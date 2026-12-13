//! Scheduling data: settings, auto messages, reminders, birthdays and polls.

use crate::changes::{channels, diff, record, Audited, ChangeBy};
use chrono::{DateTime, NaiveDate, Utc};
use sqlx::PgPool;

// ---- Settings ----

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct ScheduleSettings {
    pub guild_id: i64,
    pub utc_offset_mins: i32,
    pub quiet_enabled: bool,
    /// Minutes after midnight, server time.
    pub quiet_start: i32,
    pub quiet_end: i32,
    pub birthday_enabled: bool,
    pub birthday_channel: Option<i64>,
    pub birthday_role: Option<i64>,
    pub birthday_hour: i32,
    pub birthday_text: String,
}

const SET_COLS: &str = "guild_id, utc_offset_mins, quiet_enabled, quiet_start, quiet_end, birthday_enabled, birthday_channel, birthday_role, birthday_hour, birthday_text";

fn hhmm(m: i32) -> String {
    format!("{:02}:{:02}", m / 60, m % 60)
}

impl Audited for ScheduleSettings {
    const AREA: &'static str = "Scheduling";
    fn fields(&self) -> Vec<(&'static str, String)> {
        vec![
            ("utc_offset_mins", self.utc_offset_mins.to_string()),
            ("quiet_enabled", self.quiet_enabled.to_string()),
            ("quiet_start", hhmm(self.quiet_start)),
            ("quiet_end", hhmm(self.quiet_end)),
            ("birthday_enabled", self.birthday_enabled.to_string()),
            ("birthday_channel", self.birthday_channel.map_or("—".into(), |c| channels(&[c]))),
            ("birthday_role", self.birthday_role.map_or("—".into(), |r| crate::changes::roles(&[r]))),
            ("birthday_hour", self.birthday_hour.to_string()),
            ("birthday_text", self.birthday_text.clone()),
        ]
    }
}

pub async fn settings(db: &PgPool, guild: i64) -> sqlx::Result<ScheduleSettings> {
    sqlx::query("INSERT INTO schedule_settings (guild_id) VALUES ($1) ON CONFLICT DO NOTHING").bind(guild).execute(db).await?;
    sqlx::query_as(&format!("SELECT {SET_COLS} FROM schedule_settings WHERE guild_id = $1")).bind(guild).fetch_one(db).await
}

pub async fn save_settings(db: &PgPool, s: &ScheduleSettings, by: &ChangeBy) -> sqlx::Result<()> {
    settings(db, s.guild_id).await?;
    let mut tx = db.begin().await?;
    let old: ScheduleSettings = sqlx::query_as(&format!("SELECT {SET_COLS} FROM schedule_settings WHERE guild_id = $1 FOR UPDATE")).bind(s.guild_id).fetch_one(&mut *tx).await?;
    sqlx::query(
        "UPDATE schedule_settings SET utc_offset_mins=$2, quiet_enabled=$3, quiet_start=$4, quiet_end=$5, birthday_enabled=$6, birthday_channel=$7, birthday_role=$8, birthday_hour=$9, birthday_text=$10 WHERE guild_id=$1",
    )
    .bind(s.guild_id)
    .bind(s.utc_offset_mins)
    .bind(s.quiet_enabled)
    .bind(s.quiet_start)
    .bind(s.quiet_end)
    .bind(s.birthday_enabled)
    .bind(s.birthday_channel)
    .bind(s.birthday_role)
    .bind(s.birthday_hour)
    .bind(&s.birthday_text)
    .execute(&mut *tx)
    .await?;
    record(&mut tx, s.guild_id, by, ScheduleSettings::AREA, &diff(&old, s)).await?;
    tx.commit().await
}

// ---- Auto messages ----

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct AutoMessage {
    pub id: i64,
    pub guild_id: i64,
    pub name: String,
    pub channel_id: i64,
    pub text: String,
    pub embed: bool,
    pub title: String,
    /// Set for "every N minutes".
    pub every_mins: Option<i32>,
    /// Set for "daily at": minutes after midnight, server time.
    pub daily_at: Option<i32>,
    pub delete_previous: bool,
    pub quiet: bool,
    pub enabled: bool,
    pub next_run: DateTime<Utc>,
    pub last_message_id: Option<i64>,
}

const AUTO_COLS: &str = "id, guild_id, name, channel_id, text, embed, title, every_mins, daily_at, delete_previous, quiet, enabled, next_run, last_message_id";

impl Audited for AutoMessage {
    const AREA: &'static str = "Auto messages";
    fn fields(&self) -> Vec<(&'static str, String)> {
        vec![
            ("name", self.name.clone()),
            ("channel", channels(&[self.channel_id])),
            ("text", self.text.clone()),
            ("embed", self.embed.to_string()),
            ("title", self.title.clone()),
            ("every_mins", self.every_mins.map_or("—".into(), |m| m.to_string())),
            ("daily_at", self.daily_at.map_or("—".into(), hhmm)),
            ("delete_previous", self.delete_previous.to_string()),
            ("quiet", self.quiet.to_string()),
            ("enabled", self.enabled.to_string()),
        ]
    }
}

pub async fn auto_messages(db: &PgPool, guild: i64) -> sqlx::Result<Vec<AutoMessage>> {
    sqlx::query_as(&format!("SELECT {AUTO_COLS} FROM auto_messages WHERE guild_id = $1 ORDER BY id")).bind(guild).fetch_all(db).await
}

pub async fn get_auto(db: &PgPool, guild: i64, id: i64) -> sqlx::Result<Option<AutoMessage>> {
    sqlx::query_as(&format!("SELECT {AUTO_COLS} FROM auto_messages WHERE guild_id = $1 AND id = $2")).bind(guild).bind(id).fetch_optional(db).await
}

pub async fn auto_by_name(db: &PgPool, guild: i64, name: &str) -> sqlx::Result<Option<AutoMessage>> {
    sqlx::query_as(&format!("SELECT {AUTO_COLS} FROM auto_messages WHERE guild_id = $1 AND name = $2")).bind(guild).bind(name).fetch_optional(db).await
}

/// Inserts (`id == 0`) or updates (an unknown id is an error). Returns the id.
pub async fn save_auto(db: &PgPool, a: &AutoMessage, by: &ChangeBy) -> sqlx::Result<i64> {
    let mut tx = db.begin().await?;
    let old: Option<AutoMessage> = if a.id == 0 { None } else { sqlx::query_as(&format!("SELECT {AUTO_COLS} FROM auto_messages WHERE id = $1 AND guild_id = $2 FOR UPDATE")).bind(a.id).bind(a.guild_id).fetch_optional(&mut *tx).await? };
    if a.id != 0 && old.is_none() {
        return Err(sqlx::Error::RowNotFound);
    }
    let id = match &old {
        Some(o) => {
            sqlx::query("UPDATE auto_messages SET name=$2, channel_id=$3, text=$4, embed=$5, title=$6, every_mins=$7, daily_at=$8, delete_previous=$9, quiet=$10, enabled=$11, next_run=$12 WHERE id=$1")
                .bind(o.id)
                .bind(&a.name)
                .bind(a.channel_id)
                .bind(&a.text)
                .bind(a.embed)
                .bind(&a.title)
                .bind(a.every_mins)
                .bind(a.daily_at)
                .bind(a.delete_previous)
                .bind(a.quiet)
                .bind(a.enabled)
                .bind(a.next_run)
                .execute(&mut *tx)
                .await?;
            o.id
        }
        None => {
            sqlx::query_scalar("INSERT INTO auto_messages (guild_id, name, channel_id, text, embed, title, every_mins, daily_at, delete_previous, quiet, enabled, next_run) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12) RETURNING id")
                .bind(a.guild_id)
                .bind(&a.name)
                .bind(a.channel_id)
                .bind(&a.text)
                .bind(a.embed)
                .bind(&a.title)
                .bind(a.every_mins)
                .bind(a.daily_at)
                .bind(a.delete_previous)
                .bind(a.quiet)
                .bind(a.enabled)
                .bind(a.next_run)
                .fetch_one(&mut *tx)
                .await?
        }
    };
    let rows = match &old {
        Some(o) => diff(o, a),
        None => vec![("auto message", "—".to_string(), a.name.clone())],
    };
    record(&mut tx, a.guild_id, by, AutoMessage::AREA, &rows).await?;
    tx.commit().await?;
    Ok(id)
}

pub async fn delete_auto(db: &PgPool, guild: i64, id: i64, by: &ChangeBy) -> sqlx::Result<Option<AutoMessage>> {
    let mut tx = db.begin().await?;
    let old: Option<AutoMessage> = sqlx::query_as(&format!("DELETE FROM auto_messages WHERE id = $1 AND guild_id = $2 RETURNING {AUTO_COLS}")).bind(id).bind(guild).fetch_optional(&mut *tx).await?;
    if let Some(o) = &old {
        record(&mut tx, guild, by, AutoMessage::AREA, &[("auto message", o.name.clone(), "—".into())]).await?;
    }
    tx.commit().await?;
    Ok(old)
}

pub async fn set_auto_last_message(db: &PgPool, id: i64, message: Option<i64>) -> sqlx::Result<()> {
    sqlx::query("UPDATE auto_messages SET last_message_id = $2 WHERE id = $1").bind(id).bind(message).execute(db).await?;
    Ok(())
}

/// Due auto messages, each moved to its next run before it is returned, so a restart or an overlapping
/// tick can't send one twice. `next` returns the new run time, or `None` to leave the message due (held).
pub async fn claim_due_autos(db: &PgPool, now: DateTime<Utc>, mut next: impl FnMut(&AutoMessage) -> Option<DateTime<Utc>>) -> sqlx::Result<Vec<AutoMessage>> {
    let mut tx = db.begin().await?;
    let due: Vec<AutoMessage> = sqlx::query_as(&format!("SELECT {AUTO_COLS} FROM auto_messages WHERE enabled AND next_run <= $1 ORDER BY next_run LIMIT 50 FOR UPDATE SKIP LOCKED")).bind(now).fetch_all(&mut *tx).await?;
    let mut claimed = vec![];
    for a in due {
        if let Some(n) = next(&a) {
            sqlx::query("UPDATE auto_messages SET next_run = $2 WHERE id = $1").bind(a.id).bind(n).execute(&mut *tx).await?;
            claimed.push(a);
        }
    }
    tx.commit().await?;
    Ok(claimed)
}

// ---- Reminders ----

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct Reminder {
    pub id: i64,
    pub guild_id: i64,
    pub user_id: i64,
    pub channel_id: i64,
    pub text: String,
    pub due_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
}

const REM_COLS: &str = "id, guild_id, user_id, channel_id, text, due_at, created_at";

pub async fn add_reminder(db: &PgPool, guild: i64, user: i64, channel: i64, text: &str, due: DateTime<Utc>) -> sqlx::Result<i64> {
    sqlx::query_scalar("INSERT INTO reminders (guild_id, user_id, channel_id, text, due_at) VALUES ($1,$2,$3,$4,$5) RETURNING id").bind(guild).bind(user).bind(channel).bind(text).bind(due).fetch_one(db).await
}

pub async fn reminders_of(db: &PgPool, guild: i64, user: i64) -> sqlx::Result<Vec<Reminder>> {
    sqlx::query_as(&format!("SELECT {REM_COLS} FROM reminders WHERE guild_id = $1 AND user_id = $2 AND NOT done ORDER BY due_at")).bind(guild).bind(user).fetch_all(db).await
}

pub async fn cancel_reminder(db: &PgPool, guild: i64, user: i64, id: i64) -> sqlx::Result<bool> {
    Ok(sqlx::query("UPDATE reminders SET done = true WHERE id = $1 AND guild_id = $2 AND user_id = $3 AND NOT done").bind(id).bind(guild).bind(user).execute(db).await?.rows_affected() > 0)
}

/// Due reminders, marked done as they are taken (a failed delivery is logged, not retried forever).
pub async fn claim_due_reminders(db: &PgPool, now: DateTime<Utc>) -> sqlx::Result<Vec<Reminder>> {
    sqlx::query_as(&format!(
        "UPDATE reminders SET done = true WHERE id IN (SELECT id FROM reminders WHERE NOT done AND due_at <= $1 ORDER BY due_at LIMIT 50 FOR UPDATE SKIP LOCKED) RETURNING {REM_COLS}"
    ))
    .bind(now)
    .fetch_all(db)
    .await
}

pub async fn prune_reminders(db: &PgPool) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM reminders WHERE done AND due_at < now() - interval '7 days'").execute(db).await?;
    Ok(())
}

// ---- Birthdays ----

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct Birthday {
    pub guild_id: i64,
    pub user_id: i64,
    pub month: i16,
    pub day: i16,
    pub announced_year: Option<i32>,
    pub role_given_on: Option<NaiveDate>,
}

const BDAY_COLS: &str = "guild_id, user_id, month, day, announced_year, role_given_on";

/// Sets (or changes) a member's birthday. This year's announcement is never re-armed, so a member can't repeat it.
pub async fn set_birthday(db: &PgPool, guild: i64, user: i64, month: i16, day: i16) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO birthdays (guild_id, user_id, month, day) VALUES ($1,$2,$3,$4) \
         ON CONFLICT (guild_id, user_id) DO UPDATE SET month = EXCLUDED.month, day = EXCLUDED.day",
    )
    .bind(guild)
    .bind(user)
    .bind(month)
    .bind(day)
    .execute(db)
    .await?;
    Ok(())
}

pub async fn remove_birthday(db: &PgPool, guild: i64, user: i64) -> sqlx::Result<bool> {
    Ok(sqlx::query("DELETE FROM birthdays WHERE guild_id = $1 AND user_id = $2").bind(guild).bind(user).execute(db).await?.rows_affected() > 0)
}

pub async fn birthdays(db: &PgPool, guild: i64) -> sqlx::Result<Vec<Birthday>> {
    sqlx::query_as(&format!("SELECT {BDAY_COLS} FROM birthdays WHERE guild_id = $1 ORDER BY month, day, user_id")).bind(guild).fetch_all(db).await
}

pub async fn get_birthday(db: &PgPool, guild: i64, user: i64) -> sqlx::Result<Option<Birthday>> {
    sqlx::query_as(&format!("SELECT {BDAY_COLS} FROM birthdays WHERE guild_id = $1 AND user_id = $2")).bind(guild).bind(user).fetch_optional(db).await
}

pub async fn mark_announced(db: &PgPool, guild: i64, user: i64, year: i32) -> sqlx::Result<()> {
    sqlx::query("UPDATE birthdays SET announced_year = $3 WHERE guild_id = $1 AND user_id = $2").bind(guild).bind(user).bind(year).execute(db).await?;
    Ok(())
}

/// Marks this year's announcement as taken. False when it already was (another tick got there first).
pub async fn claim_birthday(db: &PgPool, guild: i64, user: i64, year: i32) -> sqlx::Result<bool> {
    Ok(sqlx::query("UPDATE birthdays SET announced_year = $3 WHERE guild_id = $1 AND user_id = $2 AND announced_year IS DISTINCT FROM $3")
        .bind(guild)
        .bind(user)
        .bind(year)
        .execute(db)
        .await?
        .rows_affected()
        > 0)
}

pub async fn set_role_given(db: &PgPool, guild: i64, user: i64, on: Option<NaiveDate>) -> sqlx::Result<()> {
    sqlx::query("UPDATE birthdays SET role_given_on = $3 WHERE guild_id = $1 AND user_id = $2").bind(guild).bind(user).bind(on).execute(db).await?;
    Ok(())
}

// ---- Polls ----

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct Poll {
    pub id: i64,
    pub guild_id: i64,
    pub channel_id: i64,
    pub message_id: Option<i64>,
    pub question: String,
    pub options: Vec<String>,
    /// `single`, `multiple` or `ranked`.
    pub kind: String,
    pub anonymous: bool,
    pub ends_at: Option<DateTime<Utc>>,
    pub ended: bool,
    pub created_by: i64,
}

const POLL_COLS: &str = "id, guild_id, channel_id, message_id, question, options, kind, anonymous, ends_at, ended, created_by";

pub async fn create_poll(db: &PgPool, p: &Poll, by: &ChangeBy) -> sqlx::Result<i64> {
    let mut tx = db.begin().await?;
    let id: i64 = sqlx::query_scalar("INSERT INTO polls (guild_id, channel_id, question, options, kind, anonymous, ends_at, created_by) VALUES ($1,$2,$3,$4,$5,$6,$7,$8) RETURNING id")
        .bind(p.guild_id)
        .bind(p.channel_id)
        .bind(&p.question)
        .bind(&p.options)
        .bind(&p.kind)
        .bind(p.anonymous)
        .bind(p.ends_at)
        .bind(p.created_by)
        .fetch_one(&mut *tx)
        .await?;
    record(&mut tx, p.guild_id, by, "Polls", &[("poll", "—".to_string(), p.question.clone())]).await?;
    tx.commit().await?;
    Ok(id)
}

pub async fn get_poll(db: &PgPool, id: i64) -> sqlx::Result<Option<Poll>> {
    sqlx::query_as(&format!("SELECT {POLL_COLS} FROM polls WHERE id = $1")).bind(id).fetch_optional(db).await
}

pub async fn open_polls(db: &PgPool, guild: i64) -> sqlx::Result<Vec<Poll>> {
    sqlx::query_as(&format!("SELECT {POLL_COLS} FROM polls WHERE guild_id = $1 AND NOT ended ORDER BY id")).bind(guild).fetch_all(db).await
}

pub async fn set_poll_message(db: &PgPool, id: i64, message: i64) -> sqlx::Result<()> {
    sqlx::query("UPDATE polls SET message_id = $2 WHERE id = $1").bind(id).bind(message).execute(db).await?;
    Ok(())
}

/// Ends a poll that is still open and returns it, or `None`.
pub async fn end_poll(db: &PgPool, guild: i64, id: i64, by: Option<&ChangeBy>) -> sqlx::Result<Option<Poll>> {
    let mut tx = db.begin().await?;
    let p: Option<Poll> = sqlx::query_as(&format!("UPDATE polls SET ended = true WHERE id = $1 AND guild_id = $2 AND NOT ended RETURNING {POLL_COLS}")).bind(id).bind(guild).fetch_optional(&mut *tx).await?;
    if let (Some(p), Some(by)) = (&p, by) {
        record(&mut tx, guild, by, "Polls", &[("poll ended", p.question.clone(), "ended".into())]).await?;
    }
    tx.commit().await?;
    Ok(p)
}

/// Polls whose time is up, marked ended as they are taken.
pub async fn claim_ended_polls(db: &PgPool, now: DateTime<Utc>) -> sqlx::Result<Vec<Poll>> {
    sqlx::query_as(&format!("UPDATE polls SET ended = true WHERE id IN (SELECT id FROM polls WHERE NOT ended AND ends_at <= $1 FOR UPDATE SKIP LOCKED) RETURNING {POLL_COLS}")).bind(now).fetch_all(db).await
}

pub async fn vote_of(db: &PgPool, poll: i64, user: i64) -> sqlx::Result<Vec<i32>> {
    Ok(sqlx::query_scalar("SELECT choices FROM poll_votes WHERE poll_id = $1 AND user_id = $2").bind(poll).bind(user).fetch_optional(db).await?.unwrap_or_default())
}

/// Stores a member's choices (empty clears them) while the poll is open. False when the poll has ended.
pub async fn set_vote(db: &PgPool, poll: i64, user: i64, choices: &[i32]) -> sqlx::Result<bool> {
    if choices.is_empty() {
        sqlx::query("DELETE FROM poll_votes WHERE poll_id = $1 AND user_id = $2 AND EXISTS (SELECT 1 FROM polls WHERE id = $1 AND NOT ended AND (ends_at IS NULL OR ends_at > now()))").bind(poll).bind(user).execute(db).await?;
        return Ok(sqlx::query_scalar("SELECT NOT ended AND (ends_at IS NULL OR ends_at > now()) FROM polls WHERE id = $1").bind(poll).fetch_optional(db).await?.unwrap_or(false));
    }
    Ok(sqlx::query(
        "INSERT INTO poll_votes (poll_id, user_id, choices) SELECT $1, $2, $3 WHERE EXISTS (SELECT 1 FROM polls WHERE id = $1 AND NOT ended AND (ends_at IS NULL OR ends_at > now())) \
         ON CONFLICT (poll_id, user_id) DO UPDATE SET choices = EXCLUDED.choices",
    )
    .bind(poll)
    .bind(user)
    .bind(choices)
    .execute(db)
    .await?
    .rows_affected()
        > 0)
}

/// Reads the member's choices, lets `f` compute the new ones and stores them, all under one lock, so two quick presses can't lose a toggle.
/// `None` when the poll is closed.
pub async fn vote_with(db: &PgPool, poll: i64, user: i64, f: impl FnOnce(&[i32]) -> Vec<i32>) -> sqlx::Result<Option<Vec<i32>>> {
    let mut tx = db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))").bind(format!("poll:{poll}:{user}")).execute(&mut *tx).await?;
    let open: Option<bool> = sqlx::query_scalar("SELECT NOT ended AND (ends_at IS NULL OR ends_at > now()) FROM polls WHERE id = $1").bind(poll).fetch_optional(&mut *tx).await?;
    if open != Some(true) {
        return Ok(None);
    }
    let cur: Vec<i32> = sqlx::query_scalar("SELECT choices FROM poll_votes WHERE poll_id = $1 AND user_id = $2").bind(poll).bind(user).fetch_optional(&mut *tx).await?.unwrap_or_default();
    let next = f(&cur);
    if next.is_empty() {
        sqlx::query("DELETE FROM poll_votes WHERE poll_id = $1 AND user_id = $2").bind(poll).bind(user).execute(&mut *tx).await?;
    } else {
        sqlx::query("INSERT INTO poll_votes (poll_id, user_id, choices) VALUES ($1, $2, $3) ON CONFLICT (poll_id, user_id) DO UPDATE SET choices = EXCLUDED.choices").bind(poll).bind(user).bind(&next).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(Some(next))
}

pub async fn set_next_run(db: &PgPool, id: i64, at: DateTime<Utc>) -> sqlx::Result<()> {
    sqlx::query("UPDATE auto_messages SET next_run = $2 WHERE id = $1").bind(id).bind(at).execute(db).await?;
    Ok(())
}

pub async fn all_votes(db: &PgPool, poll: i64) -> sqlx::Result<Vec<(i64, Vec<i32>)>> {
    sqlx::query_as("SELECT user_id, choices FROM poll_votes WHERE poll_id = $1 ORDER BY user_id").bind(poll).fetch_all(db).await
}

pub async fn prune_polls(db: &PgPool) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM polls WHERE ended AND (ends_at IS NULL OR ends_at < now() - interval '30 days') AND id NOT IN (SELECT id FROM polls ORDER BY id DESC LIMIT 200)").execute(db).await?;
    Ok(())
}
