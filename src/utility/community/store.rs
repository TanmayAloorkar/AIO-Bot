//! Community data: settings, suggestions, forms, tickets, lists and AFK.

use crate::changes::{channels, diff, record, roles, Audited, ChangeBy};
use chrono::{DateTime, Utc};
use sqlx::PgPool;

// ---- Settings ----

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct CommunitySettings {
    pub guild_id: i64,
    pub suggestions_enabled: bool,
    pub suggestions_channel: Option<i64>,
    pub tickets_enabled: bool,
    pub tickets_category: Option<i64>,
    pub tickets_log_channel: Option<i64>,
    pub tickets_staff_roles: Vec<i64>,
    pub tickets_max_open: i32,
    pub afk_enabled: bool,
}

const SET_COLS: &str = "guild_id, suggestions_enabled, suggestions_channel, tickets_enabled, tickets_category, tickets_log_channel, tickets_staff_roles, tickets_max_open, afk_enabled";

impl Audited for CommunitySettings {
    const AREA: &'static str = "Community";
    fn fields(&self) -> Vec<(&'static str, String)> {
        let ch = |c: Option<i64>| c.map_or("—".to_string(), |c| channels(&[c]));
        vec![
            ("suggestions_enabled", self.suggestions_enabled.to_string()),
            ("suggestions_channel", ch(self.suggestions_channel)),
            ("tickets_enabled", self.tickets_enabled.to_string()),
            ("tickets_category", ch(self.tickets_category)),
            ("tickets_log_channel", ch(self.tickets_log_channel)),
            ("tickets_staff_roles", roles(&self.tickets_staff_roles)),
            ("tickets_max_open", self.tickets_max_open.to_string()),
            ("afk_enabled", self.afk_enabled.to_string()),
        ]
    }
}

pub async fn settings(db: &PgPool, guild: i64) -> sqlx::Result<CommunitySettings> {
    sqlx::query("INSERT INTO community_settings (guild_id) VALUES ($1) ON CONFLICT DO NOTHING").bind(guild).execute(db).await?;
    sqlx::query_as(&format!("SELECT {SET_COLS} FROM community_settings WHERE guild_id = $1")).bind(guild).fetch_one(db).await
}

pub async fn save_settings(db: &PgPool, s: &CommunitySettings, by: &ChangeBy) -> sqlx::Result<()> {
    settings(db, s.guild_id).await?;
    let mut tx = db.begin().await?;
    let old: CommunitySettings = sqlx::query_as(&format!("SELECT {SET_COLS} FROM community_settings WHERE guild_id = $1 FOR UPDATE")).bind(s.guild_id).fetch_one(&mut *tx).await?;
    sqlx::query(
        "UPDATE community_settings SET suggestions_enabled=$2, suggestions_channel=$3, tickets_enabled=$4, tickets_category=$5, tickets_log_channel=$6, tickets_staff_roles=$7, tickets_max_open=$8, afk_enabled=$9 WHERE guild_id=$1",
    )
    .bind(s.guild_id)
    .bind(s.suggestions_enabled)
    .bind(s.suggestions_channel)
    .bind(s.tickets_enabled)
    .bind(s.tickets_category)
    .bind(s.tickets_log_channel)
    .bind(&s.tickets_staff_roles)
    .bind(s.tickets_max_open)
    .bind(s.afk_enabled)
    .execute(&mut *tx)
    .await?;
    record(&mut tx, s.guild_id, by, CommunitySettings::AREA, &diff(&old, s)).await?;
    tx.commit().await
}

// ---- Suggestions ----

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct Suggestion {
    pub id: i64,
    pub guild_id: i64,
    pub channel_id: i64,
    pub message_id: Option<i64>,
    pub user_id: i64,
    pub text: String,
    /// `open`, `considered`, `approved` or `denied`.
    pub status: String,
    pub reason: String,
    pub decided_by: Option<i64>,
    pub created_at: DateTime<Utc>,
}

const SUG_COLS: &str = "id, guild_id, channel_id, message_id, user_id, text, status, reason, decided_by, created_at";

pub async fn create_suggestion(db: &PgPool, guild: i64, channel: i64, user: i64, text: &str) -> sqlx::Result<i64> {
    sqlx::query_scalar("INSERT INTO suggestions (guild_id, channel_id, user_id, text) VALUES ($1,$2,$3,$4) RETURNING id").bind(guild).bind(channel).bind(user).bind(text).fetch_one(db).await
}

/// Creates a suggestion unless the member already has `max` undecided ones; atomic per member.
pub async fn create_suggestion_limited(db: &PgPool, guild: i64, channel: i64, user: i64, text: &str, max: i64) -> sqlx::Result<Option<i64>> {
    let mut tx = db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))").bind(format!("sug-new:{guild}:{user}")).execute(&mut *tx).await?;
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM suggestions WHERE guild_id = $1 AND user_id = $2 AND status IN ('open', 'considered')").bind(guild).bind(user).fetch_one(&mut *tx).await?;
    if n >= max {
        return Ok(None);
    }
    let id = sqlx::query_scalar("INSERT INTO suggestions (guild_id, channel_id, user_id, text) VALUES ($1,$2,$3,$4) RETURNING id").bind(guild).bind(channel).bind(user).bind(text).fetch_one(&mut *tx).await?;
    tx.commit().await?;
    Ok(Some(id))
}

pub async fn set_suggestion_message(db: &PgPool, id: i64, message: i64) -> sqlx::Result<()> {
    sqlx::query("UPDATE suggestions SET message_id = $2 WHERE id = $1").bind(id).bind(message).execute(db).await?;
    Ok(())
}

pub async fn delete_suggestion(db: &PgPool, id: i64) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM suggestions WHERE id = $1").bind(id).execute(db).await?;
    Ok(())
}

pub async fn get_suggestion(db: &PgPool, id: i64) -> sqlx::Result<Option<Suggestion>> {
    sqlx::query_as(&format!("SELECT {SUG_COLS} FROM suggestions WHERE id = $1")).bind(id).fetch_optional(db).await
}

/// Suggestions not decided yet (open or under consideration) by one member.
pub async fn undecided_count(db: &PgPool, guild: i64, user: i64) -> sqlx::Result<i64> {
    sqlx::query_scalar("SELECT COUNT(*) FROM suggestions WHERE guild_id = $1 AND user_id = $2 AND status IN ('open', 'considered')").bind(guild).bind(user).fetch_one(db).await
}

pub async fn recent_suggestions(db: &PgPool, guild: i64, limit: i64) -> sqlx::Result<Vec<Suggestion>> {
    sqlx::query_as(&format!("SELECT {SUG_COLS} FROM suggestions WHERE guild_id = $1 ORDER BY id DESC LIMIT $2")).bind(guild).bind(limit).fetch_all(db).await
}

/// Sets a status while the suggestion is open or considered (a decided one is final). Returns it, or `None`.
pub async fn decide_suggestion(db: &PgPool, guild: i64, id: i64, status: &str, reason: &str, by: i64) -> sqlx::Result<Option<Suggestion>> {
    sqlx::query_as(&format!(
        "UPDATE suggestions SET status = $3, reason = $4, decided_by = $5 WHERE id = $1 AND guild_id = $2 AND status IN ('open', 'considered') RETURNING {SUG_COLS}"
    ))
    .bind(id)
    .bind(guild)
    .bind(status)
    .bind(reason)
    .bind(by)
    .fetch_optional(db)
    .await
}

pub async fn suggestion_counts(db: &PgPool, id: i64) -> sqlx::Result<(i64, i64)> {
    let r: (Option<i64>, Option<i64>) = sqlx::query_as("SELECT COUNT(*) FILTER (WHERE vote = 1), COUNT(*) FILTER (WHERE vote = -1) FROM suggestion_votes WHERE suggestion_id = $1").bind(id).fetch_one(db).await?;
    Ok((r.0.unwrap_or(0), r.1.unwrap_or(0)))
}

/// One vote per member: the same vote again withdraws it, the other switches it. `None` once the suggestion is decided.
pub async fn vote(db: &PgPool, id: i64, user: i64, vote: i16) -> sqlx::Result<Option<(i64, i64)>> {
    let mut tx = db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))").bind(format!("sug:{id}:{user}")).execute(&mut *tx).await?;
    let open: Option<bool> = sqlx::query_scalar("SELECT status IN ('open', 'considered') FROM suggestions WHERE id = $1 FOR SHARE").bind(id).fetch_optional(&mut *tx).await?;
    if open != Some(true) {
        return Ok(None);
    }
    let cur: Option<i16> = sqlx::query_scalar("SELECT vote FROM suggestion_votes WHERE suggestion_id = $1 AND user_id = $2").bind(id).bind(user).fetch_optional(&mut *tx).await?;
    if cur == Some(vote) {
        sqlx::query("DELETE FROM suggestion_votes WHERE suggestion_id = $1 AND user_id = $2").bind(id).bind(user).execute(&mut *tx).await?;
    } else {
        sqlx::query("INSERT INTO suggestion_votes (suggestion_id, user_id, vote) VALUES ($1,$2,$3) ON CONFLICT (suggestion_id, user_id) DO UPDATE SET vote = EXCLUDED.vote").bind(id).bind(user).bind(vote).execute(&mut *tx).await?;
    }
    let r: (Option<i64>, Option<i64>) = sqlx::query_as("SELECT COUNT(*) FILTER (WHERE vote = 1), COUNT(*) FILTER (WHERE vote = -1) FROM suggestion_votes WHERE suggestion_id = $1").bind(id).fetch_one(&mut *tx).await?;
    tx.commit().await?;
    Ok(Some((r.0.unwrap_or(0), r.1.unwrap_or(0))))
}

// ---- Forms ----

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct Form {
    pub id: i64,
    pub guild_id: i64,
    pub name: String,
    pub title: String,
    pub questions: Vec<String>,
    pub long_answer: Vec<bool>,
    pub channel_id: i64,
    pub once: bool,
    pub enabled: bool,
}

const FORM_COLS: &str = "id, guild_id, name, title, questions, long_answer, channel_id, once, enabled";
pub const MAX_ANSWERS_PER_FORM: i64 = 500;

impl Audited for Form {
    const AREA: &'static str = "Forms";
    fn fields(&self) -> Vec<(&'static str, String)> {
        vec![
            ("name", self.name.clone()),
            ("title", self.title.clone()),
            ("questions", self.questions.join(" | ")),
            ("channel", channels(&[self.channel_id])),
            ("once", self.once.to_string()),
            ("enabled", self.enabled.to_string()),
        ]
    }
}

pub async fn forms(db: &PgPool, guild: i64) -> sqlx::Result<Vec<Form>> {
    sqlx::query_as(&format!("SELECT {FORM_COLS} FROM forms WHERE guild_id = $1 ORDER BY id")).bind(guild).fetch_all(db).await
}

pub async fn get_form(db: &PgPool, id: i64) -> sqlx::Result<Option<Form>> {
    sqlx::query_as(&format!("SELECT {FORM_COLS} FROM forms WHERE id = $1")).bind(id).fetch_optional(db).await
}

pub async fn form_by_name(db: &PgPool, guild: i64, name: &str) -> sqlx::Result<Option<Form>> {
    sqlx::query_as(&format!("SELECT {FORM_COLS} FROM forms WHERE guild_id = $1 AND name = $2")).bind(guild).bind(name).fetch_optional(db).await
}

/// Inserts (`id == 0`) or updates; an unknown id is an error. Returns the id.
pub async fn save_form(db: &PgPool, f: &Form, by: &ChangeBy) -> sqlx::Result<i64> {
    let mut tx = db.begin().await?;
    let old: Option<Form> = if f.id == 0 { None } else { sqlx::query_as(&format!("SELECT {FORM_COLS} FROM forms WHERE id = $1 AND guild_id = $2 FOR UPDATE")).bind(f.id).bind(f.guild_id).fetch_optional(&mut *tx).await? };
    if f.id != 0 && old.is_none() {
        return Err(sqlx::Error::RowNotFound);
    }
    let id = match &old {
        Some(o) => {
            sqlx::query("UPDATE forms SET name=$2, title=$3, questions=$4, long_answer=$5, channel_id=$6, once=$7, enabled=$8 WHERE id=$1")
                .bind(o.id)
                .bind(&f.name)
                .bind(&f.title)
                .bind(&f.questions)
                .bind(&f.long_answer)
                .bind(f.channel_id)
                .bind(f.once)
                .bind(f.enabled)
                .execute(&mut *tx)
                .await?;
            o.id
        }
        None => {
            sqlx::query_scalar("INSERT INTO forms (guild_id, name, title, questions, long_answer, channel_id, once, enabled) VALUES ($1,$2,$3,$4,$5,$6,$7,$8) RETURNING id")
                .bind(f.guild_id)
                .bind(&f.name)
                .bind(&f.title)
                .bind(&f.questions)
                .bind(&f.long_answer)
                .bind(f.channel_id)
                .bind(f.once)
                .bind(f.enabled)
                .fetch_one(&mut *tx)
                .await?
        }
    };
    let rows = match &old {
        Some(o) => diff(o, f),
        None => vec![("form", "—".to_string(), f.name.clone())],
    };
    record(&mut tx, f.guild_id, by, Form::AREA, &rows).await?;
    tx.commit().await?;
    Ok(id)
}

pub async fn delete_form(db: &PgPool, guild: i64, id: i64, by: &ChangeBy) -> sqlx::Result<Option<Form>> {
    let mut tx = db.begin().await?;
    let old: Option<Form> = sqlx::query_as(&format!("DELETE FROM forms WHERE id = $1 AND guild_id = $2 RETURNING {FORM_COLS}")).bind(id).bind(guild).fetch_optional(&mut *tx).await?;
    if let Some(o) = &old {
        record(&mut tx, guild, by, Form::AREA, &[("form", o.name.clone(), "—".into())]).await?;
    }
    tx.commit().await?;
    Ok(old)
}

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct FormResponse {
    pub id: i64,
    pub form_id: i64,
    pub user_id: i64,
    pub answers: Vec<String>,
    pub created_at: DateTime<Utc>,
}

/// Stores a response, keeping only the newest 500 per form. With `once`, a second response from the same member is refused (`false`).
pub async fn add_response(db: &PgPool, f: &Form, user: i64, answers: &[String]) -> sqlx::Result<bool> {
    let mut tx = db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))").bind(format!("form:{}:{user}", f.id)).execute(&mut *tx).await?;
    if f.once && sqlx::query_scalar::<_, bool>("SELECT EXISTS (SELECT 1 FROM form_responses WHERE form_id = $1 AND user_id = $2)").bind(f.id).bind(user).fetch_one(&mut *tx).await? {
        return Ok(false);
    }
    sqlx::query("INSERT INTO form_responses (form_id, user_id, answers) VALUES ($1,$2,$3)").bind(f.id).bind(user).bind(answers).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM form_responses WHERE form_id = $1 AND id NOT IN (SELECT id FROM form_responses WHERE form_id = $1 ORDER BY id DESC LIMIT $2)").bind(f.id).bind(MAX_ANSWERS_PER_FORM).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(true)
}

pub async fn responses(db: &PgPool, form: i64, limit: i64) -> sqlx::Result<Vec<FormResponse>> {
    sqlx::query_as("SELECT id, form_id, user_id, answers, created_at FROM form_responses WHERE form_id = $1 ORDER BY id DESC LIMIT $2").bind(form).bind(limit).fetch_all(db).await
}

pub async fn has_responded(db: &PgPool, form: i64, user: i64) -> sqlx::Result<bool> {
    sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM form_responses WHERE form_id = $1 AND user_id = $2)").bind(form).bind(user).fetch_one(db).await
}

pub async fn response_count(db: &PgPool, form: i64) -> sqlx::Result<i64> {
    sqlx::query_scalar("SELECT COUNT(*) FROM form_responses WHERE form_id = $1").bind(form).fetch_one(db).await
}

// ---- Tickets ----

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct Ticket {
    pub id: i64,
    pub guild_id: i64,
    pub user_id: i64,
    pub channel_id: Option<i64>,
    pub subject: String,
    pub status: String,
    pub closed_by: Option<i64>,
    pub close_reason: String,
    pub created_at: DateTime<Utc>,
    pub closed_at: Option<DateTime<Utc>>,
}

const TK_COLS: &str = "id, guild_id, user_id, channel_id, subject, status, closed_by, close_reason, created_at, closed_at";

/// Opens a ticket unless the member already has `max_open`. Atomic per member, so two quick presses can't both pass.
pub async fn open_ticket(db: &PgPool, guild: i64, user: i64, subject: &str, max_open: i32) -> sqlx::Result<Option<i64>> {
    let mut tx = db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))").bind(format!("ticket:{guild}:{user}")).execute(&mut *tx).await?;
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM community_tickets WHERE guild_id = $1 AND user_id = $2 AND status = 'open'").bind(guild).bind(user).fetch_one(&mut *tx).await?;
    if n >= i64::from(max_open) {
        return Ok(None);
    }
    let id = sqlx::query_scalar("INSERT INTO community_tickets (guild_id, user_id, subject) VALUES ($1,$2,$3) RETURNING id").bind(guild).bind(user).bind(subject).fetch_one(&mut *tx).await?;
    tx.commit().await?;
    Ok(Some(id))
}

pub async fn set_ticket_channel(db: &PgPool, id: i64, channel: i64) -> sqlx::Result<()> {
    sqlx::query("UPDATE community_tickets SET channel_id = $2 WHERE id = $1").bind(id).bind(channel).execute(db).await?;
    Ok(())
}

pub async fn get_ticket(db: &PgPool, id: i64) -> sqlx::Result<Option<Ticket>> {
    sqlx::query_as(&format!("SELECT {TK_COLS} FROM community_tickets WHERE id = $1")).bind(id).fetch_optional(db).await
}

pub async fn ticket_by_channel(db: &PgPool, channel: i64) -> sqlx::Result<Option<Ticket>> {
    sqlx::query_as(&format!("SELECT {TK_COLS} FROM community_tickets WHERE channel_id = $1 AND status = 'open'")).bind(channel).fetch_optional(db).await
}

pub async fn open_tickets(db: &PgPool, guild: i64) -> sqlx::Result<Vec<Ticket>> {
    sqlx::query_as(&format!("SELECT {TK_COLS} FROM community_tickets WHERE guild_id = $1 AND status = 'open' ORDER BY id")).bind(guild).fetch_all(db).await
}

/// Closes a ticket that is still open and returns it, or `None` (closing twice does nothing the second time).
pub async fn close_ticket(db: &PgPool, id: i64, by: i64, reason: &str) -> sqlx::Result<Option<Ticket>> {
    sqlx::query_as(&format!("UPDATE community_tickets SET status = 'closed', closed_by = $2, close_reason = $3, closed_at = now() WHERE id = $1 AND status = 'open' RETURNING {TK_COLS}")).bind(id).bind(by).bind(reason).fetch_optional(db).await
}

pub async fn prune_tickets(db: &PgPool) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM community_tickets WHERE status = 'closed' AND closed_at < now() - interval '90 days'").execute(db).await?;
    Ok(())
}

// ---- Lists ----

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct MemberList {
    pub id: i64,
    pub guild_id: i64,
    pub name: String,
    pub open: bool,
    pub created_by: i64,
}

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct ListItem {
    pub id: i64,
    pub list_id: i64,
    pub text: String,
    pub done: bool,
    pub added_by: i64,
}

impl Audited for MemberList {
    const AREA: &'static str = "Lists";
    fn fields(&self) -> Vec<(&'static str, String)> {
        vec![("name", self.name.clone()), ("open", self.open.to_string())]
    }
}

pub async fn lists(db: &PgPool, guild: i64) -> sqlx::Result<Vec<MemberList>> {
    sqlx::query_as("SELECT id, guild_id, name, open, created_by FROM member_lists WHERE guild_id = $1 ORDER BY name").bind(guild).fetch_all(db).await
}

pub async fn list_by_name(db: &PgPool, guild: i64, name: &str) -> sqlx::Result<Option<MemberList>> {
    sqlx::query_as("SELECT id, guild_id, name, open, created_by FROM member_lists WHERE guild_id = $1 AND name = $2").bind(guild).bind(name).fetch_optional(db).await
}

/// Creates a list, or changes who may edit it when the name exists. Returns the id.
pub async fn save_list(db: &PgPool, l: &MemberList, by: &ChangeBy) -> sqlx::Result<i64> {
    let mut tx = db.begin().await?;
    let old: Option<MemberList> = sqlx::query_as("SELECT id, guild_id, name, open, created_by FROM member_lists WHERE guild_id = $1 AND name = $2 FOR UPDATE").bind(l.guild_id).bind(&l.name).fetch_optional(&mut *tx).await?;
    let id = match &old {
        Some(o) => {
            sqlx::query("UPDATE member_lists SET open = $2 WHERE id = $1").bind(o.id).bind(l.open).execute(&mut *tx).await?;
            o.id
        }
        None => sqlx::query_scalar("INSERT INTO member_lists (guild_id, name, open, created_by) VALUES ($1,$2,$3,$4) RETURNING id").bind(l.guild_id).bind(&l.name).bind(l.open).bind(l.created_by).fetch_one(&mut *tx).await?,
    };
    let rows = match &old {
        Some(o) => diff(o, l),
        None => vec![("list", "—".to_string(), l.name.clone())],
    };
    record(&mut tx, l.guild_id, by, MemberList::AREA, &rows).await?;
    tx.commit().await?;
    Ok(id)
}

pub async fn delete_list(db: &PgPool, guild: i64, name: &str, by: &ChangeBy) -> sqlx::Result<bool> {
    let mut tx = db.begin().await?;
    let gone: Option<String> = sqlx::query_scalar("DELETE FROM member_lists WHERE guild_id = $1 AND name = $2 RETURNING name").bind(guild).bind(name).fetch_optional(&mut *tx).await?;
    if let Some(n) = &gone {
        record(&mut tx, guild, by, MemberList::AREA, &[("list", n.clone(), "—".into())]).await?;
    }
    tx.commit().await?;
    Ok(gone.is_some())
}

pub async fn items(db: &PgPool, list: i64) -> sqlx::Result<Vec<ListItem>> {
    sqlx::query_as("SELECT id, list_id, text, done, added_by FROM list_items WHERE list_id = $1 ORDER BY id").bind(list).fetch_all(db).await
}

/// Adds an item unless the list already has `max` items. Returns its 1-based number.
pub async fn add_item(db: &PgPool, list: i64, text: &str, by: i64, max: i64) -> sqlx::Result<Option<i64>> {
    let mut tx = db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))").bind(format!("list:{list}")).execute(&mut *tx).await?;
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM list_items WHERE list_id = $1").bind(list).fetch_one(&mut *tx).await?;
    if n >= max {
        return Ok(None);
    }
    sqlx::query("INSERT INTO list_items (list_id, text, added_by) VALUES ($1,$2,$3)").bind(list).bind(text).bind(by).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(Some(n + 1))
}

pub async fn set_item_done(db: &PgPool, id: i64, done: bool) -> sqlx::Result<()> {
    sqlx::query("UPDATE list_items SET done = $2 WHERE id = $1").bind(id).bind(done).execute(db).await?;
    Ok(())
}

pub async fn remove_item(db: &PgPool, id: i64) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM list_items WHERE id = $1").bind(id).execute(db).await?;
    Ok(())
}

// ---- AFK ----

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct Afk {
    pub guild_id: i64,
    pub user_id: i64,
    pub reason: String,
    pub since: DateTime<Utc>,
}

pub async fn set_afk(db: &PgPool, guild: i64, user: i64, reason: &str) -> sqlx::Result<()> {
    sqlx::query("INSERT INTO afk (guild_id, user_id, reason) VALUES ($1,$2,$3) ON CONFLICT (guild_id, user_id) DO UPDATE SET reason = EXCLUDED.reason, since = now()").bind(guild).bind(user).bind(reason).execute(db).await?;
    Ok(())
}

/// Clears the member's AFK and returns it, or `None` if they weren't away.
pub async fn clear_afk(db: &PgPool, guild: i64, user: i64) -> sqlx::Result<Option<Afk>> {
    sqlx::query_as("DELETE FROM afk WHERE guild_id = $1 AND user_id = $2 RETURNING guild_id, user_id, reason, since").bind(guild).bind(user).fetch_optional(db).await
}

pub async fn afks_of(db: &PgPool, guild: i64, users: &[i64]) -> sqlx::Result<Vec<Afk>> {
    sqlx::query_as("SELECT guild_id, user_id, reason, since FROM afk WHERE guild_id = $1 AND user_id = ANY($2) ORDER BY user_id").bind(guild).bind(users).fetch_all(db).await
}

/// Every away member, loaded once into the message hook's cache.
pub async fn all_afk_users(db: &PgPool, guild: i64) -> sqlx::Result<Vec<i64>> {
    sqlx::query_scalar("SELECT user_id FROM afk WHERE guild_id = $1").bind(guild).fetch_all(db).await
}
