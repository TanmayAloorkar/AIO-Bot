//! The settings change log (dashboard spec §6.4): who changed which setting, from where.
use chrono::{DateTime, Utc};
use sqlx::{PgConnection, PgPool};

/// Where a change was made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Slash,
    Panel,
    Dashboard,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Source::Slash => "/config",
            Source::Panel => "panel",
            Source::Dashboard => "dashboard",
        }
    }
}

/// Who made a change, and from where.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChangeBy {
    pub user: i64,
    pub source: Source,
}

/// A settings row whose owner-set fields can be compared for the change log.
pub trait Audited {
    const AREA: &'static str;
    /// One display string per owner-set field, in a fixed order.
    fn fields(&self) -> Vec<(&'static str, String)>;
}

/// The fields whose display value differs: (field, old, new).
pub fn diff<T: Audited>(old: &T, new: &T) -> Vec<(&'static str, String, String)> {
    old.fields()
        .into_iter()
        .zip(new.fields())
        .filter(|((_, a), (_, b))| a != b)
        .map(|((k, a), (_, b))| (k, a, b))
        .collect()
}

/// Display helpers for `Audited::fields`.
pub fn roles(ids: &[i64]) -> String {
    join_ids(ids, |i| format!("<@&{i}>"))
}

pub fn channels(ids: &[i64]) -> String {
    join_ids(ids, |i| format!("<#{i}>"))
}

pub fn opt<T: std::fmt::Display>(v: Option<T>) -> String {
    v.map_or("—".into(), |v| v.to_string())
}

fn join_ids(ids: &[i64], f: impl Fn(i64) -> String) -> String {
    if ids.is_empty() {
        return "—".into();
    }
    let mut v = ids.to_vec();
    v.sort_unstable();
    v.into_iter().map(f).collect::<Vec<_>>().join(", ")
}

pub async fn record(tx: &mut PgConnection, guild: i64, by: &ChangeBy, area: &str, rows: &[(&str, String, String)]) -> sqlx::Result<()> {
    for (key, old, new) in rows {
        sqlx::query("INSERT INTO settings_changes (guild_id, user_id, area, key, old_value, new_value, source) VALUES ($1,$2,$3,$4,$5,$6,$7)")
            .bind(guild)
            .bind(by.user)
            .bind(area)
            .bind(key)
            .bind(old)
            .bind(new)
            .bind(by.source.as_str())
            .execute(&mut *tx)
            .await?;
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct Change {
    pub id: i64,
    pub at: DateTime<Utc>,
    pub user_id: i64,
    pub area: String,
    pub key: String,
    #[sqlx(rename = "old_value")]
    pub old: String,
    #[sqlx(rename = "new_value")]
    pub new: String,
    pub source: String,
}

#[derive(Debug, Clone, Default)]
pub struct ChangeFilter {
    pub user: Option<i64>,
    pub area: Option<String>,
    pub source: Option<String>,
}

/// Newest first; `before_id` pages backwards.
pub async fn list(db: &PgPool, guild: i64, f: &ChangeFilter, before_id: Option<i64>, limit: i64) -> sqlx::Result<Vec<Change>> {
    sqlx::query_as(
        "SELECT id, at, user_id, area, key, old_value, new_value, source FROM settings_changes \
         WHERE guild_id=$1 AND ($2::bigint IS NULL OR user_id=$2) AND ($3::text IS NULL OR area=$3) AND ($4::text IS NULL OR source=$4) \
         AND ($5::bigint IS NULL OR id < $5) ORDER BY id DESC LIMIT $6",
    )
    .bind(guild)
    .bind(f.user)
    .bind(&f.area)
    .bind(&f.source)
    .bind(before_id)
    .bind(limit)
    .fetch_all(db)
    .await
}

pub async fn count_since(db: &PgPool, guild: i64, since: DateTime<Utc>) -> sqlx::Result<i64> {
    sqlx::query_scalar("SELECT count(*) FROM settings_changes WHERE guild_id=$1 AND at >= $2").bind(guild).bind(since).fetch_one(db).await
}

pub async fn prune(db: &PgPool, before: DateTime<Utc>) -> sqlx::Result<u64> {
    Ok(sqlx::query("DELETE FROM settings_changes WHERE at < $1").bind(before).execute(db).await?.rows_affected())
}

/// A settings table whose `updated_at` marks the version a dashboard page loaded (spec §10.8).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsTable {
    Guild,
    Safety,
    Protection,
    Staff,
    CommandOverrides,
    DashboardRoles,
}

/// When the guild's rows in `table` last changed; the Unix epoch when there are none yet.
pub async fn updated_at(db: &PgPool, table: SettingsTable, guild: i64) -> sqlx::Result<DateTime<Utc>> {
    let t = match table {
        SettingsTable::Guild => "guild_settings",
        SettingsTable::Safety => "safety_settings",
        SettingsTable::Protection => "protection_settings",
        SettingsTable::Staff => "staff_settings",
        SettingsTable::CommandOverrides => "command_overrides",
        SettingsTable::DashboardRoles => "dashboard_roles",
    };
    let at: Option<DateTime<Utc>> = sqlx::query_scalar(&format!("SELECT max(updated_at) FROM {t} WHERE guild_id = $1")).bind(guild).fetch_one(db).await?;
    Ok(at.unwrap_or(DateTime::UNIX_EPOCH))
}

/// Areas and people that appear in the guild's log, for the filter menus.
pub async fn distinct_areas(db: &PgPool, guild: i64) -> sqlx::Result<Vec<String>> {
    sqlx::query_scalar("SELECT DISTINCT area FROM settings_changes WHERE guild_id = $1 ORDER BY area").bind(guild).fetch_all(db).await
}

pub async fn distinct_users(db: &PgPool, guild: i64) -> sqlx::Result<Vec<i64>> {
    sqlx::query_scalar("SELECT DISTINCT user_id FROM settings_changes WHERE guild_id = $1").bind(guild).fetch_all(db).await
}
