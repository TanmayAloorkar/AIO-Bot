//! Voice data: temp-room creators and rooms, voice links and backups.

use crate::changes::{channels, diff, record, Audited, ChangeBy};
use chrono::{DateTime, Utc};
use sqlx::PgPool;

pub const MAX_BACKUP_BYTES: usize = 1_000_000;

// ---- Creators and rooms ----

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct Creator {
    pub guild_id: i64,
    pub channel_id: i64,
    pub template: String,
    pub user_limit: i32,
}

impl Audited for Creator {
    const AREA: &'static str = "Temp voice";
    fn fields(&self) -> Vec<(&'static str, String)> {
        vec![("channel", channels(&[self.channel_id])), ("template", self.template.clone()), ("user_limit", self.user_limit.to_string())]
    }
}

pub async fn creators(db: &PgPool, guild: i64) -> sqlx::Result<Vec<Creator>> {
    sqlx::query_as("SELECT guild_id, channel_id, template, user_limit FROM temp_creators WHERE guild_id = $1 ORDER BY channel_id").bind(guild).fetch_all(db).await
}

pub async fn get_creator(db: &PgPool, channel: i64) -> sqlx::Result<Option<Creator>> {
    sqlx::query_as("SELECT guild_id, channel_id, template, user_limit FROM temp_creators WHERE channel_id = $1").bind(channel).fetch_optional(db).await
}

/// Adds a creator or changes its template and limit.
pub async fn save_creator(db: &PgPool, c: &Creator, by: &ChangeBy) -> sqlx::Result<()> {
    let mut tx = db.begin().await?;
    let old: Option<Creator> = sqlx::query_as("SELECT guild_id, channel_id, template, user_limit FROM temp_creators WHERE guild_id = $1 AND channel_id = $2 FOR UPDATE").bind(c.guild_id).bind(c.channel_id).fetch_optional(&mut *tx).await?;
    sqlx::query("INSERT INTO temp_creators (guild_id, channel_id, template, user_limit) VALUES ($1,$2,$3,$4) ON CONFLICT (guild_id, channel_id) DO UPDATE SET template = EXCLUDED.template, user_limit = EXCLUDED.user_limit")
        .bind(c.guild_id)
        .bind(c.channel_id)
        .bind(&c.template)
        .bind(c.user_limit)
        .execute(&mut *tx)
        .await?;
    let rows = match &old {
        Some(o) => diff(o, c),
        None => vec![("creator", "—".to_string(), channels(&[c.channel_id]))],
    };
    record(&mut tx, c.guild_id, by, Creator::AREA, &rows).await?;
    tx.commit().await
}

pub async fn remove_creator(db: &PgPool, guild: i64, channel: i64, by: &ChangeBy) -> sqlx::Result<bool> {
    let mut tx = db.begin().await?;
    let gone = sqlx::query("DELETE FROM temp_creators WHERE guild_id = $1 AND channel_id = $2").bind(guild).bind(channel).execute(&mut *tx).await?.rows_affected() > 0;
    if gone {
        record(&mut tx, guild, by, Creator::AREA, &[("creator", channels(&[channel]), "—".into())]).await?;
    }
    tx.commit().await?;
    Ok(gone)
}

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct Room {
    pub channel_id: i64,
    pub guild_id: i64,
    pub owner_id: i64,
    pub creator_id: i64,
    pub created_at: DateTime<Utc>,
}

pub async fn add_room(db: &PgPool, channel: i64, guild: i64, owner: i64, creator: i64) -> sqlx::Result<()> {
    sqlx::query("INSERT INTO temp_rooms (channel_id, guild_id, owner_id, creator_id) VALUES ($1,$2,$3,$4) ON CONFLICT DO NOTHING").bind(channel).bind(guild).bind(owner).bind(creator).execute(db).await?;
    Ok(())
}

pub async fn room(db: &PgPool, channel: i64) -> sqlx::Result<Option<Room>> {
    sqlx::query_as("SELECT channel_id, guild_id, owner_id, creator_id, created_at FROM temp_rooms WHERE channel_id = $1").bind(channel).fetch_optional(db).await
}

pub async fn rooms(db: &PgPool, guild: i64) -> sqlx::Result<Vec<Room>> {
    sqlx::query_as("SELECT channel_id, guild_id, owner_id, creator_id, created_at FROM temp_rooms WHERE guild_id = $1 ORDER BY created_at").bind(guild).fetch_all(db).await
}

pub async fn delete_room(db: &PgPool, channel: i64) -> sqlx::Result<bool> {
    Ok(sqlx::query("DELETE FROM temp_rooms WHERE channel_id = $1").bind(channel).execute(db).await?.rows_affected() > 0)
}

// ---- Voice links ----

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct VoiceLink {
    pub guild_id: i64,
    pub channel_id: i64,
    pub label: String,
}

impl Audited for VoiceLink {
    const AREA: &'static str = "Voice links";
    fn fields(&self) -> Vec<(&'static str, String)> {
        vec![("channel", channels(&[self.channel_id])), ("label", self.label.clone())]
    }
}

pub async fn links(db: &PgPool, guild: i64) -> sqlx::Result<Vec<VoiceLink>> {
    sqlx::query_as("SELECT guild_id, channel_id, label FROM voice_links WHERE guild_id = $1 ORDER BY channel_id").bind(guild).fetch_all(db).await
}

pub async fn save_link(db: &PgPool, l: &VoiceLink, by: &ChangeBy) -> sqlx::Result<()> {
    let mut tx = db.begin().await?;
    let old: Option<VoiceLink> = sqlx::query_as("SELECT guild_id, channel_id, label FROM voice_links WHERE guild_id = $1 AND channel_id = $2 FOR UPDATE").bind(l.guild_id).bind(l.channel_id).fetch_optional(&mut *tx).await?;
    sqlx::query("INSERT INTO voice_links (guild_id, channel_id, label) VALUES ($1,$2,$3) ON CONFLICT (guild_id, channel_id) DO UPDATE SET label = EXCLUDED.label").bind(l.guild_id).bind(l.channel_id).bind(&l.label).execute(&mut *tx).await?;
    let rows = match &old {
        Some(o) => diff(o, l),
        None => vec![("link", "—".to_string(), channels(&[l.channel_id]))],
    };
    record(&mut tx, l.guild_id, by, VoiceLink::AREA, &rows).await?;
    tx.commit().await
}

pub async fn remove_link(db: &PgPool, guild: i64, channel: i64, by: &ChangeBy) -> sqlx::Result<bool> {
    let mut tx = db.begin().await?;
    let gone = sqlx::query("DELETE FROM voice_links WHERE guild_id = $1 AND channel_id = $2").bind(guild).bind(channel).execute(&mut *tx).await?.rows_affected() > 0;
    if gone {
        record(&mut tx, guild, by, VoiceLink::AREA, &[("link", channels(&[channel]), "—".into())]).await?;
    }
    tx.commit().await?;
    Ok(gone)
}

// ---- Backups ----

/// A backup without its data (for lists).
#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct BackupInfo {
    pub id: i64,
    pub guild_id: i64,
    pub name: String,
    pub created_by: i64,
    pub created_at: DateTime<Utc>,
    pub roles_n: i32,
    pub categories_n: i32,
    pub channels_n: i32,
}

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct Backup {
    pub id: i64,
    pub guild_id: i64,
    pub name: String,
    pub created_by: i64,
    pub created_at: DateTime<Utc>,
    pub roles_n: i32,
    pub categories_n: i32,
    pub channels_n: i32,
    pub data: String,
}

pub async fn backups(db: &PgPool, guild: i64) -> sqlx::Result<Vec<BackupInfo>> {
    sqlx::query_as("SELECT id, guild_id, name, created_by, created_at, roles_n, categories_n, channels_n FROM backups WHERE guild_id = $1 ORDER BY created_at DESC").bind(guild).fetch_all(db).await
}

pub async fn get_backup(db: &PgPool, guild: i64, name: &str) -> sqlx::Result<Option<Backup>> {
    sqlx::query_as("SELECT id, guild_id, name, created_by, created_at, roles_n, categories_n, channels_n, data FROM backups WHERE guild_id = $1 AND name = $2").bind(guild).bind(name).fetch_optional(db).await
}

pub async fn get_backup_by_id(db: &PgPool, guild: i64, id: i64) -> sqlx::Result<Option<Backup>> {
    sqlx::query_as("SELECT id, guild_id, name, created_by, created_at, roles_n, categories_n, channels_n, data FROM backups WHERE guild_id = $1 AND id = $2").bind(guild).bind(id).fetch_optional(db).await
}

/// Saves a backup unless the name is taken, the guild already has `max`, or the data is over 1 MB. `Ok(None)` for the first two.
pub async fn create_backup(db: &PgPool, guild: i64, name: &str, by: &ChangeBy, counts: (i32, i32, i32), data: &str, max: i64) -> sqlx::Result<Option<i64>> {
    let mut tx = db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))").bind(format!("backup:{guild}")).execute(&mut *tx).await?;
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM backups WHERE guild_id = $1").bind(guild).fetch_one(&mut *tx).await?;
    let taken: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM backups WHERE guild_id = $1 AND name = $2)").bind(guild).bind(name).fetch_one(&mut *tx).await?;
    if n >= max || taken {
        return Ok(None);
    }
    let id: i64 = sqlx::query_scalar("INSERT INTO backups (guild_id, name, created_by, roles_n, categories_n, channels_n, data) VALUES ($1,$2,$3,$4,$5,$6,$7) RETURNING id")
        .bind(guild)
        .bind(name)
        .bind(by.user)
        .bind(counts.0)
        .bind(counts.1)
        .bind(counts.2)
        .bind(data)
        .fetch_one(&mut *tx)
        .await?;
    record(&mut tx, guild, by, "Backups", &[("backup", "—".to_string(), name.to_string())]).await?;
    tx.commit().await?;
    Ok(Some(id))
}

pub async fn delete_backup(db: &PgPool, guild: i64, name: &str, by: &ChangeBy) -> sqlx::Result<bool> {
    let mut tx = db.begin().await?;
    let gone = sqlx::query("DELETE FROM backups WHERE guild_id = $1 AND name = $2").bind(guild).bind(name).execute(&mut *tx).await?.rows_affected() > 0;
    if gone {
        record(&mut tx, guild, by, "Backups", &[("backup", name.to_string(), "—".into())]).await?;
    }
    tx.commit().await?;
    Ok(gone)
}

/// Records that a restore ran (for the change log).
pub async fn log_restore(db: &PgPool, guild: i64, name: &str, summary: &str, by: &ChangeBy) -> sqlx::Result<()> {
    let mut tx = db.begin().await?;
    record(&mut tx, guild, by, "Backups", &[("restored", name.to_string(), summary.to_string())]).await?;
    tx.commit().await
}

/// A deleted channel can't be a creator, a room or a link any more.
pub async fn forget_channel(db: &PgPool, channel: i64) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM temp_rooms WHERE channel_id = $1").bind(channel).execute(db).await?;
    sqlx::query("DELETE FROM temp_creators WHERE channel_id = $1").bind(channel).execute(db).await?;
    sqlx::query("DELETE FROM voice_links WHERE channel_id = $1").bind(channel).execute(db).await?;
    Ok(())
}
