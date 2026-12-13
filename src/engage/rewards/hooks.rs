//! Live behaviour for rewards: XP from messages, level-ups and milestone roles, event check-ins and the spotlight.

use super::logic::{self, Card, Rw};
use super::store::{self, RewardSettings};
use crate::invoker::Invoker;
use crate::panel::flows::outcome_of;
use crate::utility::members::commands::role_is_safe;
use crate::{Data, Error, UserError};
use chrono::{DateTime, Utc};
use poise::serenity_prelude::{
    self as serenity, ChannelId, CreateAllowedMentions, CreateEmbed, CreateInteractionResponse, CreateInteractionResponseMessage, CreateMessage, EditMessage, GuildId, Message, MessageType, RoleId, UserId,
};
use std::collections::HashMap;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};
use tokio::sync::RwLock;

static CFG: RwLock<Option<(Instant, Arc<RewardSettings>)>> = RwLock::const_new(None);
static LAST_XP: StdMutex<Option<HashMap<u64, DateTime<Utc>>>> = StdMutex::new(None);

/// The settings, cached for 20 seconds (and dropped when they change).
pub async fn cfg(data: &Data) -> Option<Arc<RewardSettings>> {
    if let Some((t, s)) = CFG.read().await.as_ref() {
        if t.elapsed() < Duration::from_secs(20) {
            return Some(s.clone());
        }
    }
    let s = Arc::new(store::settings(&data.db, data.home_guild.get() as i64).await.ok()?);
    *CFG.write().await = Some((Instant::now(), s.clone()));
    Some(s)
}

pub async fn invalidate() {
    *CFG.write().await = None;
}

/// Records that a member earned XP now; false when they are still on cooldown. Keeps the map from growing without bound.
fn try_earn(user: u64, now: DateTime<Utc>, cooldown: i32) -> bool {
    let mut g = LAST_XP.lock().unwrap_or_else(|e| e.into_inner());
    let map = g.get_or_insert_with(HashMap::new);
    if !logic::can_earn(map.get(&user).copied(), now, cooldown) {
        return false;
    }
    if map.len() > 20_000 {
        map.retain(|_, t| (now - *t).num_seconds() < 3600);
    }
    map.insert(user, now);
    true
}

async fn quarantined(data: &Data, user: UserId) -> bool {
    crate::safety::store::quarantine_get(&data.db, data.home_guild.get() as i64, user.get() as i64).await.map(|q| q.is_some()).unwrap_or(true)
}

// ---- XP ----

pub async fn on_message(ctx: &serenity::Context, data: &Data, msg: &Message) {
    let Some(guild) = msg.guild_id.filter(|g| *g == data.home_guild) else { return };
    if msg.author.bot || !matches!(msg.kind, MessageType::Regular | MessageType::InlineReply) || (msg.content.trim().is_empty() && msg.attachments.is_empty()) {
        return;
    }
    let Some(s) = cfg(data).await else { return };
    if !s.xp_enabled || s.ignored_channels.contains(&(msg.channel_id.get() as i64)) {
        return;
    }
    // A thread counts as its parent channel for the ignore list.
    let parent = ctx.cache.guild(guild).and_then(|g| g.threads.iter().find(|t| t.id == msg.channel_id).and_then(|t| t.parent_id));
    if parent.is_some_and(|p| s.ignored_channels.contains(&(p.get() as i64))) {
        return;
    }
    let now = Utc::now();
    if !try_earn(msg.author.id.get(), now, s.xp_cooldown) {
        return;
    }
    if quarantined(data, msg.author.id).await {
        return;
    }
    let amount = logic::roll_xp(s.xp_min, s.xp_max, rand_u32());
    if let Err(e) = grant_xp(ctx, data, &s, guild, msg.author.id, amount, true, Some(msg.channel_id)).await {
        tracing::warn!("engage: awarding XP failed: {e:?}");
    }
}

fn rand_u32() -> u32 {
    use std::hash::{BuildHasher, Hasher};
    std::collections::hash_map::RandomState::new().build_hasher().finish() as u32 % 1_000_000
}

/// Adds XP (a message, or an event bonus) and handles a level-up exactly once: the announcement and the milestone roles.
#[allow(clippy::too_many_arguments)]
pub async fn grant_xp(ctx: &serenity::Context, data: &Data, s: &RewardSettings, guild: GuildId, user: UserId, amount: i64, message: bool, here: Option<ChannelId>) -> Result<(), Error> {
    let (g, u) = (guild.get() as i64, user.get() as i64);
    let (xp, stored) = if message { store::award_xp(&data.db, g, u, amount).await? } else { store::add_bonus_xp(&data.db, g, u, amount).await? };
    let level = logic::level_for(xp);
    if level == 0 || level <= stored || !store::claim_level(&data.db, g, u, level).await? {
        return Ok(());
    }
    if s.levelup_enabled {
        let channel = s.levelup_channel.map(|c| ChannelId::new(c as u64)).or(here);
        if let Some(ch) = channel {
            let text = logic::fill_levelup(&s.levelup_text, &format!("<@{u}>"), level);
            let m = CreateMessage::new().embed(logic::levelup_embed(&text)).content(format!("<@{u}>")).allowed_mentions(CreateAllowedMentions::new().users([user]));
            if let Err(e) = ch.send_message(&ctx.http, m).await {
                tracing::warn!("engage: level-up message failed: {e}");
            }
        }
    }
    sync_roles(ctx, data, s, guild, user, level).await;
    Ok(())
}

// ---- Milestone roles ----

/// Whether a role can be handed out by the bot: a real role, not managed, no staff permissions, below the bot.
pub async fn role_grantable(ctx: &serenity::Context, guild: GuildId, role: i64) -> bool {
    let Ok(top) = crate::safety::quarantine::bot_top(ctx, guild).await else { return false };
    ctx.cache.guild(guild).is_some_and(|g| g.roles.get(&RoleId::new(role as u64)).is_some_and(|r| !r.managed && r.id.get() != guild.get() && role_is_safe(r.permissions) && r.position < top))
}

/// Gives a member the milestone roles their level calls for. Lower milestones are taken away only in "replace" mode, and all of them after a level reset.
/// Roles are re-checked for safety each time they are given, and quarantined members get none.
pub async fn sync_roles(ctx: &serenity::Context, data: &Data, s: &RewardSettings, guild: GuildId, user: UserId, level: i32) {
    let Ok(map) = store::level_roles(&data.db, guild.get() as i64).await else { return };
    if map.is_empty() {
        return;
    }
    let Ok(member) = guild.member(ctx, user).await else { return };
    let (keep, drop) = logic::milestone_roles(&map, level, s.replace_roles);
    // Quarantine strips roles; a milestone must not hand access back.
    let keep = if quarantined(data, user).await { vec![] } else { keep };
    for r in keep {
        let id = RoleId::new(r as u64);
        if !member.roles.contains(&id) && role_grantable(ctx, guild, r).await {
            if let Err(e) = ctx.http.add_member_role(guild, user, id, Some("Level milestone")).await {
                tracing::warn!("engage: milestone role failed: {e}");
            }
        }
    }
    for r in drop {
        let id = RoleId::new(r as u64);
        if member.roles.contains(&id) {
            let _ = ctx.http.remove_member_role(guild, user, id, Some("Level milestone")).await;
        }
    }
}

/// Brings everyone who already has levels in line with a changed milestone map, a few per second, in the background.
pub fn resync_all(ctx: &serenity::Context, data: &Data) {
    let (ctx, data) = (ctx.clone(), data.clone());
    tokio::spawn(async move {
        let guild = data.home_guild;
        let Some(s) = cfg(&data).await else { return };
        let rows: Vec<(i64, i32)> = sqlx::query_as("SELECT user_id, level FROM member_stats WHERE guild_id = $1 AND level > 0 ORDER BY xp DESC LIMIT 1000").bind(guild.get() as i64).fetch_all(&data.db).await.unwrap_or_default();
        for (u, level) in rows {
            sync_roles(&ctx, &data, &s, guild, UserId::new(u as u64), level).await;
            tokio::time::sleep(Duration::from_millis(400)).await;
        }
    });
}

// ---- Profile card ----

/// The profile embed for a member (also used by the spotlight).
pub async fn card(ctx: &serenity::Context, data: &Data, guild: GuildId, user: UserId) -> Result<CreateEmbed, Error> {
    let (g, u) = (guild.get() as i64, user.get() as i64);
    let member = guild.member(ctx, user).await.map_err(|_| UserError("That member isn't in the server.".into()))?;
    let stats = store::stats(&data.db, g, u).await?;
    let xp = stats.as_ref().map_or(0, |s| s.xp);
    let rank = if xp > 0 { Some(store::xp_rank(&data.db, g, xp).await?) } else { None };
    let points = store::points_of(&data.db, g, u).await?;
    let rep = store::rep_of(&data.db, g, u).await?;
    let level = logic::level_for(xp);
    let joined = member.joined_at.map(|j| *j);
    let mut badges: Vec<String> = logic::auto_badges(member.premium_since.is_some(), joined, Utc::now(), level, rank).into_iter().map(String::from).collect();
    badges.extend(logic::badge_lines(&store::badges_of(&data.db, g, u).await?));
    let c = Card { name: member.display_name(), face: &member.face(), stats: stats.as_ref(), rank, points, rep, badges: &badges, joined };
    Ok(logic::profile_embed(&c))
}

// ---- Event check-in ----

async fn check_in(ctx: &serenity::Context, data: &Data, guild: GuildId, user: UserId, event: i64) -> Result<CreateEmbed, Error> {
    let g = guild.get() as i64;
    let Some(e) = store::get_event(&data.db, event).await?.filter(|e| e.guild_id == g) else { return Err(UserError("That event is gone.".into()).into()) };
    if e.ended || e.ends_at <= Utc::now() {
        return Err(UserError("Check-in for this event has closed.".into()).into());
    }
    if let Some(v) = e.voice_channel {
        let inside = ctx.cache.guild(guild).is_some_and(|gd| gd.voice_states.get(&user).and_then(|vs| vs.channel_id).is_some_and(|c| c.get() as i64 == v));
        if !inside {
            return Err(UserError(format!("Join <#{v}> first, then press the button.")).into());
        }
    }
    if quarantined(data, user).await {
        return Err(UserError("You can't check in right now.".into()).into());
    }
    if !store::check_in(&data.db, event, user.get() as i64).await? {
        return Err(UserError("You already checked in, or this event has ended.".into()).into());
    }
    let by = ctx.cache.current_user().id.get() as i64;
    let given = async {
        if e.points > 0 {
            if let Err(err) = store::adjust_points(&data.db, g, user.get() as i64, e.points, &format!("Event: {}", e.name), by).await? {
                return Err::<(), Error>(UserError(format!("{err:?}")).into());
            }
        }
        if e.xp > 0 {
            if let Some(s) = cfg(data).await {
                grant_xp(ctx, data, &s, guild, user, e.xp, false, None).await?;
            }
        }
        Ok(())
    }
    .await;
    if let Err(err) = given {
        let _ = store::undo_check_in(&data.db, event, user.get() as i64).await;
        return Err(err);
    }
    let mut parts = vec![];
    if e.points > 0 {
        parts.push(format!("{} points", e.points));
    }
    if e.xp > 0 {
        parts.push(format!("{} XP", e.xp));
    }
    Ok(crate::reply::done(crate::reply::Tone::Members, "Checked in", &[("Event", e.name.clone()), ("You earned", parts.join(" and "))], None))
}

// ---- Scheduler tick: close lapsed events, run the spotlight ----

pub async fn tick(ctx: &serenity::Context, data: &Data) {
    let gid = data.home_guild.get() as i64;
    if let Ok(list) = store::lapsed_events(&data.db, gid).await {
        for e in list {
            close_event(ctx, data, &e).await;
        }
    }
    let Ok(s) = store::settings(&data.db, gid).await else { return };
    if !s.spotlight_enabled || s.spotlight_channel.is_none() {
        return;
    }
    let offset = crate::utility::schedule::store::settings(&data.db, gid).await.map(|x| x.utc_offset_mins).unwrap_or(0);
    let Ok((last, _)) = store::spotlight_state(&data.db, gid).await else { return };
    let Some(key) = logic::spotlight_due(Utc::now(), offset, s.spotlight_hour, s.spotlight_days, &last) else { return };
    // Marked before it is posted, so a slow post or a restart can't run it twice.
    match store::claim_spotlight(&data.db, gid, &key).await {
        Ok(true) => {
            if let Err(e) = run_spotlight(ctx, data, &s).await {
                tracing::warn!("engage: spotlight failed: {e:?}");
            }
        }
        Ok(false) => {}
        Err(e) => tracing::warn!("engage: spotlight claim failed: {e}"),
    }
}

/// Ends an event and updates its message (button off, count shown).
pub async fn close_event(ctx: &serenity::Context, data: &Data, e: &store::RewardEvent) {
    if !store::end_event(&data.db, e.guild_id, e.id).await.unwrap_or(false) {
        return;
    }
    let count = store::checkin_count(&data.db, e.id).await.unwrap_or(0);
    if let Some(m) = e.message_id {
        let edit = EditMessage::new().embed(logic::event_closed_embed(e, count)).components(vec![logic::event_button(e.id, true)]);
        let _ = ChannelId::new(e.channel_id as u64).edit_message(&ctx.http, serenity::MessageId::new(m as u64), edit).await;
    }
}

/// Picks and posts the spotlight for the period just ended, then starts a new period. `Ok(None)` when nobody earned anything.
pub async fn run_spotlight(ctx: &serenity::Context, data: &Data, s: &RewardSettings) -> Result<Option<(UserId, i64)>, Error> {
    let g = s.guild_id;
    let Some(channel) = s.spotlight_channel else { return Err(UserError("Pick a spotlight channel first.".into()).into()) };
    let (_, prev) = store::spotlight_state(&data.db, g).await?;
    let Some((winner, value)) = store::pick_spotlight(&data.db, g, &s.spotlight_metric, prev).await? else {
        store::finish_period(&data.db, g, None).await?;
        return Ok(None);
    };
    let user = UserId::new(winner as u64);
    let guild = GuildId::new(g as u64);
    // A winner who left is skipped by marking the period done without a post.
    let Ok(member) = guild.member(ctx, user).await else {
        store::finish_period(&data.db, g, Some(winner)).await?;
        return Ok(None);
    };
    let head = logic::spotlight_embed(member.display_name(), &member.face(), value, &s.spotlight_metric, s.spotlight_days);
    let card = card(ctx, data, guild, user).await?;
    let m = CreateMessage::new().embeds(vec![head, card]).allowed_mentions(CreateAllowedMentions::new());
    let sent = ChannelId::new(channel as u64).send_message(&ctx.http, m).await;
    // The period ends and the winner is remembered even when the post failed, so the next one doesn't count both periods.
    store::finish_period(&data.db, g, Some(winner)).await?;
    sent?;
    Ok(Some((user, value)))
}

// ---- Interactions ----

fn say(res: Result<CreateEmbed, Error>) -> CreateInteractionResponse {
    CreateInteractionResponse::Message(CreateInteractionResponseMessage::new().embed(outcome_of("rewards", false, res)).ephemeral(true).allowed_mentions(CreateAllowedMentions::new()))
}

pub async fn handle(ctx: &serenity::Context, data: &Data, interaction: &serenity::Interaction) {
    let res = match interaction {
        serenity::Interaction::Component(ci) if ci.data.custom_id.starts_with("en:rw:") && ci.guild_id == Some(data.home_guild) => on_component(ctx, data, ci).await,
        serenity::Interaction::Modal(mi) if mi.data.custom_id.starts_with("en:rw:") && mi.guild_id == Some(data.home_guild) => on_modal(ctx, data, mi).await,
        _ => return,
    };
    if let Err(e) = res {
        tracing::error!("rewards interaction failed: {e:?}");
    }
}

async fn on_component(ctx: &serenity::Context, data: &Data, ci: &serenity::ComponentInteraction) -> Result<(), Error> {
    let Some(r) = logic::parse_rw(&ci.data.custom_id) else { return Ok(()) };
    let resp = match r {
        Rw::CheckIn(e) => say(check_in(ctx, data, ci.guild_id.expect("checked in handle"), ci.user.id, e).await),
        Rw::ProfileEdit => {
            let (g, u) = (ci.guild_id.expect("checked in handle").get() as i64, ci.user.id.get() as i64);
            let st = store::stats(&data.db, g, u).await?;
            CreateInteractionResponse::Modal(logic::profile_modal(st.as_ref().map_or("", |s| s.bio.as_str()), st.as_ref().and_then(|s| s.colour)))
        }
        Rw::ProfileModal => return Ok(()),
    };
    ci.create_response(&ctx.http, resp).await?;
    Ok(())
}

async fn on_modal(ctx: &serenity::Context, data: &Data, mi: &serenity::ModalInteraction) -> Result<(), Error> {
    if logic::parse_rw(&mi.data.custom_id) != Some(Rw::ProfileModal) {
        return Ok(());
    }
    mi.defer_ephemeral(&ctx.http).await?;
    let inv = Invoker::from_interaction(ctx, data, mi.guild_id.expect("checked in handle"), &mi.user);
    let v = crate::panel::flows::modal_values(mi);
    let get = |i: usize| v.get(i).cloned().unwrap_or_default();
    let res = super::commands::profile_edit_core(&inv, &get(0), &get(1)).await;
    mi.create_followup(&ctx.http, serenity::CreateInteractionResponseFollowup::new().embed(outcome_of("rewards", false, res)).ephemeral(true).allowed_mentions(CreateAllowedMentions::new())).await?;
    Ok(())
}
