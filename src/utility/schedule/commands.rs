//! Cores for scheduling (shared by slash commands, the panel and the dashboard), plus the slash commands.

use super::hooks;
use super::logic::{self, MAX_AUTO, MAX_POLLS, MAX_REMINDERS};
use super::store::{self, AutoMessage, Poll};
use crate::duration::parse_duration;
use crate::invoker::Invoker;
use crate::moderation::perms::require_manage_server;
use crate::reply::{self, Tone};
use crate::utility::members::commands::check_roles;
use crate::utility::roles::logic::cut;
use crate::{Context, Error, UserError};
use chrono::{Duration, Utc};
use poise::serenity_prelude::{self as serenity, ChannelId, CreateEmbed, CreateMessage};

fn gid(inv: &Invoker<'_>) -> i64 {
    inv.guild_id.get() as i64
}

fn refuse<T>(m: &str) -> Result<T, Error> {
    Err(UserError(m.into()).into())
}

fn hhmm_or_none(t: &str) -> Result<i32, Error> {
    Ok(logic::parse_hhmm(t)?)
}

// ---- Server time and quiet hours ----

pub async fn timezone_core(inv: &Invoker<'_>, offset_mins: i32) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    if !logic::valid_offset(offset_mins) {
        return refuse("The UTC offset is between -720 and +840 minutes (UTC-12:00 to UTC+14:00).");
    }
    let mut s = store::settings(&inv.data.db, gid(inv)).await?;
    s.utc_offset_mins = offset_mins;
    store::save_settings(&inv.data.db, &s, &inv.by()).await?;
    // Daily messages follow the clock, so their next run moves with the offset.
    for a in store::auto_messages(&inv.data.db, gid(inv)).await?.into_iter().filter(|a| a.daily_at.is_some()) {
        store::set_next_run(&inv.data.db, a.id, logic::next_run(a.every_mins, a.daily_at, Utc::now(), offset_mins)).await?;
    }
    let now = logic::server_time(Utc::now(), offset_mins);
    Ok(reply::done(Tone::Config, "Server time set", &[("UTC offset", format!("{offset_mins} minutes")), ("Server time now", now.format("%H:%M").to_string())], Some("There's no daylight saving: change it when the clocks change.")))
}

pub async fn quiet_set_core(inv: &Invoker<'_>, start: &str, end: &str) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let (a, b) = (hhmm_or_none(start)?, hhmm_or_none(end)?);
    if a == b {
        return refuse("Quiet hours need different start and end times.");
    }
    let mut s = store::settings(&inv.data.db, gid(inv)).await?;
    (s.quiet_enabled, s.quiet_start, s.quiet_end) = (true, a, b);
    store::save_settings(&inv.data.db, &s, &inv.by()).await?;
    Ok(reply::done(Tone::Config, "Quiet hours on", &[("From", logic::fmt_hhmm(a)), ("Until", logic::fmt_hhmm(b))], Some("Auto messages that respect quiet hours and birthday posts wait until the window ends.")))
}

/// Dashboard: saves the switch and the window together. A window may be left equal only while quiet hours are off.
pub async fn quiet_save_core(inv: &Invoker<'_>, enabled: bool, start: &str, end: &str) -> Result<(), Error> {
    require_manage_server(inv).await?;
    let (a, b) = (hhmm_or_none(start)?, hhmm_or_none(end)?);
    if enabled && a == b {
        return refuse("Quiet hours need different start and end times.");
    }
    let mut s = store::settings(&inv.data.db, gid(inv)).await?;
    (s.quiet_enabled, s.quiet_start, s.quiet_end) = (enabled, a, b);
    store::save_settings(&inv.data.db, &s, &inv.by()).await?;
    Ok(())
}

pub async fn quiet_off_core(inv: &Invoker<'_>) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let mut s = store::settings(&inv.data.db, gid(inv)).await?;
    s.quiet_enabled = false;
    store::save_settings(&inv.data.db, &s, &inv.by()).await?;
    Ok(reply::done(Tone::Config, "Quiet hours off", &[], None))
}

/// Panel toggle: off when on, otherwise on with the saved window.
pub async fn quiet_toggle_core(inv: &Invoker<'_>) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let mut s = store::settings(&inv.data.db, gid(inv)).await?;
    s.quiet_enabled = !s.quiet_enabled;
    if s.quiet_enabled && s.quiet_start == s.quiet_end {
        return refuse("Set a window first: the start and end times must differ.");
    }
    store::save_settings(&inv.data.db, &s, &inv.by()).await?;
    time_view(inv).await
}

pub async fn time_view(inv: &Invoker<'_>) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let s = store::settings(&inv.data.db, gid(inv)).await?;
    let now = logic::server_time(Utc::now(), s.utc_offset_mins);
    let quiet = if s.quiet_enabled { format!("{} to {}{}", logic::fmt_hhmm(s.quiet_start), logic::fmt_hhmm(s.quiet_end), if logic::in_quiet(&s, Utc::now()) { " (now)" } else { "" }) } else { "Off".into() };
    Ok(reply::done(Tone::Config, "Server time and quiet hours", &[("UTC offset", format!("{} minutes", s.utc_offset_mins)), ("Server time now", now.format("%H:%M").to_string()), ("Quiet hours", quiet)], None))
}

// ---- Auto messages ----

#[allow(clippy::too_many_arguments)]
pub async fn auto_save_core(inv: &Invoker<'_>, id: i64, name: &str, channel: i64, kind: &str, value: &str, text: &str, embed: bool, title: &str, delete_previous: bool, quiet: bool) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let (every, daily) = logic::parse_schedule(kind, value)?;
    let name = name.trim().to_lowercase();
    let s = store::settings(&inv.data.db, gid(inv)).await?;
    // Edits from the dashboard come by id (so a rename renames); everything else by name.
    let old = if id != 0 { store::get_auto(&inv.data.db, gid(inv), id).await? } else { store::auto_by_name(&inv.data.db, gid(inv), &name).await? };
    if id != 0 && old.is_none() {
        return refuse("That auto message no longer exists.");
    }
    if let (Some(o), Some(same)) = (&old, store::auto_by_name(&inv.data.db, gid(inv), &name).await?) {
        if same.id != o.id {
            return refuse("Another auto message already has that name.");
        }
    }
    let all = store::auto_messages(&inv.data.db, gid(inv)).await?;
    if old.is_none() && all.len() >= MAX_AUTO {
        return refuse("At most 20 auto messages. Remove one first.");
    }
    let a = AutoMessage {
        id: old.as_ref().map_or(0, |o| o.id),
        guild_id: gid(inv),
        name: name.clone(),
        channel_id: channel,
        text: text.trim().to_string(),
        embed,
        title: title.trim().to_string(),
        every_mins: every,
        daily_at: daily,
        delete_previous,
        quiet,
        enabled: old.as_ref().is_none_or(|o| o.enabled),
        // Saving without changing the schedule keeps the run that is already planned.
        next_run: match &old {
            Some(o) if (o.every_mins, o.daily_at) == (every, daily) => o.next_run,
            _ => logic::next_run(every, daily, Utc::now(), s.utc_offset_mins),
        },
        last_message_id: old.as_ref().and_then(|o| o.last_message_id),
    };
    logic::validate_auto(&a)?;
    store::save_auto(&inv.data.db, &a, &inv.by()).await?;
    Ok(reply::done(
        Tone::Config,
        if old.is_some() { "Auto message updated" } else { "Auto message added" },
        &[("Name", format!("`{name}`")), ("Channel", format!("<#{channel}>")), ("Runs", logic::describe_schedule(&a)), ("Next", format!("<t:{}:R>", a.next_run.timestamp()))],
        Some("Auto messages never ping anyone."),
    ))
}

/// Turns an auto message on or off without touching its schedule.
pub async fn auto_enable_core(inv: &Invoker<'_>, name: &str, enabled: bool) -> Result<(), Error> {
    require_manage_server(inv).await?;
    let Some(mut a) = store::auto_by_name(&inv.data.db, gid(inv), &name.trim().to_lowercase()).await? else { return refuse("There is no auto message with that name.") };
    if a.enabled == enabled {
        return Ok(());
    }
    a.enabled = enabled;
    if enabled {
        let s = store::settings(&inv.data.db, gid(inv)).await?;
        a.next_run = logic::next_run(a.every_mins, a.daily_at, Utc::now(), s.utc_offset_mins);
    }
    store::save_auto(&inv.data.db, &a, &inv.by()).await?;
    Ok(())
}

pub async fn auto_delete_core(inv: &Invoker<'_>, name: &str) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let Some(a) = store::auto_by_name(&inv.data.db, gid(inv), &name.trim().to_lowercase()).await? else { return refuse("There is no auto message with that name.") };
    store::delete_auto(&inv.data.db, gid(inv), a.id, &inv.by()).await?;
    Ok(reply::done(Tone::Config, "Auto message removed", &[("Name", format!("`{}`", a.name))], None))
}

pub async fn auto_now_core(inv: &Invoker<'_>, name: &str) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let Some(a) = store::auto_by_name(&inv.data.db, gid(inv), &name.trim().to_lowercase()).await? else { return refuse("There is no auto message with that name.") };
    hooks::send_auto(inv.ctx, inv.data, a.clone()).await;
    Ok(reply::done(Tone::Config, "Posted now", &[("Name", format!("`{}`", a.name)), ("Channel", format!("<#{}>", a.channel_id))], Some("The schedule is unchanged.")))
}

pub async fn autos_view(inv: &Invoker<'_>) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let list = store::auto_messages(&inv.data.db, gid(inv)).await?;
    let lines: Vec<String> = list
        .iter()
        .map(|a| format!("`{}` in <#{}> — {}, next <t:{}:R>{}{}", a.name, a.channel_id, logic::describe_schedule(a), a.next_run.timestamp(), if a.enabled { "" } else { " (off)" }, if a.quiet { "" } else { ", ignores quiet hours" }))
        .collect();
    let intro = lines.is_empty().then_some("No auto messages yet. Add one with /automessage add.");
    Ok(reply::list(Tone::Config, "Auto messages", intro, &[(&format!("{} of {MAX_AUTO}", list.len()), lines)]))
}

// ---- Reminders (open to every member) ----

pub async fn remind_core(inv: &Invoker<'_>, channel: i64, when: &str, text: &str) -> Result<CreateEmbed, Error> {
    logic::validate_reminder_text(text)?;
    let d = parse_duration(when)?;
    if d < Duration::minutes(1) || d > Duration::days(365) {
        return refuse("A reminder is from 1 minute to 1 year away.");
    }
    let user = inv.user.id.get() as i64;
    if store::reminders_of(&inv.data.db, gid(inv), user).await?.len() >= MAX_REMINDERS {
        return refuse("You have 25 reminders pending. Cancel one with /reminders cancel.");
    }
    let due = Utc::now() + d;
    let id = store::add_reminder(&inv.data.db, gid(inv), user, channel, text.trim(), due).await?;
    Ok(reply::done(Tone::Panel, "Reminder set", &[("When", format!("<t:{}:R>", due.timestamp())), ("About", cut(text.trim().to_string(), 200)), ("Id", format!("`{id}`"))], Some("I'll message you. If your DMs are closed I'll mention you in this channel.")))
}

pub async fn reminders_view(inv: &Invoker<'_>) -> Result<CreateEmbed, Error> {
    let list = store::reminders_of(&inv.data.db, gid(inv), inv.user.id.get() as i64).await?;
    let lines: Vec<String> = list.iter().map(|r| format!("`{}` <t:{}:R> — {}", r.id, r.due_at.timestamp(), cut(r.text.clone(), 80))).collect();
    let intro = lines.is_empty().then_some("No reminders pending. Set one with /remindme.");
    Ok(reply::list(Tone::Panel, "Your reminders", intro, &[(&format!("{} of {MAX_REMINDERS}", list.len()), lines)]))
}

pub async fn reminder_cancel_core(inv: &Invoker<'_>, id: i64) -> Result<CreateEmbed, Error> {
    if !store::cancel_reminder(&inv.data.db, gid(inv), inv.user.id.get() as i64, id).await? {
        return refuse("You have no pending reminder with that id.");
    }
    Ok(reply::done(Tone::Panel, "Reminder cancelled", &[("Id", format!("`{id}`"))], None))
}

// ---- Birthdays ----

pub async fn birthday_set_core(inv: &Invoker<'_>, month: i16, day: i16) -> Result<CreateEmbed, Error> {
    if !logic::valid_date(month, day) {
        return refuse("That isn't a real date. Give a day and month like 14 and 3.");
    }
    store::set_birthday(&inv.data.db, gid(inv), inv.user.id.get() as i64, month, day).await?;
    Ok(reply::done(Tone::Panel, "Birthday saved", &[("Date", format!("{day} {}", logic::month_name(month)))], Some("Only the day and month are kept. Remove it any time with /birthday remove.")))
}

pub async fn birthday_remove_core(inv: &Invoker<'_>) -> Result<CreateEmbed, Error> {
    if !store::remove_birthday(&inv.data.db, gid(inv), inv.user.id.get() as i64).await? {
        return refuse("You haven't set a birthday.");
    }
    Ok(reply::done(Tone::Panel, "Birthday removed", &[], None))
}

pub async fn birthdays_next_view(inv: &Invoker<'_>) -> Result<CreateEmbed, Error> {
    let s = store::settings(&inv.data.db, gid(inv)).await?;
    let today = logic::server_time(Utc::now(), s.utc_offset_mins).date();
    let list = store::birthdays(&inv.data.db, gid(inv)).await?;
    let lines: Vec<String> = logic::next_birthdays(&list, today, 10)
        .into_iter()
        .map(|(u, m, d, days)| format!("<@{u}> — {d} {}{}", logic::month_name(m), if days == 0 { " (today)".to_string() } else { format!(" (in {days} day{})", if days == 1 { "" } else { "s" }) }))
        .collect();
    let intro = lines.is_empty().then_some("No birthdays yet. Add yours with /birthday set.");
    Ok(reply::list(Tone::Panel, "Next birthdays", intro, &[("", lines)]))
}

pub async fn birthday_settings_core(inv: &Invoker<'_>, enabled: Option<bool>, channel: Option<i64>, role: Option<Option<i64>>, hour: Option<i32>, text: Option<&str>) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let mut s = store::settings(&inv.data.db, gid(inv)).await?;
    if let Some(e) = enabled {
        s.birthday_enabled = e;
    }
    if let Some(c) = channel {
        s.birthday_channel = Some(c);
    }
    if let Some(r) = role {
        if let Some(r) = r {
            check_roles(inv, &[r]).await?;
        }
        s.birthday_role = r;
    }
    if let Some(h) = hour {
        if !(0..24).contains(&h) {
            return refuse("The hour is 0 to 23.");
        }
        s.birthday_hour = h;
    }
    if let Some(t) = text {
        if t.trim().is_empty() || t.chars().count() > 500 {
            return refuse("The birthday message is 1 to 500 characters. Use {mention}, {user} and {server}.");
        }
        s.birthday_text = t.trim().to_string();
    }
    if s.birthday_enabled && s.birthday_channel.is_none() {
        return refuse("Set a channel for birthday posts first.");
    }
    store::save_settings(&inv.data.db, &s, &inv.by()).await?;
    birthday_view(inv).await
}

pub async fn birthday_view(inv: &Invoker<'_>) -> Result<CreateEmbed, Error> {
    let s = store::settings(&inv.data.db, gid(inv)).await?;
    let count = store::birthdays(&inv.data.db, gid(inv)).await?.len();
    Ok(reply::done(
        Tone::Config,
        "Birthdays",
        &[
            ("Announcements", if s.birthday_enabled { "On".into() } else { "Off".into() }),
            ("Channel", s.birthday_channel.map_or("Not set".into(), |c| format!("<#{c}>"))),
            ("Role", s.birthday_role.map_or("None".into(), |r| format!("<@&{r}>"))),
            ("Announce at", format!("{:02}:00 server time", s.birthday_hour)),
            ("Message", cut(s.birthday_text.clone(), 200)),
            ("Saved", format!("{count} birthday{}", if count == 1 { "" } else { "s" })),
        ],
        Some("Variables: {mention} {user} {server}."),
    ))
}

// ---- Polls ----

pub async fn poll_create_core(inv: &Invoker<'_>, channel: i64, question: &str, options: &str, kind: &str, anonymous: bool, minutes: Option<i64>) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    logic::validate_poll(question, kind, minutes)?;
    let opts = logic::parse_options(options)?;
    if store::open_polls(&inv.data.db, gid(inv)).await?.len() >= MAX_POLLS {
        return refuse("There are 10 open polls. End one first.");
    }
    let mut p = Poll {
        id: 0,
        guild_id: gid(inv),
        channel_id: channel,
        message_id: None,
        question: question.trim().to_string(),
        options: opts,
        kind: kind.to_string(),
        anonymous,
        ends_at: minutes.map(|m| Utc::now() + Duration::minutes(m)),
        ended: false,
        created_by: inv.user.id.get() as i64,
    };
    p.id = store::create_poll(&inv.data.db, &p, &inv.by()).await?;
    let msg: CreateMessage = logic::poll_message(&p, &[]);
    match ChannelId::new(channel as u64).send_message(&inv.ctx.http, msg).await {
        Ok(m) => store::set_poll_message(&inv.data.db, p.id, m.id.get() as i64).await?,
        Err(e) => {
            store::end_poll(&inv.data.db, gid(inv), p.id, None).await?;
            return refuse(&format!("I couldn't post the poll in that channel ({e}). Check my permissions there."));
        }
    }
    Ok(reply::done(Tone::Panel, "Poll posted", &[("Channel", format!("<#{channel}>")), ("Id", format!("`{}`", p.id)), ("Ends", p.ends_at.map_or("When ended by staff".into(), |e| format!("<t:{}:R>", e.timestamp())))], None))
}

pub async fn poll_end_core(inv: &Invoker<'_>, id: i64) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let Some(p) = store::end_poll(&inv.data.db, gid(inv), id, Some(&inv.by())).await? else { return refuse("There is no open poll with that id.") };
    hooks::finish_poll(inv.ctx, inv.data, p.clone()).await;
    Ok(reply::done(Tone::Panel, "Poll ended", &[("Question", cut(p.question, 200))], Some("The result is on the poll message.")))
}

pub async fn polls_view(inv: &Invoker<'_>) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let list = store::open_polls(&inv.data.db, gid(inv)).await?;
    let lines: Vec<String> = list.iter().map(|p| format!("`{}` {} in <#{}> — {}", p.id, cut(p.question.clone(), 80), p.channel_id, p.ends_at.map_or("no end time".into(), |e| format!("ends <t:{}:R>", e.timestamp())))).collect();
    let intro = lines.is_empty().then_some("No open polls. Start one with /poll create.");
    Ok(reply::list(Tone::Panel, "Open polls", intro, &[(&format!("{} of {MAX_POLLS}", list.len()), lines)]))
}

// ---- Slash commands ----

fn choices(names: Vec<String>) -> serenity::CreateAutocompleteResponse {
    serenity::CreateAutocompleteResponse::new().set_choices(names.into_iter().map(|n| serenity::AutocompleteChoice::new(n.clone(), n)).collect())
}

async fn auto_names(ctx: Context<'_>, partial: &str) -> serenity::CreateAutocompleteResponse {
    let gid = ctx.guild_id().map_or(0, |g| g.get() as i64);
    let p = partial.to_lowercase();
    choices(store::auto_messages(&ctx.data().db, gid).await.unwrap_or_default().into_iter().filter(|a| a.name.contains(&p)).map(|a| a.name).take(25).collect())
}

#[derive(Debug, Clone, Copy, poise::ChoiceParameter)]
pub enum ScheduleKind {
    #[name = "Every N minutes"]
    Every,
    #[name = "Daily at a time"]
    Daily,
}

#[derive(Debug, Clone, Copy, poise::ChoiceParameter)]
pub enum PollKind {
    #[name = "Single choice"]
    Single,
    #[name = "Multiple choice"]
    Multiple,
    #[name = "Ranked choice"]
    Ranked,
}

/// Messages the bot posts on a schedule.
#[poise::command(slash_command, guild_only, subcommands("auto_add", "auto_remove", "auto_list", "auto_now"), default_member_permissions = "MANAGE_GUILD", rename = "automessage")]
pub async fn automessage(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Add or replace an auto message.
#[poise::command(slash_command, guild_only, rename = "add")]
#[allow(clippy::too_many_arguments)]
async fn auto_add(
    ctx: Context<'_>,
    #[description = "Name (lowercase letters, digits, - and _)"] name: String,
    #[description = "Channel"]
    #[channel_types("Text", "News")]
    channel: serenity::GuildChannel,
    #[description = "How it repeats"] schedule: ScheduleKind,
    #[description = "Minutes between posts (5 to 10080), or the time like 09:30"] when: String,
    #[description = "The message"] text: String,
    #[description = "Send as an embed"] embed: Option<bool>,
    #[description = "Embed title"] title: Option<String>,
    #[description = "Delete the previous post first"] delete_previous: Option<bool>,
    #[description = "Hold during quiet hours (default yes)"] quiet: Option<bool>,
) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    let kind = match schedule {
        ScheduleKind::Every => "every",
        ScheduleKind::Daily => "daily",
    };
    reply::send(ctx, auto_save_core(&Invoker::from_poise(ctx)?, 0, &name, channel.id.get() as i64, kind, &when, &text.replace("\\n", "\n"), embed.unwrap_or(false), &title.unwrap_or_default(), delete_previous.unwrap_or(false), quiet.unwrap_or(true)).await?).await
}

/// Remove an auto message.
#[poise::command(slash_command, guild_only, rename = "remove")]
async fn auto_remove(ctx: Context<'_>, #[description = "Name"] #[autocomplete = "auto_names"] name: String) -> Result<(), Error> {
    reply::send(ctx, auto_delete_core(&Invoker::from_poise(ctx)?, &name).await?).await
}

/// List the auto messages.
#[poise::command(slash_command, guild_only, rename = "list")]
async fn auto_list(ctx: Context<'_>) -> Result<(), Error> {
    reply::send(ctx, autos_view(&Invoker::from_poise(ctx)?).await?).await
}

/// Post an auto message right now (its schedule is unchanged).
#[poise::command(slash_command, guild_only, rename = "now")]
async fn auto_now(ctx: Context<'_>, #[description = "Name"] #[autocomplete = "auto_names"] name: String) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, auto_now_core(&Invoker::from_poise(ctx)?, &name).await?).await
}

/// Remind yourself of something.
#[poise::command(slash_command, guild_only)]
pub async fn remindme(ctx: Context<'_>, #[description = "In how long, like 30m, 2h30m or 3d"] r#in: String, #[description = "What to remind you of"] text: String) -> Result<(), Error> {
    reply::send(ctx, remind_core(&Invoker::from_poise(ctx)?, ctx.channel_id().get() as i64, &r#in, &text).await?).await
}

/// Your pending reminders.
#[poise::command(slash_command, guild_only, subcommands("reminders_list", "reminders_cancel"))]
pub async fn reminders(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// List your reminders.
#[poise::command(slash_command, guild_only, rename = "list")]
async fn reminders_list(ctx: Context<'_>) -> Result<(), Error> {
    reply::send(ctx, reminders_view(&Invoker::from_poise(ctx)?).await?).await
}

/// Cancel one of your reminders.
#[poise::command(slash_command, guild_only, rename = "cancel")]
async fn reminders_cancel(ctx: Context<'_>, #[description = "Reminder id (see /reminders list)"] id: i64) -> Result<(), Error> {
    reply::send(ctx, reminder_cancel_core(&Invoker::from_poise(ctx)?, id).await?).await
}

/// Birthdays.
#[poise::command(slash_command, guild_only, subcommands("birthday_set", "birthday_remove", "birthday_next", "birthday_settings"))]
pub async fn birthday(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Set your birthday (day and month only).
#[poise::command(slash_command, guild_only, rename = "set")]
async fn birthday_set(ctx: Context<'_>, #[description = "Day"] #[min = 1] #[max = 31] day: i16, #[description = "Month"] #[min = 1] #[max = 12] month: i16) -> Result<(), Error> {
    reply::send(ctx, birthday_set_core(&Invoker::from_poise(ctx)?, month, day).await?).await
}

/// Remove your birthday.
#[poise::command(slash_command, guild_only, rename = "remove")]
async fn birthday_remove(ctx: Context<'_>) -> Result<(), Error> {
    reply::send(ctx, birthday_remove_core(&Invoker::from_poise(ctx)?).await?).await
}

/// The next birthdays.
#[poise::command(slash_command, guild_only, rename = "next")]
async fn birthday_next(ctx: Context<'_>) -> Result<(), Error> {
    reply::send(ctx, birthdays_next_view(&Invoker::from_poise(ctx)?).await?).await
}

/// Staff: birthday announcements.
#[poise::command(slash_command, guild_only, rename = "settings", default_member_permissions = "MANAGE_GUILD")]
async fn birthday_settings(
    ctx: Context<'_>,
    #[description = "Announce birthdays"] enabled: Option<bool>,
    #[description = "Channel for the announcement"]
    #[channel_types("Text", "News")]
    channel: Option<serenity::GuildChannel>,
    #[description = "Role for the birthday person (for the day)"] role: Option<serenity::Role>,
    #[description = "Announce at this hour, server time (0-23)"] hour: Option<i32>,
    #[description = "Message: {mention} {user} {server}"] message: Option<String>,
) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    let inv = Invoker::from_poise(ctx)?;
    reply::send(ctx, birthday_settings_core(&inv, enabled, channel.map(|c| c.id.get() as i64), role.map(|r| Some(r.id.get() as i64)), hour, message.as_deref()).await?).await
}

/// Quiet hours: a daily window that holds auto messages and birthday posts.
#[poise::command(slash_command, guild_only, subcommands("quiet_set", "quiet_off", "quiet_show"), default_member_permissions = "MANAGE_GUILD", rename = "quiethours")]
pub async fn quiethours(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Turn quiet hours on with a window.
#[poise::command(slash_command, guild_only, rename = "set")]
async fn quiet_set(ctx: Context<'_>, #[description = "From, like 23:00 (server time)"] from: String, #[description = "Until, like 08:00"] until: String) -> Result<(), Error> {
    reply::send(ctx, quiet_set_core(&Invoker::from_poise(ctx)?, &from, &until).await?).await
}

/// Turn quiet hours off.
#[poise::command(slash_command, guild_only, rename = "off")]
async fn quiet_off(ctx: Context<'_>) -> Result<(), Error> {
    reply::send(ctx, quiet_off_core(&Invoker::from_poise(ctx)?).await?).await
}

/// Show quiet hours and the server time.
#[poise::command(slash_command, guild_only, rename = "show")]
async fn quiet_show(ctx: Context<'_>) -> Result<(), Error> {
    reply::send(ctx, time_view(&Invoker::from_poise(ctx)?).await?).await
}

/// Set the server's UTC offset (what clock times mean here).
#[poise::command(slash_command, guild_only, default_member_permissions = "MANAGE_GUILD")]
pub async fn timezone(ctx: Context<'_>, #[description = "Minutes from UTC, like 330 or -300 (no daylight saving)"] offset_minutes: i32) -> Result<(), Error> {
    reply::send(ctx, timezone_core(&Invoker::from_poise(ctx)?, offset_minutes).await?).await
}

/// Polls.
#[poise::command(slash_command, guild_only, subcommands("poll_create", "poll_end", "poll_list"), default_member_permissions = "MANAGE_GUILD")]
pub async fn poll(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Start a poll.
#[poise::command(slash_command, guild_only, rename = "create")]
async fn poll_create(
    ctx: Context<'_>,
    #[description = "The question"] question: String,
    #[description = "Options separated by | (2 to 10)"] options: String,
    #[description = "Kind (default single choice)"] kind: Option<PollKind>,
    #[description = "Never show who voted"] anonymous: Option<bool>,
    #[description = "Ends after this long, like 3h or 2d"] duration: Option<String>,
    #[description = "Channel (default: here)"]
    #[channel_types("Text", "News")]
    channel: Option<serenity::GuildChannel>,
) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    let minutes = duration.map(|d| parse_duration(&d).map(|x| x.num_minutes())).transpose().map_err(Error::from)?;
    let kind = match kind.unwrap_or(PollKind::Single) {
        PollKind::Single => "single",
        PollKind::Multiple => "multiple",
        PollKind::Ranked => "ranked",
    };
    let channel = channel.map_or(ctx.channel_id(), |c| c.id).get() as i64;
    reply::send(ctx, poll_create_core(&Invoker::from_poise(ctx)?, channel, &question, &options.replace("\\n", "\n"), kind, anonymous.unwrap_or(false), minutes).await?).await
}

/// End a poll now and post the result.
#[poise::command(slash_command, guild_only, rename = "end")]
async fn poll_end(ctx: Context<'_>, #[description = "Poll id (see /poll list)"] id: i64) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, poll_end_core(&Invoker::from_poise(ctx)?, id).await?).await
}

/// List open polls.
#[poise::command(slash_command, guild_only, rename = "list")]
async fn poll_list(ctx: Context<'_>) -> Result<(), Error> {
    reply::send(ctx, polls_view(&Invoker::from_poise(ctx)?).await?).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_names_are_unique_and_valid() {
        let cmds = [automessage(), remindme(), reminders(), birthday(), quiethours(), timezone(), poll()];
        let names: Vec<&str> = cmds.iter().map(|c| &*c.name).collect();
        assert_eq!(names, ["automessage", "remindme", "reminders", "birthday", "quiethours", "timezone", "poll"]);
    }
}
