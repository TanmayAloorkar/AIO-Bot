//! Live behaviour for giveaways: posting, entering and leaving, the automatic draw, rerolls and the scheduler tick.

use super::logic::{self, Facts, Gw};
use super::store::{self, Giveaway};
use crate::engage::rewards::{logic as rl, store as rs};
use crate::panel::flows::outcome_of;
use crate::reply::{self, Tone};
use crate::{Data, Error, UserError};
use chrono::{DateTime, Timelike, Utc};
use poise::serenity_prelude::{
    self as serenity, ChannelId, CreateAllowedMentions, CreateEmbed, CreateInteractionResponse, CreateInteractionResponseMessage, CreateMessage, EditMessage, GuildId, MessageId, RoleId, UserId,
};
use std::collections::HashMap;
use std::sync::Mutex as StdMutex;

static LAST_REFRESH: StdMutex<Option<HashMap<i64, DateTime<Utc>>>> = StdMutex::new(None);
/// Members checked per draw at most, so a huge entry list can't stall the scheduler.
const MAX_CHECKS: usize = 200;

// ---- Facts ----

/// What the requirements need to know about a member (`None` when they are no longer in the server).
pub async fn facts(ctx: &serenity::Context, data: &Data, guild: GuildId, user: UserId) -> Option<Facts> {
    let member = guild.member(ctx, user).await.ok()?;
    let (g, u) = (guild.get() as i64, user.get() as i64);
    let xp = rs::stats(&data.db, g, u).await.ok()?.map_or(0, |s| s.xp);
    let points = rs::points_of(&data.db, g, u).await.ok()?;
    let quarantined = crate::safety::store::quarantine_get(&data.db, g, u).await.map(|q| q.is_some()).unwrap_or(true);
    Some(Facts { roles: member.roles.iter().map(|r| r.get() as i64).collect(), level: rl::level_for(xp), points, joined: member.joined_at.map(|j| *j), quarantined, bot: member.user.bot })
}

fn role_exists(ctx: &serenity::Context, guild: GuildId, role: i64) -> bool {
    // An empty cache (just after a restart) counts as "exists"; the member's own roles still decide.
    ctx.cache.guild(guild).is_none_or(|g| g.roles.contains_key(&RoleId::new(role as u64)))
}

async fn qualifies(ctx: &serenity::Context, data: &Data, g: &Giveaway, user: i64) -> bool {
    let guild = GuildId::new(g.guild_id as u64);
    let Some(f) = facts(ctx, data, guild, UserId::new(user as u64)).await else { return false };
    logic::unmet(&logic::reqs_of(g), &f, Utc::now(), g.req_role.is_none_or(|r| role_exists(ctx, guild, r))).is_empty()
}

// ---- Posting and updating the message ----

async fn render(data: &Data, g: &Giveaway) -> (CreateEmbed, Vec<serenity::CreateActionRow>) {
    let entries = store::entry_count(&data.db, g.id).await.unwrap_or(0);
    let winners = if g.status == "ended" { store::winners(&data.db, g.id).await.unwrap_or_default() } else { vec![] };
    (logic::giveaway_embed(g, entries, &winners), logic::enter_row(g.id, g.status != "running"))
}

/// Edits the giveaway message to match its current state (best effort: a deleted message is not an error).
pub async fn update_message(ctx: &serenity::Context, data: &Data, g: &Giveaway) {
    let Some(m) = g.message_id else { return };
    let (embed, rows) = render(data, g).await;
    let _ = ChannelId::new(g.channel_id as u64).edit_message(&ctx.http, MessageId::new(m as u64), EditMessage::new().embed(embed).components(rows)).await;
}

/// The entry count on the message follows entries, at most every few seconds.
async fn refresh_count(ctx: &serenity::Context, data: &Data, g: &Giveaway) {
    let now = Utc::now();
    {
        let mut m = LAST_REFRESH.lock().unwrap_or_else(|e| e.into_inner());
        let map = m.get_or_insert_with(HashMap::new);
        if !logic::refresh_due(map.get(&g.id).copied(), now) {
            return;
        }
        if map.len() > 500 {
            map.clear();
        }
        map.insert(g.id, now);
    }
    update_message(ctx, data, g).await;
}

/// Posts a giveaway that has just been started.
async fn post(ctx: &serenity::Context, data: &Data, g: &Giveaway) -> Result<(), Error> {
    let (embed, rows) = render(data, g).await;
    let m = CreateMessage::new().embed(embed).components(rows).allowed_mentions(CreateAllowedMentions::new());
    let sent = ChannelId::new(g.channel_id as u64).send_message(&ctx.http, m).await?;
    store::set_message(&data.db, g.id, sent.id.get() as i64).await?;
    Ok(())
}

/// Starts a scheduled giveaway whose time has come, once. `Ok(false)` when someone else already did.
pub async fn start(ctx: &serenity::Context, data: &Data, id: i64) -> Result<bool, Error> {
    if !store::claim_start(&data.db, id).await? {
        return Ok(false);
    }
    let Some(g) = store::get(&data.db, id).await? else { return Ok(false) };
    if let Err(e) = post(ctx, data, &g).await {
        // A giveaway that can't be posted is cancelled rather than left running without a message.
        let by = crate::changes::ChangeBy { user: ctx.cache.current_user().id.get() as i64, source: crate::changes::Source::Panel };
        let _ = store::cancel(&data.db, g.guild_id, id, &by).await;
        return Err(UserError(format!("I couldn't post in <#{}>: {e}", g.channel_id)).into());
    }
    Ok(true)
}

// ---- The draw ----

/// Picks up to `need` winners from the entrants who still qualify, never from `exclude`.
async fn draw(ctx: &serenity::Context, data: &Data, g: &Giveaway, need: usize, exclude: &[i64]) -> Result<Vec<i64>, Error> {
    // A deleted required role can't be met by anyone; don't spend checks on it.
    if g.req_role.is_some_and(|r| !role_exists(ctx, GuildId::new(g.guild_id as u64), r)) {
        return Ok(vec![]);
    }
    let mut pool = store::entrants(&data.db, g.id).await?;
    let (mut won, mut checked, mut skip): (Vec<i64>, usize, Vec<i64>) = (vec![], 0, exclude.to_vec());
    while won.len() < need && checked < MAX_CHECKS && !pool.is_empty() {
        let batch = store::pick_random(&data.db, &pool, &skip, ((need - won.len()) * 2).clamp(4, 20) as i64).await?;
        if batch.is_empty() {
            break;
        }
        for u in batch {
            checked += 1;
            skip.push(u);
            if won.len() < need && qualifies(ctx, data, g, u).await {
                won.push(u);
            }
        }
        pool.retain(|u| !skip.contains(u));
    }
    Ok(won)
}

async fn announce(ctx: &serenity::Context, data: &Data, g: &Giveaway, winners: &[i64], reroll: bool) {
    let users: Vec<UserId> = winners.iter().map(|u| UserId::new(*u as u64)).collect();
    let text = logic::announce_text(&g.prize, winners, reroll);
    let m = CreateMessage::new().content(text).allowed_mentions(CreateAllowedMentions::new().users(users.clone()));
    if let Err(e) = ChannelId::new(g.channel_id as u64).send_message(&ctx.http, m).await {
        tracing::warn!("giveaway: announcing winners failed: {e}");
    }
    if store::settings(&data.db, g.guild_id).await.is_ok_and(|s| s.dm_winners) {
        for u in users {
            if let Ok(dm) = u.create_dm_channel(&ctx.http).await {
                let _ = dm.send_message(&ctx.http, CreateMessage::new().content(format!("You won **{}**{}", g.prize, if reroll { " (reroll)" } else { "" })).allowed_mentions(CreateAllowedMentions::new())).await;
            }
        }
    }
}

/// Ends a running giveaway once: the draw, the saved winners, the edited message and the announcement. `Ok(false)` when it wasn't running.
pub async fn end(ctx: &serenity::Context, data: &Data, id: i64) -> Result<bool, Error> {
    if !store::claim_end(&data.db, id).await? {
        return Ok(false);
    }
    let Some(g) = store::get(&data.db, id).await? else { return Ok(false) };
    let drawn = async {
        let winners = draw(ctx, data, &g, g.winners_count as usize, &[]).await?;
        store::save_winners(&data.db, id, &winners).await?;
        Ok::<_, Error>(winners)
    }
    .await;
    let winners = match drawn {
        Ok(w) => w,
        Err(e) => {
            // The draw failed after the claim: put it back so the next tick tries again.
            let _ = store::reopen(&data.db, id).await;
            return Err(e);
        }
    };
    update_message(ctx, data, &g).await;
    announce(ctx, data, &g, &winners, false).await;
    Ok(true)
}

/// Draws new winners for an ended giveaway, never from past winners. Returns the new ones (empty when nobody else qualifies).
pub async fn reroll(ctx: &serenity::Context, data: &Data, g: &Giveaway, count: usize) -> Result<Vec<i64>, Error> {
    let past = store::winners(&data.db, g.id).await?;
    let new = draw(ctx, data, g, count, &past).await?;
    if new.is_empty() {
        return Ok(new);
    }
    store::save_winners(&data.db, g.id, &new).await?;
    update_message(ctx, data, g).await;
    announce(ctx, data, g, &new, true).await;
    Ok(new)
}

// ---- Scheduler tick ----

pub async fn tick(ctx: &serenity::Context, data: &Data) {
    let gid = data.home_guild.get() as i64;
    if let Ok(list) = store::due_to_start(&data.db, gid).await {
        for g in list {
            if let Err(e) = start(ctx, data, g.id).await {
                tracing::warn!("giveaway: starting {} failed: {e:?}", g.id);
            }
        }
    }
    if let Ok(list) = store::due_to_end(&data.db, gid).await {
        for g in list {
            if let Err(e) = end(ctx, data, g.id).await {
                tracing::warn!("giveaway: ending {} failed: {e:?}", g.id);
            }
        }
    }
    // Once an hour, tidy giveaways ended over 90 days ago.
    let now = Utc::now();
    if now.minute() == 0 && now.second() < 30 {
        let _ = store::prune(&data.db, 90).await;
    }
}

// ---- Interactions ----

fn say(res: Result<CreateEmbed, Error>) -> CreateInteractionResponse {
    CreateInteractionResponse::Message(CreateInteractionResponseMessage::new().embed(outcome_of("giveaway", false, res)).ephemeral(true).allowed_mentions(CreateAllowedMentions::new()))
}

pub async fn handle(ctx: &serenity::Context, data: &Data, interaction: &serenity::Interaction) {
    let serenity::Interaction::Component(ci) = interaction else { return };
    if !ci.data.custom_id.starts_with("en:gw:") || ci.guild_id != Some(data.home_guild) {
        return;
    }
    if let Err(e) = on_component(ctx, data, ci).await {
        tracing::error!("giveaway interaction failed: {e:?}");
    }
}

async fn on_component(ctx: &serenity::Context, data: &Data, ci: &serenity::ComponentInteraction) -> Result<(), Error> {
    let Some(action) = logic::parse_gw(&ci.data.custom_id) else { return Ok(()) };
    let guild = ci.guild_id.expect("checked in handle");
    let user = ci.user.id.get() as i64;
    // The reply goes out first (Discord wants it within 3 seconds); the message's entry count is updated afterwards.
    let mut refresh: Option<Giveaway> = None;
    let resp = match action {
        Gw::Leave(id) => match store::leave(&data.db, id, user).await? {
            false => say(Err(UserError("You weren't entered, or the giveaway has ended.".into()).into())),
            true => {
                refresh = store::get(&data.db, id).await?;
                say(Ok(reply::done(Tone::Members, "You left the giveaway", &[], None)))
            }
        },
        Gw::Enter(id) => {
            let g = store::get(&data.db, id).await?.filter(|g| g.guild_id == guild.get() as i64);
            let Some(g) = g.filter(|g| g.status == "running" && g.ends_at > Utc::now()) else { return answer(ctx, ci, say(Err(UserError("This giveaway has ended.".into()).into()))).await };
            if store::has_entered(&data.db, id, user).await? {
                let r = CreateInteractionResponse::Message(
                    CreateInteractionResponseMessage::new().embed(reply::done(Tone::Members, "You're already entered", &[("Giveaway", g.prize.clone())], Some("Press the button to leave."))).components(logic::leave_row(id)).ephemeral(true),
                );
                return answer(ctx, ci, r).await;
            }
            let Some(f) = facts(ctx, data, guild, ci.user.id).await else { return answer(ctx, ci, say(Err(UserError("I couldn't look you up. Try again.".into()).into()))).await };
            let unmet = logic::unmet(&logic::reqs_of(&g), &f, Utc::now(), g.req_role.is_none_or(|r| role_exists(ctx, guild, r)));
            if !unmet.is_empty() {
                return answer(ctx, ci, say(Err(UserError(unmet.join("\n")).into()))).await;
            }
            match store::enter(&data.db, id, user).await? {
                store::Entered::Added => {
                    let r = say(Ok(reply::done(Tone::Members, "You're in", &[("Giveaway", g.prize.clone()), ("Ends", format!("<t:{}:R>", g.ends_at.timestamp()))], Some("Good luck!"))));
                    refresh = Some(g);
                    r
                }
                store::Entered::Already => say(Ok(reply::done(Tone::Members, "You're already entered", &[], None))),
                store::Entered::Full => say(Err(UserError("This giveaway has reached its entry limit.".into()).into())),
                store::Entered::Closed => say(Err(UserError("This giveaway has ended.".into()).into())),
            }
        }
    };
    answer(ctx, ci, resp).await?;
    if let Some(g) = refresh {
        refresh_count(ctx, data, &g).await;
    }
    Ok(())
}

async fn answer(ctx: &serenity::Context, ci: &serenity::ComponentInteraction, r: CreateInteractionResponse) -> Result<(), Error> {
    ci.create_response(&ctx.http, r).await?;
    Ok(())
}
