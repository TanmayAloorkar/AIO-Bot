//! Fun data: settings, the counting game and trivia.

use crate::changes::{channels, diff, record, Audited, ChangeBy};
use chrono::{DateTime, Utc};
use sqlx::PgPool;

pub const AREA: &str = "Fun";

// ---- Settings ----

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct FunSettings {
    pub guild_id: i64,
    pub counting_enabled: bool,
    pub counting_channel: Option<i64>,
    /// A milestone is announced every this many numbers.
    pub counting_every: i32,
    /// Whether the same member may post two numbers in a row.
    pub counting_double: bool,
    /// Seconds members have to answer a trivia question.
    pub trivia_secs: i32,
    /// Where trivia may run; `None` means any channel.
    pub trivia_channel: Option<i64>,
}

const COLS: &str = "guild_id, counting_enabled, counting_channel, counting_every, counting_double, trivia_secs, trivia_channel";

impl Audited for FunSettings {
    const AREA: &'static str = AREA;
    fn fields(&self) -> Vec<(&'static str, String)> {
        let ch = |c: Option<i64>| c.map_or("—".into(), |c| channels(&[c]));
        vec![
            ("counting_enabled", self.counting_enabled.to_string()),
            ("counting_channel", ch(self.counting_channel)),
            ("counting_every", self.counting_every.to_string()),
            ("counting_double", self.counting_double.to_string()),
            ("trivia_secs", self.trivia_secs.to_string()),
            ("trivia_channel", ch(self.trivia_channel)),
        ]
    }
}

pub async fn settings(db: &PgPool, guild: i64) -> sqlx::Result<FunSettings> {
    sqlx::query("INSERT INTO fun_settings (guild_id) VALUES ($1) ON CONFLICT DO NOTHING").bind(guild).execute(db).await?;
    sqlx::query_as(&format!("SELECT {COLS} FROM fun_settings WHERE guild_id = $1")).bind(guild).fetch_one(db).await
}

pub async fn save_settings(db: &PgPool, s: &FunSettings, by: &ChangeBy) -> sqlx::Result<()> {
    settings(db, s.guild_id).await?;
    let mut tx = db.begin().await?;
    let old: FunSettings = sqlx::query_as(&format!("SELECT {COLS} FROM fun_settings WHERE guild_id = $1 FOR UPDATE")).bind(s.guild_id).fetch_one(&mut *tx).await?;
    sqlx::query("UPDATE fun_settings SET counting_enabled=$2, counting_channel=$3, counting_every=$4, counting_double=$5, trivia_secs=$6, trivia_channel=$7 WHERE guild_id=$1")
        .bind(s.guild_id)
        .bind(s.counting_enabled)
        .bind(s.counting_channel)
        .bind(s.counting_every)
        .bind(s.counting_double)
        .bind(s.trivia_secs)
        .bind(s.trivia_channel)
        .execute(&mut *tx)
        .await?;
    record(&mut tx, s.guild_id, by, AREA, &diff(&old, s)).await?;
    tx.commit().await
}

// ---- Counting ----

#[derive(Clone, Copy, Debug, PartialEq, Eq, sqlx::FromRow)]
pub struct Counting {
    pub current: i64,
    pub last_user: Option<i64>,
    pub best: i64,
}

pub async fn counting(db: &PgPool, guild: i64) -> sqlx::Result<Counting> {
    sqlx::query("INSERT INTO counting_state (guild_id) VALUES ($1) ON CONFLICT DO NOTHING").bind(guild).execute(db).await?;
    sqlx::query_as("SELECT current, last_user, best FROM counting_state WHERE guild_id = $1").bind(guild).fetch_one(db).await
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// The right next number `n`; `record` when it beat the best run so far.
    Counted { n: i64, record: bool },
    /// The same member twice in a row where that isn't allowed; nothing changes.
    Twice,
    /// A wrong number: the run was `ruined` at, and starts over.
    Ruined { expected: i64, run: i64 },
}

/// One counting message, decided in one statement so two members posting at once can't both be right.
pub async fn count_step(db: &PgPool, guild: i64, n: i64, user: i64, allow_twice: bool) -> sqlx::Result<Step> {
    counting(db, guild).await?;
    let hit: Option<(i64, i64)> = sqlx::query_as(
        "UPDATE counting_state SET current = current + 1, last_user = $3, best = GREATEST(best, current + 1) \
         WHERE guild_id = $1 AND current + 1 = $2 AND ($4 OR last_user IS DISTINCT FROM $3) RETURNING current, (SELECT best FROM counting_state WHERE guild_id = $1)",
    )
    .bind(guild)
    .bind(n)
    .bind(user)
    .bind(allow_twice)
    .fetch_optional(db)
    .await?;
    if let Some((current, old_best)) = hit {
        sqlx::query("INSERT INTO counting_scores (guild_id, user_id, correct) VALUES ($1,$2,1) ON CONFLICT (guild_id, user_id) DO UPDATE SET correct = counting_scores.correct + 1").bind(guild).bind(user).execute(db).await?;
        return Ok(Step::Counted { n: current, record: current > old_best });
    }
    let s = counting(db, guild).await?;
    if s.current + 1 == n && s.last_user == Some(user) {
        return Ok(Step::Twice);
    }
    // Only the first wrong number of a run resets it (and counts against the member).
    let reset = sqlx::query("UPDATE counting_state SET current = 0, last_user = NULL WHERE guild_id = $1 AND current = $2").bind(guild).bind(s.current).execute(db).await?;
    if reset.rows_affected() > 0 {
        sqlx::query("INSERT INTO counting_scores (guild_id, user_id, ruined) VALUES ($1,$2,1) ON CONFLICT (guild_id, user_id) DO UPDATE SET ruined = counting_scores.ruined + 1").bind(guild).bind(user).execute(db).await?;
    }
    Ok(Step::Ruined { expected: s.current + 1, run: s.current })
}

/// Staff start the count over (the best run is kept).
pub async fn reset_counting(db: &PgPool, guild: i64) -> sqlx::Result<()> {
    counting(db, guild).await?;
    sqlx::query("UPDATE counting_state SET current = 0, last_user = NULL WHERE guild_id = $1").bind(guild).execute(db).await?;
    Ok(())
}

/// (user, correct, ruined), most correct first.
pub async fn counting_top(db: &PgPool, guild: i64, limit: i64) -> sqlx::Result<Vec<(i64, i64, i32)>> {
    sqlx::query_as("SELECT user_id, correct, ruined FROM counting_scores WHERE guild_id = $1 ORDER BY correct DESC, user_id LIMIT $2").bind(guild).bind(limit).fetch_all(db).await
}

// ---- Trivia ----

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct Game {
    pub id: i64,
    pub guild_id: i64,
    pub channel_id: i64,
    pub message_id: Option<i64>,
    pub question: String,
    pub options: Vec<String>,
    pub correct_idx: i32,
    pub difficulty: String,
    pub ends_at: DateTime<Utc>,
    pub resolved: bool,
}

const GAME_COLS: &str = "id, guild_id, channel_id, message_id, question, options, correct_idx, difficulty, ends_at, resolved";

/// A channel's open question, if any.
pub async fn open_game(db: &PgPool, channel: i64) -> sqlx::Result<Option<i64>> {
    sqlx::query_scalar("SELECT id FROM trivia_games WHERE channel_id = $1 AND NOT resolved").bind(channel).fetch_optional(db).await
}

pub struct NewGame<'a> {
    pub guild_id: i64,
    pub channel_id: i64,
    pub category: &'a str,
    pub difficulty: &'a str,
    pub question: &'a str,
    pub options: &'a [String],
    pub correct_idx: i32,
    pub ends_at: DateTime<Utc>,
}

/// `None` when the channel already has an open question (decided by the database, so two starts at once can't both win).
pub async fn start_game(db: &PgPool, g: &NewGame<'_>) -> sqlx::Result<Option<i64>> {
    let mut tx = db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))").bind(format!("trivia:{}", g.channel_id)).execute(&mut *tx).await?;
    let open: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM trivia_games WHERE channel_id = $1 AND NOT resolved)").bind(g.channel_id).fetch_one(&mut *tx).await?;
    if open {
        return Ok(None);
    }
    let id = sqlx::query_scalar("INSERT INTO trivia_games (guild_id, channel_id, category, difficulty, question, options, correct_idx, ends_at) VALUES ($1,$2,$3,$4,$5,$6,$7,$8) RETURNING id")
        .bind(g.guild_id)
        .bind(g.channel_id)
        .bind(g.category)
        .bind(g.difficulty)
        .bind(g.question)
        .bind(g.options)
        .bind(g.correct_idx)
        .bind(g.ends_at)
        .fetch_one(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Some(id))
}

pub async fn set_game_message(db: &PgPool, id: i64, message: i64) -> sqlx::Result<()> {
    sqlx::query("UPDATE trivia_games SET message_id = $2 WHERE id = $1").bind(id).bind(message).execute(db).await?;
    Ok(())
}

/// A question that never got posted is dropped so the channel isn't stuck.
pub async fn drop_game(db: &PgPool, id: i64) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM trivia_games WHERE id = $1").bind(id).execute(db).await?;
    Ok(())
}

pub async fn game(db: &PgPool, id: i64) -> sqlx::Result<Option<Game>> {
    sqlx::query_as(&format!("SELECT {GAME_COLS} FROM trivia_games WHERE id = $1")).bind(id).fetch_optional(db).await
}

/// Open questions whose time is up.
pub async fn due_games(db: &PgPool, now: DateTime<Utc>) -> sqlx::Result<Vec<Game>> {
    sqlx::query_as(&format!("SELECT {GAME_COLS} FROM trivia_games WHERE NOT resolved AND ends_at <= $1 ORDER BY ends_at LIMIT 10")).bind(now).fetch_all(db).await
}

/// True for the member's first answer to an open question.
pub async fn answer(db: &PgPool, game: i64, user: i64, choice: i32) -> sqlx::Result<bool> {
    let r = sqlx::query("INSERT INTO trivia_answers (game_id, user_id, choice) SELECT $1, $2, $3 WHERE EXISTS (SELECT 1 FROM trivia_games WHERE id = $1 AND NOT resolved AND ends_at > now()) ON CONFLICT DO NOTHING")
        .bind(game)
        .bind(user)
        .bind(choice)
        .execute(db)
        .await?;
    Ok(r.rows_affected() > 0)
}

/// Closes a question once; true for the one caller that did.
pub async fn claim_resolve(db: &PgPool, id: i64) -> sqlx::Result<bool> {
    Ok(sqlx::query("UPDATE trivia_games SET resolved = true WHERE id = $1 AND NOT resolved").bind(id).execute(db).await?.rows_affected() > 0)
}

pub async fn answers(db: &PgPool, game: i64) -> sqlx::Result<Vec<(i64, i32)>> {
    sqlx::query_as("SELECT user_id, choice FROM trivia_answers WHERE game_id = $1 ORDER BY user_id").bind(game).fetch_all(db).await
}

/// One answered question: every answerer played; the right ones also score `points`.
pub async fn score(db: &PgPool, guild: i64, user: i64, right: bool, points: i64) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO trivia_scores (guild_id, user_id, points, correct, played) VALUES ($1,$2,$3,$4,1) \
         ON CONFLICT (guild_id, user_id) DO UPDATE SET points = trivia_scores.points + $3, correct = trivia_scores.correct + $4, played = trivia_scores.played + 1",
    )
    .bind(guild)
    .bind(user)
    .bind(if right { points } else { 0 })
    .bind(i32::from(right))
    .execute(db)
    .await?;
    Ok(())
}

/// (user, points, correct, played), most points first.
pub async fn trivia_top(db: &PgPool, guild: i64, limit: i64) -> sqlx::Result<Vec<(i64, i64, i32, i32)>> {
    sqlx::query_as("SELECT user_id, points, correct, played FROM trivia_scores WHERE guild_id = $1 ORDER BY points DESC, user_id LIMIT $2").bind(guild).bind(limit).fetch_all(db).await
}

pub async fn prune_games(db: &PgPool) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM trivia_games WHERE resolved AND ends_at < now() - interval '7 days'").execute(db).await?;
    Ok(())
}
