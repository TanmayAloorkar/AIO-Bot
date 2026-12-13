//! Cores for community interaction (shared by slash commands, the panel and the dashboard), plus the slash commands.

use super::hooks;
use super::logic::{self, Cm, DAYS, MAX_ANNOUNCE_CHANNELS, MAX_QUESTIONS, MAX_SUBS};
use super::store::{self, EngageSettings, Subscribed};
use crate::invoker::Invoker;
use crate::moderation::perms::require_manage_server;
use crate::reply::{self, Tone};
use crate::utility::roles::logic::cut;
use crate::{Context, Error, UserError};
use chrono::Utc;
use poise::serenity_prelude::{self as serenity, ButtonStyle, ChannelId, CreateActionRow, CreateAllowedMentions, CreateButton, CreateEmbed, CreateMessage, CreateModal, EditMessage, MessageId, RoleId, UserId};

fn gid(inv: &Invoker<'_>) -> i64 {
    inv.guild_id.get() as i64
}

fn refuse<T>(m: &str) -> Result<T, Error> {
    Err(UserError(m.into()).into())
}

pub async fn require_staff(inv: &Invoker<'_>) -> Result<(), Error> {
    require_manage_server(inv).await
}

async fn quarantined(inv: &Invoker<'_>) -> bool {
    crate::safety::store::quarantine_get(&inv.data.db, gid(inv), inv.user.id.get() as i64).await.map(|q| q.is_some()).unwrap_or(true)
}

/// Loads the settings, applies `f`, saves (logged) and drops the cache.
async fn change(inv: &Invoker<'_>, f: impl FnOnce(&mut EngageSettings) -> Result<(), UserError>) -> Result<EngageSettings, Error> {
    require_manage_server(inv).await?;
    let mut s = store::settings(&inv.data.db, gid(inv)).await?;
    f(&mut s)?;
    store::save_settings(&inv.data.db, &s, &inv.by()).await?;
    hooks::invalidate().await;
    Ok(s)
}

fn need(ok: bool, what: &str) -> Result<(), UserError> {
    if ok { Ok(()) } else { Err(UserError(format!("Pick {what} first."))) }
}

fn ch(c: Option<i64>) -> String {
    c.map_or("Not set".into(), |c| format!("<#{c}>"))
}

fn on_off(b: bool) -> String {
    if b { "On".into() } else { "Off".into() }
}

// ---- Views ----

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Feature {
    Announce,
    Questions,
    Intros,
    Starboard,
    Mail,
    Boost,
}

/// The state of one feature, as an embed (staff only).
pub async fn view(inv: &Invoker<'_>, f: Feature) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let s = store::settings(&inv.data.db, gid(inv)).await?;
    Ok(match f {
        Feature::Announce => reply::done(
            Tone::Panel,
            "Announcements",
            &[("Channels", if s.announce_channels.is_empty() { "None yet".into() } else { s.announce_channels.iter().map(|c| format!("<#{c}>")).collect::<Vec<_>>().join(" ") })],
            Some("Staff post with /announce. Only these channels are allowed."),
        ),
        Feature::Questions => {
            let (d, w) = (store::question_counts(&inv.data.db, gid(inv), "daily").await?, store::question_counts(&inv.data.db, gid(inv), "weekly").await?);
            let offset = crate::utility::schedule::store::settings(&inv.data.db, gid(inv)).await.map(|x| x.utc_offset_mins).unwrap_or(0);
            let (last_d, _) = store::markers(&inv.data.db, gid(inv)).await?;
            let next = if s.qotd_enabled { format!("next <t:{}:R>", logic::next_daily(Utc::now(), offset, s.qotd_hour, &last_d)) } else { "off".into() };
            reply::done(
                Tone::Panel,
                "Questions",
                &[
                    ("Daily", format!("{} in {} at {}:00 — {next}", on_off(s.qotd_enabled), ch(s.qotd_channel), s.qotd_hour)),
                    ("Weekly", format!("{} in {} on {} at {}:00", on_off(s.qotw_enabled), ch(s.qotw_channel), DAYS[s.qotw_day.clamp(0, 6) as usize], s.qotw_hour)),
                    ("Bank", format!("{} daily ({} unused), {} weekly ({} unused)", d.0, d.1, w.0, w.1)),
                ],
                Some("Add questions with /question add. Times use the server's time from /timezone."),
            )
        }
        Feature::Intros => reply::done(
            Tone::Panel,
            "Introductions",
            &[("State", on_off(s.intro_enabled)), ("Channel", ch(s.intro_channel)), ("Role given", s.intro_role.map_or("None".into(), |r| format!("<@&{r}>"))), ("Prompts", s.intro_prompts.lines().map(|l| format!("• {l}")).collect::<Vec<_>>().join("\n"))],
            Some("Members use /introduce. Post the button in the channel with /intro post."),
        ),
        Feature::Starboard => reply::done(Tone::Panel, "Starboard", &[("State", on_off(s.star_enabled)), ("Channel", ch(s.star_channel)), ("Needs", format!("{} {}", s.star_threshold, s.star_emoji))], Some("Reactions from the author, bots and in NSFW or starboard channels don't count.")),
        Feature::Mail => reply::done(
            Tone::Panel,
            "Mail list",
            &[("State", on_off(s.mail_enabled)), ("Channel", ch(s.mail_channel)), ("Subscribers", store::subscribers(&inv.data.db, gid(inv)).await?.len().to_string())],
            Some("Posts by staff with Manage Messages in the channel go to subscribers by DM."),
        ),
        Feature::Boost => reply::done(Tone::Panel, "Boost messages", &[("State", on_off(s.boost_enabled)), ("Channel", s.boost_channel.map_or("Where the boost happened".into(), |c| format!("<#{c}>"))), ("Text", format!("`{}`", cut(s.boost_text.clone(), 300)))], Some("{user}, {name}, {count} and {server} are filled in.")),
    })
}

// ---- Announcements ----

pub async fn announce_channels_core(inv: &Invoker<'_>, channels: Vec<i64>) -> Result<CreateEmbed, Error> {
    if channels.len() > MAX_ANNOUNCE_CHANNELS {
        return refuse("At most 5 announcement channels.");
    }
    change(inv, |s| {
        s.announce_channels = channels;
        Ok(())
    })
    .await?;
    view(inv, Feature::Announce).await
}

/// `/announce`: checks the target and answers with the button that opens the pop-up.
pub async fn announce_start(inv: &Invoker<'_>, channel: Option<i64>, role: Option<i64>) -> Result<(CreateEmbed, Vec<CreateActionRow>), Error> {
    require_manage_server(inv).await?;
    let s = store::settings(&inv.data.db, gid(inv)).await?;
    let target = logic::announce_target(&s.announce_channels, channel)?;
    if role == Some(gid(inv)) {
        return refuse("Announcements can't ping @everyone. Pick a specific role.");
    }
    let e = reply::done(Tone::Panel, "New announcement", &[("Channel", format!("<#{target}>")), ("Ping", role.map_or("Nobody".into(), |r| format!("<@&{r}>")))], Some("Press the button to write it."));
    let b = CreateButton::new(logic::cm_id(&Cm::AnnounceBtn(target as u64, role.unwrap_or(0) as u64))).label("Write the announcement").style(ButtonStyle::Primary);
    Ok((e, vec![CreateActionRow::Buttons(vec![b])]))
}

pub async fn announce_core(inv: &Invoker<'_>, channel: i64, role: i64, title: &str, body: &str, image: &str) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    logic::validate_announcement(title, body, image)?;
    let s = store::settings(&inv.data.db, gid(inv)).await?;
    logic::announce_target(&s.announce_channels, Some(channel))?;
    if role == gid(inv) {
        return refuse("Announcements can't ping @everyone.");
    }
    let mut m = CreateMessage::new().embed(logic::announcement_embed(title, body, image, &inv.user.name));
    m = if role != 0 { m.content(format!("<@&{role}>")).allowed_mentions(CreateAllowedMentions::new().roles([RoleId::new(role as u64)])) } else { m.allowed_mentions(CreateAllowedMentions::new()) };
    if let Err(e) = ChannelId::new(channel as u64).send_message(&inv.ctx.http, m).await {
        tracing::warn!("engage: posting an announcement failed: {e}");
        return refuse("I couldn't post there. Check my permissions in that channel (and that the role can be pinged).");
    }
    Ok(reply::done(Tone::Panel, "Announcement posted", &[("Channel", format!("<#{channel}>"))], None))
}

// ---- Questions ----

pub async fn question_add_core(inv: &Invoker<'_>, kind: &str, text: &str) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let kind = logic::validate_kind(kind)?;
    logic::validate_question(text)?;
    let Some(id) = store::add_question(&inv.data.db, gid(inv), kind, text.trim(), &inv.by(), MAX_QUESTIONS).await? else { return refuse("A bank holds at most 200 questions of each kind. Remove some first.") };
    Ok(reply::done(Tone::Panel, "Question added", &[("Number", format!("`#{id}`")), ("Kind", kind.to_string()), ("Question", cut(text.trim().to_string(), 300))], None))
}

pub async fn question_list_view(inv: &Invoker<'_>, kind: &str) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let kind = logic::validate_kind(kind)?;
    let all = store::questions(&inv.data.db, gid(inv), kind).await?;
    let lines: Vec<String> = logic::capped(all.iter().map(|q| format!("`#{}` {}{}", q.id, if q.used { "✓ " } else { "" }, cut(q.text.clone(), 90))).collect(), 40);
    let intro = if lines.is_empty() { "No questions yet. Add one with /question add." } else { "✓ means already used in this round." };
    Ok(reply::list(Tone::Panel, &format!("Questions: {kind}"), Some(intro), &[(&format!("{} of {MAX_QUESTIONS}", all.len()), lines)]))
}

pub async fn question_remove_core(inv: &Invoker<'_>, id: i64) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    if !store::remove_question(&inv.data.db, gid(inv), id, &inv.by()).await? {
        return refuse("There is no question with that number.");
    }
    Ok(reply::done(Tone::Panel, "Question removed", &[("Number", format!("`#{id}`"))], None))
}

#[allow(clippy::too_many_arguments)]
pub async fn question_setup_core(inv: &Invoker<'_>, kind: &str, enabled: Option<bool>, channel: Option<i64>, hour: Option<i64>, day: Option<i64>, role: Option<i64>, thread: Option<bool>) -> Result<CreateEmbed, Error> {
    let kind = logic::validate_kind(kind)?;
    if let Some(h) = hour {
        logic::validate_hour(h)?;
    }
    if day.is_some_and(|d| !(0..=6).contains(&d)) {
        return refuse("The day is Monday to Sunday.");
    }
    if role == Some(gid(inv)) {
        return refuse("Questions can't ping @everyone. Pick a specific role.");
    }
    change(inv, |s| {
        if kind == "daily" {
            s.qotd_enabled = enabled.unwrap_or(s.qotd_enabled);
            s.qotd_channel = channel.or(s.qotd_channel);
            s.qotd_hour = hour.map_or(s.qotd_hour, |h| h as i32);
            s.qotd_role = role.or(s.qotd_role);
            s.qotd_thread = thread.unwrap_or(s.qotd_thread);
            need(!s.qotd_enabled || s.qotd_channel.is_some(), "a channel")?;
        } else {
            s.qotw_enabled = enabled.unwrap_or(s.qotw_enabled);
            s.qotw_channel = channel.or(s.qotw_channel);
            s.qotw_hour = hour.map_or(s.qotw_hour, |h| h as i32);
            s.qotw_day = day.map_or(s.qotw_day, |d| d as i32);
            s.qotw_role = role.or(s.qotw_role);
            s.qotw_thread = thread.unwrap_or(s.qotw_thread);
            need(!s.qotw_enabled || s.qotw_channel.is_some(), "a channel")?;
        }
        Ok(())
    })
    .await?;
    view(inv, Feature::Questions).await
}

/// Posts a question of `kind` now (the schedule is unchanged).
pub async fn question_post_core(inv: &Invoker<'_>, kind: &str) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let kind = logic::validate_kind(kind)?;
    let s = store::settings(&inv.data.db, gid(inv)).await?;
    if !hooks::post_question(inv.ctx, inv.data, &s, kind).await? {
        return refuse("The question bank is empty. Add questions with /question add.");
    }
    Ok(reply::done(Tone::Panel, "Question posted", &[("Kind", kind.to_string())], None))
}

// ---- Introductions ----

pub async fn intro_setup_core(inv: &Invoker<'_>, enabled: Option<bool>, channel: Option<i64>, prompts: Option<&str>, role: Option<i64>) -> Result<CreateEmbed, Error> {
    let prompts = match prompts {
        Some(p) => Some(logic::parse_prompts(&p.replace('|', "\n"))?.0.iter().zip(logic::parse_prompts(&p.replace('|', "\n"))?.1).map(|(q, l)| if l { format!("?{q}") } else { q.clone() }).collect::<Vec<_>>().join("\n")),
        None => None,
    };
    if role == Some(gid(inv)) {
        return refuse("Pick a specific role.");
    }
    // The role is handed out to anyone who introduces themselves, so it gets the same checks as auto roles.
    if let Some(r) = role {
        crate::utility::members::commands::check_roles(inv, &[r]).await?;
    }
    change(inv, |s| {
        s.intro_enabled = enabled.unwrap_or(s.intro_enabled);
        s.intro_channel = channel.or(s.intro_channel);
        s.intro_role = role.or(s.intro_role);
        if let Some(p) = prompts {
            s.intro_prompts = p;
        }
        need(!s.intro_enabled || s.intro_channel.is_some(), "a channel")
    })
    .await?;
    view(inv, Feature::Intros).await
}

/// The pop-up for `/introduce` (members only; quarantined members are refused).
pub async fn intro_modal_for(inv: &Invoker<'_>) -> Result<CreateModal, Error> {
    let s = store::settings(&inv.data.db, gid(inv)).await?;
    if !s.intro_enabled || s.intro_channel.is_none() {
        return refuse("Introductions aren't open right now.");
    }
    if quarantined(inv).await {
        return refuse("You can't introduce yourself while you're in quarantine.");
    }
    Ok(logic::intro_modal(&s.intro_prompts)?)
}

/// `/introduce`: answers with the button that opens the pop-up.
pub async fn intro_start(inv: &Invoker<'_>) -> Result<(CreateEmbed, Vec<CreateActionRow>), Error> {
    let _ = intro_modal_for(inv).await?;
    Ok((reply::done(Tone::Members, "Introduce yourself", &[], Some("Press the button. Introducing again edits your earlier post.")), vec![logic::intro_button()]))
}

/// The pop-up's answers become the member's introduction (posted, or edited in place).
pub async fn intro_submit_core(inv: &Invoker<'_>, answers: &[String]) -> Result<CreateEmbed, Error> {
    let s = store::settings(&inv.data.db, gid(inv)).await?;
    let Some(channel) = s.intro_channel.filter(|_| s.intro_enabled) else { return refuse("Introductions aren't open right now.") };
    if quarantined(inv).await {
        return refuse("You can't introduce yourself while you're in quarantine.");
    }
    if answers.len() != logic::parse_prompts(&s.intro_prompts)?.0.len() {
        return refuse("The prompts changed while you were writing. Press the button again.");
    }
    let embed = logic::intro_embed(&inv.user.name, &inv.user.face(), &s.intro_prompts, answers);
    let ch = ChannelId::new(channel as u64);
    let user = inv.user.id.get() as i64;
    let old = store::get_intro(&inv.data.db, gid(inv), user).await?;
    let mut posted: Option<MessageId> = None;
    if let Some(o) = &old {
        if ChannelId::new(o.channel_id as u64).edit_message(&inv.ctx.http, MessageId::new(o.message_id as u64), EditMessage::new().embed(embed.clone())).await.is_ok() {
            posted = Some(MessageId::new(o.message_id as u64));
        }
    }
    let first = posted.is_none();
    let id = match posted {
        Some(id) => id,
        None => match ch.send_message(&inv.ctx.http, CreateMessage::new().embed(embed).allowed_mentions(CreateAllowedMentions::new())).await {
            Ok(m) => m.id,
            Err(e) => {
                tracing::warn!("engage: posting an introduction failed: {e}");
                return refuse("I couldn't post in the introductions channel. Tell staff to check my permissions there.");
            }
        },
    };
    store::save_intro(&inv.data.db, gid(inv), user, channel, id.get() as i64).await?;
    if let (true, Some(role)) = (first && old.is_none(), s.intro_role) {
        // Re-checked now: the role may have gained staff permissions since it was chosen.
        if crate::utility::members::commands::check_roles(inv, &[role]).await.is_ok() {
            let _ = inv.ctx.http.add_member_role(inv.guild_id, inv.user.id, RoleId::new(role as u64), Some("Introduced themselves")).await;
        }
    }
    Ok(reply::done(Tone::Members, if first { "Introduction posted" } else { "Introduction updated" }, &[("Channel", format!("<#{channel}>"))], None))
}

pub async fn intro_post_core(inv: &Invoker<'_>, channel: i64) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let e = CreateEmbed::new().colour(Tone::Members.colour()).title("Introduce yourself").description("Press the button and tell everyone a bit about you.");
    if let Err(err) = ChannelId::new(channel as u64).send_message(&inv.ctx.http, CreateMessage::new().embed(e).components(vec![logic::intro_button()])).await {
        tracing::warn!("engage: posting the intro button failed: {err}");
        return refuse("I couldn't post in that channel. Check my permissions there.");
    }
    Ok(reply::done(Tone::Panel, "Introduction button posted", &[("Channel", format!("<#{channel}>"))], None))
}

pub async fn intro_remove_core(inv: &Invoker<'_>, user: UserId) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let Some(i) = store::delete_intro(&inv.data.db, gid(inv), user.get() as i64).await? else { return refuse("That member has no introduction.") };
    let _ = ChannelId::new(i.channel_id as u64).delete_message(&inv.ctx.http, MessageId::new(i.message_id as u64)).await;
    Ok(reply::done(Tone::Panel, "Introduction removed", &[("Member", format!("<@{}>", user.get()))], None))
}

// ---- Starboard ----

pub async fn starboard_setup_core(inv: &Invoker<'_>, enabled: Option<bool>, channel: Option<i64>, threshold: Option<i64>, emoji: Option<&str>) -> Result<CreateEmbed, Error> {
    if let Some(t) = threshold {
        logic::validate_threshold(t)?;
    }
    if let Some(e) = emoji {
        logic::validate_emoji(e)?;
    }
    let emoji = emoji.map(logic::norm_emoji);
    change(inv, |s| {
        s.star_enabled = enabled.unwrap_or(s.star_enabled);
        s.star_channel = channel.or(s.star_channel);
        s.star_threshold = threshold.map_or(s.star_threshold, |t| t as i32);
        if let Some(e) = emoji {
            s.star_emoji = e;
        }
        need(!s.star_enabled || s.star_channel.is_some(), "a starboard channel")
    })
    .await?;
    view(inv, Feature::Starboard).await
}

// ---- Mail list ----

pub async fn mail_setup_core(inv: &Invoker<'_>, enabled: Option<bool>, channel: Option<i64>) -> Result<CreateEmbed, Error> {
    change(inv, |s| {
        s.mail_enabled = enabled.unwrap_or(s.mail_enabled);
        s.mail_channel = channel.or(s.mail_channel);
        need(!s.mail_enabled || s.mail_channel.is_some(), "the mail channel")
    })
    .await?;
    view(inv, Feature::Mail).await
}

pub async fn mail_subscribe_core(inv: &Invoker<'_>) -> Result<CreateEmbed, Error> {
    let s = store::settings(&inv.data.db, gid(inv)).await?;
    if !s.mail_enabled {
        return refuse("The mail list isn't open right now.");
    }
    if quarantined(inv).await {
        return refuse("You can't subscribe while you're in quarantine.");
    }
    Ok(match store::subscribe(&inv.data.db, gid(inv), inv.user.id.get() as i64, MAX_SUBS).await? {
        Subscribed::Added => reply::done(Tone::Panel, "Subscribed", &[], Some("You'll get mail by DM. Keep DMs from server members on. /mail unsubscribe stops it.")),
        Subscribed::Already => reply::done(Tone::Panel, "Already subscribed", &[], None),
        Subscribed::Full => return refuse("The mail list is full."),
    })
}

pub async fn mail_unsubscribe_core(inv: &Invoker<'_>) -> Result<CreateEmbed, Error> {
    if !store::unsubscribe(&inv.data.db, gid(inv), inv.user.id.get() as i64).await? {
        return refuse("You weren't subscribed.");
    }
    Ok(reply::done(Tone::Panel, "Unsubscribed", &[], Some("No more mail by DM.")))
}

pub async fn mail_panel_core(inv: &Invoker<'_>, channel: i64) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let (e, rows) = logic::mail_panel();
    if let Err(err) = ChannelId::new(channel as u64).send_message(&inv.ctx.http, CreateMessage::new().embed(e).components(rows)).await {
        tracing::warn!("engage: posting the mail panel failed: {err}");
        return refuse("I couldn't post in that channel. Check my permissions there.");
    }
    Ok(reply::done(Tone::Panel, "Mail panel posted", &[("Channel", format!("<#{channel}>"))], None))
}

// ---- Boost messages ----

pub async fn boost_setup_core(inv: &Invoker<'_>, enabled: Option<bool>, channel: Option<i64>, text: Option<&str>) -> Result<CreateEmbed, Error> {
    if let Some(t) = text {
        logic::validate_boost_text(t)?;
    }
    change(inv, |s| {
        s.boost_enabled = enabled.unwrap_or(s.boost_enabled);
        s.boost_channel = channel.or(s.boost_channel);
        if let Some(t) = text {
            s.boost_text = t.trim().to_string();
        }
        Ok(())
    })
    .await?;
    view(inv, Feature::Boost).await
}

/// Empties one optional setting (the cores keep the old value for "not given", so clearing is its own step).
pub async fn clear_core(inv: &Invoker<'_>, which: &str) -> Result<(), Error> {
    change(inv, |s| {
        match which {
            "qotd_role" => s.qotd_role = None,
            "qotw_role" => s.qotw_role = None,
            "intro_role" => s.intro_role = None,
            "boost_channel" => s.boost_channel = None,
            _ => return Err(UserError("That setting can't be cleared.".into())),
        }
        Ok(())
    })
    .await?;
    Ok(())
}

// ---- Slash commands ----

fn here(ctx: Context<'_>) -> i64 {
    ctx.channel_id().get() as i64
}

/// Staff: post an announcement in a designated channel.
#[poise::command(slash_command, guild_only, default_member_permissions = "MANAGE_GUILD")]
pub async fn announce(
    ctx: Context<'_>,
    #[description = "Channel (default: the first designated one)"]
    #[channel_types("Text", "News")]
    channel: Option<serenity::GuildChannel>,
    #[description = "A role to ping (never @everyone)"] ping: Option<serenity::Role>,
) -> Result<(), Error> {
    let (e, rows) = announce_start(&Invoker::from_poise(ctx)?, channel.map(|c| c.id.get() as i64), ping.map(|r| r.id.get() as i64)).await?;
    ctx.send(poise::CreateReply::default().embed(e).components(rows).ephemeral(true)).await?;
    Ok(())
}

/// Daily and weekly questions.
#[poise::command(slash_command, guild_only, subcommands("q_add", "q_list", "q_remove", "q_setup", "q_post"), default_member_permissions = "MANAGE_GUILD", rename = "question")]
pub async fn question(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Add a question to the bank.
#[poise::command(slash_command, guild_only, rename = "add")]
async fn q_add(ctx: Context<'_>, #[description = "daily or weekly"] #[choices("daily", "weekly")] kind: &'static str, #[description = "The question"] text: String) -> Result<(), Error> {
    reply::send(ctx, question_add_core(&Invoker::from_poise(ctx)?, kind, &text).await?).await
}

/// List the questions of a kind.
#[poise::command(slash_command, guild_only, rename = "list")]
async fn q_list(ctx: Context<'_>, #[description = "daily or weekly"] #[choices("daily", "weekly")] kind: &'static str) -> Result<(), Error> {
    reply::send(ctx, question_list_view(&Invoker::from_poise(ctx)?, kind).await?).await
}

/// Remove a question by its number.
#[poise::command(slash_command, guild_only, rename = "remove")]
async fn q_remove(ctx: Context<'_>, #[description = "Question number"] number: i64) -> Result<(), Error> {
    reply::send(ctx, question_remove_core(&Invoker::from_poise(ctx)?, number).await?).await
}

/// Set up the daily or weekly question.
#[poise::command(slash_command, guild_only, rename = "setup")]
#[allow(clippy::too_many_arguments)]
async fn q_setup(
    ctx: Context<'_>,
    #[description = "daily or weekly"] #[choices("daily", "weekly")] kind: &'static str,
    #[description = "Turn it on or off"] enabled: Option<bool>,
    #[description = "Channel to post in"]
    #[channel_types("Text", "News")]
    channel: Option<serenity::GuildChannel>,
    #[description = "Hour of the day, 0 to 23 (server time)"] hour: Option<i64>,
    #[description = "Weekly only: day, 0 = Monday to 6 = Sunday"] day: Option<i64>,
    #[description = "A role to ping"] ping: Option<serenity::Role>,
    #[description = "Open a discussion thread under each question"] thread: Option<bool>,
) -> Result<(), Error> {
    reply::send(ctx, question_setup_core(&Invoker::from_poise(ctx)?, kind, enabled, channel.map(|c| c.id.get() as i64), hour, day, ping.map(|r| r.id.get() as i64), thread).await?).await
}

/// Post a question now (the schedule is unchanged).
#[poise::command(slash_command, guild_only, rename = "post")]
async fn q_post(ctx: Context<'_>, #[description = "daily or weekly"] #[choices("daily", "weekly")] kind: &'static str) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, question_post_core(&Invoker::from_poise(ctx)?, kind).await?).await
}

/// Introduce yourself to the server.
#[poise::command(slash_command, guild_only)]
pub async fn introduce(ctx: Context<'_>) -> Result<(), Error> {
    let (e, rows) = intro_start(&Invoker::from_poise(ctx)?).await?;
    ctx.send(poise::CreateReply::default().embed(e).components(rows).ephemeral(true)).await?;
    Ok(())
}

/// Staff: set up introductions.
#[poise::command(slash_command, guild_only, subcommands("i_setup", "i_post", "i_remove"), default_member_permissions = "MANAGE_GUILD", rename = "intro")]
pub async fn intro(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Turn introductions on or off and set the channel, prompts and role.
#[poise::command(slash_command, guild_only, rename = "setup")]
async fn i_setup(
    ctx: Context<'_>,
    #[description = "Turn introductions on or off"] enabled: Option<bool>,
    #[description = "Channel the introductions go to"]
    #[channel_types("Text", "News")]
    channel: Option<serenity::GuildChannel>,
    #[description = "Prompts separated by | (up to 5, 45 characters each; start one with ? for a long answer)"] prompts: Option<String>,
    #[description = "A role given on a member's first introduction"] role: Option<serenity::Role>,
) -> Result<(), Error> {
    reply::send(ctx, intro_setup_core(&Invoker::from_poise(ctx)?, enabled, channel.map(|c| c.id.get() as i64), prompts.as_deref(), role.map(|r| r.id.get() as i64)).await?).await
}

/// Post the introduction button in a channel.
#[poise::command(slash_command, guild_only, rename = "post")]
async fn i_post(ctx: Context<'_>, #[description = "Channel (default: here)"] #[channel_types("Text", "News")] channel: Option<serenity::GuildChannel>) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, intro_post_core(&Invoker::from_poise(ctx)?, channel.map_or(here(ctx), |c| c.id.get() as i64)).await?).await
}

/// Remove a member's introduction.
#[poise::command(slash_command, guild_only, rename = "remove")]
async fn i_remove(ctx: Context<'_>, #[description = "Member"] member: serenity::User) -> Result<(), Error> {
    reply::send(ctx, intro_remove_core(&Invoker::from_poise(ctx)?, member.id).await?).await
}

/// Staff: set up the starboard.
#[poise::command(slash_command, guild_only, default_member_permissions = "MANAGE_GUILD")]
pub async fn starboard(
    ctx: Context<'_>,
    #[description = "Turn the starboard on or off"] enabled: Option<bool>,
    #[description = "Channel for starred messages"]
    #[channel_types("Text", "News")]
    channel: Option<serenity::GuildChannel>,
    #[description = "Reactions needed, 1 to 25"] needed: Option<i64>,
    #[description = "The emoji (default ⭐)"] emoji: Option<String>,
) -> Result<(), Error> {
    reply::send(ctx, starboard_setup_core(&Invoker::from_poise(ctx)?, enabled, channel.map(|c| c.id.get() as i64), needed, emoji.as_deref()).await?).await
}

/// The mail list.
#[poise::command(slash_command, guild_only, subcommands("m_subscribe", "m_unsubscribe", "m_panel", "m_setup"))]
pub async fn mail(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Get the mail by direct message.
#[poise::command(slash_command, guild_only, rename = "subscribe")]
async fn m_subscribe(ctx: Context<'_>) -> Result<(), Error> {
    reply::send(ctx, mail_subscribe_core(&Invoker::from_poise(ctx)?).await?).await
}

/// Stop getting the mail.
#[poise::command(slash_command, guild_only, rename = "unsubscribe")]
async fn m_unsubscribe(ctx: Context<'_>) -> Result<(), Error> {
    reply::send(ctx, mail_unsubscribe_core(&Invoker::from_poise(ctx)?).await?).await
}

/// Staff: post the subscribe buttons in a channel.
#[poise::command(slash_command, guild_only, rename = "panel", default_member_permissions = "MANAGE_GUILD")]
async fn m_panel(ctx: Context<'_>, #[description = "Channel (default: here)"] #[channel_types("Text", "News")] channel: Option<serenity::GuildChannel>) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, mail_panel_core(&Invoker::from_poise(ctx)?, channel.map_or(here(ctx), |c| c.id.get() as i64)).await?).await
}

/// Staff: turn the mail list on or off and pick the mail channel.
#[poise::command(slash_command, guild_only, rename = "setup", default_member_permissions = "MANAGE_GUILD")]
async fn m_setup(ctx: Context<'_>, #[description = "Turn the mail list on or off"] enabled: Option<bool>, #[description = "The mail channel"] #[channel_types("Text", "News")] channel: Option<serenity::GuildChannel>) -> Result<(), Error> {
    reply::send(ctx, mail_setup_core(&Invoker::from_poise(ctx)?, enabled, channel.map(|c| c.id.get() as i64)).await?).await
}

/// Staff: set up thank-you messages for server boosts.
#[poise::command(slash_command, guild_only, default_member_permissions = "MANAGE_GUILD", rename = "boostmessage")]
pub async fn boostmessage(
    ctx: Context<'_>,
    #[description = "Turn boost messages on or off"] enabled: Option<bool>,
    #[description = "Channel to thank in (default: where the boost happened)"]
    #[channel_types("Text", "News")]
    channel: Option<serenity::GuildChannel>,
    #[description = "The text; {user}, {name}, {count} and {server} are filled in"] text: Option<String>,
) -> Result<(), Error> {
    reply::send(ctx, boost_setup_core(&Invoker::from_poise(ctx)?, enabled, channel.map(|c| c.id.get() as i64), text.as_deref()).await?).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_command_has_both_options_and_subcommands() {
        for c in [announce(), question(), introduce(), intro(), starboard(), mail(), boostmessage()] {
            assert!(c.subcommands.is_empty() || c.parameters.is_empty(), "/{} has both", c.name);
        }
    }

    #[test]
    fn top_level_command_names_are_unique() {
        let mut seen = std::collections::HashSet::new();
        for c in crate::all_commands() {
            assert!(seen.insert(c.name.to_string()), "duplicate command /{}", c.name);
        }
    }
}
