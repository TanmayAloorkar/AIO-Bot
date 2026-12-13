//! Giveaway cores (shared by the slash commands, the panel and the dashboard) and the `/giveaway` commands.

use super::store::{self, Giveaway, GiveawaySettings};
use super::{hooks, logic};
use crate::invoker::Invoker;
use crate::moderation::perms::require_manage_server;
use crate::reply::{self, Tone};
use crate::{Context, Error, UserError};
use chrono::{Duration as Span, Utc};
use poise::serenity_prelude::{self as serenity, CreateEmbed};

fn refuse<T>(m: &str) -> Result<T, Error> {
    Err(UserError(m.into()).into())
}

fn gid(inv: &Invoker<'_>) -> i64 {
    inv.guild_id.get() as i64
}

/// Manage Server, or the giveaway manager role (which grants giveaway commands and nothing else).
pub async fn require_giveaway_staff(inv: &Invoker<'_>) -> Result<(), Error> {
    let denied = match require_manage_server(inv).await {
        Ok(()) => return Ok(()),
        Err(e) => e,
    };
    let s = store::settings(&inv.data.db, gid(inv)).await?;
    let has_role = match s.manager_role {
        Some(r) => inv.guild_id.member(inv.ctx, inv.user.id).await.is_ok_and(|m| logic::can_manage(false, m.roles.iter().any(|x| x.get() as i64 == r))),
        None => false,
    };
    if has_role {
        Ok(())
    } else {
        Err(denied)
    }
}

async fn own(inv: &Invoker<'_>, id: i64) -> Result<Giveaway, Error> {
    match store::get(&inv.data.db, id).await?.filter(|g| g.guild_id == gid(inv)) {
        Some(g) => Ok(g),
        None => refuse("There is no giveaway with that number. See /giveaway list."),
    }
}

// ---- Start, end, cancel, reroll, list ----

#[allow(clippy::too_many_arguments)]
pub async fn start_core(inv: &Invoker<'_>, channel: Option<i64>, prize: &str, duration: &str, winners: i64, reqs: (Option<i64>, i64, i64, i64), start_in: Option<&str>) -> Result<CreateEmbed, Error> {
    require_giveaway_staff(inv).await?;
    let prize = logic::validate_prize(prize)?;
    let secs = logic::parse_span(duration)?;
    let winners = logic::validate_winners(winners)?;
    let r = logic::validate_reqs(reqs.0, reqs.1, reqs.2, reqs.3)?;
    let delay = match start_in.map(str::trim).filter(|s| !s.is_empty()) {
        Some(t) => Some(logic::parse_span(t)?),
        None => None,
    };
    let s = store::settings(&inv.data.db, gid(inv)).await?;
    let Some(channel) = channel.or(s.default_channel) else { return refuse("Pick a channel for the giveaway, or set a default with /giveaway setup.") };
    if reqs.0 == Some(gid(inv)) {
        return refuse("Pick a specific role.");
    }
    // A giveaway that starts now is saved a moment in the past so the start claim takes it at once.
    let start_at = Utc::now() + Span::seconds(delay.unwrap_or(-2));
    let new = store::NewGiveaway { guild: gid(inv), channel, prize: &prize, winners, host: inv.user.id.get() as i64, start_at, duration_secs: secs, req_role: r.role, req_level: r.level, req_points: r.points, req_days: r.days };
    let Some(id) = store::create(&inv.data.db, &new, &inv.by()).await? else { return refuse("There are already 25 running or scheduled giveaways.") };
    if delay.is_none() {
        hooks::start(inv.ctx, inv.data, id).await?;
    }
    let when = match delay {
        Some(_) => format!("starts <t:{}:R>", start_at.timestamp()),
        None => format!("ends <t:{}:R>", (Utc::now() + Span::seconds(secs)).timestamp()),
    };
    Ok(reply::done(Tone::Panel, if delay.is_some() { "Giveaway scheduled" } else { "Giveaway started" }, &[("Prize", prize), ("Giveaway number", id.to_string()), ("Channel", format!("<#{channel}>")), ("When", when), ("Winners", winners.to_string())], Some("End it early with /giveaway end.")))
}

pub async fn end_core(inv: &Invoker<'_>, id: i64) -> Result<CreateEmbed, Error> {
    require_giveaway_staff(inv).await?;
    let g = own(inv, id).await?;
    if g.status == "scheduled" {
        return refuse("That giveaway hasn't started yet. Cancel it instead.");
    }
    if !hooks::end(inv.ctx, inv.data, id).await? {
        return refuse("That giveaway has already ended or was cancelled.");
    }
    let w = store::winners(&inv.data.db, id).await?;
    Ok(reply::done(Tone::Panel, "Giveaway ended", &[("Prize", g.prize), ("Winners", if w.is_empty() { "nobody (no valid entries)".into() } else { w.iter().map(|u| format!("<@{u}>")).collect::<Vec<_>>().join(", ") })], None))
}

pub async fn cancel_core(inv: &Invoker<'_>, id: i64) -> Result<CreateEmbed, Error> {
    require_giveaway_staff(inv).await?;
    let g = own(inv, id).await?;
    if !store::cancel(&inv.data.db, gid(inv), id, &inv.by()).await? {
        return refuse("That giveaway has already ended or was cancelled.");
    }
    if let Some(done) = store::get(&inv.data.db, id).await? {
        hooks::update_message(inv.ctx, inv.data, &done).await;
    }
    Ok(reply::done(Tone::Panel, "Giveaway cancelled", &[("Prize", g.prize)], Some("Nobody was picked.")))
}

pub async fn reroll_core(inv: &Invoker<'_>, id: i64, count: Option<i64>) -> Result<CreateEmbed, Error> {
    require_giveaway_staff(inv).await?;
    let g = own(inv, id).await?;
    if g.status != "ended" {
        return refuse("Only a giveaway that has ended can be rerolled.");
    }
    let n = logic::validate_winners(count.unwrap_or(1))?;
    let new = hooks::reroll(inv.ctx, inv.data, &g, n as usize).await?;
    if new.is_empty() {
        return refuse("Nobody else qualifies: every valid entrant has already won.");
    }
    Ok(reply::done(Tone::Panel, "Rerolled", &[("Prize", g.prize), ("New winners", new.iter().map(|u| format!("<@{u}>")).collect::<Vec<_>>().join(", "))], None))
}

pub async fn list_core(inv: &Invoker<'_>) -> Result<CreateEmbed, Error> {
    require_giveaway_staff(inv).await?;
    let line = |g: &Giveaway, n: i64| format!("`#{}` {} · {n} entries · {}", g.id, crate::engage::rewards::logic::plain(&g.prize), if g.status == "scheduled" { format!("starts <t:{}:R>", g.start_at.timestamp()) } else if g.status == "running" { format!("ends <t:{}:R>", g.ends_at.timestamp()) } else { g.status.clone() });
    let mut running = vec![];
    for g in store::active(&inv.data.db, gid(inv)).await? {
        running.push(line(&g, store::entry_count(&inv.data.db, g.id).await?));
    }
    let mut past = vec![];
    for g in store::recent(&inv.data.db, gid(inv), 10).await? {
        past.push(line(&g, store::entry_count(&inv.data.db, g.id).await?));
    }
    Ok(reply::list(Tone::Records, "Giveaways", None, &[("Running and scheduled", running), ("Recent", past)]))
}

// ---- Settings ----

pub fn settings_embed(s: &GiveawaySettings) -> CreateEmbed {
    reply::done(
        Tone::Config,
        "Giveaway settings",
        &[
            ("Manager role", s.manager_role.map_or("not set".into(), |r| format!("<@&{r}>"))),
            ("Default channel", s.default_channel.map_or("not set".into(), |c| format!("<#{c}>"))),
            ("Tell winners by DM", if s.dm_winners { "yes" } else { "no" }.into()),
        ],
        Some("Managers can run giveaway commands and nothing else."),
    )
}

pub async fn settings_core(inv: &Invoker<'_>, manager_role: Option<i64>, channel: Option<i64>, dm: Option<bool>) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    if manager_role == Some(gid(inv)) {
        return refuse("Pick a specific role.");
    }
    let mut s = store::settings(&inv.data.db, gid(inv)).await?;
    s.manager_role = manager_role.or(s.manager_role);
    s.default_channel = channel.or(s.default_channel);
    s.dm_winners = dm.unwrap_or(s.dm_winners);
    store::save_settings(&inv.data.db, &s, &inv.by()).await?;
    Ok(settings_embed(&s))
}

pub async fn settings_view_core(inv: &Invoker<'_>) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    Ok(settings_embed(&store::settings(&inv.data.db, gid(inv)).await?))
}

/// Empties one optional setting (the setup core keeps the old value for "not given").
pub async fn clear_core(inv: &Invoker<'_>, which: &str) -> Result<(), Error> {
    require_manage_server(inv).await?;
    let mut s = store::settings(&inv.data.db, gid(inv)).await?;
    match which {
        "manager_role" => s.manager_role = None,
        "default_channel" => s.default_channel = None,
        _ => return refuse("That setting can't be cleared."),
    }
    store::save_settings(&inv.data.db, &s, &inv.by()).await?;
    Ok(())
}

// ---- Slash commands ----

/// Giveaways: start, end, reroll and manage.
#[poise::command(slash_command, guild_only, subcommands("g_start", "g_end", "g_cancel", "g_reroll", "g_list", "g_setup"), rename = "giveaway")]
pub async fn giveaway(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Start a giveaway (now, or later with start_in).
#[poise::command(slash_command, guild_only, rename = "start")]
#[allow(clippy::too_many_arguments)]
async fn g_start(
    ctx: Context<'_>,
    #[description = "The prize (up to 100 characters)"] prize: String,
    #[description = "How long it runs, like 2h, 1d or 1w (1 minute to 30 days)"] duration: String,
    #[description = "Number of winners (default 1)"] winners: Option<i64>,
    #[description = "Channel to post in (default: the server default, else here)"]
    #[channel_types("Text", "News")]
    channel: Option<serenity::GuildChannel>,
    #[description = "Members need this role"] role: Option<serenity::Role>,
    #[description = "Members need this level"] level: Option<i64>,
    #[description = "Members need at least this many points"] points: Option<i64>,
    #[description = "Members need to have been in the server this many days"] days: Option<i64>,
    #[description = "Start later, like 3h or 2d (instead of now)"] start_in: Option<String>,
) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    let inv = Invoker::from_poise(ctx)?;
    let ch = match channel {
        Some(c) => Some(c.id.get() as i64),
        None => store::settings(&inv.data.db, gid(&inv)).await?.default_channel.or(Some(ctx.channel_id().get() as i64)),
    };
    reply::send(ctx, start_core(&inv, ch, &prize, &duration, winners.unwrap_or(1), (role.map(|r| r.id.get() as i64), level.unwrap_or(0), points.unwrap_or(0), days.unwrap_or(0)), start_in.as_deref()).await?).await
}

/// End a giveaway now and pick the winners.
#[poise::command(slash_command, guild_only, rename = "end")]
async fn g_end(ctx: Context<'_>, #[description = "Giveaway number (from /giveaway list)"] number: i64) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, end_core(&Invoker::from_poise(ctx)?, number).await?).await
}

/// Cancel a giveaway without picking anyone.
#[poise::command(slash_command, guild_only, rename = "cancel")]
async fn g_cancel(ctx: Context<'_>, #[description = "Giveaway number"] number: i64) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, cancel_core(&Invoker::from_poise(ctx)?, number).await?).await
}

/// Pick new winners for an ended giveaway.
#[poise::command(slash_command, guild_only, rename = "reroll")]
async fn g_reroll(ctx: Context<'_>, #[description = "Giveaway number"] number: i64, #[description = "How many new winners (default 1)"] count: Option<i64>) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, reroll_core(&Invoker::from_poise(ctx)?, number, count).await?).await
}

/// List running, scheduled and recent giveaways.
#[poise::command(slash_command, guild_only, rename = "list")]
async fn g_list(ctx: Context<'_>) -> Result<(), Error> {
    reply::send(ctx, list_core(&Invoker::from_poise(ctx)?).await?).await
}

/// Staff: set the manager role, default channel and winner DMs.
#[poise::command(slash_command, guild_only, rename = "setup")]
async fn g_setup(
    ctx: Context<'_>,
    #[description = "Members with this role can run giveaways"] manager_role: Option<serenity::Role>,
    #[description = "Default channel for giveaways"]
    #[channel_types("Text", "News")]
    channel: Option<serenity::GuildChannel>,
    #[description = "Tell winners by direct message"] dm_winners: Option<bool>,
) -> Result<(), Error> {
    reply::send(ctx, settings_core(&Invoker::from_poise(ctx)?, manager_role.map(|r| r.id.get() as i64), channel.map(|c| c.id.get() as i64), dm_winners).await?).await
}

#[cfg(test)]
mod tests {
    #[test]
    fn no_command_has_both_options_and_subcommands() {
        let c = super::giveaway();
        assert!(c.parameters.is_empty());
        for s in &c.subcommands {
            assert!(s.parameters.is_empty() || s.subcommands.is_empty(), "{}", s.name);
        }
    }
}
