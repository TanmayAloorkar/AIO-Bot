//! Live behaviour: checking feeds on a timer and posting what is new.

use super::logic::{self, Item, Platform};
use super::store::{self, AlertSettings, Feed, Posted};
use super::fetch;
use crate::Data;
use chrono::{Duration as Span, Utc};
use poise::serenity_prelude::{self as serenity, ChannelId, CreateAllowedMentions, CreateEmbed, CreateEmbedFooter, CreateMessage, EditMessage, MessageId, RoleId};
use std::sync::atomic::{AtomicBool, Ordering};

/// Feeds checked per scheduler tick at most.
const BATCH: i64 = 8;
const FEED_EVERY_MINS: i64 = 10;
const TWITCH_EVERY_SECS: i64 = 120;
/// Longest wait after repeated failures.
const MAX_BACKOFF_MINS: i64 = 360;
/// Checks without the stream before it counts as ended (a dropped connection comes back within a few minutes).
const MISSES_TO_END: i32 = 2;

static BUSY: AtomicBool = AtomicBool::new(false);

/// Starts a round of checks in the background; a round still running means this tick does nothing.
pub async fn tick(ctx: &serenity::Context, data: &Data) {
    if BUSY.swap(true, Ordering::SeqCst) {
        return;
    }
    let (ctx, data) = (ctx.clone(), data.clone());
    tokio::spawn(async move {
        run(&ctx, &data).await;
        BUSY.store(false, Ordering::SeqCst);
    });
}

async fn run(ctx: &serenity::Context, data: &Data) {
    let due = match store::due(&data.db, Utc::now(), BATCH).await {
        Ok(d) => d,
        Err(e) => return tracing::warn!("alerts: loading feeds failed: {e}"),
    };
    let (twitch, rest): (Vec<Feed>, Vec<Feed>) = due.into_iter().partition(|f| f.platform == "twitch");
    for f in rest {
        poll(ctx, data, &f).await;
    }
    if !twitch.is_empty() {
        poll_twitch(ctx, data, twitch).await;
    }
}

fn backoff(fails: i32) -> Span {
    Span::minutes((FEED_EVERY_MINS << fails.clamp(0, 6)).min(MAX_BACKOFF_MINS))
}

async fn finish(data: &Data, f: &Feed, result: Result<(), String>, every: Span) {
    let next = Utc::now() + if result.is_ok() { every } else { backoff(f.fails + 1) };
    if let Err(e) = store::finish(&data.db, f.id, result.as_ref().map(|_| ()).map_err(String::as_str), next).await {
        tracing::warn!("alerts: saving the result for feed {} failed: {e}", f.id);
    }
}

// ---- Feeds and websites ----

async fn items_of(f: &Feed, platform: Platform, data: &Data) -> Result<Vec<Item>, String> {
    let body = fetch::get(&f.url).await?;
    if platform == Platform::Website {
        let (hash, title) = fetch::page_state(&body);
        if hash == f.page_hash {
            return Ok(vec![]);
        }
        store::set_page_hash(&data.db, f.id, &hash).await.map_err(|_| "I couldn't save the page.".to_string())?;
        let title = if title.is_empty() { f.url.clone() } else { title };
        return Ok(vec![Item { key: hash, title: format!("{title} was updated"), link: f.url.clone(), summary: "The page changed since the last check.".into(), kind: "update".into(), ..Default::default() }]);
    }
    fetch::parse_feed(&body, platform)
}

async fn poll(ctx: &serenity::Context, data: &Data, f: &Feed) {
    let Some(platform) = Platform::parse(&f.platform) else { return };
    let items = match items_of(f, platform, data).await {
        Ok(i) => i,
        Err(e) => return finish(data, f, Err(e), Span::zero()).await,
    };
    let keys: Vec<String> = items.iter().map(|i| i.key.clone()).collect();
    let seen = match store::seen(&data.db, f.id, &keys).await {
        Ok(s) => s,
        Err(e) => return finish(data, f, Err(format!("database: {e}")), Span::zero()).await,
    };
    // Newest last, so posts appear in the order things happened.
    let mut fresh: Vec<&Item> = items.iter().filter(|i| !seen.contains(&i.key)).collect();
    fresh.reverse();
    // The first check only records what is already there. A website's first check records its page hash and posts nothing.
    let post = if f.primed { fresh.split_off(fresh.len().saturating_sub(logic::MAX_POSTS_PER_CHECK)) } else { vec![] };
    let all: Vec<String> = fresh.iter().chain(post.iter()).map(|i| i.key.clone()).collect();
    // Recorded before posting: a failed send loses one alert rather than repeating it every ten minutes.
    if let Err(e) = store::mark_seen(&data.db, f.id, &all).await {
        return finish(data, f, Err(format!("database: {e}")), Span::zero()).await;
    }
    if !post.is_empty() {
        let settings = store::settings(&data.db, f.guild_id).await;
        let Ok(settings) = settings else { return finish(data, f, Err("database: settings".into()), Span::zero()).await };
        for item in post.into_iter().filter(|i| logic::passes(&f.kinds, &f.include_words, &f.exclude_words, i)) {
            if let Err(e) = send_item(ctx, data, &settings, f, platform, item).await {
                tracing::warn!("alerts: posting feed {} failed: {e}", f.id);
                return finish(data, f, Err(format!("I couldn't post in <#{}>: {e}", f.channel_id)), Span::zero()).await;
            }
        }
    }
    finish(data, f, Ok(()), Span::minutes(FEED_EVERY_MINS)).await;
}

/// The feed's own template, else the platform's, else none.
async fn template_for(data: &Data, f: &Feed) -> String {
    if !f.template.is_empty() {
        return f.template.clone();
    }
    store::template(&data.db, f.guild_id, &f.platform).await.ok().flatten().unwrap_or_default()
}

fn mentions(f: &Feed) -> CreateAllowedMentions {
    CreateAllowedMentions::new().roles(f.role_id.map(|r| RoleId::new(r as u64)))
}

/// Posts one item; when another platform already posted the same thing in the same channel, adds to that message instead.
async fn send_item(ctx: &serenity::Context, data: &Data, s: &AlertSettings, f: &Feed, platform: Platform, item: &Item) -> Result<(), String> {
    let channel = ChannelId::new(f.channel_id as u64);
    let key = logic::bundle_key(item);
    if s.bundle {
        if let Ok(Some(p)) = store::find_post(&data.db, f.guild_id, &key, Utc::now() - Span::hours(24)).await {
            if p.channel_id == f.channel_id && !p.platforms.split(", ").any(|x| x == platform.label()) {
                let platforms = format!("{}, {}", p.platforms, platform.label());
                if let Ok(m) = channel.message(&ctx.http, MessageId::new(p.message_id as u64)).await {
                    if let Some(e) = m.embeds.first() {
                        let e = CreateEmbed::from(e.clone()).footer(CreateEmbedFooter::new(logic::bundled_footer(&platforms)));
                        if channel.edit_message(&ctx.http, m.id, EditMessage::new().embed(e)).await.is_ok() {
                            let _ = store::save_post(&data.db, f.guild_id, &key, &Posted { platforms, ..p }).await;
                            return Ok(());
                        }
                    }
                }
            }
        }
    }
    let name = if f.label.is_empty() { item.author.clone() } else { f.label.clone() };
    let embed = logic::item_embed(platform, &name, item, &template_for(data, f).await);
    let sent = post(ctx, f, embed).await?;
    let _ = store::save_post(&data.db, f.guild_id, &key, &Posted { channel_id: f.channel_id, message_id: sent.get() as i64, platforms: platform.label().into() }).await;
    Ok(())
}

async fn post(ctx: &serenity::Context, f: &Feed, embed: CreateEmbed) -> Result<MessageId, String> {
    let mut m = CreateMessage::new().embed(embed).allowed_mentions(mentions(f));
    if let Some(r) = f.role_id {
        m = m.content(format!("<@&{r}>"));
    }
    ChannelId::new(f.channel_id as u64).send_message(&ctx.http, m).await.map(|m| m.id).map_err(|e| e.to_string())
}

// ---- Twitch ----

async fn poll_twitch(ctx: &serenity::Context, data: &Data, feeds: Vec<Feed>) {
    let logins: Vec<String> = feeds.iter().map(|f| f.url.clone()).collect();
    let streams = match fetch::twitch_streams(&logins).await {
        Ok(s) => s,
        Err(e) => {
            for f in &feeds {
                finish(data, f, Err(e.clone()), Span::zero()).await;
            }
            return;
        }
    };
    for f in &feeds {
        let live = streams.iter().find(|s| s.user_login.eq_ignore_ascii_case(&f.url));
        let res = twitch_one(ctx, data, f, live).await;
        finish(data, f, res, Span::seconds(TWITCH_EVERY_SECS)).await;
    }
}

async fn twitch_one(ctx: &serenity::Context, data: &Data, f: &Feed, live: Option<&fetch::Stream>) -> Result<(), String> {
    let db = |e: sqlx::Error| format!("database: {e}");
    let s = store::settings(&data.db, f.guild_id).await.map_err(db)?;
    let name = if f.label.is_empty() { live.map_or(f.url.clone(), |l| l.user_name.clone()) } else { f.label.clone() };
    match (live, f.live_since) {
        (Some(l), None) => {
            store::set_live(&data.db, f.id, l.started_at, &l.game_name, &l.title).await.map_err(db)?;
            // The first check only learns that the channel is already live.
            if f.primed && (f.kinds.is_empty() || f.kinds.split(',').any(|k| k == "live")) && logic::passes("", &f.include_words, &f.exclude_words, &Item { title: l.title.clone(), summary: l.game_name.clone(), ..Default::default() }) {
                let e = logic::live_embed(&name, &f.url, &l.title, &l.game_name, l.viewer_count, &l.thumbnail_url);
                post(ctx, f, e).await.map_err(|e| format!("I couldn't post in <#{}>: {e}", f.channel_id))?;
            }
        }
        (Some(l), Some(_)) => store::touch_live(&data.db, f.id, &l.game_name, &l.title).await.map_err(db)?,
        (None, Some(since)) => {
            if store::miss_live(&data.db, f.id).await.map_err(db)? >= MISSES_TO_END {
                store::clear_live(&data.db, f.id).await.map_err(db)?;
                if s.recaps {
                    let e = logic::recap_embed(&name, &f.url, &f.live_title, &f.live_game, (Utc::now() - since).num_seconds());
                    // No ping on a recap: it is not news.
                    ChannelId::new(f.channel_id as u64).send_message(&ctx.http, CreateMessage::new().embed(e).allowed_mentions(CreateAllowedMentions::new())).await.map_err(|e| format!("I couldn't post in <#{}>: {e}", f.channel_id))?;
                }
            }
        }
        (None, None) => {}
    }
    Ok(())
}
