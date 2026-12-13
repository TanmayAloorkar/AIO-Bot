use chrono::{DateTime, Duration, Utc};
use sqlx::{PgPool, Postgres, Transaction};

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct StaffSettings {
    pub guild_id: i64,
    pub modmail_enabled: bool,
    pub appeals_enabled: bool,
    pub modmail_channel: Option<i64>,
    pub ticket_category: Option<i64>,
    pub staff_channel: Option<i64>,
    pub modmail_roles: Vec<i64>,
    pub substaff_roles: Vec<i64>,
    pub standby_role: Option<i64>,
    pub standby_commands: Vec<String>,
    pub standby_max_mins: i32,
    pub appeal_cooldown_days: i32,
    pub board_message: Option<i64>,
    pub presence_ok: bool,
}

impl StaffSettings {
    /// Matches the column defaults in `0012_staff.sql`.
    pub fn defaults(guild_id: i64) -> Self {
        Self {
            guild_id,
            modmail_enabled: false,
            appeals_enabled: false,
            modmail_channel: None,
            ticket_category: None,
            staff_channel: None,
            modmail_roles: vec![],
            substaff_roles: vec![],
            standby_role: None,
            standby_commands: ["warn", "timeout", "purge", "voice_mute", "voice_disconnect"].map(String::from).to_vec(),
            standby_max_mins: 180,
            appeal_cooldown_days: 7,
            board_message: None,
            presence_ok: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct StandbySession {
    pub id: i64,
    pub guild_id: i64,
    pub user_id: i64,
    pub reason: String,
    pub started_at: DateTime<Utc>,
    pub ends_at: DateTime<Utc>,
    pub ended_at: Option<DateTime<Utc>>,
    pub ended_how: Option<String>,
    pub announce_channel: Option<i64>,
    pub announce_message: Option<i64>,
    /// The Standby role granted at start; removed at end even if settings changed since.
    pub role_id: Option<i64>,
}

/// The user's running session: not ended and not past `ends_at`.
pub async fn active_standby(db: &PgPool, gid: i64, user: i64) -> sqlx::Result<Option<StandbySession>> {
    sqlx::query_as("SELECT * FROM standby_sessions WHERE guild_id = $1 AND user_id = $2 AND ended_at IS NULL AND ends_at > now()")
        .bind(gid)
        .bind(user)
        .fetch_optional(db)
        .await
}

pub async fn is_on_standby(db: &PgPool, gid: i64, user: i64) -> sqlx::Result<bool> {
    Ok(active_standby(db, gid, user).await?.is_some())
}

#[derive(Debug, PartialEq, Eq)]
pub struct AlreadyActive;

/// One open session per member: the partial unique index decides races.
pub async fn start_standby(db: &PgPool, gid: i64, user: i64, reason: &str, ends: DateTime<Utc>, role: i64) -> sqlx::Result<Result<StandbySession, AlreadyActive>> {
    let row: Option<StandbySession> = sqlx::query_as(
        "INSERT INTO standby_sessions (guild_id, user_id, reason, ends_at, role_id) VALUES ($1,$2,$3,$4,$5) ON CONFLICT (guild_id, user_id) WHERE ended_at IS NULL DO NOTHING RETURNING *",
    )
    .bind(gid)
    .bind(user)
    .bind(reason)
    .bind(ends)
    .bind(role)
    .fetch_optional(db)
    .await?;
    Ok(row.ok_or(AlreadyActive))
}

/// Moves the end and replaces both jobs in one transaction, so a failure cannot leave a session with no end job.
/// `None` when the session already ended.
pub async fn extend_standby(db: &PgPool, id: i64, new_end: DateTime<Utc>) -> sqlx::Result<Option<StandbySession>> {
    let mut tx = db.begin().await?;
    let s: Option<StandbySession> = sqlx::query_as("UPDATE standby_sessions SET ends_at = $2 WHERE id = $1 AND ended_at IS NULL RETURNING *").bind(id).bind(new_end).fetch_optional(&mut *tx).await?;
    let Some(s) = s else { return Ok(None) };
    sqlx::query("UPDATE scheduled_jobs SET done = true WHERE guild_id = $1 AND kind IN ('standby_end','standby_warn') AND target_id = $2 AND NOT done").bind(s.guild_id).bind(id).execute(&mut *tx).await?;
    sqlx::query("INSERT INTO scheduled_jobs (guild_id, kind, target_id, run_at) VALUES ($1,'standby_end',$2,$3)").bind(s.guild_id).bind(id).bind(new_end).execute(&mut *tx).await?;
    let warn_at = new_end - Duration::minutes(5);
    if warn_at > Utc::now() {
        sqlx::query("INSERT INTO scheduled_jobs (guild_id, kind, target_id, run_at) VALUES ($1,'standby_warn',$2,$3)").bind(s.guild_id).bind(id).bind(warn_at).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(Some(s))
}

/// Sessions past their end that nobody ended (missed or failed end job).
pub async fn overdue_sessions(db: &PgPool, now: DateTime<Utc>) -> sqlx::Result<Vec<StandbySession>> {
    sqlx::query_as("SELECT * FROM standby_sessions WHERE ended_at IS NULL AND ends_at < $1 ORDER BY ends_at LIMIT 100").bind(now).fetch_all(db).await
}

/// `None` when the session already ended.
pub async fn end_standby(db: &PgPool, id: i64, how: &str, now: DateTime<Utc>) -> sqlx::Result<Option<StandbySession>> {
    sqlx::query_as("UPDATE standby_sessions SET ended_at = $3, ended_how = $2 WHERE id = $1 AND ended_at IS NULL RETURNING *").bind(id).bind(how).bind(now).fetch_optional(db).await
}

/// Sessions not yet ended, even past their end time (the end job is still due).
pub async fn active_sessions(db: &PgPool, gid: i64) -> sqlx::Result<Vec<StandbySession>> {
    sqlx::query_as("SELECT * FROM standby_sessions WHERE guild_id = $1 AND ended_at IS NULL ORDER BY ends_at").bind(gid).fetch_all(db).await
}

pub async fn session(db: &PgPool, id: i64) -> sqlx::Result<Option<StandbySession>> {
    sqlx::query_as("SELECT * FROM standby_sessions WHERE id = $1").bind(id).fetch_optional(db).await
}

pub async fn set_announce(db: &PgPool, id: i64, channel: i64, message: i64) -> sqlx::Result<()> {
    sqlx::query("UPDATE standby_sessions SET announce_channel = $2, announce_message = $3 WHERE id = $1").bind(id).bind(channel).bind(message).execute(db).await?;
    Ok(())
}

/// True when the member was newly blocked.
pub async fn standby_block(db: &PgPool, gid: i64, user: i64) -> sqlx::Result<bool> {
    Ok(sqlx::query("INSERT INTO standby_blocks (guild_id, user_id) VALUES ($1,$2) ON CONFLICT DO NOTHING").bind(gid).bind(user).execute(db).await?.rows_affected() > 0)
}

pub async fn standby_unblock(db: &PgPool, gid: i64, user: i64) -> sqlx::Result<bool> {
    Ok(sqlx::query("DELETE FROM standby_blocks WHERE guild_id = $1 AND user_id = $2").bind(gid).bind(user).execute(db).await?.rows_affected() > 0)
}

pub async fn standby_blocked_list(db: &PgPool, gid: i64) -> sqlx::Result<Vec<i64>> {
    sqlx::query_scalar("SELECT user_id FROM standby_blocks WHERE guild_id=$1 ORDER BY user_id").bind(gid).fetch_all(db).await
}

pub async fn standby_blocked(db: &PgPool, gid: i64, user: i64) -> sqlx::Result<bool> {
    sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM standby_blocks WHERE guild_id = $1 AND user_id = $2)").bind(gid).bind(user).fetch_one(db).await
}

/// A missing row is created with the column defaults.
pub async fn get_settings(db: &PgPool, gid: i64) -> sqlx::Result<StaffSettings> {
    sqlx::query("INSERT INTO staff_settings (guild_id) VALUES ($1) ON CONFLICT DO NOTHING").bind(gid).execute(db).await?;
    sqlx::query_as("SELECT * FROM staff_settings WHERE guild_id = $1").bind(gid).fetch_one(db).await
}

/// Saves the owner-set fields. `board_message` and `presence_ok` have their own setters, so a stale copy never overwrites them.
pub async fn save_settings(db: &PgPool, s: &StaffSettings, by: &crate::changes::ChangeBy) -> sqlx::Result<()> {
    let mut tx = db.begin().await?;
    let old: StaffSettings = sqlx::query_as("SELECT * FROM staff_settings WHERE guild_id = $1 FOR UPDATE")
        .bind(s.guild_id)
        .fetch_optional(&mut *tx)
        .await?
        .unwrap_or_else(|| StaffSettings::defaults(s.guild_id));
    sqlx::query(
        "INSERT INTO staff_settings (guild_id, modmail_enabled, appeals_enabled, modmail_channel, ticket_category, staff_channel, modmail_roles, substaff_roles, \
         standby_role, standby_commands, standby_max_mins, appeal_cooldown_days) \
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12) \
         ON CONFLICT (guild_id) DO UPDATE SET modmail_enabled=$2, appeals_enabled=$3, modmail_channel=$4, ticket_category=$5, staff_channel=$6, modmail_roles=$7, \
         substaff_roles=$8, standby_role=$9, standby_commands=$10, standby_max_mins=$11, appeal_cooldown_days=$12, updated_at=now()",
    )
    .bind(s.guild_id)
    .bind(s.modmail_enabled)
    .bind(s.appeals_enabled)
    .bind(s.modmail_channel)
    .bind(s.ticket_category)
    .bind(s.staff_channel)
    .bind(&s.modmail_roles)
    .bind(&s.substaff_roles)
    .bind(s.standby_role)
    .bind(&s.standby_commands)
    .bind(s.standby_max_mins)
    .bind(s.appeal_cooldown_days)
    .execute(&mut *tx)
    .await?;
    crate::changes::record(&mut tx, s.guild_id, by, <StaffSettings as crate::changes::Audited>::AREA, &crate::changes::diff(&old, s)).await?;
    tx.commit().await
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TicketKind {
    Ticket,
    Appeal,
}

impl TicketKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ticket => "ticket",
            Self::Appeal => "appeal",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "ticket" => Some(Self::Ticket),
            "appeal" => Some(Self::Appeal),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TicketStatus {
    Waiting,
    Open,
    Closed,
    Accepted,
    Denied,
}

impl TicketStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Open => "open",
            Self::Closed => "closed",
            Self::Accepted => "accepted",
            Self::Denied => "denied",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "waiting" => Some(Self::Waiting),
            "open" => Some(Self::Open),
            "closed" => Some(Self::Closed),
            "accepted" => Some(Self::Accepted),
            "denied" => Some(Self::Denied),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MsgKind {
    Member,
    Reply,
    AnonReply,
    Internal,
}

impl MsgKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Member => "member",
            Self::Reply => "reply",
            Self::AnonReply => "anon_reply",
            Self::Internal => "internal",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "member" => Some(Self::Member),
            "reply" => Some(Self::Reply),
            "anon_reply" => Some(Self::AnonReply),
            "internal" => Some(Self::Internal),
            _ => None,
        }
    }
}

/// `kind` and `status` hold the stored text; parse with `TicketKind::parse` / `TicketStatus::parse`.
#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct Ticket {
    pub guild_id: i64,
    pub number: i32,
    pub member_id: i64,
    pub kind: String,
    pub case_number: Option<i32>,
    pub status: String,
    pub opened_by: Option<i64>,
    pub closed_by: Option<i64>,
    pub channel_id: Option<i64>,
    pub card_channel: Option<i64>,
    pub card_message: Option<i64>,
    pub sticky_message: Option<i64>,
    pub created_at: DateTime<Utc>,
    pub closed_at: Option<DateTime<Utc>>,
    pub preserved: bool,
    pub purge_at: Option<DateTime<Utc>>,
}

const TICKET_COLS: &str = "guild_id, number, member_id, kind, case_number, status, opened_by, closed_by, channel_id, card_channel, card_message, sticky_message, \
                           created_at, closed_at, preserved, purge_at";

#[derive(Clone, Debug, PartialEq)]
pub struct TicketMessage {
    pub id: i64,
    pub author_id: i64,
    pub kind: MsgKind,
    pub content: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct NewFile {
    pub name: String,
    pub size: i64,
    pub content_type: Option<String>,
    /// DM channel, DM message and attachment ids; `None` for files that are not kept (internal notes).
    pub dm: Option<(i64, i64, i64)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StoredFile {
    pub id: i64,
    pub message_id: i64,
    pub author_id: i64,
    pub kind: MsgKind,
    pub created_at: DateTime<Utc>,
    pub name: String,
    pub size: i64,
    pub content_type: Option<String>,
    pub dm: Option<(i64, i64, i64)>,
}

#[derive(sqlx::FromRow)]
struct FileRow {
    id: i64,
    message_id: i64,
    guild_id: i64,
    number: i32,
    author_id: i64,
    kind: String,
    created_at: DateTime<Utc>,
    name: String,
    size: i64,
    content_type: Option<String>,
    dm_channel: Option<i64>,
    dm_message: Option<i64>,
    attachment_id: Option<i64>,
}

impl FileRow {
    fn into_stored(self) -> StoredFile {
        StoredFile {
            id: self.id,
            message_id: self.message_id,
            author_id: self.author_id,
            kind: MsgKind::parse(&self.kind).unwrap_or(MsgKind::Member),
            created_at: self.created_at,
            name: self.name,
            size: self.size,
            content_type: self.content_type,
            dm: self.dm_channel.zip(self.dm_message).zip(self.attachment_id).map(|((c, m), a)| (c, m, a)),
        }
    }
}

const FILE_SELECT: &str = "SELECT f.id, f.message_id, m.guild_id, m.number, m.author_id, m.kind, m.created_at, f.name, f.size, f.content_type, f.dm_channel, f.dm_message, f.attachment_id \
                           FROM ticket_files f JOIN ticket_messages m ON m.id = f.message_id";

/// Next ticket number for the guild; call inside the transaction that inserts the ticket.
async fn next_number(tx: &mut Transaction<'_, Postgres>, gid: i64) -> sqlx::Result<i32> {
    sqlx::query_scalar("INSERT INTO ticket_counters (guild_id, next) VALUES ($1, 2) ON CONFLICT (guild_id) DO UPDATE SET next = ticket_counters.next + 1 RETURNING next - 1")
        .bind(gid)
        .fetch_one(&mut **tx)
        .await
}

async fn insert_message(tx: &mut Transaction<'_, Postgres>, gid: i64, number: i32, author: i64, kind: MsgKind, content: &str, files: &[NewFile]) -> sqlx::Result<i64> {
    let id: i64 = sqlx::query_scalar("INSERT INTO ticket_messages (guild_id, number, author_id, kind, content) VALUES ($1,$2,$3,$4,$5) RETURNING id")
        .bind(gid)
        .bind(number)
        .bind(author)
        .bind(kind.as_str())
        .bind(content)
        .fetch_one(&mut **tx)
        .await?;
    for f in files {
        sqlx::query("INSERT INTO ticket_files (message_id, name, size, content_type, dm_channel, dm_message, attachment_id) VALUES ($1,$2,$3,$4,$5,$6,$7)")
            .bind(id)
            .bind(&f.name)
            .bind(f.size)
            .bind(&f.content_type)
            .bind(f.dm.map(|d| d.0))
            .bind(f.dm.map(|d| d.1))
            .bind(f.dm.map(|d| d.2))
            .execute(&mut **tx)
            .await?;
    }
    Ok(id)
}

async fn live_ticket(tx: &mut Transaction<'_, Postgres>, gid: i64, member: i64) -> sqlx::Result<Option<Ticket>> {
    sqlx::query_as(&format!("SELECT {TICKET_COLS} FROM tickets WHERE guild_id=$1 AND member_id=$2 AND kind='ticket' AND status IN ('waiting','open')"))
        .bind(gid)
        .bind(member)
        .fetch_optional(&mut **tx)
        .await
}

/// Appends to the member's live ticket or opens a new one (`created`). The partial unique index makes concurrent calls share one ticket.
pub async fn open_or_append(db: &PgPool, gid: i64, member: i64, content: &str, files: &[NewFile]) -> sqlx::Result<(Ticket, bool)> {
    let mut tx = db.begin().await?;
    let mut created = false;
    let mut found = live_ticket(&mut tx, gid, member).await?;
    if found.is_none() {
        let number = next_number(&mut tx, gid).await?;
        found = sqlx::query_as(&format!(
            "INSERT INTO tickets (guild_id, number, member_id, kind, status) VALUES ($1,$2,$3,'ticket','waiting') \
             ON CONFLICT (guild_id, member_id) WHERE kind = 'ticket' AND status IN ('waiting','open') DO NOTHING RETURNING {TICKET_COLS}"
        ))
        .bind(gid)
        .bind(number)
        .bind(member)
        .fetch_optional(&mut *tx)
        .await?;
        created = found.is_some();
        if !created {
            found = live_ticket(&mut tx, gid, member).await?;
        }
    }
    let t = found.ok_or(sqlx::Error::RowNotFound)?;
    insert_message(&mut tx, gid, t.number, member, MsgKind::Member, content, files).await?;
    tx.commit().await?;
    Ok((t, created))
}

#[derive(Debug, PartialEq, Eq)]
pub struct AlreadyPending;

/// Appeals never touch the member's modmail ticket: they are separate rows. One pending appeal per case (partial unique index).
pub async fn create_appeal(db: &PgPool, gid: i64, member: i64, case_number: i32, answers: &str) -> sqlx::Result<Result<Ticket, AlreadyPending>> {
    let mut tx = db.begin().await?;
    let number = next_number(&mut tx, gid).await?;
    let t: Option<Ticket> = sqlx::query_as(&format!(
        "INSERT INTO tickets (guild_id, number, member_id, kind, case_number, status) VALUES ($1,$2,$3,'appeal',$4,'waiting') \
         ON CONFLICT (guild_id, case_number) WHERE kind = 'appeal' AND status IN ('waiting','open') DO NOTHING RETURNING {TICKET_COLS}"
    ))
    .bind(gid)
    .bind(number)
    .bind(member)
    .bind(case_number)
    .fetch_optional(&mut *tx)
    .await?;
    // Dropping the transaction rolls the counter back too.
    let Some(t) = t else { return Ok(Err(AlreadyPending)) };
    insert_message(&mut tx, gid, number, member, MsgKind::Member, answers, &[]).await?;
    tx.commit().await?;
    Ok(Ok(t))
}

pub async fn ticket(db: &PgPool, gid: i64, number: i32) -> sqlx::Result<Option<Ticket>> {
    sqlx::query_as(&format!("SELECT {TICKET_COLS} FROM tickets WHERE guild_id=$1 AND number=$2")).bind(gid).bind(number).fetch_optional(db).await
}

pub async fn ticket_by_channel(db: &PgPool, channel_id: i64) -> sqlx::Result<Option<Ticket>> {
    sqlx::query_as(&format!("SELECT {TICKET_COLS} FROM tickets WHERE channel_id=$1")).bind(channel_id).fetch_optional(db).await
}

pub async fn open_ticket_for(db: &PgPool, gid: i64, member: i64) -> sqlx::Result<Option<Ticket>> {
    sqlx::query_as(&format!("SELECT {TICKET_COLS} FROM tickets WHERE guild_id=$1 AND member_id=$2 AND kind='ticket' AND status IN ('waiting','open')"))
        .bind(gid)
        .bind(member)
        .fetch_optional(db)
        .await
}

pub async fn add_message(db: &PgPool, gid: i64, number: i32, author: i64, kind: MsgKind, content: &str, files: &[NewFile]) -> sqlx::Result<i64> {
    let mut tx = db.begin().await?;
    let id = insert_message(&mut tx, gid, number, author, kind, content, files).await?;
    tx.commit().await?;
    Ok(id)
}

/// Deletes the ticket's newest member message (its files cascade). For a DM re-routed off a ticket whose channel died.
/// shortcut: "newest" not "this DM", so two DMs racing the same dead channel may swap rows; return the message id from intake if that matters.
pub async fn drop_newest_member_message(db: &PgPool, gid: i64, number: i32) -> sqlx::Result<bool> {
    let q = "DELETE FROM ticket_messages WHERE id = (SELECT max(id) FROM ticket_messages WHERE guild_id=$1 AND number=$2 AND kind='member')";
    Ok(sqlx::query(q).bind(gid).bind(number).execute(db).await?.rows_affected() > 0)
}

pub async fn messages(db: &PgPool, gid: i64, number: i32) -> sqlx::Result<Vec<(TicketMessage, Vec<StoredFile>)>> {
    let rows: Vec<(i64, i64, String, String, DateTime<Utc>)> =
        sqlx::query_as("SELECT id, author_id, kind, content, created_at FROM ticket_messages WHERE guild_id=$1 AND number=$2 ORDER BY id").bind(gid).bind(number).fetch_all(db).await?;
    let mut files = self::files(db, gid, number).await?;
    Ok(rows
        .into_iter()
        .map(|(id, author_id, kind, content, created_at)| {
            let (mine, rest): (Vec<_>, Vec<_>) = files.drain(..).partition(|f| f.message_id == id);
            files = rest;
            (TicketMessage { id, author_id, kind: MsgKind::parse(&kind).unwrap_or(MsgKind::Member), content, created_at }, mine)
        })
        .collect())
}

pub async fn files(db: &PgPool, gid: i64, number: i32) -> sqlx::Result<Vec<StoredFile>> {
    let rows: Vec<FileRow> = sqlx::query_as(&format!("{FILE_SELECT} WHERE m.guild_id=$1 AND m.number=$2 ORDER BY f.id")).bind(gid).bind(number).fetch_all(db).await?;
    Ok(rows.into_iter().map(FileRow::into_stored).collect())
}

pub async fn file(db: &PgPool, file_id: i64) -> sqlx::Result<Option<(i64, i32, StoredFile)>> {
    let row: Option<FileRow> = sqlx::query_as(&format!("{FILE_SELECT} WHERE f.id=$1")).bind(file_id).fetch_optional(db).await?;
    Ok(row.map(|r| (r.guild_id, r.number, r.into_stored())))
}

/// Marks a Waiting ticket open, records who opened it and its channel. False when it was no longer Waiting (someone else opened it first).
pub async fn set_open(db: &PgPool, gid: i64, number: i32, opened_by: i64, channel_id: i64) -> sqlx::Result<bool> {
    let q = sqlx::query("UPDATE tickets SET status='open', opened_by=$3, channel_id=$4 WHERE guild_id=$1 AND number=$2 AND status='waiting'");
    Ok(q.bind(gid).bind(number).bind(opened_by).bind(channel_id).execute(db).await?.rows_affected() > 0)
}

pub async fn set_assigned(db: &PgPool, gid: i64, number: i32, user: i64) -> sqlx::Result<()> {
    sqlx::query("UPDATE tickets SET opened_by=$3 WHERE guild_id=$1 AND number=$2").bind(gid).bind(number).bind(user).execute(db).await?;
    Ok(())
}

pub async fn set_card(db: &PgPool, gid: i64, number: i32, channel: i64, message: i64) -> sqlx::Result<()> {
    sqlx::query("UPDATE tickets SET card_channel=$3, card_message=$4 WHERE guild_id=$1 AND number=$2").bind(gid).bind(number).bind(channel).bind(message).execute(db).await?;
    Ok(())
}

pub async fn set_sticky(db: &PgPool, gid: i64, number: i32, message: Option<i64>) -> sqlx::Result<()> {
    sqlx::query("UPDATE tickets SET sticky_message=$3 WHERE guild_id=$1 AND number=$2").bind(gid).bind(number).bind(message).execute(db).await?;
    Ok(())
}

/// `None` when the ticket was already closed (or missing). Purge is scheduled 30 days out.
pub async fn close(db: &PgPool, gid: i64, number: i32, closed_by: i64, status: TicketStatus, now: DateTime<Utc>) -> sqlx::Result<Option<Ticket>> {
    sqlx::query_as(&format!(
        "UPDATE tickets SET status=$3, closed_by=$4, closed_at=$5, purge_at=$6 WHERE guild_id=$1 AND number=$2 AND status IN ('waiting','open') RETURNING {TICKET_COLS}"
    ))
    .bind(gid)
    .bind(number)
    .bind(status.as_str())
    .bind(closed_by)
    .bind(now)
    .bind(now + Duration::days(30))
    .fetch_optional(db)
    .await
}

/// Preserving clears the purge date; unpreserving a closed ticket restarts the 30 days. An open ticket never gets a purge date.
pub async fn set_preserved(db: &PgPool, gid: i64, number: i32, preserved: bool, now: DateTime<Utc>) -> sqlx::Result<()> {
    sqlx::query("UPDATE tickets SET preserved=$3, purge_at = CASE WHEN $3 OR closed_at IS NULL THEN NULL ELSE $4 END WHERE guild_id=$1 AND number=$2")
        .bind(gid)
        .bind(number)
        .bind(preserved)
        .bind(now + Duration::days(30))
        .execute(db)
        .await?;
    Ok(())
}

/// Deletes due, unpreserved tickets (messages and files cascade), menu rows of tickets that no longer exist, and resolved handoff notes
/// older than 30 days. Returns the ticket count.
pub async fn purge_due(db: &PgPool, now: DateTime<Utc>) -> sqlx::Result<u64> {
    let mut tx = db.begin().await?;
    let n = sqlx::query("DELETE FROM tickets WHERE purge_at <= $1 AND NOT preserved").bind(now).execute(&mut *tx).await?.rows_affected();
    sqlx::query("DELETE FROM transcript_menus m WHERE NOT EXISTS (SELECT 1 FROM tickets t WHERE t.guild_id = m.guild_id AND t.number = m.number)").execute(&mut *tx).await?;
    sqlx::query("DELETE FROM handoff_notes WHERE resolved_at IS NOT NULL AND resolved_at < $1").bind(now - Duration::days(30)).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(n)
}

pub async fn history(db: &PgPool, gid: i64, member: i64) -> sqlx::Result<Vec<Ticket>> {
    sqlx::query_as(&format!("SELECT {TICKET_COLS} FROM tickets WHERE guild_id=$1 AND member_id=$2 ORDER BY number")).bind(gid).bind(member).fetch_all(db).await
}

/// Waiting tickets plus pending appeals, oldest first.
pub async fn waiting(db: &PgPool, gid: i64) -> sqlx::Result<Vec<Ticket>> {
    sqlx::query_as(&format!(
        "SELECT {TICKET_COLS} FROM tickets WHERE guild_id=$1 AND ((kind='ticket' AND status='waiting') OR (kind='appeal' AND status IN ('waiting','open'))) ORDER BY created_at, number"
    ))
    .bind(gid)
    .fetch_all(db)
    .await
}

/// True when the user was newly blocked.
pub async fn block(db: &PgPool, gid: i64, user: i64) -> sqlx::Result<bool> {
    Ok(sqlx::query("INSERT INTO modmail_blocks (guild_id, user_id) VALUES ($1,$2) ON CONFLICT DO NOTHING").bind(gid).bind(user).execute(db).await?.rows_affected() > 0)
}

pub async fn unblock(db: &PgPool, gid: i64, user: i64) -> sqlx::Result<bool> {
    Ok(sqlx::query("DELETE FROM modmail_blocks WHERE guild_id=$1 AND user_id=$2").bind(gid).bind(user).execute(db).await?.rows_affected() > 0)
}

/// `None` when not blocked, else whether the user was already told.
pub async fn blocked(db: &PgPool, gid: i64, user: i64) -> sqlx::Result<Option<bool>> {
    sqlx::query_scalar("SELECT notified FROM modmail_blocks WHERE guild_id=$1 AND user_id=$2").bind(gid).bind(user).fetch_optional(db).await
}

pub async fn mark_block_notified(db: &PgPool, gid: i64, user: i64) -> sqlx::Result<()> {
    sqlx::query("UPDATE modmail_blocks SET notified=true WHERE guild_id=$1 AND user_id=$2").bind(gid).bind(user).execute(db).await?;
    Ok(())
}

pub const SNIPPET_CAP: i64 = 25;

#[derive(Debug, PartialEq, Eq)]
pub struct SnippetFull;

/// Editing an existing name always works; a new name past the cap is refused.
pub async fn snippet_set(db: &PgPool, gid: i64, name: &str, body: &str) -> sqlx::Result<Result<(), SnippetFull>> {
    let mut tx = db.begin().await?;
    // Serialises concurrent writers for the guild so the cap cannot be raced past.
    sqlx::query("SELECT pg_advisory_xact_lock($1)").bind(gid).execute(&mut *tx).await?;
    let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM snippets WHERE guild_id=$1 AND name=$2)").bind(gid).bind(name).fetch_one(&mut *tx).await?;
    if !exists {
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM snippets WHERE guild_id=$1").bind(gid).fetch_one(&mut *tx).await?;
        if count >= SNIPPET_CAP {
            return Ok(Err(SnippetFull));
        }
    }
    sqlx::query("INSERT INTO snippets (guild_id, name, body) VALUES ($1,$2,$3) ON CONFLICT (guild_id, name) DO UPDATE SET body=$3").bind(gid).bind(name).bind(body).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(Ok(()))
}

pub async fn snippet_remove(db: &PgPool, gid: i64, name: &str) -> sqlx::Result<bool> {
    Ok(sqlx::query("DELETE FROM snippets WHERE guild_id=$1 AND name=$2").bind(gid).bind(name).execute(db).await?.rows_affected() > 0)
}

pub async fn snippets(db: &PgPool, gid: i64) -> sqlx::Result<Vec<(String, String)>> {
    sqlx::query_as("SELECT name, body FROM snippets WHERE guild_id=$1 ORDER BY name").bind(gid).fetch_all(db).await
}

/// Stores the transcript menu message for a user; returns the replaced one, if any.
pub async fn menu_set(db: &PgPool, gid: i64, number: i32, user: i64, dm_channel: i64, dm_message: i64) -> sqlx::Result<Option<(i64, i64)>> {
    let mut tx = db.begin().await?;
    let old: Option<(i64, i64)> = sqlx::query_as("SELECT dm_channel, dm_message FROM transcript_menus WHERE guild_id=$1 AND number=$2 AND user_id=$3 FOR UPDATE")
        .bind(gid)
        .bind(number)
        .bind(user)
        .fetch_optional(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO transcript_menus (guild_id, number, user_id, dm_channel, dm_message) VALUES ($1,$2,$3,$4,$5) \
         ON CONFLICT (guild_id, number, user_id) DO UPDATE SET dm_channel=$4, dm_message=$5",
    )
    .bind(gid)
    .bind(number)
    .bind(user)
    .bind(dm_channel)
    .bind(dm_message)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(old)
}

pub async fn menu_remove(db: &PgPool, gid: i64, number: i32, user: i64) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM transcript_menus WHERE guild_id=$1 AND number=$2 AND user_id=$3").bind(gid).bind(number).bind(user).execute(db).await?;
    Ok(())
}

pub async fn deny_appeal(db: &PgPool, gid: i64, case: i32, now: DateTime<Utc>) -> sqlx::Result<()> {
    sqlx::query("INSERT INTO appeal_denials (guild_id, case_number, denied_at) VALUES ($1,$2,$3) ON CONFLICT (guild_id, case_number) DO UPDATE SET denied_at=$3").bind(gid).bind(case).bind(now).execute(db).await?;
    Ok(())
}

pub async fn last_denial(db: &PgPool, gid: i64, case: i32) -> sqlx::Result<Option<DateTime<Utc>>> {
    sqlx::query_scalar("SELECT denied_at FROM appeal_denials WHERE guild_id=$1 AND case_number=$2").bind(gid).bind(case).fetch_optional(db).await
}

pub async fn pending_appeal(db: &PgPool, gid: i64, case: i32) -> sqlx::Result<Option<Ticket>> {
    sqlx::query_as(&format!("SELECT {TICKET_COLS} FROM tickets WHERE guild_id=$1 AND case_number=$2 AND kind='appeal' AND status IN ('waiting','open')")).bind(gid).bind(case).fetch_optional(db).await
}

/// Users marked available in the guild.
pub async fn available_staff(db: &PgPool, gid: i64) -> sqlx::Result<Vec<i64>> {
    sqlx::query_scalar("SELECT user_id FROM staff_status WHERE guild_id=$1 AND status='available'").bind(gid).fetch_all(db).await
}

/// Board and presence fields are written only here, never through `save_settings` from a possibly stale struct.
pub async fn set_board_message(db: &PgPool, gid: i64, message: Option<i64>) -> sqlx::Result<()> {
    sqlx::query("INSERT INTO staff_settings (guild_id, board_message) VALUES ($1,$2) ON CONFLICT (guild_id) DO UPDATE SET board_message=$2").bind(gid).bind(message).execute(db).await?;
    Ok(())
}

pub async fn set_presence_ok(db: &PgPool, gid: i64, ok: bool) -> sqlx::Result<()> {
    sqlx::query("INSERT INTO staff_settings (guild_id, presence_ok) VALUES ($1,$2) ON CONFLICT (guild_id) DO UPDATE SET presence_ok=$2").bind(gid).bind(ok).execute(db).await?;
    Ok(())
}

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct StatusRow {
    pub user_id: i64,
    /// `available`, `busy` or `unavailable`.
    pub status: String,
    pub note: Option<String>,
    pub offline_since: Option<DateTime<Utc>>,
}

/// Sets a member's status and note; clears their offline time.
pub async fn set_status(db: &PgPool, gid: i64, user: i64, status: &str, note: Option<&str>) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO staff_status (guild_id, user_id, status, note) VALUES ($1,$2,$3,$4) \
         ON CONFLICT (guild_id, user_id) DO UPDATE SET status=$3, note=$4, offline_since=NULL, updated_at=now()",
    )
    .bind(gid)
    .bind(user)
    .bind(status)
    .bind(note)
    .execute(db)
    .await?;
    Ok(())
}

/// Every member with a status, oldest change first.
pub async fn statuses(db: &PgPool, gid: i64) -> sqlx::Result<Vec<StatusRow>> {
    sqlx::query_as("SELECT user_id, status, note, offline_since FROM staff_status WHERE guild_id=$1 ORDER BY updated_at, user_id").bind(gid).fetch_all(db).await
}

/// Available members only: `Some` records when they went offline (the first time is kept), `None` clears it.
pub async fn set_offline_since(db: &PgPool, gid: i64, user: i64, since: Option<DateTime<Utc>>) -> sqlx::Result<()> {
    sqlx::query("UPDATE staff_status SET offline_since = CASE WHEN $3::timestamptz IS NULL THEN NULL ELSE COALESCE(offline_since, $3) END WHERE guild_id=$1 AND user_id=$2 AND status='available'")
        .bind(gid)
        .bind(user)
        .bind(since)
        .execute(db)
        .await?;
    Ok(())
}

/// At startup: offline times from before the restart are stale; the GuildCreate presence sync sets them again.
pub async fn clear_offline(db: &PgPool) -> sqlx::Result<()> {
    sqlx::query("UPDATE staff_status SET offline_since=NULL WHERE offline_since IS NOT NULL").execute(db).await?;
    Ok(())
}

/// Available members offline since `before` or earlier become unavailable with no note, in one step. Returns (guild, user).
pub async fn expire_offline(db: &PgPool, before: DateTime<Utc>) -> sqlx::Result<Vec<(i64, i64)>> {
    sqlx::query_as(
        "UPDATE staff_status SET status='unavailable', note=NULL, offline_since=NULL, updated_at=now() \
         WHERE status='available' AND offline_since <= $1 RETURNING guild_id, user_id",
    )
    .bind(before)
    .fetch_all(db)
    .await
}

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct HandoffNote {
    pub id: i32,
    pub text: String,
    pub author_id: i64,
    pub created_at: DateTime<Utc>,
}

/// Adds a note; ids count up per guild from 1. Returns the id.
pub async fn handoff_add(db: &PgPool, gid: i64, author: i64, text: &str) -> sqlx::Result<i32> {
    let mut tx = db.begin().await?;
    let id: i32 = sqlx::query_scalar(
        "INSERT INTO handoff_counters (guild_id, next) VALUES ($1, 2) ON CONFLICT (guild_id) DO UPDATE SET next = handoff_counters.next + 1 RETURNING next - 1",
    )
    .bind(gid)
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query("INSERT INTO handoff_notes (guild_id, id, text, author_id) VALUES ($1,$2,$3,$4)").bind(gid).bind(id).bind(text).bind(author).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(id)
}

/// True when an open note was resolved now.
pub async fn handoff_resolve(db: &PgPool, gid: i64, id: i32, by: i64, now: DateTime<Utc>) -> sqlx::Result<bool> {
    Ok(sqlx::query("UPDATE handoff_notes SET resolved_by=$3, resolved_at=$4 WHERE guild_id=$1 AND id=$2 AND resolved_at IS NULL")
        .bind(gid)
        .bind(id)
        .bind(by)
        .bind(now)
        .execute(db)
        .await?
        .rows_affected()
        > 0)
}

/// Open notes, newest first.
pub async fn handoff_open(db: &PgPool, gid: i64) -> sqlx::Result<Vec<HandoffNote>> {
    sqlx::query_as("SELECT id, text, author_id, created_at FROM handoff_notes WHERE guild_id=$1 AND resolved_at IS NULL ORDER BY id DESC").bind(gid).fetch_all(db).await
}

impl crate::changes::Audited for StaffSettings {
    const AREA: &'static str = "Staff";
    fn fields(&self) -> Vec<(&'static str, String)> {
        use crate::changes::{opt, roles};
        let ch = |c: Option<i64>| opt(c.map(|c| format!("<#{c}>")));
        vec![
            ("modmail_enabled", self.modmail_enabled.to_string()),
            ("appeals_enabled", self.appeals_enabled.to_string()),
            ("modmail_channel", ch(self.modmail_channel)),
            ("ticket_category", ch(self.ticket_category)),
            ("staff_channel", ch(self.staff_channel)),
            ("modmail_roles", roles(&self.modmail_roles)),
            ("substaff_roles", roles(&self.substaff_roles)),
            ("standby_role", roles(&self.standby_role.into_iter().collect::<Vec<_>>())),
            ("standby_commands", self.standby_commands.join(", ")),
            ("standby_max_mins", self.standby_max_mins.to_string()),
            ("appeal_cooldown_days", self.appeal_cooldown_days.to_string()),
        ]
    }
}
