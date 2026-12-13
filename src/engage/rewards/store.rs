//! Rewards data: settings, XP and levels, milestone roles, points, reputation, badges, event rewards and the spotlight.

use crate::changes::{channels, diff, record, roles, Audited, ChangeBy};
use chrono::{DateTime, Utc};
use sqlx::PgPool;

pub const AREA: &str = "Rewards";

// ---- Settings ----

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct RewardSettings {
    pub guild_id: i64,
    pub xp_enabled: bool,
    pub xp_min: i32,
    pub xp_max: i32,
    pub xp_cooldown: i32,
    pub levelup_enabled: bool,
    pub levelup_channel: Option<i64>,
    pub levelup_text: String,
    pub replace_roles: bool,
    pub ignored_channels: Vec<i64>,
    pub rep_enabled: bool,
    pub rep_cooldown_hours: i32,
    pub spotlight_enabled: bool,
    pub spotlight_channel: Option<i64>,
    pub spotlight_days: i32,
    pub spotlight_metric: String,
    pub spotlight_hour: i32,
}

const COLS: &str = "guild_id, xp_enabled, xp_min, xp_max, xp_cooldown, levelup_enabled, levelup_channel, levelup_text, replace_roles, ignored_channels, rep_enabled, rep_cooldown_hours, spotlight_enabled, spotlight_channel, spotlight_days, spotlight_metric, spotlight_hour";

impl Audited for RewardSettings {
    const AREA: &'static str = AREA;
    fn fields(&self) -> Vec<(&'static str, String)> {
        let ch = |c: Option<i64>| c.map_or("—".to_string(), |c| channels(&[c]));
        vec![
            ("xp_enabled", self.xp_enabled.to_string()),
            ("xp_min", self.xp_min.to_string()),
            ("xp_max", self.xp_max.to_string()),
            ("xp_cooldown", self.xp_cooldown.to_string()),
            ("levelup_enabled", self.levelup_enabled.to_string()),
            ("levelup_channel", ch(self.levelup_channel)),
            ("levelup_text", self.levelup_text.clone()),
            ("replace_roles", self.replace_roles.to_string()),
            ("ignored_channels", channels(&self.ignored_channels)),
            ("rep_enabled", self.rep_enabled.to_string()),
            ("rep_cooldown_hours", self.rep_cooldown_hours.to_string()),
            ("spotlight_enabled", self.spotlight_enabled.to_string()),
            ("spotlight_channel", ch(self.spotlight_channel)),
            ("spotlight_days", self.spotlight_days.to_string()),
            ("spotlight_metric", self.spotlight_metric.clone()),
            ("spotlight_hour", self.spotlight_hour.to_string()),
        ]
    }
}

pub async fn settings(db: &PgPool, guild: i64) -> sqlx::Result<RewardSettings> {
    sqlx::query("INSERT INTO rewards_settings (guild_id) VALUES ($1) ON CONFLICT DO NOTHING").bind(guild).execute(db).await?;
    sqlx::query_as(&format!("SELECT {COLS} FROM rewards_settings WHERE guild_id = $1")).bind(guild).fetch_one(db).await
}

pub async fn save_settings(db: &PgPool, s: &RewardSettings, by: &ChangeBy) -> sqlx::Result<()> {
    settings(db, s.guild_id).await?;
    let mut tx = db.begin().await?;
    let old: RewardSettings = sqlx::query_as(&format!("SELECT {COLS} FROM rewards_settings WHERE guild_id = $1 FOR UPDATE")).bind(s.guild_id).fetch_one(&mut *tx).await?;
    sqlx::query(
        "UPDATE rewards_settings SET xp_enabled=$2, xp_min=$3, xp_max=$4, xp_cooldown=$5, levelup_enabled=$6, levelup_channel=$7, levelup_text=$8, replace_roles=$9, ignored_channels=$10, rep_enabled=$11, rep_cooldown_hours=$12, \
         spotlight_enabled=$13, spotlight_channel=$14, spotlight_days=$15, spotlight_metric=$16, spotlight_hour=$17 WHERE guild_id=$1",
    )
    .bind(s.guild_id)
    .bind(s.xp_enabled)
    .bind(s.xp_min)
    .bind(s.xp_max)
    .bind(s.xp_cooldown)
    .bind(s.levelup_enabled)
    .bind(s.levelup_channel)
    .bind(&s.levelup_text)
    .bind(s.replace_roles)
    .bind(&s.ignored_channels)
    .bind(s.rep_enabled)
    .bind(s.rep_cooldown_hours)
    .bind(s.spotlight_enabled)
    .bind(s.spotlight_channel)
    .bind(s.spotlight_days)
    .bind(&s.spotlight_metric)
    .bind(s.spotlight_hour)
    .execute(&mut *tx)
    .await?;
    record(&mut tx, s.guild_id, by, AREA, &diff(&old, s)).await?;
    tx.commit().await
}

// ---- XP and levels ----

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct Stats {
    pub guild_id: i64,
    pub user_id: i64,
    pub xp: i64,
    pub level: i32,
    pub messages: i64,
    pub period_xp: i64,
    pub bio: String,
    pub colour: Option<i32>,
}

const SCOLS: &str = "guild_id, user_id, xp, level, messages, period_xp, bio, colour";

/// Adds XP for a message; returns the new XP total and the level stored so far.
pub async fn award_xp(db: &PgPool, guild: i64, user: i64, amount: i64) -> sqlx::Result<(i64, i32)> {
    sqlx::query_as(
        "INSERT INTO member_stats (guild_id, user_id, xp, messages, period_xp) VALUES ($1,$2,$3,1,$3) \
         ON CONFLICT (guild_id, user_id) DO UPDATE SET xp = member_stats.xp + $3, messages = member_stats.messages + 1, period_xp = member_stats.period_xp + $3 \
         RETURNING xp, level",
    )
    .bind(guild)
    .bind(user)
    .bind(amount)
    .fetch_one(db)
    .await
}

/// Adds XP without counting a message (event rewards).
pub async fn add_bonus_xp(db: &PgPool, guild: i64, user: i64, amount: i64) -> sqlx::Result<(i64, i32)> {
    sqlx::query_as(
        "INSERT INTO member_stats (guild_id, user_id, xp, period_xp) VALUES ($1,$2,$3,$3) \
         ON CONFLICT (guild_id, user_id) DO UPDATE SET xp = member_stats.xp + $3, period_xp = member_stats.period_xp + $3 RETURNING xp, level",
    )
    .bind(guild)
    .bind(user)
    .bind(amount)
    .fetch_one(db)
    .await
}

/// Records that a member reached `level`; true for exactly the caller that moved it up (so it is announced once).
pub async fn claim_level(db: &PgPool, guild: i64, user: i64, level: i32) -> sqlx::Result<bool> {
    Ok(sqlx::query("UPDATE member_stats SET level = $3 WHERE guild_id = $1 AND user_id = $2 AND level < $3").bind(guild).bind(user).bind(level).execute(db).await?.rows_affected() > 0)
}

pub async fn stats(db: &PgPool, guild: i64, user: i64) -> sqlx::Result<Option<Stats>> {
    sqlx::query_as(&format!("SELECT {SCOLS} FROM member_stats WHERE guild_id = $1 AND user_id = $2")).bind(guild).bind(user).fetch_optional(db).await
}

/// 1-based XP rank among members with XP.
pub async fn xp_rank(db: &PgPool, guild: i64, xp: i64) -> sqlx::Result<i64> {
    let ahead: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM member_stats WHERE guild_id = $1 AND xp > $2").bind(guild).bind(xp).fetch_one(db).await?;
    Ok(ahead + 1)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Board {
    Xp,
    Points,
    Rep,
}

/// The top `n` members by a measure: (user, value).
pub async fn top(db: &PgPool, guild: i64, board: Board, n: i64) -> sqlx::Result<Vec<(i64, i64)>> {
    let q = match board {
        Board::Xp => "SELECT user_id, xp FROM member_stats WHERE guild_id = $1 AND xp > 0 ORDER BY xp DESC, user_id LIMIT $2",
        Board::Points => "SELECT user_id, balance FROM points WHERE guild_id = $1 AND balance > 0 ORDER BY balance DESC, user_id LIMIT $2",
        Board::Rep => "SELECT receiver_id, COUNT(*) AS n FROM reps WHERE guild_id = $1 GROUP BY receiver_id ORDER BY n DESC, receiver_id LIMIT $2",
    };
    sqlx::query_as(q).bind(guild).bind(n).fetch_all(db).await
}

pub async fn reset_xp(db: &PgPool, guild: i64, user: i64) -> sqlx::Result<bool> {
    Ok(sqlx::query("UPDATE member_stats SET xp = 0, level = 0, period_xp = 0 WHERE guild_id = $1 AND user_id = $2").bind(guild).bind(user).execute(db).await?.rows_affected() > 0)
}

pub async fn set_profile(db: &PgPool, guild: i64, user: i64, bio: &str, colour: Option<i32>) -> sqlx::Result<()> {
    sqlx::query("INSERT INTO member_stats (guild_id, user_id, bio, colour) VALUES ($1,$2,$3,$4) ON CONFLICT (guild_id, user_id) DO UPDATE SET bio = EXCLUDED.bio, colour = EXCLUDED.colour")
        .bind(guild)
        .bind(user)
        .bind(bio)
        .bind(colour)
        .execute(db)
        .await?;
    Ok(())
}

// ---- Milestone roles ----

pub async fn level_roles(db: &PgPool, guild: i64) -> sqlx::Result<Vec<(i32, i64)>> {
    sqlx::query_as("SELECT level, role_id FROM level_roles WHERE guild_id = $1 ORDER BY level").bind(guild).fetch_all(db).await
}

/// Maps a level to a role (replacing that level's role); `false` at the limit of `max` milestones.
pub async fn set_level_role(db: &PgPool, guild: i64, level: i32, role: i64, by: &ChangeBy, max: i64) -> sqlx::Result<bool> {
    let mut tx = db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))").bind(format!("level-roles:{guild}")).execute(&mut *tx).await?;
    let old: Option<i64> = sqlx::query_scalar("SELECT role_id FROM level_roles WHERE guild_id = $1 AND level = $2").bind(guild).bind(level).fetch_optional(&mut *tx).await?;
    if old.is_none() {
        let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM level_roles WHERE guild_id = $1").bind(guild).fetch_one(&mut *tx).await?;
        if n >= max {
            return Ok(false);
        }
    }
    sqlx::query("INSERT INTO level_roles (guild_id, level, role_id) VALUES ($1,$2,$3) ON CONFLICT (guild_id, level) DO UPDATE SET role_id = EXCLUDED.role_id").bind(guild).bind(level).bind(role).execute(&mut *tx).await?;
    record(&mut tx, guild, by, AREA, &[("milestone", format!("level {level}: {}", old.map_or("—".to_string(), |r| roles(&[r]))), format!("level {level}: {}", roles(&[role])))]).await?;
    tx.commit().await?;
    Ok(true)
}

pub async fn remove_level_role(db: &PgPool, guild: i64, level: i32, by: &ChangeBy) -> sqlx::Result<bool> {
    let mut tx = db.begin().await?;
    let old: Option<i64> = sqlx::query_scalar("DELETE FROM level_roles WHERE guild_id = $1 AND level = $2 RETURNING role_id").bind(guild).bind(level).fetch_optional(&mut *tx).await?;
    if let Some(r) = old {
        record(&mut tx, guild, by, AREA, &[("milestone", format!("level {level}: {}", roles(&[r])), "—".to_string())]).await?;
    }
    tx.commit().await?;
    Ok(old.is_some())
}

// ---- Points ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointsError {
    /// Taking more than the member has.
    Insufficient,
}

pub async fn points_of(db: &PgPool, guild: i64, user: i64) -> sqlx::Result<i64> {
    Ok(sqlx::query_scalar("SELECT balance FROM points WHERE guild_id = $1 AND user_id = $2").bind(guild).bind(user).fetch_optional(db).await?.unwrap_or(0))
}

/// Changes a balance by `delta` and logs it; `Err(Insufficient)` when it would go below 0. Returns the new balance.
pub async fn adjust_points(db: &PgPool, guild: i64, user: i64, delta: i64, reason: &str, by: i64) -> sqlx::Result<Result<i64, PointsError>> {
    let mut tx = db.begin().await?;
    sqlx::query("INSERT INTO points (guild_id, user_id) VALUES ($1,$2) ON CONFLICT DO NOTHING").bind(guild).bind(user).execute(&mut *tx).await?;
    let cur: i64 = sqlx::query_scalar("SELECT balance FROM points WHERE guild_id = $1 AND user_id = $2 FOR UPDATE").bind(guild).bind(user).fetch_one(&mut *tx).await?;
    if cur + delta < 0 {
        return Ok(Err(PointsError::Insufficient));
    }
    let new: i64 = sqlx::query_scalar("UPDATE points SET balance = balance + $3, period_earned = period_earned + GREATEST($3, 0) WHERE guild_id = $1 AND user_id = $2 RETURNING balance").bind(guild).bind(user).bind(delta).fetch_one(&mut *tx).await?;
    sqlx::query("INSERT INTO point_log (guild_id, user_id, delta, reason, by_user) VALUES ($1,$2,$3,$4,$5)").bind(guild).bind(user).bind(delta).bind(reason).bind(by).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(Ok(new))
}

/// Sets a balance exactly (logged as the difference).
pub async fn set_points(db: &PgPool, guild: i64, user: i64, amount: i64, reason: &str, by: i64) -> sqlx::Result<i64> {
    let cur = points_of(db, guild, user).await?;
    match adjust_points(db, guild, user, amount - cur, reason, by).await? {
        Ok(n) => Ok(n),
        Err(_) => Ok(cur),
    }
}

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct PointEntry {
    pub delta: i64,
    pub reason: String,
    pub by_user: i64,
    pub created_at: DateTime<Utc>,
}

pub async fn points_log(db: &PgPool, guild: i64, user: i64, n: i64) -> sqlx::Result<Vec<PointEntry>> {
    sqlx::query_as("SELECT delta, reason, by_user, created_at FROM point_log WHERE guild_id = $1 AND user_id = $2 ORDER BY id DESC LIMIT $3").bind(guild).bind(user).bind(n).fetch_all(db).await
}

// ---- Reputation ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rep {
    /// Given; the receiver's new total.
    Given(i64),
    /// Too soon; seconds left.
    Wait(i64),
}

pub async fn give_rep(db: &PgPool, guild: i64, giver: i64, receiver: i64, cooldown_hours: i32) -> sqlx::Result<Rep> {
    let mut tx = db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))").bind(format!("rep:{guild}:{giver}")).execute(&mut *tx).await?;
    let left: Option<i64> = sqlx::query_scalar("SELECT GREATEST(0, CEIL(EXTRACT(EPOCH FROM (MAX(created_at) + make_interval(hours => $3) - now()))))::BIGINT FROM reps WHERE guild_id = $1 AND giver_id = $2")
        .bind(guild)
        .bind(giver)
        .bind(cooldown_hours)
        .fetch_one(&mut *tx)
        .await?;
    if let Some(l) = left.filter(|l| *l > 0) {
        return Ok(Rep::Wait(l));
    }
    sqlx::query("INSERT INTO reps (guild_id, giver_id, receiver_id) VALUES ($1,$2,$3)").bind(guild).bind(giver).bind(receiver).execute(&mut *tx).await?;
    let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM reps WHERE guild_id = $1 AND receiver_id = $2").bind(guild).bind(receiver).fetch_one(&mut *tx).await?;
    tx.commit().await?;
    Ok(Rep::Given(total))
}

pub async fn rep_of(db: &PgPool, guild: i64, user: i64) -> sqlx::Result<i64> {
    sqlx::query_scalar("SELECT COUNT(*) FROM reps WHERE guild_id = $1 AND receiver_id = $2").bind(guild).bind(user).fetch_one(db).await
}

// ---- Badges ----

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct Badge {
    pub id: i64,
    pub name: String,
    pub emoji: String,
}

pub async fn badges(db: &PgPool, guild: i64) -> sqlx::Result<Vec<Badge>> {
    sqlx::query_as("SELECT id, name, emoji FROM badges WHERE guild_id = $1 ORDER BY id").bind(guild).fetch_all(db).await
}

/// Creates a badge (or `None` when the name is taken or `max` exist).
pub async fn create_badge(db: &PgPool, guild: i64, name: &str, emoji: &str, by: &ChangeBy, max: i64) -> sqlx::Result<Option<i64>> {
    let mut tx = db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))").bind(format!("badges:{guild}")).execute(&mut *tx).await?;
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM badges WHERE guild_id = $1").bind(guild).fetch_one(&mut *tx).await?;
    let taken: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM badges WHERE guild_id = $1 AND lower(name) = lower($2))").bind(guild).bind(name).fetch_one(&mut *tx).await?;
    if n >= max || taken {
        return Ok(None);
    }
    let id: i64 = sqlx::query_scalar("INSERT INTO badges (guild_id, name, emoji) VALUES ($1,$2,$3) RETURNING id").bind(guild).bind(name).bind(emoji).fetch_one(&mut *tx).await?;
    record(&mut tx, guild, by, AREA, &[("badge", "—".to_string(), format!("{emoji} {name}"))]).await?;
    tx.commit().await?;
    Ok(Some(id))
}

pub async fn delete_badge(db: &PgPool, guild: i64, name: &str, by: &ChangeBy) -> sqlx::Result<bool> {
    let mut tx = db.begin().await?;
    let old: Option<(String, String)> = sqlx::query_as("DELETE FROM badges WHERE guild_id = $1 AND lower(name) = lower($2) RETURNING emoji, name").bind(guild).bind(name).fetch_optional(&mut *tx).await?;
    if let Some((e, n)) = &old {
        record(&mut tx, guild, by, AREA, &[("badge", format!("{e} {n}"), "—".to_string())]).await?;
    }
    tx.commit().await?;
    Ok(old.is_some())
}

pub async fn badge_by_name(db: &PgPool, guild: i64, name: &str) -> sqlx::Result<Option<Badge>> {
    sqlx::query_as("SELECT id, name, emoji FROM badges WHERE guild_id = $1 AND lower(name) = lower($2)").bind(guild).bind(name).fetch_optional(db).await
}

pub async fn give_badge(db: &PgPool, guild: i64, user: i64, badge: i64) -> sqlx::Result<bool> {
    Ok(sqlx::query("INSERT INTO member_badges (guild_id, user_id, badge_id) VALUES ($1,$2,$3) ON CONFLICT DO NOTHING").bind(guild).bind(user).bind(badge).execute(db).await?.rows_affected() > 0)
}

pub async fn take_badge(db: &PgPool, guild: i64, user: i64, badge: i64) -> sqlx::Result<bool> {
    Ok(sqlx::query("DELETE FROM member_badges WHERE guild_id = $1 AND user_id = $2 AND badge_id = $3").bind(guild).bind(user).bind(badge).execute(db).await?.rows_affected() > 0)
}

pub async fn badges_of(db: &PgPool, guild: i64, user: i64) -> sqlx::Result<Vec<Badge>> {
    sqlx::query_as("SELECT b.id, b.name, b.emoji FROM badges b JOIN member_badges m ON m.badge_id = b.id WHERE m.guild_id = $1 AND m.user_id = $2 ORDER BY b.id").bind(guild).bind(user).fetch_all(db).await
}

// ---- Event rewards ----

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct RewardEvent {
    pub id: i64,
    pub guild_id: i64,
    pub name: String,
    pub points: i64,
    pub xp: i64,
    pub channel_id: i64,
    pub message_id: Option<i64>,
    pub voice_channel: Option<i64>,
    pub ends_at: DateTime<Utc>,
    pub ended: bool,
}

const ECOLS: &str = "id, guild_id, name, points, xp, channel_id, message_id, voice_channel, ends_at, ended";

#[allow(clippy::too_many_arguments)]
pub async fn create_event(db: &PgPool, guild: i64, name: &str, points: i64, xp: i64, channel: i64, voice: Option<i64>, ends_at: DateTime<Utc>) -> sqlx::Result<i64> {
    sqlx::query_scalar("INSERT INTO reward_events (guild_id, name, points, xp, channel_id, voice_channel, ends_at) VALUES ($1,$2,$3,$4,$5,$6,$7) RETURNING id").bind(guild).bind(name).bind(points).bind(xp).bind(channel).bind(voice).bind(ends_at).fetch_one(db).await
}

pub async fn set_event_message(db: &PgPool, id: i64, message: i64) -> sqlx::Result<()> {
    sqlx::query("UPDATE reward_events SET message_id = $2 WHERE id = $1").bind(id).bind(message).execute(db).await?;
    Ok(())
}

pub async fn get_event(db: &PgPool, id: i64) -> sqlx::Result<Option<RewardEvent>> {
    sqlx::query_as(&format!("SELECT {ECOLS} FROM reward_events WHERE id = $1")).bind(id).fetch_optional(db).await
}

pub async fn recent_events(db: &PgPool, guild: i64, n: i64) -> sqlx::Result<Vec<RewardEvent>> {
    sqlx::query_as(&format!("SELECT {ECOLS} FROM reward_events WHERE guild_id = $1 ORDER BY id DESC LIMIT $2")).bind(guild).bind(n).fetch_all(db).await
}

/// One check-in per member; true only for the press that counted.
pub async fn check_in(db: &PgPool, event: i64, user: i64) -> sqlx::Result<bool> {
    Ok(sqlx::query("INSERT INTO event_checkins (event_id, user_id) SELECT $1, $2 WHERE EXISTS (SELECT 1 FROM reward_events WHERE id = $1 AND NOT ended AND ends_at > now()) ON CONFLICT DO NOTHING").bind(event).bind(user).execute(db).await?.rows_affected() > 0)
}

/// Takes a check-in back (when giving the reward failed), so the member can press again.
pub async fn undo_check_in(db: &PgPool, event: i64, user: i64) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM event_checkins WHERE event_id = $1 AND user_id = $2").bind(event).bind(user).execute(db).await?;
    Ok(())
}

pub async fn checkin_count(db: &PgPool, event: i64) -> sqlx::Result<i64> {
    sqlx::query_scalar("SELECT COUNT(*) FROM event_checkins WHERE event_id = $1").bind(event).fetch_one(db).await
}

/// Ends an event; true when it was still running.
pub async fn end_event(db: &PgPool, guild: i64, id: i64) -> sqlx::Result<bool> {
    Ok(sqlx::query("UPDATE reward_events SET ended = TRUE WHERE guild_id = $1 AND id = $2 AND NOT ended").bind(guild).bind(id).execute(db).await?.rows_affected() > 0)
}

/// Events past their end that haven't been closed yet.
pub async fn lapsed_events(db: &PgPool, guild: i64) -> sqlx::Result<Vec<RewardEvent>> {
    sqlx::query_as(&format!("SELECT {ECOLS} FROM reward_events WHERE guild_id = $1 AND NOT ended AND ends_at <= now()")).bind(guild).fetch_all(db).await
}

// ---- Spotlight ----

/// Claims this period's spotlight (`key` is the server's date); true for the one caller that moved the marker.
pub async fn claim_spotlight(db: &PgPool, guild: i64, key: &str) -> sqlx::Result<bool> {
    Ok(sqlx::query("UPDATE rewards_settings SET spotlight_last = $2 WHERE guild_id = $1 AND spotlight_last <> $2").bind(guild).bind(key).execute(db).await?.rows_affected() > 0)
}

pub async fn spotlight_state(db: &PgPool, guild: i64) -> sqlx::Result<(String, Option<i64>)> {
    settings(db, guild).await?;
    sqlx::query_as("SELECT spotlight_last, spotlight_winner FROM rewards_settings WHERE guild_id = $1").bind(guild).fetch_one(db).await
}

/// The member with the most earned in the period by `metric` ("xp" or "points"), other than `exclude`; `None` when nobody earned anything.
pub async fn pick_spotlight(db: &PgPool, guild: i64, metric: &str, exclude: Option<i64>) -> sqlx::Result<Option<(i64, i64)>> {
    let q = if metric == "points" {
        "SELECT user_id, period_earned FROM points WHERE guild_id = $1 AND period_earned > 0 AND user_id <> $2 ORDER BY period_earned DESC, random() LIMIT 1"
    } else {
        "SELECT user_id, period_xp FROM member_stats WHERE guild_id = $1 AND period_xp > 0 AND user_id <> $2 ORDER BY period_xp DESC, random() LIMIT 1"
    };
    sqlx::query_as(q).bind(guild).bind(exclude.unwrap_or(0)).fetch_optional(db).await
}

/// Starts a new period: remembers the winner and zeroes the period counters.
pub async fn finish_period(db: &PgPool, guild: i64, winner: Option<i64>) -> sqlx::Result<()> {
    let mut tx = db.begin().await?;
    if let Some(w) = winner {
        sqlx::query("UPDATE rewards_settings SET spotlight_winner = $2 WHERE guild_id = $1").bind(guild).bind(w).execute(&mut *tx).await?;
    }
    sqlx::query("UPDATE member_stats SET period_xp = 0 WHERE guild_id = $1").bind(guild).execute(&mut *tx).await?;
    sqlx::query("UPDATE points SET period_earned = 0 WHERE guild_id = $1").bind(guild).execute(&mut *tx).await?;
    tx.commit().await
}
