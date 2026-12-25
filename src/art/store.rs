//! Art of the Week data: settings, entries and winners.

use crate::changes::{channels, diff, record, Audited, ChangeBy};
use chrono::{DateTime, Utc};
use sqlx::PgPool;

pub const AREA: &str = "Art";

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct ArtSettings {
    pub guild_id: i64,
    pub enabled: bool,
    pub art_channel: Option<i64>,
    pub showcase_channel: Option<i64>,
    /// 0 is Monday.
    pub day: i32,
    pub hour: i32,
    pub emoji: String,
    pub last_week: String,
}

const COLS: &str = "guild_id, enabled, art_channel, showcase_channel, day, hour, emoji, last_week";

impl Audited for ArtSettings {
    const AREA: &'static str = AREA;
    fn fields(&self) -> Vec<(&'static str, String)> {
        let ch = |c: Option<i64>| c.map_or("—".into(), |c| channels(&[c]));
        vec![("enabled", self.enabled.to_string()), ("art_channel", ch(self.art_channel)), ("showcase_channel", ch(self.showcase_channel)), ("day", self.day.to_string()), ("hour", self.hour.to_string()), ("emoji", self.emoji.clone())]
    }
}

pub async fn settings(db: &PgPool, guild: i64) -> sqlx::Result<ArtSettings> {
    sqlx::query("INSERT INTO art_settings (guild_id) VALUES ($1) ON CONFLICT DO NOTHING").bind(guild).execute(db).await?;
    sqlx::query_as(&format!("SELECT {COLS} FROM art_settings WHERE guild_id = $1")).bind(guild).fetch_one(db).await
}

pub async fn save_settings(db: &PgPool, s: &ArtSettings, by: &ChangeBy) -> sqlx::Result<()> {
    settings(db, s.guild_id).await?;
    let mut tx = db.begin().await?;
    let old: ArtSettings = sqlx::query_as(&format!("SELECT {COLS} FROM art_settings WHERE guild_id = $1 FOR UPDATE")).bind(s.guild_id).fetch_one(&mut *tx).await?;
    sqlx::query("UPDATE art_settings SET enabled=$2, art_channel=$3, showcase_channel=$4, day=$5, hour=$6, emoji=$7 WHERE guild_id=$1")
        .bind(s.guild_id)
        .bind(s.enabled)
        .bind(s.art_channel)
        .bind(s.showcase_channel)
        .bind(s.day)
        .bind(s.hour)
        .bind(&s.emoji)
        .execute(&mut *tx)
        .await?;
    record(&mut tx, s.guild_id, by, AREA, &diff(&old, s)).await?;
    tx.commit().await
}

/// Marks a week as done; true for the one caller that did.
pub async fn claim_week(db: &PgPool, guild: i64, key: &str) -> sqlx::Result<bool> {
    Ok(sqlx::query("UPDATE art_settings SET last_week = $2 WHERE guild_id = $1 AND last_week <> $2").bind(guild).bind(key).execute(db).await?.rows_affected() > 0)
}

pub async fn add_entry(db: &PgPool, guild: i64, channel: i64, message: i64, user: i64) -> sqlx::Result<()> {
    sqlx::query("INSERT INTO art_entries (guild_id, channel_id, message_id, user_id) VALUES ($1,$2,$3,$4) ON CONFLICT DO NOTHING").bind(guild).bind(channel).bind(message).bind(user).execute(db).await?;
    Ok(())
}

/// (channel, message, user) posted since `since` that haven't won yet, newest first.
pub async fn candidates(db: &PgPool, guild: i64, since: DateTime<Utc>) -> sqlx::Result<Vec<(i64, i64, i64)>> {
    sqlx::query_as(
        "SELECT e.channel_id, e.message_id, e.user_id FROM art_entries e WHERE e.guild_id = $1 AND e.posted_at >= $2 \
         AND NOT EXISTS (SELECT 1 FROM art_winners w WHERE w.guild_id = e.guild_id AND w.message_id = e.message_id) ORDER BY e.posted_at DESC LIMIT 100",
    )
    .bind(guild)
    .bind(since)
    .fetch_all(db)
    .await
}

/// False when that post already won.
pub async fn add_winner(db: &PgPool, guild: i64, user: i64, channel: i64, message: i64, votes: i32) -> sqlx::Result<bool> {
    let r = sqlx::query("INSERT INTO art_winners (guild_id, user_id, channel_id, message_id, votes) VALUES ($1,$2,$3,$4,$5) ON CONFLICT DO NOTHING").bind(guild).bind(user).bind(channel).bind(message).bind(votes).execute(db).await?;
    Ok(r.rows_affected() > 0)
}

/// Undoes a win that couldn't be posted.
pub async fn drop_winner(db: &PgPool, guild: i64, message: i64) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM art_winners WHERE guild_id = $1 AND message_id = $2").bind(guild).bind(message).execute(db).await?;
    Ok(())
}

/// (user, channel, message, votes), newest first.
pub async fn winners(db: &PgPool, guild: i64, limit: i64) -> sqlx::Result<Vec<(i64, i64, i64, i32)>> {
    sqlx::query_as("SELECT user_id, channel_id, message_id, votes FROM art_winners WHERE guild_id = $1 ORDER BY picked_at DESC, id DESC LIMIT $2").bind(guild).bind(limit).fetch_all(db).await
}

pub async fn prune(db: &PgPool) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM art_entries WHERE posted_at < now() - interval '30 days'").execute(db).await?;
    Ok(())
}
