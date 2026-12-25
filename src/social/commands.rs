//! Social alert cores (shared by the slash commands and the dashboard) and the `/alerts` and `/clip` commands.

use super::logic::{self, Platform, Target};
use super::store::{self, AlertSettings, Feed, NewFeed};
use super::fetch;
use crate::invoker::Invoker;
use crate::moderation::perms::require_manage_server;
use crate::reply::{self, Tone};
use crate::{Context, Error, UserError};
use poise::serenity_prelude::{self as serenity, CreateActionRow, CreateAllowedMentions, CreateButton, CreateEmbed, CreateEmbedFooter, CreateMessage};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const CLIP_WAIT: Duration = Duration::from_secs(300);

static CLIPS: Mutex<Option<HashMap<u64, Instant>>> = Mutex::new(None);

fn refuse<T>(m: &str) -> Result<T, Error> {
    Err(UserError(m.into()).into())
}

fn gid(inv: &Invoker<'_>) -> i64 {
    inv.guild_id.get() as i64
}

fn on_off(b: bool) -> String {
    if b { "On".into() } else { "Off".into() }
}

async fn own(inv: &Invoker<'_>, id: i64) -> Result<Feed, Error> {
    match store::get_feed(&inv.data.db, gid(inv), id).await? {
        Some(f) => Ok(f),
        None => refuse("There is no feed with that number. See /alerts list."),
    }
}

fn check_role(inv: &Invoker<'_>, role: Option<i64>) -> Result<(), Error> {
    if role == Some(gid(inv)) {
        return refuse("Pick a role other than @everyone to ping.");
    }
    Ok(())
}

/// One line per feed for lists.
pub fn feed_line(f: &Feed) -> String {
    let p = Platform::parse(&f.platform).map_or_else(|| f.platform.clone(), |p| p.label().to_string());
    let state = if !f.enabled {
        "paused".to_string()
    } else if f.fails > 0 {
        format!("⚠ {}", f.last_error)
    } else if f.live_since.is_some() {
        "🔴 live".into()
    } else if !f.primed {
        "starting".into()
    } else {
        "ok".into()
    };
    let role = f.role_id.map_or(String::new(), |r| format!(" pings <@&{r}>"));
    let name = if f.label.is_empty() { f.account.clone() } else { format!("{} ({})", f.label, f.account) };
    format!("`#{}` **{p}** {} → <#{}>{role} · {state}", f.id, name.chars().take(80).collect::<String>(), f.channel_id)
}

// ---- Feeds ----

pub async fn add_core(inv: &Invoker<'_>, platform: Platform, account: &str, channel: i64, role: Option<i64>, label: Option<&str>) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    check_role(inv, role)?;
    let label = label.map(str::trim).unwrap_or_default();
    if label.chars().count() > 60 {
        return refuse("A label can be at most 60 characters.");
    }
    let (account, url) = match logic::parse_target(platform, account)? {
        Target::Ready { account, url } => (account, url),
        Target::YoutubeHandle(h) => {
            let id = fetch::resolve_youtube(&h).await.map_err(UserError)?;
            match logic::parse_target(platform, &id)? {
                Target::Ready { url, .. } => (format!("@{h}"), url),
                Target::YoutubeHandle(_) => return refuse("I couldn't read that channel."),
            }
        }
    };
    let mut shown = label.to_string();
    let mut account = account;
    if platform == Platform::Twitch {
        if !fetch::twitch_ready() {
            return refuse(fetch::TWITCH_MISSING);
        }
        let Some((login, display)) = fetch::twitch_user(&url).await.map_err(UserError)? else { return refuse("Twitch has no channel with that name.") };
        account = login;
        if shown.is_empty() {
            shown = display;
        }
    }
    let url = if platform == Platform::Twitch { account.clone() } else { url };
    let f = NewFeed { guild_id: gid(inv), platform: platform.key().into(), account: account.clone(), url, label: shown, channel_id: channel, role_id: role };
    let Some(id) = store::add_feed(&inv.data.db, &f, &inv.by()).await? else { return refuse(&format!("A server can follow at most {} feeds. Remove one first.", store::MAX_FEEDS)) };
    Ok(reply::done(
        Tone::Panel,
        "Feed added",
        &[("Number", format!("#{id}")), ("Platform", platform.label().into()), ("Account", account), ("Posts in", format!("<#{channel}>"))],
        Some("The first check only records what is already there. New posts after that are announced."),
    ))
}

pub async fn remove_core(inv: &Invoker<'_>, id: i64) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    if !store::remove_feed(&inv.data.db, gid(inv), id, &inv.by()).await? {
        return refuse("There is no feed with that number. See /alerts list.");
    }
    Ok(reply::done(Tone::Panel, "Feed removed", &[("Number", format!("#{id}"))], None))
}

pub async fn list_core(inv: &Invoker<'_>) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let feeds = store::feeds(&inv.data.db, gid(inv)).await?;
    let lines: Vec<String> = feeds.iter().map(feed_line).collect();
    let intro = lines.is_empty().then_some("No feeds yet. Add one with /alerts add.");
    Ok(reply::list(Tone::Panel, "📣 Social alerts", intro, &[(&format!("{} of {}", feeds.len(), store::MAX_FEEDS), lines)]))
}

/// What `/alerts edit` and the dashboard change; `None` leaves a field alone, an empty string clears it.
#[derive(Default, Clone)]
pub struct EditArgs {
    pub channel: Option<i64>,
    pub role: Option<i64>,
    pub clear_role: bool,
    pub label: Option<String>,
    pub kinds: Option<String>,
    pub include: Option<String>,
    pub exclude: Option<String>,
    pub template: Option<String>,
    pub enabled: Option<bool>,
}

pub async fn edit_core(inv: &Invoker<'_>, id: i64, a: EditArgs) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    check_role(inv, a.role)?;
    let mut f = own(inv, id).await?;
    let platform = Platform::parse(&f.platform).unwrap_or(Platform::Rss);
    f.channel_id = a.channel.unwrap_or(f.channel_id);
    if a.clear_role {
        f.role_id = None;
    } else if a.role.is_some() {
        f.role_id = a.role;
    }
    if let Some(l) = a.label {
        if l.trim().chars().count() > 60 {
            return refuse("A label can be at most 60 characters.");
        }
        f.label = l.trim().to_string();
    }
    if let Some(k) = a.kinds {
        f.kinds = logic::validate_kinds(platform, &k)?;
    }
    if let Some(w) = a.include {
        f.include_words = logic::validate_words(&w)?;
    }
    if let Some(w) = a.exclude {
        f.exclude_words = logic::validate_words(&w)?;
    }
    if let Some(t) = a.template {
        f.template = logic::validate_template(&t)?;
    }
    f.enabled = a.enabled.unwrap_or(f.enabled);
    store::save_feed(&inv.data.db, &f, &inv.by()).await?;
    Ok(reply::done(Tone::Panel, "Feed saved", &[("Feed", feed_line(&f))], Some("It is checked again within a minute.")))
}

pub async fn check_core(inv: &Invoker<'_>, id: i64) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let f = own(inv, id).await?;
    store::check_now(&inv.data.db, gid(inv), id).await?;
    Ok(reply::done(Tone::Panel, "Check queued", &[("Feed", feed_line(&f))], Some("It runs within a minute. Run /alerts list to see how it went.")))
}

/// A platform's template (empty text puts the plain default back).
pub async fn template_core(inv: &Invoker<'_>, platform: Platform, text: &str) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let text = logic::validate_template(text)?;
    let new = (!text.is_empty()).then_some(text.as_str());
    store::set_template(&inv.data.db, gid(inv), platform.key(), new, &inv.by()).await?;
    Ok(reply::done(Tone::Panel, &format!("{} template", platform.label()), &[("Now", new.map_or("The plain default".to_string(), |t| format!("`{t}`")))], Some("{title} {link} {author} {platform} {summary} are filled in. A feed's own template wins over this one.")))
}

pub fn view_settings(s: &AlertSettings) -> CreateEmbed {
    reply::done(
        Tone::Panel,
        "Social alert settings",
        &[
            ("Bundle same posts", on_off(s.bundle)),
            ("Stream recaps", on_off(s.recaps)),
            ("Clip submissions", on_off(s.clips_enabled)),
            ("Clips channel", s.clips_channel.map_or("Not set".into(), |c| format!("<#{c}>"))),
        ],
        Some("Twitch needs TWITCH_CLIENT_ID and TWITCH_CLIENT_SECRET in the bot's environment."),
    )
}

pub async fn setup_core(inv: &Invoker<'_>, bundle: Option<bool>, recaps: Option<bool>, clips: Option<bool>, clips_channel: Option<i64>) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let mut s = store::settings(&inv.data.db, gid(inv)).await?;
    s.bundle = bundle.unwrap_or(s.bundle);
    s.recaps = recaps.unwrap_or(s.recaps);
    s.clips_enabled = clips.unwrap_or(s.clips_enabled);
    s.clips_channel = clips_channel.or(s.clips_channel);
    if s.clips_enabled && s.clips_channel.is_none() {
        return refuse("Pick a clips channel first.");
    }
    store::save_settings(&inv.data.db, &s, &inv.by()).await?;
    Ok(view_settings(&s))
}

// ---- Clip submissions ----

/// Members send a Twitch clip; it is posted in the clips channel.
pub async fn clip_core(inv: &Invoker<'_>, link: &str, note: &str) -> Result<CreateEmbed, Error> {
    let s = store::settings(&inv.data.db, gid(inv)).await?;
    let Some(channel) = s.clips_channel.filter(|_| s.clips_enabled) else { return refuse("Clip submissions aren't open right now.") };
    if crate::safety::store::quarantine_get(&inv.data.db, gid(inv), inv.user.id.get() as i64).await.map(|q| q.is_some()).unwrap_or(true) {
        return refuse("You can't submit clips while you're in quarantine.");
    }
    let note: String = note.trim().chars().take(200).collect();
    // The bot posts the note, so a link in it would get past the link filters.
    if note.contains("://") || note.to_ascii_lowercase().contains("discord.gg") {
        return refuse("Leave links out of the words. The clip link has its own box.");
    }
    let Some(slug) = logic::clip_slug(link) else { return refuse("That isn't a Twitch clip link. Use a link like https://clips.twitch.tv/…") };
    {
        let mut m = CLIPS.lock().unwrap_or_else(|e| e.into_inner());
        let map = m.get_or_insert_with(HashMap::new);
        if map.len() > 500 {
            map.retain(|_, t| t.elapsed() < CLIP_WAIT);
        }
        if let Some(t) = map.get(&inv.user.id.get()).filter(|t| t.elapsed() < CLIP_WAIT) {
            return refuse(&format!("You can send another clip in {} minutes.", (CLIP_WAIT - t.elapsed()).as_secs() / 60 + 1));
        }
        map.insert(inv.user.id.get(), Instant::now());
    }
    let url = format!("https://clips.twitch.tv/{slug}");
    let mut e = CreateEmbed::new().colour(Platform::Twitch.colour()).url(&url).footer(CreateEmbedFooter::new(format!("Submitted by {}", inv.user.name)));
    e = match if fetch::twitch_ready() { fetch::twitch_clip(&slug).await.unwrap_or(None) } else { None } {
        Some(c) => {
            let mut d = format!("**Channel** {}\n**Clipped by** {}", c.broadcaster_name, c.creator_name);
            if c.duration > 0.0 {
                d.push_str(&format!("\n**Length** {}s", c.duration.round() as i64));
            }
            if !note.is_empty() {
                d.push_str(&format!("\n\n{note}"));
            }
            e.title(format!("🎬 {}", c.title.chars().take(240).collect::<String>())).description(d).image(c.thumbnail_url)
        }
        None => e.title("🎬 A new clip").description(format!("{url}\n{note}")),
    };
    let m = CreateMessage::new().embed(e).components(vec![CreateActionRow::Buttons(vec![CreateButton::new_link(&url).label("Watch the clip")])]).allowed_mentions(CreateAllowedMentions::new());
    if serenity::ChannelId::new(channel as u64).send_message(&inv.ctx.http, m).await.is_err() {
        CLIPS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).remove(&inv.user.id.get());
        return refuse("I couldn't post in the clips channel. Ask a moderator to check my permissions there.");
    }
    Ok(reply::done(Tone::Panel, "Clip submitted", &[("Channel", format!("<#{channel}>"))], None))
}

// ---- Slash commands ----

/// Social alerts: follow feeds and announce new posts, videos and streams.
#[poise::command(slash_command, guild_only, default_member_permissions = "MANAGE_GUILD", subcommands("a_add", "a_remove", "a_list", "a_edit", "a_check", "a_template", "a_setup"))]
pub async fn alerts(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Follow an account, channel, feed or website.
#[poise::command(slash_command, guild_only, rename = "add")]
async fn a_add(
    ctx: Context<'_>,
    #[description = "Where it comes from"] platform: Platform,
    #[description = "Name, handle or link (links for RSS, websites and bridged platforms)"] account: String,
    #[description = "Channel to announce in"]
    #[channel_types("Text", "News")]
    channel: serenity::GuildChannel,
    #[description = "Role to ping"] role: Option<serenity::Role>,
    #[description = "A name to show instead of the account"] label: Option<String>,
) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, add_core(&Invoker::from_poise(ctx)?, platform, &account, channel.id.get() as i64, role.map(|r| r.id.get() as i64), label.as_deref()).await?).await
}

/// Stop following a feed.
#[poise::command(slash_command, guild_only, rename = "remove")]
async fn a_remove(ctx: Context<'_>, #[description = "Feed number from /alerts list"] id: i64) -> Result<(), Error> {
    reply::send(ctx, remove_core(&Invoker::from_poise(ctx)?, id).await?).await
}

/// List the feeds and how each is doing.
#[poise::command(slash_command, guild_only, rename = "list")]
async fn a_list(ctx: Context<'_>) -> Result<(), Error> {
    reply::send(ctx, list_core(&Invoker::from_poise(ctx)?).await?).await
}

/// Change a feed's channel, ping role, filters or template.
#[poise::command(slash_command, guild_only, rename = "edit")]
#[allow(clippy::too_many_arguments)]
async fn a_edit(
    ctx: Context<'_>,
    #[description = "Feed number from /alerts list"] id: i64,
    #[description = "New channel"]
    #[channel_types("Text", "News")]
    channel: Option<serenity::GuildChannel>,
    #[description = "New ping role"] role: Option<serenity::Role>,
    #[description = "Stop pinging a role"] clear_role: Option<bool>,
    #[description = "Name to show (empty clears it)"] label: Option<String>,
    #[description = "Only these kinds, like video,short (empty means all)"] kinds: Option<String>,
    #[description = "Only posts with one of these words (empty clears)"] include: Option<String>,
    #[description = "Skip posts with any of these words (empty clears)"] exclude: Option<String>,
    #[description = "Template for this feed (empty clears)"] template: Option<String>,
    #[description = "Pause or resume it"] enabled: Option<bool>,
) -> Result<(), Error> {
    let a = EditArgs { channel: channel.map(|c| c.id.get() as i64), role: role.map(|r| r.id.get() as i64), clear_role: clear_role.unwrap_or(false), label, kinds, include, exclude, template, enabled };
    reply::send(ctx, edit_core(&Invoker::from_poise(ctx)?, id, a).await?).await
}

/// Check a feed again right now.
#[poise::command(slash_command, guild_only, rename = "check")]
async fn a_check(ctx: Context<'_>, #[description = "Feed number from /alerts list"] id: i64) -> Result<(), Error> {
    reply::send(ctx, check_core(&Invoker::from_poise(ctx)?, id).await?).await
}

/// Set how a platform's alerts look.
#[poise::command(slash_command, guild_only, rename = "template")]
async fn a_template(
    ctx: Context<'_>,
    #[description = "Platform"] platform: Platform,
    #[description = "Text for the embed ({title} {link} {author} {platform} {summary}); empty resets"] text: Option<String>,
) -> Result<(), Error> {
    reply::send(ctx, template_core(&Invoker::from_poise(ctx)?, platform, text.as_deref().unwrap_or("")).await?).await
}

/// Bundling, stream recaps and clip submissions.
#[poise::command(slash_command, guild_only, rename = "setup")]
async fn a_setup(
    ctx: Context<'_>,
    #[description = "One message when several platforms post the same thing"] bundle: Option<bool>,
    #[description = "Announce when a Twitch stream ends"] recaps: Option<bool>,
    #[description = "Let members submit Twitch clips"] clips: Option<bool>,
    #[description = "Where submitted clips go"]
    #[channel_types("Text", "News")]
    clips_channel: Option<serenity::GuildChannel>,
) -> Result<(), Error> {
    reply::send(ctx, setup_core(&Invoker::from_poise(ctx)?, bundle, recaps, clips, clips_channel.map(|c| c.id.get() as i64)).await?).await
}

/// Submit a Twitch clip to the clips channel.
#[poise::command(slash_command, guild_only)]
pub async fn clip(ctx: Context<'_>, #[description = "Link to a Twitch clip"] link: String) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, clip_core(&Invoker::from_poise(ctx)?, &link, "").await?).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_command_has_both_options_and_subcommands() {
        let a = alerts();
        assert!(a.parameters.is_empty() && a.subcommands.len() == 7);
        assert!(clip().subcommands.is_empty());
    }

    #[test]
    fn feed_lines_show_state() {
        let mut f = Feed {
            id: 3, guild_id: 1, platform: "youtube".into(), account: "@Kai".into(), url: "u".into(), label: "Kai's channel".into(), channel_id: 9, role_id: Some(5), kinds: String::new(), include_words: String::new(), exclude_words: String::new(),
            template: String::new(), enabled: true, primed: true, next_check: chrono::Utc::now(), fails: 0, last_error: String::new(), last_ok: None, page_hash: String::new(), live_since: None, live_game: String::new(), live_title: String::new(), live_misses: 0,
        };
        let l = feed_line(&f);
        assert!(l.contains("`#3` **YouTube** Kai's channel (@Kai) → <#9> pings <@&5> · ok"), "{l}");
        f.fails = 2;
        f.last_error = "HTTP 404".into();
        assert!(feed_line(&f).ends_with("⚠ HTTP 404"));
        f.enabled = false;
        assert!(feed_line(&f).ends_with("paused"));
    }
}
