//! Game alert data: settings and which deals were already seen.

use crate::changes::{channels, diff, record, Audited, ChangeBy};
use chrono::{DateTime, Utc};
use sqlx::PgPool;

pub const AREA: &str = "Game alerts";

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct GameAlertSettings {
    pub guild_id: i64,
    pub enabled: bool,
    pub channel: Option<i64>,
    pub ping_role: Option<i64>,
    /// Comma separated names to match; empty means every platform.
    pub platforms: String,
    pub kinds: String,
    pub primed: bool,
    pub next_check: DateTime<Utc>,
    pub last_error: Option<String>,
}

const COLS: &str = "guild_id, enabled, channel, ping_role, platforms, kinds, primed, next_check, last_error";

impl Audited for GameAlertSettings {
    const AREA: &'static str = AREA;
    fn fields(&self) -> Vec<(&'static str, String)> {
        vec![
            ("enabled", self.enabled.to_string()),
            ("channel", self.channel.map_or("—".into(), |c| channels(&[c]))),
            ("ping_role", self.ping_role.map_or("—".into(), |r| format!("<@&{r}>"))),
            ("platforms", if self.platforms.is_empty() { "all".into() } else { self.platforms.clone() }),
            ("kinds", self.kinds.clone()),
        ]
    }
}

pub async fn settings(db: &PgPool, guild: i64) -> sqlx::Result<GameAlertSettings> {
    sqlx::query("INSERT INTO game_alert_settings (guild_id) VALUES ($1) ON CONFLICT DO NOTHING").bind(guild).execute(db).await?;
    sqlx::query_as(&format!("SELECT {COLS} FROM game_alert_settings WHERE guild_id = $1")).bind(guild).fetch_one(db).await
}

/// Saves the options members can change. Changing what is watched starts the first check over, so old deals aren't posted as new.
pub async fn save_settings(db: &PgPool, s: &GameAlertSettings, by: &ChangeBy) -> sqlx::Result<()> {
    settings(db, s.guild_id).await?;
    let mut tx = db.begin().await?;
    let old: GameAlertSettings = sqlx::query_as(&format!("SELECT {COLS} FROM game_alert_settings WHERE guild_id = $1 FOR UPDATE")).bind(s.guild_id).fetch_one(&mut *tx).await?;
    let reprime = old.kinds != s.kinds || (s.enabled && !old.enabled);
    sqlx::query("UPDATE game_alert_settings SET enabled=$2, channel=$3, ping_role=$4, platforms=$5, kinds=$6, primed = primed AND NOT $7, next_check = CASE WHEN $7 THEN now() ELSE next_check END WHERE guild_id=$1")
        .bind(s.guild_id)
        .bind(s.enabled)
        .bind(s.channel)
        .bind(s.ping_role)
        .bind(&s.platforms)
        .bind(&s.kinds)
        .bind(reprime)
        .execute(&mut *tx)
        .await?;
    record(&mut tx, s.guild_id, by, AREA, &diff(&old, s)).await?;
    tx.commit().await
}

/// Servers whose check is due.
pub async fn due(db: &PgPool, now: DateTime<Utc>) -> sqlx::Result<Vec<GameAlertSettings>> {
    sqlx::query_as(&format!("SELECT {COLS} FROM game_alert_settings WHERE enabled AND channel IS NOT NULL AND next_check <= $1 ORDER BY next_check LIMIT 20")).bind(now).fetch_all(db).await
}

pub async fn finish(db: &PgPool, guild: i64, primed: bool, error: Option<&str>, next: DateTime<Utc>) -> sqlx::Result<()> {
    sqlx::query("UPDATE game_alert_settings SET primed = $2, last_error = $3, next_check = $4 WHERE guild_id = $1").bind(guild).bind(primed).bind(error).bind(next).execute(db).await?;
    Ok(())
}

/// The ids not seen before, in the order given.
pub async fn unseen(db: &PgPool, guild: i64, ids: &[i64]) -> sqlx::Result<Vec<i64>> {
    let seen: Vec<i64> = sqlx::query_scalar("SELECT deal_id FROM game_alert_seen WHERE guild_id = $1 AND deal_id = ANY($2)").bind(guild).bind(ids).fetch_all(db).await?;
    Ok(ids.iter().copied().filter(|i| !seen.contains(i)).collect())
}

pub async fn mark_seen(db: &PgPool, guild: i64, ids: &[i64]) -> sqlx::Result<()> {
    sqlx::query("INSERT INTO game_alert_seen (guild_id, deal_id) SELECT $1, unnest($2::bigint[]) ON CONFLICT DO NOTHING").bind(guild).bind(ids).execute(db).await?;
    Ok(())
}

pub async fn prune(db: &PgPool) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM game_alert_seen WHERE seen_at < now() - interval '90 days'").execute(db).await?;
    Ok(())
}
