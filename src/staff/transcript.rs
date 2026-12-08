//! Self-contained .html transcript of a closed modmail ticket.

use std::collections::HashMap;

use chrono::{DateTime, Utc};

use super::store::{MsgKind, StoredFile, Ticket, TicketMessage};

pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

pub fn file_name(t: &Ticket, member_name: &str) -> String {
    let mut user: String = member_name
        .to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    if user.is_empty() {
        user = "user".into();
    }
    format!("modmail-{}-{}.html", t.number, user)
}

pub fn human_size(n: i64) -> String {
    let n = n.max(0) as f64;
    if n < 1024.0 {
        format!("{} B", n as i64)
    } else if n < 1024.0 * 1024.0 {
        format!("{:.1} KB", n / 1024.0)
    } else {
        format!("{:.1} MB", n / 1024.0 / 1024.0)
    }
}

fn time(t: DateTime<Utc>) -> String {
    t.format("%Y-%m-%d %H:%M UTC").to_string()
}

fn name_of(names: &HashMap<i64, String>, id: i64) -> String {
    names.get(&id).cloned().unwrap_or_else(|| format!("User {id}"))
}

fn by(names: &HashMap<i64, String>, id: Option<i64>) -> String {
    match id {
        Some(0) | None => "unknown".into(),
        Some(id) => name_of(names, id),
    }
}

const STYLE: &str = "body{background:#313338;color:#dbdee1;font-family:sans-serif;margin:0;padding:24px}\
.head{border-bottom:1px solid #3f4147;padding-bottom:12px;margin-bottom:16px}\
.head h1{font-size:20px;margin:0 0 8px}.head div{color:#949ba4;font-size:14px}\
.msg{display:flex;gap:12px;padding:6px 0}\
.av{width:40px;height:40px;border-radius:50%;background:#5865f2;color:#fff;display:flex;align-items:center;justify-content:center;font-weight:bold;flex:none}\
.who{font-weight:600}.when{color:#949ba4;font-size:12px;margin-left:8px}\
.tag{color:#949ba4;font-size:12px;margin-left:8px}\
.internal .body{background:#2b2d31;border-left:3px solid #f0b232;padding:6px 8px}\
.body{overflow-wrap:anywhere;white-space:pre-wrap}\
.file{display:inline-block;background:#2b2d31;border:1px solid #3f4147;border-radius:4px;padding:4px 8px;margin:6px 6px 0 0;font-size:13px}";

pub fn render(
    t: &Ticket,
    member_name: &str,
    names: &HashMap<i64, String>,
    msgs: &[(TicketMessage, Vec<StoredFile>)],
) -> String {
    let closed = match t.closed_at {
        Some(at) => format!("Closed by: {} · {}", escape(&by(names, t.closed_by)), time(at)),
        None => "Closed: still open".to_string(),
    };
    let mut h = format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>Modmail #{n}</title><style>{STYLE}</style></head><body>\
         <div class=\"head\"><h1>Modmail #{n}</h1>\
         <div>Member: {m}</div><div>Opened by: {ob} · {oa}</div><div>{closed}</div></div>",
        n = t.number,
        m = escape(member_name),
        ob = escape(&by(names, t.opened_by)),
        oa = time(t.created_at),
    );
    for (m, files) in msgs {
        let name = name_of(names, m.author_id);
        let initial = name.chars().next().map_or("?".to_string(), |c| c.to_uppercase().to_string());
        let marker = match m.kind {
            MsgKind::Member => String::new(),
            MsgKind::Reply => "sent to member".into(),
            MsgKind::AnonReply => format!("sent anonymously as Staff · by {name}"),
            MsgKind::Internal => "internal".into(),
        };
        let class = if m.kind == MsgKind::Internal { "msg internal" } else { "msg" };
        h.push_str(&format!(
            "<div class=\"{class}\"><div class=\"av\">{}</div><div><span class=\"who\">{}</span><span class=\"when\">{}</span>",
            escape(&initial),
            escape(&name),
            time(m.created_at),
        ));
        if !marker.is_empty() {
            h.push_str(&format!("<span class=\"tag\">{}</span>", escape(&marker)));
        }
        h.push_str(&format!("<div class=\"body\">{}</div>", escape(&m.content.replace('\r', "")).replace('\n', "<br>")));
        for f in files {
            // store rule: dm None means an internal file that is not kept
            let kept = if f.dm.is_none() { " · not kept" } else { "" };
            h.push_str(&format!(
                "<span class=\"file\">{} · {}{}</span>",
                escape(&f.name),
                human_size(f.size),
                kept
            ));
        }
        h.push_str("</div></div>");
    }
    h.push_str("</body></html>");
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ticket() -> Ticket {
        Ticket {
            guild_id: 1,
            number: 42,
            member_id: 7,
            kind: "general".into(),
            case_number: None,
            status: "closed".into(),
            opened_by: Some(7),
            closed_by: Some(0),
            channel_id: None,
            card_channel: None,
            card_message: None,
            sticky_message: None,
            created_at: Utc::now(),
            closed_at: Some(Utc::now()),
            preserved: false,
            purge_at: None,
        }
    }

    fn msg(kind: MsgKind, author: i64, content: &str) -> TicketMessage {
        TicketMessage { id: 1, author_id: author, kind, content: content.into(), created_at: Utc::now() }
    }

    fn file(dm: Option<(i64, i64, i64)>) -> StoredFile {
        StoredFile {
            id: 1,
            message_id: 1,
            author_id: 9,
            kind: MsgKind::Internal,
            created_at: Utc::now(),
            name: "log.txt".into(),
            size: 1536,
            content_type: None,
            dm,
        }
    }

    #[test]
    fn transcript_escapes_html() {
        let names = HashMap::from([(9, "</div>&".to_string())]);
        let m = msg(MsgKind::Reply, 9, "<script>alert(1)</script> \" '");
        let mut f = file(Some((1, 2, 3)));
        f.name = "<b>\".txt".into();
        let out = render(&ticket(), "<i>Riya", &names, &[(m, vec![f])]);
        assert!(out.contains("&lt;i&gt;Riya"));
        assert!(out.contains("&lt;b&gt;&quot;.txt"));
        assert!(out.contains("&quot; &#39;"));
        assert!(!out.contains("<script"));
        assert!(out.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
        assert!(out.contains("&lt;/div&gt;&amp;"));
    }

    #[test]
    fn transcript_has_no_urls() {
        let out = render(&ticket(), "Riya", &HashMap::new(), &[(msg(MsgKind::Member, 7, "hi"), vec![])]);
        assert!(!out.contains("http"));
    }

    #[test]
    fn transcript_markers() {
        let names = HashMap::from([(9, "Sam".to_string())]);
        let msgs = vec![
            (msg(MsgKind::Reply, 9, "a"), vec![]),
            (msg(MsgKind::AnonReply, 9, "b"), vec![]),
            (msg(MsgKind::Internal, 9, "c"), vec![file(None)]),
        ];
        let out = render(&ticket(), "Riya", &names, &msgs);
        assert!(out.contains("<span class=\"tag\">sent to member</span>"));
        assert!(out.contains("<span class=\"tag\">sent anonymously as Staff · by Sam</span>"));
        assert!(out.contains("<span class=\"tag\">internal</span>"));
        let plain = render(&ticket(), "R", &names, &[(msg(MsgKind::Member, 7, "hi"), vec![])]);
        assert!(!plain.contains("class=\"tag\""));
        assert!(out.contains("log.txt · 1.5 KB · not kept"));
        assert!(out.contains("Closed by: unknown"));
        assert!(out.contains("Opened by: User 7"));
    }

    #[test]
    fn not_kept_follows_dm() {
        let m = || msg(MsgKind::Reply, 9, "x");
        let kept = render(&ticket(), "R", &HashMap::new(), &[(m(), vec![file(Some((1, 2, 3)))])]);
        assert!(!kept.contains("not kept"));
        let gone = render(&ticket(), "R", &HashMap::new(), &[(m(), vec![file(None)])]);
        assert!(gone.contains("not kept"));
    }

    #[test]
    fn open_ticket_header() {
        let mut t = ticket();
        t.closed_at = None;
        let out = render(&t, "R", &HashMap::new(), &[]);
        assert!(out.contains("Closed: still open"));
        assert!(!out.contains("Closed by"));
    }

    #[test]
    fn crlf_normalized() {
        let out = render(&ticket(), "R", &HashMap::new(), &[(msg(MsgKind::Member, 7, "a\r\nb"), vec![])]);
        assert!(out.contains("a<br>b"));
    }

    #[test]
    fn file_name_sanitized() {
        assert_eq!(file_name(&ticket(), "Riya ✨"), "modmail-42-riya.html");
    }

    #[test]
    fn long_message_kept() {
        let text = "a".repeat(4000);
        let out = render(&ticket(), "R", &HashMap::new(), &[(msg(MsgKind::Member, 7, &text), vec![])]);
        assert!(out.contains(&text));
    }
}
