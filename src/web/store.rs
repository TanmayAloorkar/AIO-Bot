//! Dashboard sessions, OAuth states and dashboard roles.
use crate::changes::{record, roles, ChangeBy};
use chrono::{DateTime, Utc};
use sqlx::PgPool;

/// 64 hex characters from two random UUIDs (Postgres `gen_random_uuid`, a CSPRNG).
const TOKEN: &str = "replace(gen_random_uuid()::text || gen_random_uuid()::text, '-', '')";

#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct Session {
    pub id: String,
    pub guild_id: i64,
    pub user_id: i64,
    pub csrf: String,
    pub expires_at: DateTime<Utc>,
}

/// A single-use OAuth `state`, valid for 10 minutes.
pub async fn new_state(db: &PgPool) -> sqlx::Result<String> {
    sqlx::query_scalar(&format!("INSERT INTO oauth_states (state) VALUES ({TOKEN}) RETURNING state")).fetch_one(db).await
}

/// True once for a state made in the last 10 minutes; it is used up either way.
pub async fn take_state(db: &PgPool, state: &str) -> sqlx::Result<bool> {
    let row: Option<bool> = sqlx::query_scalar("DELETE FROM oauth_states WHERE state = $1 RETURNING created_at > now() - interval '10 minutes'").bind(state).fetch_optional(db).await?;
    Ok(row == Some(true))
}

pub async fn create_session(db: &PgPool, guild: i64, user: i64) -> sqlx::Result<Session> {
    sqlx::query_as(&format!(
        "INSERT INTO dashboard_sessions (id, guild_id, user_id, csrf, expires_at) VALUES ({TOKEN}, $1, $2, {TOKEN}, now() + interval '7 days') \
         RETURNING id, guild_id, user_id, csrf, expires_at"
    ))
    .bind(guild)
    .bind(user)
    .fetch_one(db)
    .await
}

/// A live session, renewed for another 7 days; `None` when unknown or expired.
pub async fn session(db: &PgPool, id: &str) -> sqlx::Result<Option<Session>> {
    sqlx::query_as(
        "UPDATE dashboard_sessions SET last_seen = now(), expires_at = now() + interval '7 days' WHERE id = $1 AND expires_at > now() \
         RETURNING id, guild_id, user_id, csrf, expires_at",
    )
    .bind(id)
    .fetch_optional(db)
    .await
}

pub async fn end_session(db: &PgPool, id: &str) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM dashboard_sessions WHERE id = $1").bind(id).execute(db).await.map(drop)
}

pub async fn end_all(db: &PgPool, guild: i64, user: i64) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM dashboard_sessions WHERE guild_id = $1 AND user_id = $2").bind(guild).bind(user).execute(db).await.map(drop)
}

pub async fn end_everyone(db: &PgPool, guild: i64) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM dashboard_sessions WHERE guild_id = $1").bind(guild).execute(db).await.map(drop)
}

/// Signed-in members and when each was last seen, most recent first.
pub async fn recent_sign_ins(db: &PgPool, guild: i64, limit: i64) -> sqlx::Result<Vec<(i64, DateTime<Utc>)>> {
    sqlx::query_as("SELECT user_id, max(last_seen) AS seen FROM dashboard_sessions WHERE guild_id = $1 AND expires_at > now() GROUP BY user_id ORDER BY seen DESC LIMIT $2")
        .bind(guild)
        .bind(limit)
        .fetch_all(db)
        .await
}

/// Expired sessions and states older than 10 minutes.
pub async fn prune(db: &PgPool) -> sqlx::Result<u64> {
    let a = sqlx::query("DELETE FROM dashboard_sessions WHERE expires_at <= now()").execute(db).await?.rows_affected();
    let b = sqlx::query("DELETE FROM oauth_states WHERE created_at <= now() - interval '10 minutes'").execute(db).await?.rows_affected();
    Ok(a + b)
}

/// The roles that may open the dashboard and when they last changed (the epoch when never set).
pub async fn get_roles(db: &PgPool, guild: i64) -> sqlx::Result<(Vec<i64>, DateTime<Utc>)> {
    let row: Option<(Vec<i64>, DateTime<Utc>)> = sqlx::query_as("SELECT roles, updated_at FROM dashboard_roles WHERE guild_id = $1").bind(guild).fetch_optional(db).await?;
    Ok(row.unwrap_or((vec![], DateTime::UNIX_EPOCH)))
}

pub async fn set_roles(db: &PgPool, guild: i64, new: &[i64], by: &ChangeBy) -> sqlx::Result<()> {
    let mut tx = db.begin().await?;
    let old: Vec<i64> = sqlx::query_scalar("SELECT roles FROM dashboard_roles WHERE guild_id = $1 FOR UPDATE").bind(guild).fetch_optional(&mut *tx).await?.unwrap_or_default();
    sqlx::query("INSERT INTO dashboard_roles (guild_id, roles) VALUES ($1, $2) ON CONFLICT (guild_id) DO UPDATE SET roles = $2, updated_at = now()")
        .bind(guild)
        .bind(new)
        .execute(&mut *tx)
        .await?;
    let (a, b) = (roles(&old), roles(new));
    if a != b {
        record(&mut tx, guild, by, "Dashboard access", &[("roles", a, b)]).await?;
    }
    tx.commit().await
}
