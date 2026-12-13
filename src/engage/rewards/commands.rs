//! Rewards cores (shared by the slash commands, the panel and the dashboard) and the slash commands themselves.

use super::store::{self, Board, PointsError, Rep, RewardSettings};
use super::{hooks, logic};
use crate::invoker::Invoker;
use crate::moderation::perms::require_manage_server;
use crate::reply::{self, Tone};
use crate::utility::members::commands::{check_roles, parse_colour};
use crate::{Context, Error, UserError};
use chrono::{Duration as Span, Utc};
use poise::serenity_prelude::{self as serenity, ChannelId, CreateActionRow, CreateAllowedMentions, CreateButton, CreateEmbed, CreateMessage};

fn refuse<T>(m: &str) -> Result<T, Error> {
    Err(UserError(m.into()).into())
}

fn gid(inv: &Invoker<'_>) -> i64 {
    inv.guild_id.get() as i64
}

async fn quarantined(inv: &Invoker<'_>) -> bool {
    crate::safety::store::quarantine_get(&inv.data.db, gid(inv), inv.user.id.get() as i64).await.map(|q| q.is_some()).unwrap_or(true)
}

/// Loads the settings, applies `f`, saves (logged) and drops the cache.
async fn change(inv: &Invoker<'_>, f: impl FnOnce(&mut RewardSettings) -> Result<(), UserError>) -> Result<RewardSettings, Error> {
    require_manage_server(inv).await?;
    let mut s = store::settings(&inv.data.db, gid(inv)).await?;
    f(&mut s)?;
    store::save_settings(&inv.data.db, &s, &inv.by()).await?;
    hooks::invalidate().await;
    Ok(s)
}

fn chan(c: Option<i64>) -> String {
    c.map_or("not set".to_string(), |c| format!("<#{c}>"))
}

fn onoff(b: bool) -> String {
    if b { "on" } else { "off" }.to_string()
}

// ---- Levels ----

pub fn levels_embed(s: &RewardSettings, map: &[(i32, i64)]) -> CreateEmbed {
    let milestones: Vec<String> = map.iter().map(|(l, r)| format!("Level {l}: <@&{r}>")).collect();
    reply::list(
        Tone::Config,
        "Levels",
        Some(&format!("XP is {}. Each message earns {} to {} XP, at most once every {} seconds.", onoff(s.xp_enabled), s.xp_min, s.xp_max, s.xp_cooldown)),
        &[
            (
                "Level-ups",
                vec![
                    format!("Announcements: {}", onoff(s.levelup_enabled)),
                    format!("Channel: {}", if s.levelup_channel.is_some() { chan(s.levelup_channel) } else { "where they were typing".into() }),
                    format!("Message: {}", logic::plain(&s.levelup_text)),
                    format!("Milestone roles: {}", if s.replace_roles { "only the highest" } else { "all reached" }),
                ],
            ),
            ("Milestone roles", milestones),
            ("Ignored channels", s.ignored_channels.iter().map(|c| format!("<#{c}>")).collect()),
        ],
    )
}

#[allow(clippy::too_many_arguments)]
pub async fn levels_setup_core(inv: &Invoker<'_>, enabled: Option<bool>, xp_min: Option<i64>, xp_max: Option<i64>, cooldown: Option<i64>, announce: Option<bool>, channel: Option<i64>, text: Option<&str>, replace: Option<bool>) -> Result<CreateEmbed, Error> {
    let s = change(inv, |s| {
        let (mn, mx) = (xp_min.unwrap_or(s.xp_min.into()), xp_max.unwrap_or(s.xp_max.into()));
        logic::validate_xp(mn, mx)?;
        let cd = cooldown.unwrap_or(s.xp_cooldown.into());
        logic::validate_cooldown(cd)?;
        if let Some(t) = text {
            logic::validate_levelup_text(t)?;
            s.levelup_text = t.trim().to_string();
        }
        s.xp_min = mn as i32;
        s.xp_max = mx as i32;
        s.xp_cooldown = cd as i32;
        s.xp_enabled = enabled.unwrap_or(s.xp_enabled);
        s.levelup_enabled = announce.unwrap_or(s.levelup_enabled);
        s.replace_roles = replace.unwrap_or(s.replace_roles);
        if channel.is_some() {
            s.levelup_channel = channel;
        }
        Ok(())
    })
    .await?;
    if replace.is_some() {
        hooks::resync_all(inv.ctx, inv.data);
    }
    Ok(levels_embed(&s, &store::level_roles(&inv.data.db, gid(inv)).await?))
}

pub async fn levels_view_core(inv: &Invoker<'_>) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let s = store::settings(&inv.data.db, gid(inv)).await?;
    Ok(levels_embed(&s, &store::level_roles(&inv.data.db, gid(inv)).await?))
}

pub async fn milestone_core(inv: &Invoker<'_>, level: i64, role: i64) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let level = logic::validate_milestone_level(level)?;
    if role == gid(inv) {
        return refuse("Pick a specific role.");
    }
    check_roles(inv, &[role]).await?;
    if !store::set_level_role(&inv.data.db, gid(inv), level, role, &inv.by(), logic::MAX_MILESTONES).await? {
        return refuse("There are already 15 milestone roles. Remove one first.");
    }
    hooks::resync_all(inv.ctx, inv.data);
    Ok(reply::done(Tone::Config, "Milestone role saved", &[("Level", level.to_string()), ("Role", format!("<@&{role}>"))], Some("Members who already reached it get the role in the next few minutes.")))
}

pub async fn milestone_remove_core(inv: &Invoker<'_>, level: i64) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let level = logic::validate_milestone_level(level)?;
    if !store::remove_level_role(&inv.data.db, gid(inv), level, &inv.by()).await? {
        return refuse("There is no milestone role at that level.");
    }
    Ok(reply::done(Tone::Config, "Milestone role removed", &[("Level", level.to_string())], Some("Members keep the role they already have.")))
}

pub async fn ignore_core(inv: &Invoker<'_>, channel: i64, add: bool) -> Result<CreateEmbed, Error> {
    let s = change(inv, |s| {
        s.ignored_channels.retain(|c| *c != channel);
        if add {
            s.ignored_channels.push(channel);
        }
        logic::validate_ignored(&s.ignored_channels)
    })
    .await?;
    Ok(reply::done(Tone::Config, if add { "Channel ignored for XP" } else { "Channel counts for XP again" }, &[("Channel", format!("<#{channel}>")), ("Ignored channels", s.ignored_channels.len().to_string())], None))
}

pub async fn reset_core(inv: &Invoker<'_>, user: &serenity::User) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    if !store::reset_xp(&inv.data.db, gid(inv), user.id.get() as i64).await? {
        return refuse("That member has no XP.");
    }
    let s = store::settings(&inv.data.db, gid(inv)).await?;
    hooks::sync_roles(inv.ctx, inv.data, &s, inv.guild_id, user.id, 0).await;
    Ok(reply::done(Tone::Config, "XP reset", &[("Member", format!("<@{}>", user.id))], Some("Their points and reputation are unchanged.")))
}

/// Replaces the list of channels that give no XP (the dashboard sends the whole list).
pub async fn ignored_set_core(inv: &Invoker<'_>, list: Vec<i64>) -> Result<CreateEmbed, Error> {
    let s = change(inv, |s| {
        logic::validate_ignored(&list)?;
        s.ignored_channels = list;
        Ok(())
    })
    .await?;
    Ok(reply::done(Tone::Config, "Ignored channels saved", &[("Channels", s.ignored_channels.len().to_string())], None))
}

/// Empties one optional setting (the setup cores keep the old value for "not given", so clearing is its own step).
pub async fn clear_core(inv: &Invoker<'_>, which: &str) -> Result<(), Error> {
    change(inv, |s| {
        match which {
            "levelup_channel" => s.levelup_channel = None,
            "spotlight_channel" => s.spotlight_channel = None,
            _ => return Err(UserError("That setting can't be cleared.".into())),
        }
        Ok(())
    })
    .await?;
    Ok(())
}

// ---- Rank, leaderboard, profile ----

fn not_bot(u: &serenity::User) -> Result<(), Error> {
    if u.bot {
        return refuse("Bots don't take part.");
    }
    Ok(())
}

pub async fn rank_core(inv: &Invoker<'_>, user: &serenity::User) -> Result<CreateEmbed, Error> {
    not_bot(user)?;
    let st = store::stats(&inv.data.db, gid(inv), user.id.get() as i64).await?;
    let xp = st.map_or(0, |s| s.xp);
    if xp == 0 {
        return Ok(reply::done(Tone::Members, &format!("{} // rank", logic::plain(&user.name)), &[("Level", "0".into()), ("XP", "none yet".into())], Some("Chat to earn XP.")));
    }
    let rank = store::xp_rank(&inv.data.db, gid(inv), xp).await?;
    Ok(logic::rank_embed(&user.name, xp, rank))
}

pub async fn leaderboard_core(inv: &Invoker<'_>, board: &str) -> Result<CreateEmbed, Error> {
    let b = match board {
        "points" => Board::Points,
        "rep" => Board::Rep,
        _ => Board::Xp,
    };
    let rows = store::top(&inv.data.db, gid(inv), b, 10).await?;
    Ok(logic::leaderboard_embed(b, &rows, &Default::default()))
}

pub async fn profile_core(inv: &Invoker<'_>, user: &serenity::User) -> Result<CreateEmbed, Error> {
    not_bot(user)?;
    hooks::card(inv.ctx, inv.data, inv.guild_id, user.id).await
}

/// The "Edit my profile" button row, shown under your own card.
pub fn profile_buttons() -> Vec<CreateActionRow> {
    vec![CreateActionRow::Buttons(vec![CreateButton::new(logic::rw_id(&logic::Rw::ProfileEdit)).label("Edit my profile").style(serenity::ButtonStyle::Secondary)])]
}

pub async fn profile_edit_core(inv: &Invoker<'_>, bio: &str, colour: &str) -> Result<CreateEmbed, Error> {
    if quarantined(inv).await {
        return refuse("You can't change your profile right now.");
    }
    let bio = logic::validate_bio(bio)?;
    let colour = if colour.trim().is_empty() { None } else { Some(parse_colour(colour)?) };
    store::set_profile(&inv.data.db, gid(inv), inv.user.id.get() as i64, &bio, colour).await?;
    Ok(reply::done(Tone::Members, "Profile saved", &[("About", if bio.is_empty() { "empty".into() } else { logic::plain(&bio) }), ("Accent colour", colour.map_or("default".into(), |c| format!("#{c:06x}")))], None))
}

// ---- Points ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointsMode {
    Give,
    Take,
    Set,
}

pub async fn points_core(inv: &Invoker<'_>, user: &serenity::User, amount: i64, reason: &str, mode: PointsMode) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    not_bot(user)?;
    let reason = logic::validate_reason(reason)?;
    let (g, u, by) = (gid(inv), user.id.get() as i64, inv.user.id.get() as i64);
    let new = match mode {
        PointsMode::Give => store::adjust_points(&inv.data.db, g, u, logic::validate_amount(amount)?, &reason, by).await?,
        PointsMode::Take => store::adjust_points(&inv.data.db, g, u, -logic::validate_amount(amount)?, &reason, by).await?,
        PointsMode::Set => Ok(store::set_points(&inv.data.db, g, u, logic::validate_set_amount(amount)?, &reason, by).await?),
    };
    match new {
        Ok(n) => Ok(reply::done(
            Tone::Members,
            match mode {
                PointsMode::Give => "Points given",
                PointsMode::Take => "Points taken",
                PointsMode::Set => "Balance set",
            },
            &[("Member", format!("<@{}>", user.id)), ("Balance", n.to_string()), ("Reason", if reason.is_empty() { "none".into() } else { logic::plain(&reason) })],
            None,
        )),
        Err(PointsError::Insufficient) => {
            let have = store::points_of(&inv.data.db, g, u).await?;
            refuse(&format!("They only have {have} points."))
        }
    }
}

pub async fn points_balance_core(inv: &Invoker<'_>, user: &serenity::User) -> Result<CreateEmbed, Error> {
    not_bot(user)?;
    let n = store::points_of(&inv.data.db, gid(inv), user.id.get() as i64).await?;
    Ok(reply::done(Tone::Members, "Points", &[("Member", format!("<@{}>", user.id)), ("Balance", n.to_string())], None))
}

pub async fn points_log_core(inv: &Invoker<'_>, user: &serenity::User) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let log = store::points_log(&inv.data.db, gid(inv), user.id.get() as i64, 15).await?;
    let lines: Vec<String> = log
        .iter()
        .map(|e| format!("{:+} · <t:{}:R> by <@{}>{}", e.delta, e.created_at.timestamp(), e.by_user, if e.reason.is_empty() { String::new() } else { format!(" · {}", logic::plain(&e.reason)) }))
        .collect();
    Ok(reply::list(Tone::Records, &format!("Points log for {}", logic::plain(&user.name)), Some(&format!("The last {} changes.", lines.len())), &[("Changes", lines)]))
}

// ---- Reputation ----

pub async fn rep_give_core(inv: &Invoker<'_>, target: &serenity::User) -> Result<CreateEmbed, Error> {
    let s = store::settings(&inv.data.db, gid(inv)).await?;
    if !s.rep_enabled {
        return refuse("Reputation is turned off on this server.");
    }
    not_bot(target)?;
    if target.id == inv.user.id {
        return refuse("You can't give yourself reputation.");
    }
    if quarantined(inv).await {
        return refuse("You can't give reputation right now.");
    }
    if inv.guild_id.member(inv.ctx, target.id).await.is_err() {
        return refuse("That member isn't in the server.");
    }
    match store::give_rep(&inv.data.db, gid(inv), inv.user.id.get() as i64, target.id.get() as i64, s.rep_cooldown_hours).await? {
        Rep::Given(n) => Ok(reply::done(Tone::Members, "Reputation given", &[("To", format!("<@{}>", target.id)), ("Their reputation", n.to_string())], None)),
        Rep::Wait(secs) => refuse(&format!("You can give reputation again in {}.", logic::wait_text(secs))),
    }
}

pub async fn rep_show_core(inv: &Invoker<'_>, user: &serenity::User) -> Result<CreateEmbed, Error> {
    not_bot(user)?;
    let n = store::rep_of(&inv.data.db, gid(inv), user.id.get() as i64).await?;
    Ok(reply::done(Tone::Members, "Reputation", &[("Member", format!("<@{}>", user.id)), ("Reputation", n.to_string())], None))
}

pub async fn rep_setup_core(inv: &Invoker<'_>, enabled: Option<bool>, hours: Option<i64>) -> Result<CreateEmbed, Error> {
    let s = change(inv, |s| {
        let h = hours.unwrap_or(s.rep_cooldown_hours.into());
        logic::validate_rep_hours(h)?;
        s.rep_cooldown_hours = h as i32;
        s.rep_enabled = enabled.unwrap_or(s.rep_enabled);
        Ok(())
    })
    .await?;
    Ok(reply::done(Tone::Config, "Reputation", &[("Reputation", onoff(s.rep_enabled)), ("Time between gifts", format!("{} hours", s.rep_cooldown_hours))], None))
}

// ---- Badges ----

pub async fn badge_create_core(inv: &Invoker<'_>, name: &str, emoji: &str) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let (name, emoji) = logic::validate_badge(name, emoji)?;
    if store::create_badge(&inv.data.db, gid(inv), &name, &emoji, &inv.by(), logic::MAX_BADGES).await?.is_none() {
        return refuse("A badge with that name exists, or there are already 20 badges.");
    }
    Ok(reply::done(Tone::Config, "Badge created", &[("Badge", format!("{emoji} {}", logic::plain(&name)))], Some("Give it with /badge give.")))
}

pub async fn badge_delete_core(inv: &Invoker<'_>, name: &str) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    if !store::delete_badge(&inv.data.db, gid(inv), name.trim(), &inv.by()).await? {
        return refuse("There is no badge with that name.");
    }
    Ok(reply::done(Tone::Config, "Badge deleted", &[("Badge", logic::plain(name.trim()))], Some("It was removed from every member who had it.")))
}

pub async fn badge_give_core(inv: &Invoker<'_>, user: &serenity::User, name: &str, give: bool) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    not_bot(user)?;
    let Some(b) = store::badge_by_name(&inv.data.db, gid(inv), name.trim()).await? else { return refuse("There is no badge with that name. See /badge list.") };
    let u = user.id.get() as i64;
    let changed = if give { store::give_badge(&inv.data.db, gid(inv), u, b.id).await? } else { store::take_badge(&inv.data.db, gid(inv), u, b.id).await? };
    if !changed {
        return refuse(if give { "They already have that badge." } else { "They don't have that badge." });
    }
    Ok(reply::done(Tone::Members, if give { "Badge given" } else { "Badge taken" }, &[("Member", format!("<@{}>", user.id)), ("Badge", format!("{} {}", b.emoji, logic::plain(&b.name)))], None))
}

pub async fn badge_list_core(inv: &Invoker<'_>) -> Result<CreateEmbed, Error> {
    let b = store::badges(&inv.data.db, gid(inv)).await?;
    Ok(reply::list(Tone::Members, "Badges", Some("Automatic badges (Booster, Veteran, level and top 3) are not listed here."), &[("Server badges", logic::badge_lines(&b))]))
}

// ---- Event rewards ----

#[allow(clippy::too_many_arguments)]
pub async fn event_start_core(inv: &Invoker<'_>, channel: i64, name: &str, points: i64, xp: i64, minutes: i64, voice: Option<i64>) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let name = logic::validate_event(name, points, xp)?;
    let minutes = logic::parse_minutes(minutes)?;
    let ends = Utc::now() + Span::minutes(minutes);
    let id = store::create_event(&inv.data.db, gid(inv), &name, points, xp, channel, voice, ends).await?;
    let e = store::get_event(&inv.data.db, id).await?.expect("just created");
    let m = CreateMessage::new().embed(logic::event_embed(&e)).components(vec![logic::event_button(id, false)]).allowed_mentions(CreateAllowedMentions::new());
    match ChannelId::new(channel as u64).send_message(&inv.ctx.http, m).await {
        Ok(sent) => store::set_event_message(&inv.data.db, id, sent.id.get() as i64).await?,
        Err(err) => {
            let _ = store::end_event(&inv.data.db, gid(inv), id).await;
            return refuse(&format!("I couldn't post in <#{channel}>: {err}"));
        }
    }
    Ok(reply::done(Tone::Panel, "Event started", &[("Event", name), ("Channel", format!("<#{channel}>")), ("Ends", format!("<t:{}:R>", ends.timestamp())), ("Event number", id.to_string())], Some("End it early with /eventreward end.")))
}

pub async fn event_end_core(inv: &Invoker<'_>, id: i64) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let Some(e) = store::get_event(&inv.data.db, id).await?.filter(|e| e.guild_id == gid(inv)) else { return refuse("There is no event with that number.") };
    if e.ended {
        return refuse("That event has already ended.");
    }
    hooks::close_event(inv.ctx, inv.data, &e).await;
    let n = store::checkin_count(&inv.data.db, id).await?;
    Ok(reply::done(Tone::Panel, "Event ended", &[("Event", logic::plain(&e.name)), ("Check-ins", n.to_string())], None))
}

pub async fn event_list_core(inv: &Invoker<'_>) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let list = store::recent_events(&inv.data.db, gid(inv), 10).await?;
    let mut lines = vec![];
    for e in &list {
        let n = store::checkin_count(&inv.data.db, e.id).await?;
        lines.push(format!("`#{}` {} · {n} checked in · {}", e.id, logic::plain(&e.name), if e.ended || e.ends_at <= Utc::now() { "ended".to_string() } else { format!("ends <t:{}:R>", e.ends_at.timestamp()) }));
    }
    Ok(reply::list(Tone::Records, "Event rewards", None, &[("Recent events", lines)]))
}

// ---- Spotlight ----

pub async fn spotlight_setup_core(inv: &Invoker<'_>, enabled: Option<bool>, channel: Option<i64>, days: Option<i64>, metric: Option<&str>, hour: Option<i64>) -> Result<CreateEmbed, Error> {
    let was_on = store::settings(&inv.data.db, gid(inv)).await?.spotlight_enabled;
    let s = change(inv, |s| {
        let (d, h) = (days.unwrap_or(s.spotlight_days.into()), hour.unwrap_or(s.spotlight_hour.into()));
        let m = metric.unwrap_or(&s.spotlight_metric).to_string();
        logic::validate_spotlight(d, h, &m)?;
        s.spotlight_days = d as i32;
        s.spotlight_hour = h as i32;
        s.spotlight_metric = m;
        s.spotlight_enabled = enabled.unwrap_or(s.spotlight_enabled);
        if channel.is_some() {
            s.spotlight_channel = channel;
        }
        if s.spotlight_enabled && s.spotlight_channel.is_none() {
            return Err(UserError("Pick a channel before turning the spotlight on.".into()));
        }
        Ok(())
    })
    .await?;
    // Switching it on starts a fresh period, so months of old XP don't decide the first spotlight.
    if !was_on && s.spotlight_enabled {
        store::finish_period(&inv.data.db, gid(inv), None).await?;
    }
    Ok(spotlight_embed_of(&s))
}

fn spotlight_embed_of(s: &RewardSettings) -> CreateEmbed {
    reply::done(
        Tone::Config,
        "Member spotlight",
        &[("Spotlight", onoff(s.spotlight_enabled)), ("Channel", chan(s.spotlight_channel)), ("Every", format!("{} days at {:02}:00", s.spotlight_days, s.spotlight_hour)), ("Picked by", if s.spotlight_metric == "points" { "points earned".into() } else { "XP earned".into() })],
        Some("The member with the most earned in the period is highlighted, never the same one twice in a row."),
    )
}

pub async fn spotlight_view_core(inv: &Invoker<'_>) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    Ok(spotlight_embed_of(&store::settings(&inv.data.db, gid(inv)).await?))
}

pub async fn spotlight_now_core(inv: &Invoker<'_>) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let s = store::settings(&inv.data.db, gid(inv)).await?;
    // Marked first, like the scheduled run, so the schedule doesn't post a second one and a double press can't either.
    let offset = crate::utility::schedule::store::settings(&inv.data.db, gid(inv)).await.map(|x| x.utc_offset_mins).unwrap_or(0);
    if !store::claim_spotlight(&inv.data.db, gid(inv), &logic::today_key(Utc::now(), offset)).await? {
        return refuse("A spotlight already ran today.");
    }
    match hooks::run_spotlight(inv.ctx, inv.data, &s).await? {
        Some((u, v)) => Ok(reply::done(Tone::Panel, "Spotlight posted", &[("Member", format!("<@{u}>")), ("Earned", v.to_string())], Some("A new period has started."))),
        None => refuse("Nobody has earned anything in this period yet, or the winner left the server."),
    }
}

// ---- Slash commands ----

fn target(ctx: Context<'_>, user: Option<serenity::User>) -> serenity::User {
    user.unwrap_or_else(|| ctx.author().clone())
}

async fn public(ctx: Context<'_>, e: CreateEmbed) -> Result<(), Error> {
    ctx.send(poise::CreateReply::default().embed(e).allowed_mentions(CreateAllowedMentions::new())).await?;
    Ok(())
}

/// Show your level and XP, or someone else's.
#[poise::command(slash_command, guild_only)]
pub async fn rank(ctx: Context<'_>, #[description = "Member (default: you)"] member: Option<serenity::User>) -> Result<(), Error> {
    let u = target(ctx, member);
    public(ctx, rank_core(&Invoker::from_poise(ctx)?, &u).await?).await
}

/// The top ten members by XP, points or reputation.
#[poise::command(slash_command, guild_only)]
pub async fn leaderboard(ctx: Context<'_>, #[description = "What to rank by"] #[choices("xp", "points", "rep")] by: Option<&'static str>) -> Result<(), Error> {
    public(ctx, leaderboard_core(&Invoker::from_poise(ctx)?, by.unwrap_or("xp")).await?).await
}

/// Show a member's profile card.
#[poise::command(slash_command, guild_only)]
pub async fn profile(ctx: Context<'_>, #[description = "Member (default: you)"] member: Option<serenity::User>) -> Result<(), Error> {
    ctx.defer().await?;
    let u = target(ctx, member);
    let inv = Invoker::from_poise(ctx)?;
    let e = profile_core(&inv, &u).await?;
    let mut r = poise::CreateReply::default().embed(e).allowed_mentions(CreateAllowedMentions::new());
    if u.id == ctx.author().id {
        r = r.components(profile_buttons());
    }
    ctx.send(r).await?;
    Ok(())
}

/// Staff: levels, milestone roles and XP settings.
#[poise::command(slash_command, guild_only, subcommands("l_setup", "l_show", "l_milestone", "l_unmilestone", "l_ignore", "l_unignore", "l_reset"), default_member_permissions = "MANAGE_GUILD", rename = "levels")]
pub async fn levels(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Change the XP settings.
#[poise::command(slash_command, guild_only, rename = "setup")]
#[allow(clippy::too_many_arguments)]
async fn l_setup(
    ctx: Context<'_>,
    #[description = "Turn XP on or off"] enabled: Option<bool>,
    #[description = "Lowest XP per message (1 to 100)"] xp_min: Option<i64>,
    #[description = "Highest XP per message (1 to 100)"] xp_max: Option<i64>,
    #[description = "Seconds between XP awards for one member"] cooldown: Option<i64>,
    #[description = "Announce level-ups"] announce: Option<bool>,
    #[description = "Channel for level-up messages (default: where they were typing)"]
    #[channel_types("Text", "News")]
    channel: Option<serenity::GuildChannel>,
    #[description = "Level-up message ({user} and {level} are filled in)"] text: Option<String>,
    #[description = "Give only the highest milestone role instead of all reached"] replace_roles: Option<bool>,
) -> Result<(), Error> {
    reply::send(ctx, levels_setup_core(&Invoker::from_poise(ctx)?, enabled, xp_min, xp_max, cooldown, announce, channel.map(|c| c.id.get() as i64), text.as_deref(), replace_roles).await?).await
}

/// Show the XP settings and milestone roles.
#[poise::command(slash_command, guild_only, rename = "show")]
async fn l_show(ctx: Context<'_>) -> Result<(), Error> {
    reply::send(ctx, levels_view_core(&Invoker::from_poise(ctx)?).await?).await
}

/// Give a role to members who reach a level.
#[poise::command(slash_command, guild_only, rename = "milestone")]
async fn l_milestone(ctx: Context<'_>, #[description = "Level (1 to 500)"] level: i64, #[description = "The role to give"] role: serenity::Role) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, milestone_core(&Invoker::from_poise(ctx)?, level, role.id.get() as i64).await?).await
}

/// Remove a milestone role.
#[poise::command(slash_command, guild_only, rename = "milestone-remove")]
async fn l_unmilestone(ctx: Context<'_>, #[description = "Level"] level: i64) -> Result<(), Error> {
    reply::send(ctx, milestone_remove_core(&Invoker::from_poise(ctx)?, level).await?).await
}

/// Stop a channel from giving XP.
#[poise::command(slash_command, guild_only, rename = "ignore")]
async fn l_ignore(ctx: Context<'_>, #[description = "Channel"] #[channel_types("Text", "News", "Voice")] channel: serenity::GuildChannel) -> Result<(), Error> {
    reply::send(ctx, ignore_core(&Invoker::from_poise(ctx)?, channel.id.get() as i64, true).await?).await
}

/// Let a channel give XP again.
#[poise::command(slash_command, guild_only, rename = "unignore")]
async fn l_unignore(ctx: Context<'_>, #[description = "Channel"] #[channel_types("Text", "News", "Voice")] channel: serenity::GuildChannel) -> Result<(), Error> {
    reply::send(ctx, ignore_core(&Invoker::from_poise(ctx)?, channel.id.get() as i64, false).await?).await
}

/// Set a member's XP and level back to zero.
#[poise::command(slash_command, guild_only, rename = "reset")]
async fn l_reset(ctx: Context<'_>, #[description = "Member"] member: serenity::User) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, reset_core(&Invoker::from_poise(ctx)?, &member).await?).await
}

/// Community points.
#[poise::command(slash_command, guild_only, subcommands("p_give", "p_take", "p_set", "p_balance", "p_log"), rename = "points")]
pub async fn points(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

async fn points_cmd(ctx: Context<'_>, user: serenity::User, amount: i64, reason: Option<String>, mode: PointsMode) -> Result<(), Error> {
    reply::send(ctx, points_core(&Invoker::from_poise(ctx)?, &user, amount, reason.as_deref().unwrap_or(""), mode).await?).await
}

/// Staff: give points to a member.
#[poise::command(slash_command, guild_only, rename = "give")]
async fn p_give(ctx: Context<'_>, #[description = "Member"] member: serenity::User, #[description = "Points (1 to 1,000,000)"] amount: i64, #[description = "Why"] reason: Option<String>) -> Result<(), Error> {
    points_cmd(ctx, member, amount, reason, PointsMode::Give).await
}

/// Staff: take points from a member.
#[poise::command(slash_command, guild_only, rename = "take")]
async fn p_take(ctx: Context<'_>, #[description = "Member"] member: serenity::User, #[description = "Points (1 to 1,000,000)"] amount: i64, #[description = "Why"] reason: Option<String>) -> Result<(), Error> {
    points_cmd(ctx, member, amount, reason, PointsMode::Take).await
}

/// Staff: set a member's balance.
#[poise::command(slash_command, guild_only, rename = "set")]
async fn p_set(ctx: Context<'_>, #[description = "Member"] member: serenity::User, #[description = "New balance (0 to 1,000,000)"] amount: i64, #[description = "Why"] reason: Option<String>) -> Result<(), Error> {
    points_cmd(ctx, member, amount, reason, PointsMode::Set).await
}

/// Show a points balance.
#[poise::command(slash_command, guild_only, rename = "balance")]
async fn p_balance(ctx: Context<'_>, #[description = "Member (default: you)"] member: Option<serenity::User>) -> Result<(), Error> {
    let u = target(ctx, member);
    reply::send(ctx, points_balance_core(&Invoker::from_poise(ctx)?, &u).await?).await
}

/// Staff: the recent point changes of a member.
#[poise::command(slash_command, guild_only, rename = "log")]
async fn p_log(ctx: Context<'_>, #[description = "Member"] member: serenity::User) -> Result<(), Error> {
    reply::send(ctx, points_log_core(&Invoker::from_poise(ctx)?, &member).await?).await
}

/// Reputation: thank members who helped.
#[poise::command(slash_command, guild_only, subcommands("r_give", "r_show", "r_setup"), rename = "rep")]
pub async fn rep(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Give a member one reputation point.
#[poise::command(slash_command, guild_only, rename = "give")]
async fn r_give(ctx: Context<'_>, #[description = "Member"] member: serenity::User) -> Result<(), Error> {
    public(ctx, rep_give_core(&Invoker::from_poise(ctx)?, &member).await?).await
}

/// Show a member's reputation.
#[poise::command(slash_command, guild_only, rename = "show")]
async fn r_show(ctx: Context<'_>, #[description = "Member (default: you)"] member: Option<serenity::User>) -> Result<(), Error> {
    let u = target(ctx, member);
    reply::send(ctx, rep_show_core(&Invoker::from_poise(ctx)?, &u).await?).await
}

/// Staff: turn reputation on or off and set the wait between gifts.
#[poise::command(slash_command, guild_only, rename = "setup")]
async fn r_setup(ctx: Context<'_>, #[description = "Turn reputation on or off"] enabled: Option<bool>, #[description = "Hours between gifts from one member (0 to 168)"] hours: Option<i64>) -> Result<(), Error> {
    reply::send(ctx, rep_setup_core(&Invoker::from_poise(ctx)?, enabled, hours).await?).await
}

/// Badges shown on profile cards.
#[poise::command(slash_command, guild_only, subcommands("b_create", "b_delete", "b_give", "b_take", "b_list"), rename = "badge")]
pub async fn badge(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Staff: create a badge.
#[poise::command(slash_command, guild_only, rename = "create")]
async fn b_create(ctx: Context<'_>, #[description = "Name (up to 24 characters)"] name: String, #[description = "One emoji"] emoji: String) -> Result<(), Error> {
    reply::send(ctx, badge_create_core(&Invoker::from_poise(ctx)?, &name, &emoji).await?).await
}

/// Staff: delete a badge (it leaves every member who had it).
#[poise::command(slash_command, guild_only, rename = "delete")]
async fn b_delete(ctx: Context<'_>, #[description = "Badge name"] name: String) -> Result<(), Error> {
    reply::send(ctx, badge_delete_core(&Invoker::from_poise(ctx)?, &name).await?).await
}

/// Staff: give a badge to a member.
#[poise::command(slash_command, guild_only, rename = "give")]
async fn b_give(ctx: Context<'_>, #[description = "Member"] member: serenity::User, #[description = "Badge name"] name: String) -> Result<(), Error> {
    reply::send(ctx, badge_give_core(&Invoker::from_poise(ctx)?, &member, &name, true).await?).await
}

/// Staff: take a badge from a member.
#[poise::command(slash_command, guild_only, rename = "take")]
async fn b_take(ctx: Context<'_>, #[description = "Member"] member: serenity::User, #[description = "Badge name"] name: String) -> Result<(), Error> {
    reply::send(ctx, badge_give_core(&Invoker::from_poise(ctx)?, &member, &name, false).await?).await
}

/// List the server's badges.
#[poise::command(slash_command, guild_only, rename = "list")]
async fn b_list(ctx: Context<'_>) -> Result<(), Error> {
    reply::send(ctx, badge_list_core(&Invoker::from_poise(ctx)?).await?).await
}

/// Staff: reward members for attending an event.
#[poise::command(slash_command, guild_only, subcommands("e_start", "e_end", "e_list"), default_member_permissions = "MANAGE_GUILD", rename = "eventreward")]
pub async fn eventreward(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Post a check-in button that gives points or XP.
#[poise::command(slash_command, guild_only, rename = "start")]
#[allow(clippy::too_many_arguments)]
async fn e_start(
    ctx: Context<'_>,
    #[description = "Event name"] name: String,
    #[description = "Points for checking in"] points: Option<i64>,
    #[description = "XP for checking in"] xp: Option<i64>,
    #[description = "Minutes the check-in stays open (default 60)"] minutes: Option<i64>,
    #[description = "Members must be in this voice channel to check in"]
    #[channel_types("Voice", "Stage")]
    voice: Option<serenity::GuildChannel>,
    #[description = "Channel to post in (default: here)"]
    #[channel_types("Text", "News")]
    channel: Option<serenity::GuildChannel>,
) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    let ch = channel.map_or(ctx.channel_id().get() as i64, |c| c.id.get() as i64);
    reply::send(ctx, event_start_core(&Invoker::from_poise(ctx)?, ch, &name, points.unwrap_or(0), xp.unwrap_or(0), minutes.unwrap_or(60), voice.map(|v| v.id.get() as i64)).await?).await
}

/// End an event's check-in early.
#[poise::command(slash_command, guild_only, rename = "end")]
async fn e_end(ctx: Context<'_>, #[description = "Event number (from /eventreward list)"] number: i64) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, event_end_core(&Invoker::from_poise(ctx)?, number).await?).await
}

/// Recent event rewards.
#[poise::command(slash_command, guild_only, rename = "list")]
async fn e_list(ctx: Context<'_>) -> Result<(), Error> {
    reply::send(ctx, event_list_core(&Invoker::from_poise(ctx)?).await?).await
}

/// Staff: the member spotlight.
#[poise::command(slash_command, guild_only, subcommands("s_setup", "s_now"), default_member_permissions = "MANAGE_GUILD", rename = "spotlight")]
pub async fn spotlight(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Set up the spotlight.
#[poise::command(slash_command, guild_only, rename = "setup")]
async fn s_setup(
    ctx: Context<'_>,
    #[description = "Turn the spotlight on or off"] enabled: Option<bool>,
    #[description = "Channel to post in"]
    #[channel_types("Text", "News")]
    channel: Option<serenity::GuildChannel>,
    #[description = "Every 7 or 30 days"] #[choices(7, 30)] days: Option<i64>,
    #[description = "Pick by XP or points earned"] #[choices("xp", "points")] by: Option<&'static str>,
    #[description = "Hour of the day, 0 to 23 (server time)"] hour: Option<i64>,
) -> Result<(), Error> {
    reply::send(ctx, spotlight_setup_core(&Invoker::from_poise(ctx)?, enabled, channel.map(|c| c.id.get() as i64), days, by, hour).await?).await
}

/// Pick and post a spotlight now (starts a new period).
#[poise::command(slash_command, guild_only, rename = "now")]
async fn s_now(ctx: Context<'_>) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, spotlight_now_core(&Invoker::from_poise(ctx)?).await?).await
}

#[cfg(test)]
mod tests {
    #[test]
    fn no_command_has_both_options_and_subcommands() {
        for c in [super::rank(), super::leaderboard(), super::profile(), super::levels(), super::points(), super::rep(), super::badge(), super::eventreward(), super::spotlight()] {
            assert!(c.parameters.is_empty() || c.subcommands.is_empty(), "{}", c.name);
            for s in &c.subcommands {
                assert!(s.parameters.is_empty() || s.subcommands.is_empty(), "{} {}", c.name, s.name);
            }
        }
    }

    #[test]
    fn staff_groups_are_hidden_from_members() {
        for c in [super::levels(), super::eventreward(), super::spotlight()] {
            assert!(c.default_member_permissions.contains(poise::serenity_prelude::Permissions::MANAGE_GUILD), "{}", c.name);
        }
    }
}
