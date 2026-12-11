//! Standby (spec §6): sub-staff switch on a temporary role and a limited command set.
use super::ids::StaffId;
use super::logic::{extend_to, Audience, EXTEND_MINS, WARN_BEFORE_MINS};
use super::status;
use super::store::{self, AlreadyActive, StandbySession};
use crate::invoker::Invoker;
use crate::logging::{send_log, LogCategory};
use crate::moderation::jobs::{self, Job, JobKind};
use crate::moderation::perms::{is_absent, require_manage_server, require_member};
use crate::panel::flows::outcome_of;
use crate::reply::{self, Tone, BAR, CLOSED};
use crate::{Data, Error, UserError};
use chrono::{DateTime, Duration, Utc};
use poise::serenity_prelude::{
    self as serenity, ButtonStyle, ChannelId, ComponentInteraction, CreateActionRow, CreateButton, CreateEmbed, CreateInteractionResponse, CreateInteractionResponseMessage,
    CreateMessage, EditInteractionResponse, EditMessage, GuildId, MessageId, RoleId, UserId,
};

const DEFAULT_MINS: i64 = 60;
const REASON_MAX: usize = 500;

fn ue(s: impl Into<String>) -> Error {
    UserError(s.into()).into()
}

fn cut(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

// ---- pure ----

/// A warning only makes sense while the session still runs and its end is ahead.
pub fn should_warn(session_ended: bool, ends: DateTime<Utc>, now: DateTime<Utc>) -> bool {
    !session_ended && now <= ends
}

/// Why a start is refused, first reason wins.
pub fn start_check(substaff: bool, blocked: bool, active: bool, role_set: bool, mins: i64, max_mins: i32) -> Result<(), String> {
    if !substaff {
        return Err("Only members with a sub-staff role can go on Standby.".into());
    }
    if blocked {
        return Err("This member is blocked from Standby.".into());
    }
    if active {
        return Err("Standby is already on.".into());
    }
    if !role_set {
        return Err("No Standby role is set. Ask an admin to set one.".into());
    }
    if mins < 1 {
        return Err("Standby lasts at least 1 minute.".into());
    }
    if mins > max_mins as i64 {
        return Err(format!("The Standby maximum is {max_mins} minutes."));
    }
    Ok(())
}

fn how_label(how: &str) -> &'static str {
    match how {
        "expired" => "time ran out",
        "self" => "ended by the member",
        "admin" => "ended by an admin",
        "role_lost" => "sub-staff role lost",
        "blocked" => "blocked from Standby",
        _ => "failed to start",
    }
}

fn until(t: DateTime<Utc>) -> String {
    format!("<t:{ts}:t> (<t:{ts}:R>)", ts = t.timestamp())
}

/// The staff-channel announcement; `ended` is the `how` once the session is over.
pub fn announce_embed(s: &StandbySession, commands: &[String], ended: Option<&str>) -> CreateEmbed {
    let cmds = if commands.is_empty() { "none".to_string() } else { commands.join(", ") };
    let (title, colour, when) = match ended {
        None => ("On Standby".to_string(), BAR, "Until"),
        Some(h) => (format!("Standby ended ({})", how_label(h)), CLOSED, "Was until"),
    };
    CreateEmbed::new()
        .colour(colour)
        .title(title)
        .field("Who", format!("<@{}>", s.user_id), true)
        .field(when, until(s.ends_at), true)
        .field("Reason", cut(&s.reason, 1024), false)
        .field("Allowed commands", cut(&cmds, 1024), false)
}

pub fn announce_rows(id: i64) -> Vec<CreateActionRow> {
    vec![CreateActionRow::Buttons(vec![
        CreateButton::new(StaffId::StandbyEnd(id).encode()).label("End Standby").style(ButtonStyle::Danger),
        CreateButton::new(StaffId::StandbyBlock(id).encode()).label("Block from Standby").style(ButtonStyle::Secondary),
    ])]
}

/// The private 5-minute notice; Extend is disabled with a note when the cap is reached.
pub fn warn_message(s: &StandbySession, can_extend: bool) -> CreateMessage {
    let mut d = format!("Your Standby ends {}.", until(s.ends_at));
    if !can_extend {
        d.push_str("\nIt can't be extended: it's at the maximum length.");
    }
    let e = CreateEmbed::new().colour(BAR).title(format!("Standby ends in {WARN_BEFORE_MINS} minutes")).description(d);
    let row = CreateActionRow::Buttons(vec![
        CreateButton::new(StaffId::StandbyExtend(s.id).encode()).label(format!("Extend {EXTEND_MINS} min")).style(ButtonStyle::Primary).disabled(!can_extend),
        CreateButton::new(StaffId::StandbyEnd(s.id).encode()).label("End now").style(ButtonStyle::Secondary),
    ]);
    CreateMessage::new().embed(e).components(vec![row])
}

fn log_embed(title: &str, s: &StandbySession, how: Option<&str>, by: Option<i64>) -> CreateEmbed {
    let mut lines = vec![
        ("Member", format!("<@{}>", s.user_id)),
        ("Started", format!("<t:{}:f>", s.started_at.timestamp())),
        ("Ends", format!("<t:{}:f>", s.ends_at.timestamp())),
        ("Duration", crate::duration::format_duration(s.ends_at - s.started_at)),
        ("Reason", s.reason.clone()),
    ];
    if let Some(h) = how {
        lines.push(("Ended", how_label(h).to_string()));
    }
    if let Some(b) = by {
        lines.push(("By", format!("<@{b}>")));
    }
    reply::done(Tone::Panel, title, &lines, None)
}

// ---- flows ----

async fn admin_only(inv: &Invoker<'_>) -> Result<(), Error> {
    require_manage_server(inv).await.map_err(|e| if e.is::<UserError>() { ue("You need Manage Server to do that.") } else { e })
}

fn gid_of(s: &StandbySession) -> GuildId {
    GuildId::new(s.guild_id as u64)
}

fn uid_of(s: &StandbySession) -> UserId {
    UserId::new(s.user_id as u64)
}

async fn schedule_jobs(data: &Data, s: &StandbySession) -> sqlx::Result<()> {
    jobs::schedule(&data.db, s.guild_id, JobKind::StandbyEnd, s.id, s.ends_at).await?;
    let warn_at = s.ends_at - Duration::minutes(WARN_BEFORE_MINS);
    if warn_at > Utc::now() {
        jobs::schedule(&data.db, s.guild_id, JobKind::StandbyWarn, s.id, warn_at).await?;
    }
    Ok(())
}

async fn cancel_jobs(data: &Data, s: &StandbySession) -> sqlx::Result<()> {
    jobs::cancel(&data.db, s.guild_id, JobKind::StandbyEnd, s.id).await?;
    jobs::cancel(&data.db, s.guild_id, JobKind::StandbyWarn, s.id).await?;
    Ok(())
}

async fn edit_announcement(ctx: &serenity::Context, data: &Data, s: &StandbySession, ended: Option<&str>) {
    let (Some(ch), Some(m)) = (s.announce_channel, s.announce_message) else { return };
    let cmds = match store::get_settings(&data.db, s.guild_id).await {
        Ok(ss) => ss.standby_commands,
        Err(e) => {
            tracing::warn!("standby announcement: settings read failed: {e}");
            return;
        }
    };
    let rows = if ended.is_some() { vec![] } else { announce_rows(s.id) };
    let edit = EditMessage::new().content("").embed(announce_embed(s, &cmds, ended)).components(rows);
    if let Err(e) = ChannelId::new(ch as u64).edit_message(&ctx.http, MessageId::new(m as u64), edit).await {
        tracing::warn!("standby #{} announcement edit failed: {e}", s.id);
    }
}

async fn announce(ctx: &serenity::Context, data: &Data, s: &StandbySession, cmds: &[String], channel: Option<i64>) {
    let Some(ch) = channel else { return };
    let (content, mentions) = status::ping(ctx, data, gid_of(s), Audience::Staff).await;
    let msg = CreateMessage::new().content(content).embed(announce_embed(s, cmds, None)).components(announce_rows(s.id)).allowed_mentions(mentions);
    match ChannelId::new(ch as u64).send_message(&ctx.http, msg).await {
        Ok(m) => {
            if let Err(e) = store::set_announce(&data.db, s.id, ch, m.id.get() as i64).await {
                tracing::warn!("standby #{} announcement id not stored: {e}", s.id);
            }
        }
        Err(e) => tracing::warn!("standby #{} announcement failed: {e}", s.id),
    }
}

/// Starts a session for `member` (the invoker, or anyone with Manage Server on their behalf).
pub async fn start(inv: &Invoker<'_>, member: UserId, mins: Option<i64>, reason: String) -> Result<CreateEmbed, Error> {
    let (ctx, data) = (inv.ctx, inv.data);
    let gid = inv.guild_id.get() as i64;
    let ss = store::get_settings(&data.db, gid).await?;
    if member != inv.user.id {
        admin_only(inv).await?;
    }
    let m = require_member(inv, member).await?;
    let reason = reason.trim().to_string();
    if reason.is_empty() {
        return Err(ue("Give a reason."));
    }
    if reason.chars().count() > REASON_MAX {
        return Err(ue(format!("The reason can be at most {REASON_MAX} characters.")));
    }
    let mins = mins.unwrap_or_else(|| DEFAULT_MINS.min(ss.standby_max_mins as i64));
    let uid = member.get() as i64;
    let substaff = m.roles.iter().any(|r| ss.substaff_roles.contains(&(r.get() as i64)));
    let blocked = store::standby_blocked(&data.db, gid, uid).await?;
    let active = store::active_standby(&data.db, gid, uid).await?.is_some();
    start_check(substaff, blocked, active, ss.standby_role.is_some(), mins, ss.standby_max_mins).map_err(ue)?;
    let (role, ends) = (ss.standby_role.unwrap_or_default(), Utc::now() + Duration::minutes(mins));
    let s = match store::start_standby(&data.db, gid, uid, &reason, ends, role).await? {
        Ok(s) => s,
        Err(AlreadyActive) => return Err(ue("Standby is already on.")),
    };
    schedule_jobs(data, &s).await?;
    if let Err(e) = ctx.http.add_member_role(inv.guild_id, member, RoleId::new(role as u64), Some("Standby started")).await {
        tracing::warn!("standby #{} role grant failed: {e}", s.id);
        cancel_jobs(data, &s).await?;
        store::end_standby(&data.db, s.id, "failed", Utc::now()).await?;
        return Err(ue("Couldn't give the Standby role. Check that it's below the bot's highest role."));
    }
    announce(ctx, data, &s, &ss.standby_commands, ss.staff_channel).await;
    send_log(&ctx.http, &data.db, inv.guild_id, LogCategory::ModActions, log_embed("Standby started", &s, None, (member != inv.user.id).then_some(inv.user.id.get() as i64))).await;
    status::refresh_board(ctx, data, inv.guild_id).await;
    Ok(reply::done(Tone::Panel, "You're on Standby", &[("Until", until(s.ends_at)), ("Reason", s.reason.clone())], Some("End it any time with /standby off.")))
}

/// Ends the invoker's own running session.
pub async fn off(inv: &Invoker<'_>) -> Result<CreateEmbed, Error> {
    let s = store::active_standby(&inv.data.db, inv.guild_id.get() as i64, inv.user.id.get() as i64).await?.ok_or_else(|| ue("You're not on Standby."))?;
    end(inv.ctx, inv.data, s.id, "self", None).await?.ok_or_else(|| ue("That session already ended."))?;
    Ok(reply::done(Tone::Panel, "Standby ended", &[], None))
}

pub async fn unblock(inv: &Invoker<'_>, user: UserId) -> Result<CreateEmbed, Error> {
    admin_only(inv).await?;
    if !store::standby_unblock(&inv.data.db, inv.guild_id.get() as i64, user.get() as i64).await? {
        return Err(ue("That member isn't blocked from Standby."));
    }
    Ok(reply::done(Tone::Panel, "Standby unblocked", &[("Member", format!("<@{}>", user.get()))], None))
}

/// A role that is gone, or a member who left, leaves nothing to remove.
fn nothing_to_remove(e: &serenity::Error) -> bool {
    is_absent(e) || matches!(e, serenity::Error::Http(serenity::HttpError::UnsuccessfulRequest(r)) if r.error.code == 10011)
}

/// Removes the role first so a failure retries (via the end job) instead of leaving permissions behind.
/// `None` when the session was already over.
pub async fn end(ctx: &serenity::Context, data: &Data, id: i64, how: &str, by: Option<i64>) -> Result<Option<StandbySession>, Error> {
    let Some(s) = store::session(&data.db, id).await?.filter(|s| s.ended_at.is_none()) else { return Ok(None) };
    if let Some(role) = s.role_id {
        match ctx.http.remove_member_role(gid_of(&s), uid_of(&s), RoleId::new(role as u64), Some("Standby ended")).await {
            Ok(()) => {}
            Err(e) if nothing_to_remove(&e) => {}
            Err(e) => return Err(e.into()),
        }
    }
    let Some(s) = store::end_standby(&data.db, id, how, Utc::now()).await? else { return Ok(None) };
    cancel_jobs(data, &s).await?;
    edit_announcement(ctx, data, &s, Some(how)).await;
    send_log(&ctx.http, &data.db, gid_of(&s), LogCategory::ModActions, log_embed("Standby ended", &s, Some(how), by)).await;
    status::refresh_board(ctx, data, gid_of(&s)).await;
    Ok(Some(s))
}

/// Ends every session past its end that the job path missed (spec §6: ended at once).
pub async fn sweep(ctx: &serenity::Context, data: &Data) {
    match store::overdue_sessions(&data.db, Utc::now()).await {
        Ok(list) => {
            for s in list {
                if let Err(e) = end(ctx, data, s.id, "expired", None).await {
                    tracing::warn!("standby sweep: ending session {} failed: {e}", s.id);
                }
            }
        }
        Err(e) => tracing::warn!("standby sweep: loading sessions failed: {e}"),
    }
}

/// Runs a Standby job; true when it is finished (a failed attempt stays due and retries).
pub async fn on_job(ctx: &serenity::Context, data: &Data, job: &Job) -> bool {
    match job.kind {
        JobKind::StandbyEnd => match end(ctx, data, job.target_id, "expired", None).await {
            Ok(_) => true,
            Err(e) => {
                tracing::warn!("standby end job {} failed, will retry: {e}", job.id);
                false
            }
        },
        JobKind::StandbyWarn => match warn_member(ctx, data, job.target_id).await {
            Ok(()) => true,
            Err(e) => {
                tracing::warn!("standby warn job {} failed, will retry: {e}", job.id);
                false
            }
        },
        // Never dispatched here; not ours to finish.
        JobKind::Unban => false,
    }
}

async fn warn_member(ctx: &serenity::Context, data: &Data, id: i64) -> Result<(), Error> {
    let Some(s) = store::session(&data.db, id).await? else { return Ok(()) };
    if !should_warn(s.ended_at.is_some(), s.ends_at, Utc::now()) {
        return Ok(());
    }
    let ss = store::get_settings(&data.db, s.guild_id).await?;
    let can = extend_to(s.started_at, s.ends_at, ss.standby_max_mins).is_some();
    // Bots can't send an ephemeral message unprompted, so the notice goes to DMs.
    if let Err(e) = uid_of(&s).direct_message(&ctx.http, warn_message(&s, can)).await {
        tracing::warn!("standby #{} 5-minute notice DM failed: {e}", s.id);
    }
    Ok(())
}

/// Losing every sub-staff role ends the member's session.
pub async fn on_member_update(ctx: &serenity::Context, data: &Data, guild: GuildId, user: UserId, roles: &[RoleId]) {
    if guild != data.home_guild {
        return;
    }
    let (gid, uid) = (guild.get() as i64, user.get() as i64);
    let res: Result<(), Error> = async {
        let Some(s) = store::active_standby(&data.db, gid, uid).await? else { return Ok(()) };
        let ss = store::get_settings(&data.db, gid).await?;
        if !roles.iter().any(|r| ss.substaff_roles.contains(&(r.get() as i64))) {
            end(ctx, data, s.id, "role_lost", None).await?;
        }
        Ok(())
    }
    .await;
    if let Err(e) = res {
        tracing::warn!("standby role-loss check for {uid} failed: {e}");
    }
}

// ---- buttons ----

async fn session_of(data: &Data, id: i64) -> Result<StandbySession, Error> {
    store::session(&data.db, id).await?.ok_or_else(|| ue("That session no longer exists."))
}

fn inv_for<'a>(ctx: &'a serenity::Context, data: &'a Data, ci: &ComponentInteraction, s: &StandbySession) -> Invoker<'a> {
    Invoker::from_interaction(ctx, data, gid_of(s), &ci.user)
}

async fn end_button(ctx: &serenity::Context, data: &Data, ci: &ComponentInteraction, id: i64) -> Result<CreateEmbed, Error> {
    let s = session_of(data, id).await?;
    let (how, by) = if ci.user.id.get() as i64 == s.user_id {
        ("self", None)
    } else {
        admin_only(&inv_for(ctx, data, ci, &s)).await?;
        ("admin", Some(ci.user.id.get() as i64))
    };
    end(ctx, data, id, how, by).await?.ok_or_else(|| ue("That session already ended."))?;
    Ok(reply::done(Tone::Panel, "Standby ended", &[("Member", format!("<@{}>", s.user_id))], None))
}

async fn block_button(ctx: &serenity::Context, data: &Data, ci: &ComponentInteraction, id: i64) -> Result<CreateEmbed, Error> {
    let s = session_of(data, id).await?;
    admin_only(&inv_for(ctx, data, ci, &s)).await?;
    store::standby_block(&data.db, s.guild_id, s.user_id).await?;
    end(ctx, data, id, "blocked", Some(ci.user.id.get() as i64)).await?;
    Ok(reply::done(Tone::Panel, "Blocked from Standby", &[("Member", format!("<@{}>", s.user_id)), ("Undo", "/standby unblock".into())], None))
}

async fn extend_button(ctx: &serenity::Context, data: &Data, ci: &ComponentInteraction, id: i64) -> Result<CreateEmbed, Error> {
    let s = session_of(data, id).await?;
    if ci.user.id.get() as i64 != s.user_id {
        return Err(ue("Only the member on Standby can extend it."));
    }
    if s.ended_at.is_some() || s.ends_at <= Utc::now() {
        return Err(ue("That Standby is already over."));
    }
    let ss = store::get_settings(&data.db, s.guild_id).await?;
    let new_end = extend_to(s.started_at, s.ends_at, ss.standby_max_mins).ok_or_else(|| ue("Standby can't go past its maximum length."))?;
    let s = store::extend_standby(&data.db, id, new_end).await?.ok_or_else(|| ue("That Standby is already over."))?;
    edit_announcement(ctx, data, &s, None).await;
    send_log(&ctx.http, &data.db, gid_of(&s), LogCategory::ModActions, log_embed("Standby extended", &s, None, None)).await;
    status::refresh_board(ctx, data, gid_of(&s)).await;
    Ok(reply::done(Tone::Panel, "Standby extended", &[("Until", until(s.ends_at))], None))
}

/// `StandbyEnd`, `StandbyBlock` and `StandbyExtend` presses, from the staff channel or the member's DMs.
pub async fn on_button(ctx: &serenity::Context, data: &Data, ci: &ComponentInteraction, id: StaffId) -> Result<(), Error> {
    ci.create_response(&ctx.http, CreateInteractionResponse::Defer(CreateInteractionResponseMessage::new().ephemeral(true))).await?;
    let res = match id {
        StaffId::StandbyEnd(n) => end_button(ctx, data, ci, n).await,
        StaffId::StandbyBlock(n) => block_button(ctx, data, ci, n).await,
        StaffId::StandbyExtend(n) => extend_button(ctx, data, ci, n).await,
        _ => Err(ue("This button is out of date.")),
    };
    let ok = res.is_ok();
    ci.edit_response(&ctx.http, EditInteractionResponse::new().embed(outcome_of(id, false, res)).components(vec![]).allowed_mentions(Default::default())).await?;
    // The DM notice has done its job: drop its buttons so they can't be pressed stale.
    if ok && ci.guild_id.is_none() {
        if let Err(e) = ci.channel_id.edit_message(&ctx.http, ci.message.id, EditMessage::new().components(vec![])).await {
            tracing::warn!("standby DM notice cleanup failed: {e}");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(ends_in: i64) -> StandbySession {
        let now = Utc::now();
        StandbySession {
            id: 7,
            guild_id: 1,
            user_id: 5,
            reason: "covering".into(),
            started_at: now,
            ends_at: now + Duration::minutes(ends_in),
            ended_at: None,
            ended_how: None,
            announce_channel: None,
            announce_message: None,
            role_id: Some(9),
        }
    }

    #[test]
    fn warn_skipped_when_past_end() {
        let now = Utc::now();
        assert!(should_warn(false, now + Duration::minutes(5), now));
        assert!(should_warn(false, now, now));
        assert!(!should_warn(false, now - Duration::seconds(1), now));
        assert!(!should_warn(true, now + Duration::minutes(5), now));
    }

    #[test]
    fn start_refusals() {
        assert_eq!(start_check(true, false, false, true, 60, 180), Ok(()));
        assert_eq!(start_check(true, false, false, true, 180, 180), Ok(()));
        assert!(start_check(false, false, false, true, 60, 180).unwrap_err().contains("sub-staff"));
        assert!(start_check(true, true, false, true, 60, 180).unwrap_err().contains("blocked"));
        assert!(start_check(true, false, true, true, 60, 180).unwrap_err().contains("already"));
        assert!(start_check(true, false, false, false, 60, 180).unwrap_err().contains("Standby role"));
        assert!(start_check(true, false, false, true, 181, 180).unwrap_err().contains("180 minutes"));
        assert!(start_check(true, false, false, true, 0, 180).is_err());
        // Not sub-staff beats every other reason; blocked beats active.
        assert!(start_check(false, true, true, false, 999, 180).unwrap_err().contains("sub-staff"));
        assert!(start_check(true, true, true, false, 999, 180).unwrap_err().contains("blocked"));
    }

    #[test]
    fn announcement_and_buttons() {
        let s = session(60);
        let v = serde_json::to_value(announce_embed(&s, &["warn".into(), "purge".into()], None)).unwrap();
        assert_eq!(v["title"], "On Standby");
        assert_eq!(v["fields"][0]["value"], "<@5>");
        assert_eq!(v["fields"][3]["value"], "warn, purge");
        let r = serde_json::to_value(announce_rows(7)).unwrap();
        let b = &r[0]["components"];
        assert_eq!((b[0]["custom_id"].as_str(), b[0]["label"].as_str()), (Some("st:se:7"), Some("End Standby")));
        assert_eq!((b[1]["custom_id"].as_str(), b[1]["label"].as_str()), (Some("st:sk:7"), Some("Block from Standby")));
        let v = serde_json::to_value(announce_embed(&s, &[], Some("admin"))).unwrap();
        assert_eq!(v["title"], "Standby ended (ended by an admin)");
        assert_eq!(v["fields"][1]["name"], "Was until");
        assert_eq!(v["fields"][3]["value"], "none");
    }

    #[test]
    fn warn_notice_disables_extend_at_cap() {
        let s = session(5);
        let comps = |can| serde_json::to_value(warn_message(&s, can)).unwrap();
        let on = comps(true);
        let b = &on["components"][0]["components"];
        assert_eq!((b[0]["custom_id"].as_str(), b[0]["label"].as_str(), b[0]["disabled"].as_bool().unwrap_or(false)), (Some("st:sx:7"), Some("Extend 30 min"), false));
        assert_eq!(b[1]["custom_id"], "st:se:7");
        let off = comps(false);
        assert_eq!(off["components"][0]["components"][0]["disabled"], true);
        assert!(off["embeds"][0]["description"].as_str().unwrap().contains("can't be extended"));
        assert_eq!(off["embeds"][0]["title"], "Standby ends in 5 minutes");
    }
}
