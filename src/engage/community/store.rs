//! Engagement data: settings, questions, introductions, starboard posts and mail subscribers.

use crate::changes::{channels, diff, record, roles, Audited, ChangeBy};
use sqlx::PgPool;

pub const AREA: &str = "Engagement";

// ---- Settings ----

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct EngageSettings {
    pub guild_id: i64,
    pub announce_channels: Vec<i64>,
    pub qotd_enabled: bool,
    pub qotd_channel: Option<i64>,
    pub qotd_hour: i32,
    pub qotd_role: Option<i64>,
    pub qotd_thread: bool,
    pub qotw_enabled: bool,
    pub qotw_channel: Option<i64>,
    pub qotw_day: i32,
    pub qotw_hour: i32,
    pub qotw_role: Option<i64>,
    pub qotw_thread: bool,
    pub intro_enabled: bool,
    pub intro_channel: Option<i64>,
    pub intro_prompts: String,
    pub intro_role: Option<i64>,
    pub star_enabled: bool,
    pub star_channel: Option<i64>,
    pub star_threshold: i32,
    pub star_emoji: String,
    pub mail_enabled: bool,
    pub mail_channel: Option<i64>,
    pub boost_enabled: bool,
    pub boost_channel: Option<i64>,
    pub boost_text: String,
}

const COLS: &str = "guild_id, announce_channels, qotd_enabled, qotd_channel, qotd_hour, qotd_role, qotd_thread, qotw_enabled, qotw_channel, qotw_day, qotw_hour, qotw_role, qotw_thread, intro_enabled, intro_channel, intro_prompts, intro_role, star_enabled, star_channel, star_threshold, star_emoji, mail_enabled, mail_channel, boost_enabled, boost_channel, boost_text";

impl Audited for EngageSettings {
    const AREA: &'static str = AREA;
    fn fields(&self) -> Vec<(&'static str, String)> {
        let ch = |c: Option<i64>| c.map_or("—".to_string(), |c| channels(&[c]));
        let ro = |r: Option<i64>| r.map_or("—".to_string(), |r| roles(&[r]));
        vec![
            ("announce_channels", channels(&self.announce_channels)),
            ("qotd_enabled", self.qotd_enabled.to_string()),
            ("qotd_channel", ch(self.qotd_channel)),
            ("qotd_hour", self.qotd_hour.to_string()),
            ("qotd_role", ro(self.qotd_role)),
            ("qotd_thread", self.qotd_thread.to_string()),
            ("qotw_enabled", self.qotw_enabled.to_string()),
            ("qotw_channel", ch(self.qotw_channel)),
            ("qotw_day", self.qotw_day.to_string()),
            ("qotw_hour", self.qotw_hour.to_string()),
            ("qotw_role", ro(self.qotw_role)),
            ("qotw_thread", self.qotw_thread.to_string()),
            ("intro_enabled", self.intro_enabled.to_string()),
            ("intro_channel", ch(self.intro_channel)),
            ("intro_prompts", self.intro_prompts.replace('\n', " | ")),
            ("intro_role", ro(self.intro_role)),
            ("star_enabled", self.star_enabled.to_string()),
            ("star_channel", ch(self.star_channel)),
            ("star_threshold", self.star_threshold.to_string()),
            ("star_emoji", self.star_emoji.clone()),
            ("mail_enabled", self.mail_enabled.to_string()),
            ("mail_channel", ch(self.mail_channel)),
            ("boost_enabled", self.boost_enabled.to_string()),
            ("boost_channel", ch(self.boost_channel)),
            ("boost_text", self.boost_text.clone()),
        ]
    }
}

pub async fn settings(db: &PgPool, guild: i64) -> sqlx::Result<EngageSettings> {
    sqlx::query("INSERT INTO engage_settings (guild_id) VALUES ($1) ON CONFLICT DO NOTHING").bind(guild).execute(db).await?;
    sqlx::query_as(&format!("SELECT {COLS} FROM engage_settings WHERE guild_id = $1")).bind(guild).fetch_one(db).await
}

pub async fn save_settings(db: &PgPool, s: &EngageSettings, by: &ChangeBy) -> sqlx::Result<()> {
    settings(db, s.guild_id).await?;
    let mut tx = db.begin().await?;
    let old: EngageSettings = sqlx::query_as(&format!("SELECT {COLS} FROM engage_settings WHERE guild_id = $1 FOR UPDATE")).bind(s.guild_id).fetch_one(&mut *tx).await?;
    sqlx::query(
        "UPDATE engage_settings SET announce_channels=$2, qotd_enabled=$3, qotd_channel=$4, qotd_hour=$5, qotd_role=$6, qotd_thread=$7, qotw_enabled=$8, qotw_channel=$9, qotw_day=$10, qotw_hour=$11, qotw_role=$12, qotw_thread=$13, \
         intro_enabled=$14, intro_channel=$15, intro_prompts=$16, intro_role=$17, star_enabled=$18, star_channel=$19, star_threshold=$20, star_emoji=$21, mail_enabled=$22, mail_channel=$23, boost_enabled=$24, boost_channel=$25, boost_text=$26 WHERE guild_id=$1",
    )
    .bind(s.guild_id)
    .bind(&s.announce_channels)
    .bind(s.qotd_enabled)
    .bind(s.qotd_channel)
    .bind(s.qotd_hour)
    .bind(s.qotd_role)
    .bind(s.qotd_thread)
    .bind(s.qotw_enabled)
    .bind(s.qotw_channel)
    .bind(s.qotw_day)
    .bind(s.qotw_hour)
    .bind(s.qotw_role)
    .bind(s.qotw_thread)
    .bind(s.intro_enabled)
    .bind(s.intro_channel)
    .bind(&s.intro_prompts)
    .bind(s.intro_role)
    .bind(s.star_enabled)
    .bind(s.star_channel)
    .bind(s.star_threshold)
    .bind(&s.star_emoji)
    .bind(s.mail_enabled)
    .bind(s.mail_channel)
    .bind(s.boost_enabled)
    .bind(s.boost_channel)
    .bind(&s.boost_text)
    .execute(&mut *tx)
    .await?;
    record(&mut tx, s.guild_id, by, AREA, &diff(&old, s)).await?;
    tx.commit().await
}

/// The last-posted markers (daily date, weekly key).
pub async fn markers(db: &PgPool, guild: i64) -> sqlx::Result<(String, String)> {
    settings(db, guild).await?;
    sqlx::query_as("SELECT qotd_last, qotw_last FROM engage_settings WHERE guild_id = $1").bind(guild).fetch_one(db).await
}

/// Claims today's daily question (`key` is the server's date). True for the one caller that moved the marker.
pub async fn claim_daily(db: &PgPool, guild: i64, key: &str) -> sqlx::Result<bool> {
    Ok(sqlx::query("UPDATE engage_settings SET qotd_last = $2 WHERE guild_id = $1 AND qotd_last <> $2").bind(guild).bind(key).execute(db).await?.rows_affected() > 0)
}

/// Claims this week's question (`key` like `2026-W50`).
pub async fn claim_weekly(db: &PgPool, guild: i64, key: &str) -> sqlx::Result<bool> {
    Ok(sqlx::query("UPDATE engage_settings SET qotw_last = $2 WHERE guild_id = $1 AND qotw_last <> $2").bind(guild).bind(key).execute(db).await?.rows_affected() > 0)
}

// ---- Questions ----

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct Question {
    pub id: i64,
    pub guild_id: i64,
    pub kind: String,
    pub text: String,
    pub used: bool,
}

const QCOLS: &str = "id, guild_id, kind, text, used";

/// Adds a question unless the kind already holds `max`; `None` at the limit.
pub async fn add_question(db: &PgPool, guild: i64, kind: &str, text: &str, by: &ChangeBy, max: i64) -> sqlx::Result<Option<i64>> {
    let mut tx = db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))").bind(format!("question:{guild}:{kind}")).execute(&mut *tx).await?;
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM questions WHERE guild_id = $1 AND kind = $2").bind(guild).bind(kind).fetch_one(&mut *tx).await?;
    if n >= max {
        return Ok(None);
    }
    let id: i64 = sqlx::query_scalar("INSERT INTO questions (guild_id, kind, text, created_by) VALUES ($1,$2,$3,$4) RETURNING id").bind(guild).bind(kind).bind(text).bind(by.user).fetch_one(&mut *tx).await?;
    record(&mut tx, guild, by, AREA, &[("question added", "—".to_string(), format!("{kind}: {}", text.chars().take(80).collect::<String>()))]).await?;
    tx.commit().await?;
    Ok(Some(id))
}

pub async fn questions(db: &PgPool, guild: i64, kind: &str) -> sqlx::Result<Vec<Question>> {
    sqlx::query_as(&format!("SELECT {QCOLS} FROM questions WHERE guild_id = $1 AND kind = $2 ORDER BY id")).bind(guild).bind(kind).fetch_all(db).await
}

pub async fn remove_question(db: &PgPool, guild: i64, id: i64, by: &ChangeBy) -> sqlx::Result<bool> {
    let mut tx = db.begin().await?;
    let gone: Option<(String, String)> = sqlx::query_as("DELETE FROM questions WHERE guild_id = $1 AND id = $2 RETURNING kind, text").bind(guild).bind(id).fetch_optional(&mut *tx).await?;
    if let Some((kind, text)) = &gone {
        record(&mut tx, guild, by, AREA, &[("question removed", format!("{kind}: {}", text.chars().take(80).collect::<String>()), "—".to_string())]).await?;
    }
    tx.commit().await?;
    Ok(gone.is_some())
}

/// (all, unused) for a kind.
pub async fn question_counts(db: &PgPool, guild: i64, kind: &str) -> sqlx::Result<(i64, i64)> {
    sqlx::query_as("SELECT COUNT(*), COUNT(*) FILTER (WHERE NOT used) FROM questions WHERE guild_id = $1 AND kind = $2").bind(guild).bind(kind).fetch_one(db).await
}

/// A random question that wasn't used yet, now marked used; when all were used the bank starts over. `None` for an empty bank.
pub async fn pick_question(db: &PgPool, guild: i64, kind: &str) -> sqlx::Result<Option<Question>> {
    let mut tx = db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))").bind(format!("question:{guild}:{kind}")).execute(&mut *tx).await?;
    let pick = format!("SELECT {QCOLS} FROM questions WHERE guild_id = $1 AND kind = $2 AND NOT used ORDER BY random() LIMIT 1");
    let mut q: Option<Question> = sqlx::query_as(&pick).bind(guild).bind(kind).fetch_optional(&mut *tx).await?;
    if q.is_none() {
        sqlx::query("UPDATE questions SET used = FALSE WHERE guild_id = $1 AND kind = $2").bind(guild).bind(kind).execute(&mut *tx).await?;
        q = sqlx::query_as(&pick).bind(guild).bind(kind).fetch_optional(&mut *tx).await?;
    }
    if let Some(q) = &q {
        sqlx::query("UPDATE questions SET used = TRUE WHERE id = $1").bind(q.id).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(q)
}

// ---- Introductions ----

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct Intro {
    pub guild_id: i64,
    pub user_id: i64,
    pub channel_id: i64,
    pub message_id: i64,
}

pub async fn get_intro(db: &PgPool, guild: i64, user: i64) -> sqlx::Result<Option<Intro>> {
    sqlx::query_as("SELECT guild_id, user_id, channel_id, message_id FROM intros WHERE guild_id = $1 AND user_id = $2").bind(guild).bind(user).fetch_optional(db).await
}

pub async fn save_intro(db: &PgPool, guild: i64, user: i64, channel: i64, message: i64) -> sqlx::Result<()> {
    sqlx::query("INSERT INTO intros (guild_id, user_id, channel_id, message_id) VALUES ($1,$2,$3,$4) ON CONFLICT (guild_id, user_id) DO UPDATE SET channel_id = EXCLUDED.channel_id, message_id = EXCLUDED.message_id")
        .bind(guild)
        .bind(user)
        .bind(channel)
        .bind(message)
        .execute(db)
        .await?;
    Ok(())
}

pub async fn delete_intro(db: &PgPool, guild: i64, user: i64) -> sqlx::Result<Option<Intro>> {
    sqlx::query_as("DELETE FROM intros WHERE guild_id = $1 AND user_id = $2 RETURNING guild_id, user_id, channel_id, message_id").bind(guild).bind(user).fetch_optional(db).await
}

// ---- Starboard ----

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct StarPost {
    pub guild_id: i64,
    pub source_message_id: i64,
    pub source_channel_id: i64,
    pub author_id: i64,
    pub star_message_id: Option<i64>,
    pub stars: i32,
}

const SCOLS: &str = "guild_id, source_message_id, source_channel_id, author_id, star_message_id, stars";

pub async fn get_star(db: &PgPool, source: i64) -> sqlx::Result<Option<StarPost>> {
    sqlx::query_as(&format!("SELECT {SCOLS} FROM star_posts WHERE source_message_id = $1")).bind(source).fetch_optional(db).await
}

/// Claims the right to post a message to the starboard; true for exactly one caller.
pub async fn claim_star(db: &PgPool, guild: i64, source: i64, channel: i64, author: i64) -> sqlx::Result<bool> {
    Ok(sqlx::query("INSERT INTO star_posts (guild_id, source_message_id, source_channel_id, author_id) VALUES ($1,$2,$3,$4) ON CONFLICT DO NOTHING").bind(guild).bind(source).bind(channel).bind(author).execute(db).await?.rows_affected() > 0)
}

pub async fn set_star_message(db: &PgPool, source: i64, star_message: Option<i64>, stars: i32) -> sqlx::Result<()> {
    sqlx::query("UPDATE star_posts SET star_message_id = $2, stars = $3 WHERE source_message_id = $1").bind(source).bind(star_message).bind(stars).execute(db).await?;
    Ok(())
}

pub async fn delete_star(db: &PgPool, source: i64) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM star_posts WHERE source_message_id = $1").bind(source).execute(db).await?;
    Ok(())
}

// ---- Mail list ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Subscribed {
    Added,
    Already,
    Full,
}

pub async fn subscribe(db: &PgPool, guild: i64, user: i64, max: i64) -> sqlx::Result<Subscribed> {
    let mut tx = db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))").bind(format!("mail:{guild}")).execute(&mut *tx).await?;
    let has: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM mail_subs WHERE guild_id = $1 AND user_id = $2)").bind(guild).bind(user).fetch_one(&mut *tx).await?;
    if has {
        return Ok(Subscribed::Already);
    }
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM mail_subs WHERE guild_id = $1").bind(guild).fetch_one(&mut *tx).await?;
    if n >= max {
        return Ok(Subscribed::Full);
    }
    sqlx::query("INSERT INTO mail_subs (guild_id, user_id) VALUES ($1,$2)").bind(guild).bind(user).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(Subscribed::Added)
}

pub async fn unsubscribe(db: &PgPool, guild: i64, user: i64) -> sqlx::Result<bool> {
    Ok(sqlx::query("DELETE FROM mail_subs WHERE guild_id = $1 AND user_id = $2").bind(guild).bind(user).execute(db).await?.rows_affected() > 0)
}

pub async fn subscribers(db: &PgPool, guild: i64) -> sqlx::Result<Vec<i64>> {
    sqlx::query_scalar("SELECT user_id FROM mail_subs WHERE guild_id = $1 ORDER BY user_id").bind(guild).fetch_all(db).await
}
