//! Giveaway data: settings, giveaways, entries and winners.

use crate::changes::{channels, diff, record, roles, Audited, ChangeBy};
use chrono::{DateTime, Duration as Span, Utc};
use sqlx::PgPool;

pub const AREA: &str = "Giveaways";
/// Running plus scheduled giveaways at once, per server.
pub const MAX_ACTIVE: i64 = 25;
pub const MAX_ENTRIES: i64 = 10_000;

// ---- Settings ----

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct GiveawaySettings {
    pub guild_id: i64,
    pub manager_role: Option<i64>,
    pub default_channel: Option<i64>,
    pub dm_winners: bool,
}

impl Audited for GiveawaySettings {
    const AREA: &'static str = AREA;
    fn fields(&self) -> Vec<(&'static str, String)> {
        vec![
            ("manager_role", self.manager_role.map_or("—".into(), |r| roles(&[r]))),
            ("default_channel", self.default_channel.map_or("—".into(), |c| channels(&[c]))),
            ("dm_winners", self.dm_winners.to_string()),
        ]
    }
}

pub async fn settings(db: &PgPool, guild: i64) -> sqlx::Result<GiveawaySettings> {
    sqlx::query("INSERT INTO giveaway_settings (guild_id) VALUES ($1) ON CONFLICT DO NOTHING").bind(guild).execute(db).await?;
    sqlx::query_as("SELECT guild_id, manager_role, default_channel, dm_winners FROM giveaway_settings WHERE guild_id = $1").bind(guild).fetch_one(db).await
}

pub async fn save_settings(db: &PgPool, s: &GiveawaySettings, by: &ChangeBy) -> sqlx::Result<()> {
    settings(db, s.guild_id).await?;
    let mut tx = db.begin().await?;
    let old: GiveawaySettings = sqlx::query_as("SELECT guild_id, manager_role, default_channel, dm_winners FROM giveaway_settings WHERE guild_id = $1 FOR UPDATE").bind(s.guild_id).fetch_one(&mut *tx).await?;
    sqlx::query("UPDATE giveaway_settings SET manager_role = $2, default_channel = $3, dm_winners = $4 WHERE guild_id = $1").bind(s.guild_id).bind(s.manager_role).bind(s.default_channel).bind(s.dm_winners).execute(&mut *tx).await?;
    record(&mut tx, s.guild_id, by, AREA, &diff(&old, s)).await?;
    tx.commit().await
}

// ---- Giveaways ----

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct Giveaway {
    pub id: i64,
    pub guild_id: i64,
    pub channel_id: i64,
    pub message_id: Option<i64>,
    pub prize: String,
    pub winners_count: i32,
    pub host_id: i64,
    pub start_at: DateTime<Utc>,
    pub duration_secs: i64,
    pub ends_at: DateTime<Utc>,
    pub status: String,
    pub req_role: Option<i64>,
    pub req_level: i32,
    pub req_points: i64,
    pub req_days: i32,
}

const COLS: &str = "id, guild_id, channel_id, message_id, prize, winners_count, host_id, start_at, duration_secs, ends_at, status, req_role, req_level, req_points, req_days";

pub struct NewGiveaway<'a> {
    pub guild: i64,
    pub channel: i64,
    pub prize: &'a str,
    pub winners: i32,
    pub host: i64,
    pub start_at: DateTime<Utc>,
    pub duration_secs: i64,
    pub req_role: Option<i64>,
    pub req_level: i32,
    pub req_points: i64,
    pub req_days: i32,
}

/// Saves a giveaway as scheduled; `None` at the limit of running and scheduled ones.
pub async fn create(db: &PgPool, g: &NewGiveaway<'_>, by: &ChangeBy) -> sqlx::Result<Option<i64>> {
    let mut tx = db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))").bind(format!("giveaways:{}", g.guild)).execute(&mut *tx).await?;
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM giveaways WHERE guild_id = $1 AND status IN ('scheduled','running')").bind(g.guild).fetch_one(&mut *tx).await?;
    if n >= MAX_ACTIVE {
        return Ok(None);
    }
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO giveaways (guild_id, channel_id, prize, winners_count, host_id, start_at, duration_secs, ends_at, req_role, req_level, req_points, req_days) \
         VALUES ($1,$2,$3,$4,$5,$6,$7,$6 + make_interval(secs => $7::double precision),$8,$9,$10,$11) RETURNING id",
    )
    .bind(g.guild)
    .bind(g.channel)
    .bind(g.prize)
    .bind(g.winners)
    .bind(g.host)
    .bind(g.start_at)
    .bind(g.duration_secs)
    .bind(g.req_role)
    .bind(g.req_level)
    .bind(g.req_points)
    .bind(g.req_days)
    .fetch_one(&mut *tx)
    .await?;
    record(&mut tx, g.guild, by, AREA, &[("giveaway", "—".to_string(), format!("#{id} {}", g.prize))]).await?;
    tx.commit().await?;
    Ok(Some(id))
}

pub async fn get(db: &PgPool, id: i64) -> sqlx::Result<Option<Giveaway>> {
    sqlx::query_as(&format!("SELECT {COLS} FROM giveaways WHERE id = $1")).bind(id).fetch_optional(db).await
}

pub async fn active(db: &PgPool, guild: i64) -> sqlx::Result<Vec<Giveaway>> {
    sqlx::query_as(&format!("SELECT {COLS} FROM giveaways WHERE guild_id = $1 AND status IN ('scheduled','running') ORDER BY ends_at")).bind(guild).fetch_all(db).await
}

pub async fn recent(db: &PgPool, guild: i64, n: i64) -> sqlx::Result<Vec<Giveaway>> {
    sqlx::query_as(&format!("SELECT {COLS} FROM giveaways WHERE guild_id = $1 AND status IN ('ended','cancelled') ORDER BY id DESC LIMIT $2")).bind(guild).bind(n).fetch_all(db).await
}

pub async fn set_message(db: &PgPool, id: i64, message: i64) -> sqlx::Result<()> {
    sqlx::query("UPDATE giveaways SET message_id = $2 WHERE id = $1").bind(id).bind(message).execute(db).await?;
    Ok(())
}

/// Scheduled giveaways whose start time has come.
pub async fn due_to_start(db: &PgPool, guild: i64) -> sqlx::Result<Vec<Giveaway>> {
    sqlx::query_as(&format!("SELECT {COLS} FROM giveaways WHERE guild_id = $1 AND status = 'scheduled' AND start_at <= now()")).bind(guild).fetch_all(db).await
}

/// Running giveaways whose end time has come.
pub async fn due_to_end(db: &PgPool, guild: i64) -> sqlx::Result<Vec<Giveaway>> {
    sqlx::query_as(&format!("SELECT {COLS} FROM giveaways WHERE guild_id = $1 AND status = 'running' AND ends_at <= now()")).bind(guild).fetch_all(db).await
}

/// Starts a scheduled giveaway (the end time runs from now); true for the one caller that did it, so it is posted once.
pub async fn claim_start(db: &PgPool, id: i64) -> sqlx::Result<bool> {
    Ok(sqlx::query("UPDATE giveaways SET status = 'running', ends_at = now() + make_interval(secs => duration_secs::double precision) WHERE id = $1 AND status = 'scheduled' AND start_at <= now()").bind(id).execute(db).await?.rows_affected() > 0)
}

/// Ends a running giveaway; true for the one caller that did it, so winners are picked and announced once.
pub async fn claim_end(db: &PgPool, id: i64) -> sqlx::Result<bool> {
    Ok(sqlx::query("UPDATE giveaways SET status = 'ended', ends_at = LEAST(ends_at, now()) WHERE id = $1 AND status = 'running'").bind(id).execute(db).await?.rows_affected() > 0)
}

/// Cancels a scheduled or running giveaway; true when it was still active.
pub async fn cancel(db: &PgPool, guild: i64, id: i64, by: &ChangeBy) -> sqlx::Result<bool> {
    let mut tx = db.begin().await?;
    let prize: Option<String> = sqlx::query_scalar("UPDATE giveaways SET status = 'cancelled' WHERE guild_id = $1 AND id = $2 AND status IN ('scheduled','running') RETURNING prize").bind(guild).bind(id).fetch_optional(&mut *tx).await?;
    if let Some(p) = &prize {
        record(&mut tx, guild, by, AREA, &[("giveaway", format!("#{id} {p}"), "cancelled".to_string())]).await?;
    }
    tx.commit().await?;
    Ok(prize.is_some())
}

// ---- Entries ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entered {
    Added,
    Already,
    Full,
    Closed,
}

pub async fn enter(db: &PgPool, id: i64, user: i64) -> sqlx::Result<Entered> {
    let mut tx = db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))").bind(format!("gw-enter:{id}")).execute(&mut *tx).await?;
    let open: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM giveaways WHERE id = $1 AND status = 'running' AND ends_at > now())").bind(id).fetch_one(&mut *tx).await?;
    if !open {
        return Ok(Entered::Closed);
    }
    let already: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM giveaway_entries WHERE giveaway_id = $1 AND user_id = $2)").bind(id).bind(user).fetch_one(&mut *tx).await?;
    if already {
        return Ok(Entered::Already);
    }
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM giveaway_entries WHERE giveaway_id = $1").bind(id).fetch_one(&mut *tx).await?;
    if n >= MAX_ENTRIES {
        return Ok(Entered::Full);
    }
    sqlx::query("INSERT INTO giveaway_entries (giveaway_id, user_id) VALUES ($1,$2)").bind(id).bind(user).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(Entered::Added)
}

pub async fn leave(db: &PgPool, id: i64, user: i64) -> sqlx::Result<bool> {
    Ok(sqlx::query("DELETE FROM giveaway_entries e USING giveaways g WHERE e.giveaway_id = g.id AND g.id = $1 AND g.status = 'running' AND e.user_id = $2").bind(id).bind(user).execute(db).await?.rows_affected() > 0)
}

pub async fn entry_count(db: &PgPool, id: i64) -> sqlx::Result<i64> {
    sqlx::query_scalar("SELECT COUNT(*) FROM giveaway_entries WHERE giveaway_id = $1").bind(id).fetch_one(db).await
}

pub async fn has_entered(db: &PgPool, id: i64, user: i64) -> sqlx::Result<bool> {
    sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM giveaway_entries WHERE giveaway_id = $1 AND user_id = $2)").bind(id).bind(user).fetch_one(db).await
}

pub async fn entrants(db: &PgPool, id: i64) -> sqlx::Result<Vec<i64>> {
    sqlx::query_scalar("SELECT user_id FROM giveaway_entries WHERE giveaway_id = $1 ORDER BY created_at LIMIT $2").bind(id).bind(MAX_ENTRIES).fetch_all(db).await
}

// ---- Winners ----

pub async fn winners(db: &PgPool, id: i64) -> sqlx::Result<Vec<i64>> {
    sqlx::query_scalar("SELECT user_id FROM giveaway_winners WHERE giveaway_id = $1 ORDER BY user_id").bind(id).fetch_all(db).await
}

/// Saves winners in one statement, so a failure saves none of them.
pub async fn save_winners(db: &PgPool, id: i64, users: &[i64]) -> sqlx::Result<()> {
    sqlx::query("INSERT INTO giveaway_winners (giveaway_id, user_id) SELECT $1, u FROM unnest($2::bigint[]) AS u ON CONFLICT DO NOTHING").bind(id).bind(users).execute(db).await?;
    Ok(())
}

/// Puts an ended giveaway with no winners back to running, so the next tick draws again (after a draw that failed). True when it was reopened.
pub async fn reopen(db: &PgPool, id: i64) -> sqlx::Result<bool> {
    Ok(sqlx::query("UPDATE giveaways SET status = 'running' WHERE id = $1 AND status = 'ended' AND NOT EXISTS (SELECT 1 FROM giveaway_winners WHERE giveaway_id = $1)").bind(id).execute(db).await?.rows_affected() > 0)
}

/// `n` distinct members drawn at random from `candidates`, never from `exclude`.
pub async fn pick_random(db: &PgPool, candidates: &[i64], exclude: &[i64], n: i64) -> sqlx::Result<Vec<i64>> {
    sqlx::query_scalar("SELECT u FROM unnest($1::bigint[]) AS u WHERE NOT (u = ANY($2::bigint[])) GROUP BY u ORDER BY random() LIMIT $3").bind(candidates).bind(exclude).bind(n).fetch_all(db).await
}

/// A giveaway that ended over `days` ago, for tidying (entries go with it).
pub async fn prune(db: &PgPool, days: i64) -> sqlx::Result<u64> {
    Ok(sqlx::query("DELETE FROM giveaways WHERE status IN ('ended','cancelled') AND ends_at < $1").bind(Utc::now() - Span::days(days)).execute(db).await?.rows_affected())
}
