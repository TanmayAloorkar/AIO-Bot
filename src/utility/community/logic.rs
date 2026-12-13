//! Pure logic for the community tools: parsing, validation and the embeds, buttons and pop-ups built from stored data.

use super::store::{Form, ListItem, MemberList, Suggestion, Ticket};
use crate::reply::Tone;
use crate::utility::roles::logic::{cut, valid_name};
use crate::UserError;
use chrono::{DateTime, Utc};
use poise::serenity_prelude::{
    ButtonStyle, CreateActionRow, CreateButton, CreateEmbed, CreateEmbedFooter, CreateInputText, CreateModal, GuildId, InputTextStyle, PermissionOverwrite, PermissionOverwriteType, Permissions, RoleId, UserId,
};
use std::time::{Duration, Instant};

pub const MAX_FORMS: usize = 10;
pub const MAX_QUESTIONS: usize = 5;
pub const MAX_LISTS: usize = 20;
pub const MAX_ITEMS: i64 = 50;
pub const MAX_UNDECIDED: i64 = 5;
pub const TRANSCRIPT_MAX: u8 = 10; // pages of 100 messages
pub const AFK_COOLDOWN: Duration = Duration::from_secs(30);

fn bad<T>(m: &str) -> Result<T, UserError> {
    Err(UserError(m.into()))
}

fn len(t: &str) -> usize {
    t.chars().count()
}

// ---- Suggestions ----

pub fn validate_suggestion(text: &str) -> Result<(), UserError> {
    if text.trim().is_empty() || len(text) > 1000 { bad("A suggestion is 1 to 1,000 characters.") } else { Ok(()) }
}

/// The status a staff verb sets.
pub fn status_for(verb: &str) -> Option<&'static str> {
    match verb {
        "approve" => Some("approved"),
        "deny" => Some("denied"),
        "consider" => Some("considered"),
        _ => None,
    }
}

fn status_text(status: &str) -> &'static str {
    match status {
        "approved" => "Approved",
        "denied" => "Denied",
        "considered" => "Under consideration",
        _ => "Open for votes",
    }
}

fn status_colour(status: &str) -> u32 {
    match status {
        "approved" => 0x57f287,
        "denied" => 0xed4245,
        "considered" => 0xf0b232,
        _ => Tone::Panel.colour(),
    }
}

pub fn suggestion_embed(s: &Suggestion, author: &str, decider: Option<&str>) -> CreateEmbed {
    let mut body = format!("{}\n\n**Status:** {}", cut(s.text.clone(), 1000), status_text(&s.status));
    if !s.reason.is_empty() {
        body.push_str(&format!("\n**Reason:** {}", cut(s.reason.clone(), 500)));
    }
    let mut footer = format!("Suggested by {author}");
    if let Some(d) = decider {
        footer.push_str(&format!(" · decided by {d}"));
    }
    CreateEmbed::new().colour(status_colour(&s.status)).title(format!("💡 Suggestion #{}", s.id)).description(body).footer(CreateEmbedFooter::new(footer))
}

/// Vote buttons with their counts as text; none once the suggestion is approved or denied.
pub fn suggestion_components(s: &Suggestion, up: i64, down: i64) -> Vec<CreateActionRow> {
    if matches!(s.status.as_str(), "approved" | "denied") {
        return vec![];
    }
    vec![CreateActionRow::Buttons(vec![
        CreateButton::new(format!("su:{}:u", s.id)).label(format!("▲ {up}")).style(ButtonStyle::Secondary),
        CreateButton::new(format!("su:{}:d", s.id)).label(format!("▼ {down}")).style(ButtonStyle::Secondary),
    ])]
}

/// `su:<id>:u|d` to (suggestion id, +1 or -1).
pub fn parse_su(id: &str) -> Option<(i64, i16)> {
    let mut p = id.strip_prefix("su:")?.split(':');
    let n = p.next()?.parse().ok()?;
    let v = match p.next()? {
        "u" => 1,
        "d" => -1,
        _ => return None,
    };
    p.next().is_none().then_some((n, v))
}

// ---- Forms ----

/// One question per line; a leading `?` makes it a long answer. 1 to 5 questions of up to 45 characters.
pub fn parse_questions(raw: &str) -> Result<(Vec<String>, Vec<bool>), UserError> {
    let mut qs = vec![];
    let mut long = vec![];
    for line in raw.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let (is_long, q) = match line.strip_prefix('?') {
            Some(rest) => (true, rest.trim()),
            None => (false, line),
        };
        if q.is_empty() || len(q) > 45 {
            return bad("Each question is 1 to 45 characters (Discord's limit for a pop-up label).");
        }
        qs.push(q.to_string());
        long.push(is_long);
    }
    if qs.is_empty() || qs.len() > MAX_QUESTIONS {
        return bad("A form has 1 to 5 questions, one per line. Start a line with ? for a long answer.");
    }
    Ok((qs, long))
}

pub fn validate_form(name: &str, title: &str) -> Result<(), UserError> {
    if !valid_name(name) {
        return bad("Names use lowercase letters, digits, - and _ (up to 32).");
    }
    if title.trim().is_empty() || len(title) > 45 {
        return bad("The title is 1 to 45 characters (it is the pop-up's title).");
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fm {
    /// The button on a posted form.
    Open(i64),
    /// The pop-up's own id.
    Submit(i64),
}

pub fn fm_id(f: Fm) -> String {
    match f {
        Fm::Open(i) => format!("fm:{i}"),
        Fm::Submit(i) => format!("fm:m:{i}"),
    }
}

pub fn parse_fm(id: &str) -> Option<Fm> {
    let rest = id.strip_prefix("fm:")?;
    match rest.strip_prefix("m:") {
        Some(n) => n.parse().ok().map(Fm::Submit),
        None => rest.parse().ok().map(Fm::Open),
    }
}

pub fn form_modal(f: &Form) -> CreateModal {
    let rows = f
        .questions
        .iter()
        .enumerate()
        .map(|(i, q)| {
            let long = f.long_answer.get(i).copied().unwrap_or(false);
            CreateActionRow::InputText(CreateInputText::new(if long { InputTextStyle::Paragraph } else { InputTextStyle::Short }, cut(q.clone(), 45), format!("q{i}")).max_length(if long { 1000 } else { 300 }).required(true))
        })
        .collect::<Vec<_>>();
    CreateModal::new(fm_id(Fm::Submit(f.id)), cut(f.title.clone(), 45)).components(rows)
}

pub fn form_post(f: &Form) -> (CreateEmbed, Vec<CreateActionRow>) {
    let e = CreateEmbed::new().colour(Tone::Panel.colour()).title(format!("📝 {}", cut(f.title.clone(), 240))).description(format!("{} question{}. Press the button to answer.", f.questions.len(), if f.questions.len() == 1 { "" } else { "s" }));
    (e, vec![CreateActionRow::Buttons(vec![CreateButton::new(fm_id(Fm::Open(f.id))).label("Fill in the form").style(ButtonStyle::Primary)])])
}

/// The answers as staff see them.
pub fn response_embed(f: &Form, user_id: i64, answers: &[String]) -> CreateEmbed {
    let mut e = CreateEmbed::new().colour(Tone::Panel.colour()).title(format!("📝 {}", cut(f.title.clone(), 240))).description(format!("From <@{user_id}>"));
    for (q, a) in f.questions.iter().zip(answers) {
        let a = if a.trim().is_empty() { "—".to_string() } else { cut(a.clone(), 1024) };
        e = e.field(cut(q.clone(), 256), a, false);
    }
    e
}

// ---- Tickets ----

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tk {
    Open,
    Submit,
    Close(i64),
}

pub fn tk_id(t: Tk) -> String {
    match t {
        Tk::Open => "tk:o".into(),
        Tk::Submit => "tk:m".into(),
        Tk::Close(i) => format!("tk:c:{i}"),
    }
}

pub fn parse_tk(id: &str) -> Option<Tk> {
    match id.strip_prefix("tk:")? {
        "o" => Some(Tk::Open),
        "m" => Some(Tk::Submit),
        c => c.strip_prefix("c:")?.parse().ok().map(Tk::Close),
    }
}

pub fn ticket_channel_name(id: i64) -> String {
    format!("ticket-{id:04}")
}

pub fn validate_subject(s: &str) -> Result<(), UserError> {
    if s.trim().is_empty() || len(s) > 100 { bad("Give a subject of 1 to 100 characters.") } else { Ok(()) }
}

/// Who sees a ticket channel: nobody by default, then the member, the staff roles and the bot.
pub fn overwrites(guild: GuildId, bot: UserId, member: UserId, staff_roles: &[i64]) -> Vec<PermissionOverwrite> {
    let see = Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES | Permissions::READ_MESSAGE_HISTORY | Permissions::ATTACH_FILES | Permissions::EMBED_LINKS;
    let mut v = vec![PermissionOverwrite { allow: Permissions::empty(), deny: Permissions::VIEW_CHANNEL, kind: PermissionOverwriteType::Role(RoleId::new(guild.get())) }];
    v.push(PermissionOverwrite { allow: see, deny: Permissions::empty(), kind: PermissionOverwriteType::Member(member) });
    v.extend(staff_roles.iter().filter(|r| **r as u64 != guild.get()).map(|r| PermissionOverwrite { allow: see | Permissions::MANAGE_MESSAGES, deny: Permissions::empty(), kind: PermissionOverwriteType::Role(RoleId::new(*r as u64)) }));
    v.push(PermissionOverwrite { allow: see | Permissions::MANAGE_CHANNELS | Permissions::MANAGE_MESSAGES, deny: Permissions::empty(), kind: PermissionOverwriteType::Member(bot) });
    v
}

pub fn ticket_panel() -> (CreateEmbed, Vec<CreateActionRow>) {
    let e = CreateEmbed::new().colour(Tone::Panel.colour()).title("🎫 Support").description("Need help? Press the button and tell us what it's about. A private channel opens for you and the staff.");
    (e, vec![CreateActionRow::Buttons(vec![CreateButton::new(tk_id(Tk::Open)).label("Open a ticket").style(ButtonStyle::Primary)])])
}

pub fn ticket_modal() -> CreateModal {
    CreateModal::new(tk_id(Tk::Submit), "Open a ticket").components(vec![CreateActionRow::InputText(CreateInputText::new(InputTextStyle::Short, "What is this about?", "subject").max_length(100).required(true))])
}

pub fn ticket_welcome(t: &Ticket) -> (CreateEmbed, Vec<CreateActionRow>) {
    let e = CreateEmbed::new()
        .colour(Tone::Panel.colour())
        .title(format!("🎫 Ticket #{}", t.id))
        .description(format!("Opened by <@{}>. Staff will be with you soon.\n**Subject:** {}", t.user_id, cut(t.subject.clone(), 200)));
    (e, vec![CreateActionRow::Buttons(vec![CreateButton::new(tk_id(Tk::Close(t.id))).label("Close ticket").style(ButtonStyle::Danger)])])
}

/// A plain-text copy of the conversation: a header, then `[time] author: text` lines.
pub fn transcript_text(t: &Ticket, closer: &str, lines: &[(DateTime<Utc>, String, String)]) -> String {
    let mut out = format!(
        "Ticket #{} — {}\nOpened by user {} on {}\nClosed by {} on {}\n{}\n\n",
        t.id,
        t.subject,
        t.user_id,
        t.created_at.format("%Y-%m-%d %H:%M UTC"),
        closer,
        t.closed_at.unwrap_or_else(Utc::now).format("%Y-%m-%d %H:%M UTC"),
        if t.close_reason.is_empty() { String::new() } else { format!("Reason: {}", t.close_reason) }
    );
    for (at, who, text) in lines {
        out.push_str(&format!("[{}] {}: {}\n", at.format("%Y-%m-%d %H:%M"), who, text));
    }
    out
}

/// Keeps a transcript under Discord's upload limit, cutting on a character boundary.
pub fn cap_bytes(s: String, max: usize) -> String {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n[transcript cut]", &s[..end])
}

pub fn ticket_log_embed(t: &Ticket, closer: &str, messages: usize) -> CreateEmbed {
    CreateEmbed::new()
        .colour(Tone::Panel.colour())
        .title(format!("🎫 Ticket #{} closed", t.id))
        .description(format!("**Opened by:** <@{}>\n**Subject:** {}\n**Closed by:** {}\n**Messages:** {messages}{}", t.user_id, cut(t.subject.clone(), 200), closer, if t.close_reason.is_empty() { String::new() } else { format!("\n**Reason:** {}", cut(t.close_reason.clone(), 300)) }))
}

// ---- Lists ----

pub fn validate_item(text: &str) -> Result<(), UserError> {
    if text.trim().is_empty() || len(text) > 200 { bad("An item is 1 to 200 characters.") } else { Ok(()) }
}

/// The item with 1-based `number`.
pub fn item_by_number(items: &[ListItem], number: i64) -> Option<&ListItem> {
    usize::try_from(number).ok().filter(|n| *n >= 1).and_then(|n| items.get(n - 1))
}

pub fn list_embed(l: &MemberList, items: &[ListItem]) -> CreateEmbed {
    let done = items.iter().filter(|i| i.done).count();
    let body = if items.is_empty() {
        "Nothing here yet.".to_string()
    } else {
        items.iter().enumerate().map(|(i, it)| if it.done { format!("{}. ☑ ~~{}~~", i + 1, it.text) } else { format!("{}. ☐ {}", i + 1, it.text) }).collect::<Vec<_>>().join("\n")
    };
    CreateEmbed::new()
        .colour(Tone::Panel.colour())
        .title(format!("📋 {}", l.name))
        .description(cut(body, 4096))
        .footer(CreateEmbedFooter::new(format!("{done} of {} done · {}", items.len(), if l.open { "anyone can edit" } else { "staff edit" })))
}

// ---- AFK ----

pub fn clean_reason(r: &str) -> String {
    cut(r.trim().replace('\n', " "), 100)
}

/// A reply once per `AFK_COOLDOWN` per channel.
pub fn cooldown_ok(last: Option<Instant>, now: Instant) -> bool {
    last.is_none_or(|l| now.duration_since(l) >= AFK_COOLDOWN)
}

pub fn afk_embed(away: &[(i64, String, DateTime<Utc>)]) -> Option<CreateEmbed> {
    if away.is_empty() {
        return None;
    }
    let lines: Vec<String> = away
        .iter()
        .take(10)
        .map(|(u, r, since)| format!("<@{u}> is AFK{} — since <t:{}:R>", if r.is_empty() { String::new() } else { format!(": {}", cut(r.clone(), 100)) }, since.timestamp()))
        .collect();
    Some(CreateEmbed::new().colour(Tone::Panel.colour()).title("🌙 Away").description(lines.join("\n")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn sug(status: &str) -> Suggestion {
        Suggestion { id: 14, guild_id: 1, channel_id: 2, message_id: None, user_id: 5, text: "More cats".into(), status: status.into(), reason: String::new(), decided_by: None, created_at: Utc::now() }
    }

    fn form() -> Form {
        Form { id: 3, guild_id: 1, name: "fb".into(), title: "Feedback".into(), questions: vec!["Went well?".into(), "Change?".into()], long_answer: vec![false, true], channel_id: 9, once: false, enabled: true }
    }

    fn ticket() -> Ticket {
        Ticket { id: 42, guild_id: 1, user_id: 5, channel_id: Some(8), subject: "rules".into(), status: "open".into(), closed_by: None, close_reason: String::new(), created_at: Utc.with_ymd_and_hms(2026, 12, 13, 10, 0, 0).unwrap(), closed_at: None }
    }

    #[test]
    fn suggestion_rules_and_ids() {
        assert!(validate_suggestion("ok").is_ok() && validate_suggestion(" ").is_err() && validate_suggestion(&"x".repeat(1001)).is_err());
        assert_eq!((status_for("approve"), status_for("deny"), status_for("consider"), status_for("x")), (Some("approved"), Some("denied"), Some("considered"), None));
        assert_eq!(parse_su("su:14:u"), Some((14, 1)));
        assert_eq!(parse_su("su:14:d"), Some((14, -1)));
        assert_eq!((parse_su("su:x:u"), parse_su("su:14:z"), parse_su("su:14:u:x"), parse_su("tk:o")), (None, None, None, None));
    }

    #[test]
    fn suggestion_views_follow_status() {
        let v = serde_json::to_value(suggestion_embed(&sug("considered"), "Nova", Some("Rowan"))).unwrap();
        assert_eq!(v["color"], 0xf0b232);
        assert!(v["description"].as_str().unwrap().contains("Under consideration") && v["footer"]["text"].as_str().unwrap().contains("decided by Rowan"));
        let mut s = sug("denied");
        s.reason = "Not now".into();
        assert!(serde_json::to_value(suggestion_embed(&s, "Nova", None)).unwrap()["description"].as_str().unwrap().contains("**Reason:** Not now"));
        let rows = serde_json::to_value(suggestion_components(&sug("open"), 12, 3)).unwrap();
        let labels: Vec<&str> = rows[0]["components"].as_array().unwrap().iter().map(|c| c["label"].as_str().unwrap()).collect();
        assert_eq!(labels, ["▲ 12", "▼ 3"], "counts are text");
        assert!(suggestion_components(&sug("approved"), 1, 1).is_empty() && suggestion_components(&sug("denied"), 1, 1).is_empty());
        assert!(!suggestion_components(&sug("considered"), 1, 1).is_empty(), "still votable while considered");
    }

    #[test]
    fn question_parsing() {
        let (q, l) = parse_questions("What went well?\n?What should change?\n\n  ").unwrap();
        assert_eq!((q, l), (vec!["What went well?".to_string(), "What should change?".to_string()], vec![false, true]));
        assert!(parse_questions("").is_err() && parse_questions("a\nb\nc\nd\ne\nf").is_err());
        assert!(parse_questions(&"x".repeat(46)).is_err() && parse_questions("?").is_err());
        assert!(parse_questions(&"x".repeat(45)).is_ok());
        assert!(validate_form("fb", "Feedback").is_ok() && validate_form("Bad Name", "T").is_err() && validate_form("fb", "").is_err() && validate_form("fb", &"x".repeat(46)).is_err());
    }

    #[test]
    fn form_ids_and_views() {
        assert_eq!(parse_fm(&fm_id(Fm::Open(3))), Some(Fm::Open(3)));
        assert_eq!(parse_fm(&fm_id(Fm::Submit(3))), Some(Fm::Submit(3)));
        assert_eq!((parse_fm("fm:x"), parse_fm("fm:m:x"), parse_fm("su:1")), (None, None, None));
        let v = serde_json::to_value(form_modal(&form())).unwrap();
        assert_eq!(v["custom_id"], "fm:m:3");
        let comps = v["components"].as_array().unwrap();
        assert_eq!(comps.len(), 2);
        assert_eq!(comps[1]["components"][0]["style"], 2, "long answers are paragraphs");
        let (e, rows) = form_post(&form());
        assert!(serde_json::to_value(&e).unwrap()["description"].as_str().unwrap().contains("2 questions"));
        assert_eq!(serde_json::to_value(&rows).unwrap()[0]["components"][0]["custom_id"], "fm:3");
        let r = serde_json::to_value(response_embed(&form(), 5, &["yes".into(), " ".into()])).unwrap();
        assert_eq!(r["fields"][0]["value"], "yes");
        assert_eq!(r["fields"][1]["value"], "—", "empty answers never produce an empty field");
        assert!(r["description"].as_str().unwrap().contains("<@5>"));
    }

    #[test]
    fn ticket_rules() {
        assert_eq!(ticket_channel_name(42), "ticket-0042");
        assert_eq!(ticket_channel_name(12345), "ticket-12345");
        assert_eq!((parse_tk("tk:o"), parse_tk("tk:m"), parse_tk("tk:c:42"), parse_tk("tk:c:x"), parse_tk("fm:1")), (Some(Tk::Open), Some(Tk::Submit), Some(Tk::Close(42)), None, None));
        assert_eq!(tk_id(Tk::Close(7)), "tk:c:7");
        assert!(validate_subject("help").is_ok() && validate_subject("").is_err() && validate_subject(&"x".repeat(101)).is_err());
        let ov = overwrites(GuildId::new(100), UserId::new(1), UserId::new(5), &[30, 31]);
        assert_eq!(ov.len(), 5);
        assert!(matches!(ov[0].kind, PermissionOverwriteType::Role(r) if r.get() == 100) && ov[0].deny.contains(Permissions::VIEW_CHANNEL), "@everyone is denied");
        assert!(matches!(ov[1].kind, PermissionOverwriteType::Member(m) if m.get() == 5) && ov[1].allow.contains(Permissions::VIEW_CHANNEL));
        assert!(ov.iter().filter(|o| matches!(o.kind, PermissionOverwriteType::Role(r) if r.get() != 100)).count() == 2);
        assert!(ov.last().unwrap().allow.contains(Permissions::MANAGE_CHANNELS), "the bot can delete it");
        assert!(!ov[1].allow.contains(Permissions::MANAGE_CHANNELS) && !ov[1].allow.contains(Permissions::MENTION_EVERYONE), "members get no power");
        let (e, rows) = ticket_welcome(&ticket());
        assert!(serde_json::to_value(e).unwrap()["description"].as_str().unwrap().contains("<@5>"));
        assert_eq!(serde_json::to_value(rows).unwrap()[0]["components"][0]["custom_id"], "tk:c:42");
        assert_eq!(serde_json::to_value(ticket_modal()).unwrap()["components"].as_array().unwrap().len(), 1);
        assert_eq!(serde_json::to_value(ticket_panel().1).unwrap()[0]["components"][0]["custom_id"], "tk:o");
    }

    #[test]
    fn everyone_and_managed_roles_never_widen_ticket_access() {
        let ov = overwrites(GuildId::new(100), UserId::new(1), UserId::new(5), &[100, 30]);
        let on_everyone: Vec<_> = ov.iter().filter(|o| matches!(o.kind, PermissionOverwriteType::Role(r) if r.get() == 100)).collect();
        assert_eq!(on_everyone.len(), 1, "@everyone is never a staff role");
        assert!(on_everyone[0].deny.contains(Permissions::VIEW_CHANNEL) && on_everyone[0].allow.is_empty());
    }

    #[test]
    fn transcripts_are_capped_on_a_char_boundary() {
        assert_eq!(cap_bytes("short".into(), 100), "short");
        let big = "é".repeat(100);
        let capped = cap_bytes(big, 51);
        assert!(capped.len() <= 51 + 20 && capped.ends_with("[transcript cut]"), "{}", capped.len());
    }

    #[test]
    fn transcript_has_header_and_lines() {
        let mut t = ticket();
        t.closed_at = Some(Utc.with_ymd_and_hms(2026, 12, 13, 11, 0, 0).unwrap());
        t.close_reason = "solved".into();
        let at = Utc.with_ymd_and_hms(2026, 12, 13, 10, 5, 0).unwrap();
        let out = transcript_text(&t, "Rowan", &[(at, "Nova".into(), "hello".into())]);
        assert!(out.contains("Ticket #42 — rules") && out.contains("Closed by Rowan on 2026-12-13 11:00 UTC") && out.contains("Reason: solved"));
        assert!(out.contains("[2026-12-13 10:05] Nova: hello"));
        let l = serde_json::to_value(ticket_log_embed(&t, "Rowan", 12)).unwrap();
        assert!(l["description"].as_str().unwrap().contains("**Messages:** 12"));
    }

    #[test]
    fn list_rendering() {
        let l = MemberList { id: 1, guild_id: 1, name: "todo".into(), open: true, created_by: 5 };
        let it = |id, text: &str, done| ListItem { id, list_id: 1, text: text.into(), done, added_by: 5 };
        let items = vec![it(10, "milk", true), it(11, "eggs", false)];
        let v = serde_json::to_value(list_embed(&l, &items)).unwrap();
        assert_eq!(v["description"], "1. ☑ ~~milk~~\n2. ☐ eggs");
        assert_eq!(v["footer"]["text"], "1 of 2 done · anyone can edit");
        assert_eq!(serde_json::to_value(list_embed(&l, &[])).unwrap()["description"], "Nothing here yet.");
        assert_eq!(item_by_number(&items, 2).map(|i| i.id), Some(11));
        assert!(item_by_number(&items, 0).is_none() && item_by_number(&items, 3).is_none() && item_by_number(&items, -1).is_none());
        assert!(validate_item("x").is_ok() && validate_item("").is_err() && validate_item(&"x".repeat(201)).is_err());
    }

    #[test]
    fn afk_text_and_cooldown() {
        assert_eq!(clean_reason("  lunch\nbreak "), "lunch break");
        assert!(clean_reason(&"x".repeat(200)).chars().count() <= 100);
        assert!(afk_embed(&[]).is_none());
        let since = Utc.with_ymd_and_hms(2026, 12, 13, 10, 0, 0).unwrap();
        let v = serde_json::to_value(afk_embed(&[(5, "dentist".into(), since), (6, String::new(), since)]).unwrap()).unwrap();
        let d = v["description"].as_str().unwrap();
        assert!(d.contains("<@5> is AFK: dentist — since <t:") && d.contains("<@6> is AFK — since"), "{d}");
        let t0 = Instant::now();
        assert!(cooldown_ok(None, t0) && !cooldown_ok(Some(t0), t0) && cooldown_ok(Some(t0), t0 + AFK_COOLDOWN));
    }
}
