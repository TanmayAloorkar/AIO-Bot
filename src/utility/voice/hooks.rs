//! Live behaviour: temporary rooms (create on join, delete when empty, sweep leftovers) and restore-button dispatch.

use super::logic::{self, MAX_ROOMS, ROOM_EMPTY_DELAY};
use super::store;
use crate::Data;
use poise::serenity_prelude::{self as serenity, ChannelId, ChannelType, CreateChannel, GuildId, UserId, VoiceState};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

static RECENT: LazyLock<Mutex<HashMap<u64, Instant>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static EDITS: LazyLock<Mutex<HashMap<u64, Vec<Instant>>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static LAST_SWEEP: Mutex<Option<Instant>> = Mutex::new(None);

/// People in a voice channel now (`usize::MAX` when the server isn't cached, so nothing gets deleted by mistake).
fn occupants(ctx: &serenity::Context, guild: GuildId, channel: ChannelId) -> usize {
    ctx.cache.guild(guild).map_or(usize::MAX, |g| g.voice_states.values().filter(|v| v.channel_id == Some(channel)).count())
}

/// The voice channel a member is in right now.
pub fn voice_channel_of(ctx: &serenity::Context, guild: GuildId, user: UserId) -> Option<ChannelId> {
    ctx.cache.guild(guild)?.voice_states.get(&user)?.channel_id
}

/// Counts a rename or limit change of a room against Discord's budget; false when it would have to wait.
pub fn edit_budget(channel: ChannelId) -> bool {
    let mut m = EDITS.lock().unwrap_or_else(|e| e.into_inner());
    let list = m.entry(channel.get()).or_default();
    list.retain(|t| t.elapsed() < Duration::from_secs(600));
    let ages: Vec<Duration> = list.iter().map(Instant::elapsed).collect();
    if !logic::edits_allowed(&ages) {
        return false;
    }
    list.push(Instant::now());
    true
}

fn start_ok(user: u64) -> bool {
    let mut m = RECENT.lock().unwrap_or_else(|e| e.into_inner());
    m.retain(|_, t| t.elapsed() < logic::ROOM_COOLDOWN * 3);
    if !logic::cooldown_ok(m.get(&user).map(Instant::elapsed)) {
        return false;
    }
    m.insert(user, Instant::now());
    true
}

pub async fn on_voice(ctx: &serenity::Context, data: &Data, old: Option<&VoiceState>, new: &VoiceState) {
    let Some(guild) = new.guild_id else { return };
    if guild != data.home_guild {
        return;
    }
    let was = old.and_then(|o| o.channel_id);
    if was == new.channel_id {
        return;
    }
    if let Some(c) = was {
        schedule_empty_check(ctx, data, guild, c).await;
    }
    if let Some(c) = new.channel_id {
        maybe_create(ctx, data, guild, c, new).await;
    }
}

async fn schedule_empty_check(ctx: &serenity::Context, data: &Data, guild: GuildId, channel: ChannelId) {
    if !matches!(store::room(&data.db, channel.get() as i64).await, Ok(Some(_))) {
        return;
    }
    let (ctx, data) = (ctx.clone(), data.clone());
    tokio::spawn(async move {
        tokio::time::sleep(ROOM_EMPTY_DELAY).await;
        delete_if_empty(&ctx, &data, guild, channel).await;
    });
}

async fn delete_if_empty(ctx: &serenity::Context, data: &Data, guild: GuildId, channel: ChannelId) {
    if occupants(ctx, guild, channel) != 0 {
        return;
    }
    match channel.delete(&ctx.http).await {
        Ok(_) => {}
        Err(serenity::Error::Http(e)) if e.status_code().is_some_and(|s| s.as_u16() == 404) => {}
        Err(e) => {
            tracing::warn!("voice: deleting an empty room failed: {e}");
            return;
        }
    }
    let _ = store::delete_room(&data.db, channel.get() as i64).await;
}

async fn maybe_create(ctx: &serenity::Context, data: &Data, guild: GuildId, channel: ChannelId, state: &VoiceState) {
    let Ok(Some(creator)) = store::get_creator(&data.db, channel.get() as i64).await else { return };
    let Some(member) = state.member.as_ref() else { return };
    if member.user.bot || !start_ok(member.user.id.get()) {
        return;
    }
    let rooms = store::rooms(&data.db, guild.get() as i64).await.unwrap_or_default();
    if rooms.len() >= MAX_ROOMS {
        tracing::warn!("voice: {MAX_ROOMS} temporary rooms already exist, not creating another");
        return;
    }
    let (parent, overwrites) = ctx.cache.guild(guild).and_then(|g| g.channels.get(&channel).map(|c| (c.parent_id, c.permission_overwrites.clone()))).unwrap_or_default();
    let number = rooms.iter().filter(|r| r.creator_id == creator.channel_id).count() + 1;
    let name = logic::room_name(&creator.template, member.display_name(), number);
    let mut build = CreateChannel::new(name).kind(ChannelType::Voice).user_limit(creator.user_limit.max(0) as u32).permissions(logic::room_overwrites(&overwrites, member.user.id));
    if let Some(p) = parent {
        build = build.category(p);
    }
    let room = match guild.create_channel(&ctx.http, build).await {
        Ok(r) => r,
        Err(e) => {
            tracing::warn!("voice: creating a room failed: {e}");
            return;
        }
    };
    if let Err(e) = store::add_room(&data.db, room.id.get() as i64, guild.get() as i64, member.user.id.get() as i64, creator.channel_id).await {
        tracing::warn!("voice: saving a room failed: {e}");
        let _ = room.id.delete(&ctx.http).await;
        return;
    }
    if let Err(e) = guild.move_member(&ctx.http, member.user.id, room.id).await {
        // They left before the move, or I can't move them: the empty room goes in a few seconds.
        tracing::warn!("voice: moving a member into their room failed: {e}");
        schedule_empty_check(ctx, data, guild, room.id).await;
    }
}

/// Deletes rooms that were left behind (a restart, a missed event) and forgets rooms whose channel is gone; at most every 10 minutes.
pub async fn sweep(ctx: &serenity::Context, data: &Data) {
    {
        let mut last = LAST_SWEEP.lock().unwrap_or_else(|e| e.into_inner());
        if last.is_some_and(|t| t.elapsed() < Duration::from_secs(600)) {
            return;
        }
        if ctx.cache.guild(data.home_guild).is_none() {
            return; // not cached yet; try again next tick
        }
        *last = Some(Instant::now());
    }
    let rooms = store::rooms(&data.db, data.home_guild.get() as i64).await.unwrap_or_default();
    for r in rooms {
        let id = ChannelId::new(r.channel_id as u64);
        let exists = ctx.cache.guild(data.home_guild).is_some_and(|g| g.channels.contains_key(&id));
        if !exists {
            let _ = store::delete_room(&data.db, r.channel_id).await;
        } else if (chrono::Utc::now() - r.created_at).num_seconds() > 30 {
            delete_if_empty(ctx, data, data.home_guild, id).await;
        }
    }
}

pub async fn on_channel_delete(data: &Data, channel: &serenity::GuildChannel) {
    if let Err(e) = store::forget_channel(&data.db, channel.id.get() as i64).await {
        tracing::warn!("voice: forgetting a deleted channel failed: {e}");
    }
}

/// Restore buttons (`bk:`).
pub async fn handle(ctx: &serenity::Context, data: &Data, interaction: &serenity::Interaction) {
    let serenity::Interaction::Component(ci) = interaction else { return };
    let Some(bk) = logic::Bk::parse(&ci.data.custom_id) else { return };
    if let Err(e) = super::restore::on_component(ctx, data, ci, bk).await {
        tracing::warn!("voice: restore button failed: {e}");
        // Answer anyway so Discord doesn't show "This interaction failed" (a no-op if the button was already answered).
        let r = serenity::CreateInteractionResponse::UpdateMessage(serenity::CreateInteractionResponseMessage::new().embed(crate::reply::refused("Something went wrong. Nothing was changed. Run /backup restore again.", false)).components(vec![]));
        let _ = ci.create_response(&ctx.http, r).await;
    }
}
