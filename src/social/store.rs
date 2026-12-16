//! Social alerts data: settings, feeds, seen items, bundled posts and per-platform templates.

use crate::changes::{channels, diff, record, Audited, ChangeBy};
use chrono::{DateTime, Utc};
use sqlx::PgPool;
use std::collections::HashSet;

pub const AREA: &str = "Social alerts";
pub const MAX_FEEDS: i64 = 25;

// ---- Settings ----

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct AlertSettings {
    pub guild_id: i64,
    /// One message, "also on ...", when several platforms publish the same thing.
    pub bundle: bool,
    /// Announce when a Twitch stream ends.
    pub recaps: bool,
    pub clips_enabled: bool,
    pub clips_channel: Option<i64>,
}

const SETTINGS_COLS: &str = "guild_id, bundle, recaps, clips_enabled, clips_channel";

impl Audited for AlertSettings {
    const AREA: &'static str = AREA;
    fn fields(&self) -> Vec<(&'static str, String)> {
        vec![
            ("bundle", self.bundle.to_string()),
            ("recaps", self.recaps.to_string()),
            ("clips_enabled", self.clips_enabled.to_string()),
            ("clips_channel", self.clips_channel.map_or("—".into(), |c| channels(&[c]))),
        ]
    }
}

pub async fn settings(db: &PgPool, guild: i64) -> sqlx::Result<AlertSettings> {
    sqlx::query("INSERT INTO alert_settings (guild_id) VALUES ($1) ON CONFLICT DO NOTHING").bind(guild).execute(db).await?;
    sqlx::query_as(&format!("SELECT {SETTINGS_COLS} FROM alert_settings WHERE guild_id = $1")).bind(guild).fetch_one(db).await
}

pub async fn save_settings(db: &PgPool, s: &AlertSettings, by: &ChangeBy) -> sqlx::Result<()> {
    settings(db, s.guild_id).await?;
    let mut tx = db.begin().await?;
    let old: AlertSettings = sqlx::query_as(&format!("SELECT {SETTINGS_COLS} FROM alert_settings WHERE guild_id = $1 FOR UPDATE")).bind(s.guild_id).fetch_one(&mut *tx).await?;
    sqlx::query("UPDATE alert_settings SET bundle=$2, recaps=$3, clips_enabled=$4, clips_channel=$5 WHERE guild_id=$1")
        .bind(s.guild_id)
        .bind(s.bundle)
        .bind(s.recaps)
        .bind(s.clips_enabled)
        .bind(s.clips_channel)
        .execute(&mut *tx)
        .await?;
    record(&mut tx, s.guild_id, by, AREA, &diff(&old, s)).await?;
    tx.commit().await
}

// ---- Feeds ----

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct Feed {
    pub id: i64,
    pub guild_id: i64,
    pub platform: String,
    /// What staff typed, tidied: a handle, channel name or link.
    pub account: String,
    /// The address polled (a Twitch login for Twitch).
    pub url: String,
    pub label: String,
    pub channel_id: i64,
    pub role_id: Option<i64>,
    pub kinds: String,
    pub include_words: String,
    pub exclude_words: String,
    pub template: String,
    pub enabled: bool,
    /// False until the first check has recorded what is already there.
    pub primed: bool,
    pub next_check: DateTime<Utc>,
    pub fails: i32,
    pub last_error: String,
    pub last_ok: Option<DateTime<Utc>>,
    pub page_hash: String,
    pub live_since: Option<DateTime<Utc>>,
    pub live_game: String,
    pub live_title: String,
    pub live_misses: i32,
}

const FEED_COLS: &str = "id, guild_id, platform, account, url, label, channel_id, role_id, kinds, include_words, exclude_words, template, enabled, primed, next_check, fails, last_error, last_ok, page_hash, live_since, live_game, live_title, live_misses";

pub async fn feeds(db: &PgPool, guild: i64) -> sqlx::Result<Vec<Feed>> {
    sqlx::query_as(&format!("SELECT {FEED_COLS} FROM alert_feeds WHERE guild_id = $1 ORDER BY id")).bind(guild).fetch_all(db).await
}

pub async fn get_feed(db: &PgPool, guild: i64, id: i64) -> sqlx::Result<Option<Feed>> {
    sqlx::query_as(&format!("SELECT {FEED_COLS} FROM alert_feeds WHERE guild_id = $1 AND id = $2")).bind(guild).bind(id).fetch_optional(db).await
}

pub struct NewFeed {
    pub guild_id: i64,
    pub platform: String,
    pub account: String,
    pub url: String,
    pub label: String,
    pub channel_id: i64,
    pub role_id: Option<i64>,
}

fn summary(f: &NewFeed) -> String {
    format!("{} {} in <#{}>", f.platform, f.account, f.channel_id)
}

/// `None` when the server already follows the most feeds it may.
pub async fn add_feed(db: &PgPool, f: &NewFeed, by: &ChangeBy) -> sqlx::Result<Option<i64>> {
    let mut tx = db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))").bind(format!("alerts:{}", f.guild_id)).execute(&mut *tx).await?;
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM alert_feeds WHERE guild_id = $1").bind(f.guild_id).fetch_one(&mut *tx).await?;
    if n >= MAX_FEEDS {
        return Ok(None);
    }
    let id: i64 = sqlx::query_scalar("INSERT INTO alert_feeds (guild_id, platform, account, url, label, channel_id, role_id) VALUES ($1,$2,$3,$4,$5,$6,$7) RETURNING id")
        .bind(f.guild_id)
        .bind(&f.platform)
        .bind(&f.account)
        .bind(&f.url)
        .bind(&f.label)
        .bind(f.channel_id)
        .bind(f.role_id)
        .fetch_one(&mut *tx)
        .await?;
    record(&mut tx, f.guild_id, by, AREA, &[("feed_added", "—".into(), format!("#{id} {}", summary(f)))]).await?;
    tx.commit().await?;
    Ok(Some(id))
}

/// Saves the owner-set fields of a feed and queues an immediate check.
pub async fn save_feed(db: &PgPool, f: &Feed, by: &ChangeBy) -> sqlx::Result<bool> {
    let mut tx = db.begin().await?;
    let old: Option<Feed> = sqlx::query_as(&format!("SELECT {FEED_COLS} FROM alert_feeds WHERE guild_id = $1 AND id = $2 FOR UPDATE")).bind(f.guild_id).bind(f.id).fetch_optional(&mut *tx).await?;
    let Some(old) = old else { return Ok(false) };
    sqlx::query("UPDATE alert_feeds SET label=$3, channel_id=$4, role_id=$5, kinds=$6, include_words=$7, exclude_words=$8, template=$9, enabled=$10, next_check=now() WHERE guild_id=$1 AND id=$2")
        .bind(f.guild_id)
        .bind(f.id)
        .bind(&f.label)
        .bind(f.channel_id)
        .bind(f.role_id)
        .bind(&f.kinds)
        .bind(&f.include_words)
        .bind(&f.exclude_words)
        .bind(&f.template)
        .bind(f.enabled)
        .execute(&mut *tx)
        .await?;
    let mut rows: Vec<(&str, String, String)> = vec![];
    let mut note = |k: &'static str, a: String, b: String| {
        if a != b {
            rows.push((k, a, b));
        }
    };
    let ch = |c: i64| channels(&[c]);
    let ro = |r: Option<i64>| r.map_or("—".to_string(), |r| format!("<@&{r}>"));
    let id = f.id;
    note("feed_channel", format!("#{id} {}", ch(old.channel_id)), format!("#{id} {}", ch(f.channel_id)));
    note("feed_role", format!("#{id} {}", ro(old.role_id)), format!("#{id} {}", ro(f.role_id)));
    note("feed_enabled", format!("#{id} {}", old.enabled), format!("#{id} {}", f.enabled));
    note("feed_label", format!("#{id} {}", old.label), format!("#{id} {}", f.label));
    note("feed_kinds", format!("#{id} {}", old.kinds), format!("#{id} {}", f.kinds));
    note("feed_include", format!("#{id} {}", old.include_words), format!("#{id} {}", f.include_words));
    note("feed_exclude", format!("#{id} {}", old.exclude_words), format!("#{id} {}", f.exclude_words));
    note("feed_template", format!("#{id} {}", old.template), format!("#{id} {}", f.template));
    record(&mut tx, f.guild_id, by, AREA, &rows).await?;
    tx.commit().await?;
    Ok(true)
}

pub async fn remove_feed(db: &PgPool, guild: i64, id: i64, by: &ChangeBy) -> sqlx::Result<bool> {
    let mut tx = db.begin().await?;
    let gone: Option<(String, String)> = sqlx::query_as("DELETE FROM alert_feeds WHERE guild_id = $1 AND id = $2 RETURNING platform, account").bind(guild).bind(id).fetch_optional(&mut *tx).await?;
    let Some((p, a)) = gone else { return Ok(false) };
    record(&mut tx, guild, by, AREA, &[("feed_removed", format!("#{id} {p} {a}"), "—".into())]).await?;
    tx.commit().await?;
    Ok(true)
}

/// Feeds whose turn has come, oldest due first.
pub async fn due(db: &PgPool, now: DateTime<Utc>, limit: i64) -> sqlx::Result<Vec<Feed>> {
    sqlx::query_as(&format!("SELECT {FEED_COLS} FROM alert_feeds WHERE enabled AND next_check <= $1 ORDER BY next_check LIMIT $2")).bind(now).bind(limit).fetch_all(db).await
}

/// Records how a check went and when the next one is. A failure keeps `primed` as it was.
pub async fn finish(db: &PgPool, id: i64, result: Result<(), &str>, next: DateTime<Utc>) -> sqlx::Result<()> {
    match result {
        Ok(()) => sqlx::query("UPDATE alert_feeds SET fails=0, last_error='', last_ok=now(), primed=true, next_check=$2 WHERE id=$1").bind(id).bind(next).execute(db).await?,
        Err(e) => sqlx::query("UPDATE alert_feeds SET fails=fails+1, last_error=$3, next_check=$2 WHERE id=$1").bind(id).bind(next).bind(e.chars().take(200).collect::<String>()).execute(db).await?,
    };
    Ok(())
}

/// Checks this feed on the next scheduler tick.
pub async fn check_now(db: &PgPool, guild: i64, id: i64) -> sqlx::Result<bool> {
    Ok(sqlx::query("UPDATE alert_feeds SET next_check = now() WHERE guild_id = $1 AND id = $2").bind(guild).bind(id).execute(db).await?.rows_affected() > 0)
}

pub async fn set_page_hash(db: &PgPool, id: i64, hash: &str) -> sqlx::Result<()> {
    sqlx::query("UPDATE alert_feeds SET page_hash = $2 WHERE id = $1").bind(id).bind(hash).execute(db).await?;
    Ok(())
}

// ---- Seen items ----

pub async fn seen(db: &PgPool, feed: i64, keys: &[String]) -> sqlx::Result<HashSet<String>> {
    let v: Vec<String> = sqlx::query_scalar("SELECT item_key FROM alert_seen WHERE feed_id = $1 AND item_key = ANY($2)").bind(feed).bind(keys).fetch_all(db).await?;
    Ok(v.into_iter().collect())
}

pub async fn mark_seen(db: &PgPool, feed: i64, keys: &[String]) -> sqlx::Result<()> {
    sqlx::query("INSERT INTO alert_seen (feed_id, item_key) SELECT $1, k FROM unnest($2::text[]) AS k ON CONFLICT DO NOTHING").bind(feed).bind(keys).execute(db).await?;
    Ok(())
}

// ---- Twitch live state ----

pub async fn set_live(db: &PgPool, id: i64, since: DateTime<Utc>, game: &str, title: &str) -> sqlx::Result<()> {
    sqlx::query("UPDATE alert_feeds SET live_since=$2, live_game=$3, live_title=$4, live_misses=0 WHERE id=$1").bind(id).bind(since).bind(game).bind(title).execute(db).await?;
    Ok(())
}

/// Still live: keep the latest category and title for the recap.
pub async fn touch_live(db: &PgPool, id: i64, game: &str, title: &str) -> sqlx::Result<()> {
    sqlx::query("UPDATE alert_feeds SET live_game=$2, live_title=$3, live_misses=0 WHERE id=$1").bind(id).bind(game).bind(title).execute(db).await?;
    Ok(())
}

/// One more check without the stream; returns how many in a row.
pub async fn miss_live(db: &PgPool, id: i64) -> sqlx::Result<i32> {
    sqlx::query_scalar("UPDATE alert_feeds SET live_misses = live_misses + 1 WHERE id = $1 RETURNING live_misses").bind(id).fetch_one(db).await
}

pub async fn clear_live(db: &PgPool, id: i64) -> sqlx::Result<()> {
    sqlx::query("UPDATE alert_feeds SET live_since=NULL, live_misses=0, live_game='', live_title='' WHERE id=$1").bind(id).execute(db).await?;
    Ok(())
}

// ---- Bundled posts ----

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct Posted {
    pub channel_id: i64,
    pub message_id: i64,
    pub platforms: String,
}

pub async fn find_post(db: &PgPool, guild: i64, key: &str, since: DateTime<Utc>) -> sqlx::Result<Option<Posted>> {
    sqlx::query_as("SELECT channel_id, message_id, platforms FROM alert_posts WHERE guild_id = $1 AND link_key = $2 AND posted_at >= $3").bind(guild).bind(key).bind(since).fetch_optional(db).await
}

pub async fn save_post(db: &PgPool, guild: i64, key: &str, p: &Posted) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO alert_posts (guild_id, link_key, channel_id, message_id, platforms) VALUES ($1,$2,$3,$4,$5) \
         ON CONFLICT (guild_id, link_key) DO UPDATE SET channel_id=$3, message_id=$4, platforms=$5, posted_at=now()",
    )
    .bind(guild)
    .bind(key)
    .bind(p.channel_id)
    .bind(p.message_id)
    .bind(&p.platforms)
    .execute(db)
    .await?;
    Ok(())
}

// ---- Templates ----

pub async fn template(db: &PgPool, guild: i64, platform: &str) -> sqlx::Result<Option<String>> {
    sqlx::query_scalar("SELECT template FROM alert_templates WHERE guild_id = $1 AND platform = $2").bind(guild).bind(platform).fetch_optional(db).await
}

pub async fn templates(db: &PgPool, guild: i64) -> sqlx::Result<Vec<(String, String)>> {
    sqlx::query_as("SELECT platform, template FROM alert_templates WHERE guild_id = $1 ORDER BY platform").bind(guild).fetch_all(db).await
}

/// `None` removes the platform's template (back to the plain default).
pub async fn set_template(db: &PgPool, guild: i64, platform: &str, text: Option<&str>, by: &ChangeBy) -> sqlx::Result<bool> {
    let mut tx = db.begin().await?;
    let old: Option<String> = sqlx::query_scalar("SELECT template FROM alert_templates WHERE guild_id = $1 AND platform = $2 FOR UPDATE").bind(guild).bind(platform).fetch_optional(&mut *tx).await?;
    if old.as_deref() == text {
        return Ok(false);
    }
    match text {
        Some(t) => sqlx::query("INSERT INTO alert_templates (guild_id, platform, template) VALUES ($1,$2,$3) ON CONFLICT (guild_id, platform) DO UPDATE SET template=$3").bind(guild).bind(platform).bind(t).execute(&mut *tx).await?,
        None => sqlx::query("DELETE FROM alert_templates WHERE guild_id = $1 AND platform = $2").bind(guild).bind(platform).execute(&mut *tx).await?,
    };
    record(&mut tx, guild, by, AREA, &[("template", format!("{platform}: {}", old.unwrap_or_else(|| "default".into())), format!("{platform}: {}", text.unwrap_or("default")))]).await?;
    tx.commit().await?;
    Ok(true)
}

/// Old seen markers (a feed lists far fewer items than this) and old bundle markers.
pub async fn prune(db: &PgPool) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM alert_seen WHERE seen_at < now() - interval '180 days'").execute(db).await?;
    sqlx::query("DELETE FROM alert_posts WHERE posted_at < now() - interval '7 days'").execute(db).await?;
    Ok(())
}
