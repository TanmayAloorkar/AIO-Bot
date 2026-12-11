//! Staff status, the status board, handoff notes and presence (spec §7), and who to ping.
use super::ids::{StaffId, StatusKind};
use super::logic::{board_outcome, is_staff, ping_targets, render_board, Audience, BoardData, BoardOutcome, Ping, HANDOFF_MAX, NOTE_MAX, OFFLINE_MINS};
use super::{modmail, store};
use crate::invoker::Invoker;
use crate::reply::{self, Tone, BAR};
use crate::{settings, Data, Error, UserError};
use chrono::Utc;
use poise::serenity_prelude::{
    self as serenity, ButtonStyle, ChannelId, CreateActionRow, CreateAllowedMentions, CreateButton, CreateEmbed, CreateInputText, CreateMessage, CreateModal,
    CreateSelectMenu, CreateSelectMenuKind, CreateSelectMenuOption, EditMessage, GuildId, InputTextStyle, MessageId, OnlineStatus, RoleId, UserId,
};
use std::time::{Duration, Instant};

const DEBOUNCE: Duration = Duration::from_secs(5);
const STANDBY_REFRESH: Duration = Duration::from_secs(60);

/// (kind, stored text, emoji, label, button style)
const KINDS: [(StatusKind, &str, &str, &str, ButtonStyle); 3] = [
    (StatusKind::Available, "available", "🟢", "Available", ButtonStyle::Success),
    (StatusKind::Busy, "busy", "🟡", "Busy", ButtonStyle::Primary),
    (StatusKind::Unavailable, "unavailable", "⚫", "Unavailable", ButtonStyle::Secondary),
];
const HANDOFF_EMOJI: &str = "📝";

/// Board debounce: at most one edit per 5 s; `pending` while an edit is scheduled.
pub struct BoardState {
    pub pending: bool,
    pub last: Instant,
}

impl Default for BoardState {
    fn default() -> Self {
        Self { pending: false, last: Instant::now() }
    }
}

fn ue(s: impl Into<String>) -> Error {
    UserError(s.into()).into()
}

fn kind_info(k: StatusKind) -> (&'static str, &'static str, &'static str) {
    let (_, stored, emoji, label, _) = KINDS.iter().find(|x| x.0 == k).expect("every kind is listed");
    (stored, emoji, label)
}

fn cut(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

/// Ping content and allowed mentions limited to exactly those targets (spec §7.3). Empty on failure, logged.
pub async fn ping(ctx: &serenity::Context, data: &Data, gid: GuildId, audience: Audience) -> (String, CreateAllowedMentions) {
    match targets(ctx, data, gid, audience).await {
        Ok(p) => render(&p),
        Err(e) => {
            tracing::error!("staff ping lookup failed: {e:?}");
            (String::new(), CreateAllowedMentions::new())
        }
    }
}

// ---- status ----

/// Trimmed note, blank as none; refused past 60 characters.
pub fn validate_note(note: Option<&str>) -> Result<Option<String>, String> {
    match note.map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) if n.chars().count() > NOTE_MAX => Err(format!("A status note is at most {NOTE_MAX} characters.")),
        n => Ok(n.map(String::from)),
    }
}

/// Staff means mod roles, Administrators and sub-staff roles (spec §13), in the home guild.
async fn require_staff(ctx: &serenity::Context, data: &Data, user: UserId) -> Result<(), Error> {
    let facts = modmail::facts_of(ctx, data, user).await?;
    let g = data.home_guild.get() as i64;
    let (ss, gs) = (store::get_settings(&data.db, g).await?, settings::get_or_create(&data.db, g).await?);
    if is_staff(&facts, &gs, &ss) {
        Ok(())
    } else {
        Err(ue("Only staff can do that."))
    }
}

fn note_lines(notes: &[store::HandoffNote]) -> String {
    notes.iter().map(|n| format!("**#{}** {} (<@{}>, <t:{}:R>)", n.id, n.text, n.author_id, n.created_at.timestamp())).collect::<Vec<_>>().join("\n")
}

/// Sets the invoker's status. Switching to available also shows the open handoff notes (spec §7.4).
pub async fn set(inv: &Invoker<'_>, kind: StatusKind, note: Option<&str>) -> Result<CreateEmbed, Error> {
    let (ctx, data) = (inv.ctx, inv.data);
    require_staff(ctx, data, inv.user.id).await?;
    let note = validate_note(note).map_err(ue)?;
    let g = data.home_guild.get() as i64;
    let (stored, emoji, label) = kind_info(kind);
    store::set_status(&data.db, g, inv.user.id.get() as i64, stored, note.as_deref()).await?;
    refresh_board(ctx, data, data.home_guild).await;
    let mut parts = vec![];
    if let Some(n) = &note {
        parts.push(format!("Note: \"{n}\""));
    }
    if kind == StatusKind::Available {
        let notes = store::handoff_open(&data.db, g).await?;
        parts.push(if notes.is_empty() { "No open handoff notes.".into() } else { format!("**{HANDOFF_EMOJI} Open handoff notes ({})**\n{}", notes.len(), note_lines(&notes)) });
    }
    let mut e = CreateEmbed::new().colour(BAR).title(format!("{emoji} You're {}", label.to_lowercase()));
    if !parts.is_empty() {
        e = e.description(cut(&parts.join("\n\n"), 4096));
    }
    Ok(e)
}

/// The note pop-up behind the board's status buttons.
pub fn status_modal(kind: StatusKind) -> CreateModal {
    let input = CreateInputText::new(InputTextStyle::Short, "Note (optional)", "note").max_length(NOTE_MAX as u16).required(false);
    CreateModal::new(StaffId::StatusModal(kind).encode(), format!("Set status: {}", kind_info(kind).2)).components(vec![CreateActionRow::InputText(input)])
}

// ---- handoff ----

pub async fn handoff_add(inv: &Invoker<'_>, text: &str) -> Result<CreateEmbed, Error> {
    let (ctx, data) = (inv.ctx, inv.data);
    require_staff(ctx, data, inv.user.id).await?;
    let text = text.trim();
    if text.is_empty() || text.chars().count() > HANDOFF_MAX {
        return Err(ue(format!("A handoff note is 1 to {HANDOFF_MAX} characters.")));
    }
    let id = store::handoff_add(&data.db, data.home_guild.get() as i64, inv.user.id.get() as i64, text).await?;
    refresh_board(ctx, data, data.home_guild).await;
    Ok(reply::done(Tone::Panel, "Handoff note added", &[("ID", format!("#{id}")), ("Note", text.to_string())], None))
}

/// Any staff member may resolve any note.
pub async fn handoff_resolve(inv: &Invoker<'_>, id: i32) -> Result<CreateEmbed, Error> {
    let (ctx, data) = (inv.ctx, inv.data);
    require_staff(ctx, data, inv.user.id).await?;
    if !store::handoff_resolve(&data.db, data.home_guild.get() as i64, id, inv.user.id.get() as i64, Utc::now()).await? {
        return Err(ue(format!("There is no open handoff note #{id}.")));
    }
    refresh_board(ctx, data, data.home_guild).await;
    Ok(reply::done(Tone::Panel, "Handoff note resolved", &[("ID", format!("#{id}"))], None))
}

pub async fn handoff_list(inv: &Invoker<'_>) -> Result<CreateEmbed, Error> {
    let (ctx, data) = (inv.ctx, inv.data);
    require_staff(ctx, data, inv.user.id).await?;
    let notes = store::handoff_open(&data.db, data.home_guild.get() as i64).await?;
    let body = if notes.is_empty() { "No open handoff notes. Add one with /handoff add.".into() } else { cut(&note_lines(&notes), 4096) };
    Ok(CreateEmbed::new().colour(BAR).title(format!("{HANDOFF_EMOJI} Handoff notes ({} open)", notes.len())).description(body))
}

pub fn handoff_modal() -> CreateModal {
    let input = CreateInputText::new(InputTextStyle::Paragraph, "Note", "note").max_length(HANDOFF_MAX as u16).required(true);
    CreateModal::new(StaffId::HandoffModal.encode(), "Add handoff note").components(vec![CreateActionRow::InputText(input)])
}

/// The Resolve select for the Staff page: the 25 newest open notes. `None` when there are none.
pub fn resolve_menu(notes: &[store::HandoffNote]) -> Option<CreateActionRow> {
    if notes.is_empty() {
        return None;
    }
    let options = notes.iter().take(25).map(|n| CreateSelectMenuOption::new(cut(&format!("#{} {}", n.id, n.text), 100), n.id.to_string())).collect();
    Some(CreateActionRow::SelectMenu(CreateSelectMenu::new(StaffId::HandoffResolvePick.encode(), CreateSelectMenuKind::String { options }).placeholder("Resolve a note")))
}

// ---- board ----

pub fn board_rows() -> Vec<CreateActionRow> {
    let mut buttons: Vec<CreateButton> = KINDS.iter().map(|(k, _, emoji, label, style)| CreateButton::new(StaffId::Status(*k).encode()).label(format!("{emoji} {label}")).style(*style)).collect();
    buttons.push(CreateButton::new(StaffId::HandoffAdd.encode()).label(format!("{HANDOFF_EMOJI} Add handoff note")).style(ButtonStyle::Secondary));
    vec![CreateActionRow::Buttons(buttons)]
}

/// Schedules a board update in the home guild: at most one edit per 5 s, later triggers fold into the pending one.
pub async fn refresh_board(ctx: &serenity::Context, data: &Data, gid: GuildId) {
    if gid != data.home_guild {
        return;
    }
    let wait = {
        let mut b = data.staff.board.lock().expect("board lock");
        if b.pending {
            return;
        }
        b.pending = true;
        DEBOUNCE.saturating_sub(b.last.elapsed())
    };
    let (ctx, data) = (ctx.clone(), data.clone());
    tokio::spawn(async move {
        tokio::time::sleep(wait).await;
        {
            let mut b = data.staff.board.lock().expect("board lock");
            b.pending = false;
            b.last = Instant::now();
        }
        if let Err(e) = post_board(&ctx, &data).await {
            tracing::warn!("status board update failed: {e:?}");
        }
    });
}

async fn board_data(data: &Data, g: i64) -> Result<BoardData, Error> {
    let mut d = BoardData::default();
    for r in store::statuses(&data.db, g).await? {
        let entry = (r.user_id, r.note);
        match r.status.as_str() {
            "available" => d.available.push(entry),
            "busy" => d.busy.push(entry),
            _ => d.unavailable.push(entry),
        }
    }
    d.standby = store::active_sessions(&data.db, g).await?.into_iter().map(|s| (s.user_id, s.ends_at, Some(s.reason))).collect();
    let waiting = store::waiting(&data.db, g).await?;
    d.waiting_tickets = waiting.iter().filter(|t| t.kind == "ticket").count();
    d.waiting_appeals = waiting.len() - d.waiting_tickets;
    d.oldest = waiting.iter().find_map(|t| Some((format!("https://discord.com/channels/{g}/{}/{}", t.card_channel?, t.card_message?), t.created_at)));
    let notes = store::handoff_open(&data.db, g).await?;
    d.notes_total = notes.len();
    d.notes = notes.into_iter().take(5).map(|n| (n.id as i64, n.text, n.author_id, n.created_at)).collect();
    Ok(d)
}

/// Edits the stored board; a board deleted by hand (Unknown Message) is posted anew and its id stored.
async fn post_board(ctx: &serenity::Context, data: &Data) -> Result<(), Error> {
    let g = data.home_guild.get() as i64;
    let ss = store::get_settings(&data.db, g).await?;
    let Some(ch) = ss.staff_channel.map(|c| ChannelId::new(c as u64)) else { return Ok(()) };
    let (title, desc) = render_board(&board_data(data, g).await?, Utc::now());
    let embed = CreateEmbed::new().colour(BAR).title(title).description(desc);
    if let Some(m) = ss.board_message {
        let edit = EditMessage::new().embed(embed.clone()).components(board_rows());
        match ch.edit_message(&ctx.http, MessageId::new(m as u64), edit).await {
            Ok(_) => return Ok(()),
            Err(e) if board_outcome(modmail::is_unknown_message(&e)) == BoardOutcome::Edited => return Err(e.into()),
            Err(_) => {}
        }
    }
    let sent = ch.send_message(&ctx.http, CreateMessage::new().embed(embed).components(board_rows())).await?;
    store::set_board_message(&data.db, g, Some(sent.id.get() as i64)).await?;
    Ok(())
}

// ---- presence ----

/// An available member going offline starts their 15 minutes; coming back clears it.
pub async fn on_presence(data: &Data, p: &serenity::Presence) {
    if p.guild_id != Some(data.home_guild) {
        return;
    }
    let since = (p.status == OnlineStatus::Offline).then(Utc::now);
    if let Err(e) = store::set_offline_since(&data.db, data.home_guild.get() as i64, p.user.id.get() as i64, since).await {
        tracing::warn!("staff presence update failed: {e}");
    }
}

/// On connect, syncs offline times with the presences Discord sends, since changes while the bot was down were missed.
pub async fn on_guild_create(data: &Data, guild: &serenity::Guild) {
    let g = guild.id.get() as i64;
    let res = async {
        // Without the Presence Intent every member looks offline: leave offline times alone.
        if !store::get_settings(&data.db, g).await?.presence_ok {
            return Ok(());
        }
        for u in store::available_staff(&data.db, g).await? {
            let online = guild.presences.get(&UserId::new(u as u64)).is_some_and(|p| p.status != OnlineStatus::Offline);
            store::set_offline_since(&data.db, g, u, (!online).then(Utc::now)).await?;
        }
        Ok::<_, sqlx::Error>(())
    }
    .await;
    if let Err(e) = res {
        tracing::warn!("staff presence sync failed: {e}");
    }
}

/// Scheduler tick: members offline 15 min become unavailable; the board refreshes once a minute while a Standby runs.
pub async fn tick(ctx: &serenity::Context, data: &Data) {
    let g = data.home_guild.get() as i64;
    let res = async {
        if store::get_settings(&data.db, g).await?.presence_ok && !store::expire_offline(&data.db, Utc::now() - chrono::Duration::minutes(OFFLINE_MINS)).await?.is_empty() {
            refresh_board(ctx, data, data.home_guild).await;
        }
        let stale = data.staff.board.lock().expect("board lock").last.elapsed() >= STANDBY_REFRESH;
        if stale && !store::active_sessions(&data.db, g).await?.is_empty() {
            refresh_board(ctx, data, data.home_guild).await;
        }
        Ok::<_, sqlx::Error>(())
    }
    .await;
    if let Err(e) = res {
        tracing::warn!("staff status tick failed: {e}");
    }
}

async fn targets(ctx: &serenity::Context, data: &Data, gid: GuildId, audience: Audience) -> Result<Ping, Error> {
    let g = gid.get() as i64;
    let ss = store::get_settings(&data.db, g).await?;
    let gs = settings::get_or_create(&data.db, g).await?;
    let ids = store::available_staff(&data.db, g).await?;
    // Roles come from the member cache; a member missing from it counts as holding no roles.
    let available: Vec<(i64, Vec<i64>)> = {
        let guild = ctx.cache.guild(gid);
        ids.iter()
            .map(|&u| {
                let roles = guild.as_ref().and_then(|g| g.members.get(&UserId::new(u as u64))).map(|m| m.roles.iter().map(|r| r.get() as i64).collect()).unwrap_or_default();
                (u, roles)
            })
            .collect()
    };
    Ok(ping_targets(&available, audience, &ss, &gs))
}

fn render(p: &Ping) -> (String, CreateAllowedMentions) {
    match p {
        Ping::Users(u) => (
            u.iter().map(|u| format!("<@{u}>")).collect::<Vec<_>>().join(" "),
            CreateAllowedMentions::new().users(u.iter().map(|u| UserId::new(*u as u64))),
        ),
        Ping::Roles(r) => (
            r.iter().map(|r| format!("<@&{r}>")).collect::<Vec<_>>().join(" "),
            CreateAllowedMentions::new().roles(r.iter().map(|r| RoleId::new(*r as u64))),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_limits_mentions() {
        let (c, m) = render(&Ping::Users(vec![5, 6]));
        assert_eq!(c, "<@5> <@6>");
        let v = serde_json::to_value(m).unwrap();
        assert_eq!(v["users"], serde_json::json!(["5", "6"]));
        assert!(v["roles"].as_array().is_none_or(|r| r.is_empty()));
        let (c, m) = render(&Ping::Roles(vec![9]));
        assert_eq!(c, "<@&9>");
        assert_eq!(serde_json::to_value(m).unwrap()["roles"], serde_json::json!(["9"]));
        assert_eq!(render(&Ping::Roles(vec![])).0, "");
    }

    #[test]
    fn note_too_long_refused() {
        assert_eq!(validate_note(None), Ok(None));
        assert_eq!(validate_note(Some("   ")), Ok(None));
        assert_eq!(validate_note(Some(" till 11pm ")), Ok(Some("till 11pm".into())));
        assert_eq!(validate_note(Some(&"é".repeat(NOTE_MAX))), Ok(Some("é".repeat(NOTE_MAX))));
        assert_eq!(validate_note(Some(&"a".repeat(NOTE_MAX + 1))), Err("A status note is at most 60 characters.".into()));
    }

    #[test]
    fn board_rows_and_modals_fit_discord() {
        let v = serde_json::to_value(&board_rows()[0]).unwrap();
        let ids: Vec<&str> = v["components"].as_array().unwrap().iter().map(|b| b["custom_id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["st:s:a", "st:s:b", "st:s:u", "st:ha"]);
        for id in ids {
            assert!(StaffId::decode(id).is_some());
        }
        let m = serde_json::to_value(status_modal(StatusKind::Busy)).unwrap();
        assert_eq!((m["custom_id"].as_str(), m["components"][0]["components"][0]["max_length"].as_u64()), (Some("st:sm:b"), Some(60)));
        let m = serde_json::to_value(handoff_modal()).unwrap();
        assert_eq!((m["custom_id"].as_str(), m["components"][0]["components"][0]["max_length"].as_u64()), (Some("st:hm"), Some(500)));
    }
}
