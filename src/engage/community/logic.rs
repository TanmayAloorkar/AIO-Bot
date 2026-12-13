//! Pure logic for community interaction: validation, ids, schedules and the embeds, buttons and pop-ups built from stored data.

use crate::reply::Tone;
use crate::utility::community::logic::parse_questions;
use crate::utility::roles::logic::cut;
use crate::UserError;
use chrono::{DateTime, Datelike, Duration as Span, Timelike, Utc};
use poise::serenity_prelude::{ButtonStyle, PermissionOverwrite, PermissionOverwriteType, Permissions, CreateActionRow, CreateButton, CreateEmbed, CreateEmbedAuthor, CreateEmbedFooter, CreateInputText, CreateModal, InputTextStyle};
use std::time::Duration;

pub const MAX_ANNOUNCE_CHANNELS: usize = 5;
pub const MAX_QUESTIONS: i64 = 200;
pub const MAX_SUBS: i64 = 2000;
pub const MAIL_GAP: Duration = Duration::from_millis(1100);
pub const STAR_MAX: i32 = 25;
/// One mail being sent plus one waiting; more are dropped so a burst of posts can't flood DMs.
pub const MAIL_QUEUE_MAX: usize = 2;

fn bad<T>(m: &str) -> Result<T, UserError> {
    Err(UserError(m.into()))
}

fn len(t: &str) -> usize {
    t.chars().count()
}

fn http(u: &str) -> bool {
    (u.starts_with("https://") || u.starts_with("http://")) && !u.contains(char::is_whitespace) && len(u) <= 500
}

// ---- Announcements ----

pub fn validate_announcement(title: &str, body: &str, image: &str) -> Result<(), UserError> {
    if title.trim().is_empty() || len(title) > 256 {
        return bad("The title is 1 to 256 characters.");
    }
    if body.trim().is_empty() || len(body) > 4000 {
        return bad("The message is 1 to 4,000 characters.");
    }
    if !image.trim().is_empty() && !http(image.trim()) {
        return bad("The image must be a web link starting with https://.");
    }
    Ok(())
}

pub fn announcement_embed(title: &str, body: &str, image: &str, by: &str) -> CreateEmbed {
    let mut e = CreateEmbed::new().colour(Tone::Panel.colour()).title(cut(title.trim().to_string(), 256)).description(cut(body.trim().to_string(), 4000)).footer(CreateEmbedFooter::new(format!("Announcement by {by}")));
    if !image.trim().is_empty() {
        e = e.image(image.trim());
    }
    e
}

/// The channel a staff member may announce in: the one asked for, else the first designated; it must be designated.
pub fn announce_target(designated: &[i64], asked: Option<i64>) -> Result<i64, UserError> {
    match (asked, designated.first()) {
        (_, None) => bad("No announcement channels are set up yet. Add one in the panel or on the dashboard."),
        (Some(c), _) if designated.contains(&c) => Ok(c),
        (Some(_), _) => bad("That isn't a designated announcement channel."),
        (None, Some(first)) => Ok(*first),
    }
}

// ---- Questions ----

pub fn validate_question(text: &str) -> Result<(), UserError> {
    if text.trim().is_empty() || len(text) > 300 { bad("A question is 1 to 300 characters.") } else { Ok(()) }
}

pub fn validate_kind(kind: &str) -> Result<&'static str, UserError> {
    match kind {
        "daily" => Ok("daily"),
        "weekly" => Ok("weekly"),
        _ => bad("The kind is daily or weekly."),
    }
}

pub fn question_embed(kind: &str, text: &str) -> CreateEmbed {
    let (title, foot) = if kind == "weekly" { ("Question of the week", "Weekly discussion // answer below") } else { ("Question of the day", "Daily question // answer below") };
    CreateEmbed::new().colour(Tone::Panel.colour()).title(title).description(cut(text.to_string(), 300)).footer(CreateEmbedFooter::new(foot))
}

pub fn validate_hour(h: i64) -> Result<(), UserError> {
    if (0..=23).contains(&h) { Ok(()) } else { bad("The hour is 0 to 23 (server time).") }
}

pub const DAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

fn local(now: DateTime<Utc>, offset_mins: i32) -> DateTime<Utc> {
    now + Span::minutes(offset_mins.into())
}

/// The marker for today's daily question when it is due (the hour has come and today's wasn't posted), else `None`.
pub fn due_daily(now: DateTime<Utc>, offset_mins: i32, hour: i32, last: &str) -> Option<String> {
    let l = local(now, offset_mins);
    let key = l.format("%Y-%m-%d").to_string();
    (l.hour() as i32 >= hour && key != last).then_some(key)
}

/// The marker for this week's question when it is due: the weekday and hour have come (a missed slot is posted late, same week).
pub fn due_weekly(now: DateTime<Utc>, offset_mins: i32, day: i32, hour: i32, last: &str) -> Option<String> {
    let l = local(now, offset_mins);
    let key = format!("{}-W{:02}", l.iso_week().year(), l.iso_week().week());
    ((l.weekday().num_days_from_monday() as i32, l.hour() as i32) >= (day, hour) && key != last).then_some(key)
}

/// When the next daily question is due, as a Discord timestamp base (unix seconds), for the dashboard and panel.
pub fn next_daily(now: DateTime<Utc>, offset_mins: i32, hour: i32, last: &str) -> i64 {
    let l = local(now, offset_mins);
    let posted_today = l.format("%Y-%m-%d").to_string() == last;
    let mut day = l.date_naive();
    if posted_today || l.hour() as i32 >= hour {
        day = day.succ_opt().expect("a date");
    }
    let at = DateTime::<Utc>::from_naive_utc_and_offset(day.and_hms_opt(hour as u32, 0, 0).expect("hour validated"), Utc);
    (at - Span::minutes(offset_mins.into())).timestamp()
}

// ---- Introductions ----

pub fn parse_prompts(raw: &str) -> Result<(Vec<String>, Vec<bool>), UserError> {
    parse_questions(raw).map_err(|_| UserError("Introductions have 1 to 5 prompts, one per line, each up to 45 characters. Start a line with ? for a long answer.".into()))
}

/// The pop-up for an introduction (prompts joined as they are stored, `?` marking long answers).
pub fn intro_modal(prompts_text: &str) -> Result<CreateModal, UserError> {
    let (qs, long) = parse_prompts(prompts_text)?;
    let rows: Vec<CreateActionRow> = qs
        .iter()
        .enumerate()
        .map(|(i, q)| {
            let l = long[i];
            CreateActionRow::InputText(CreateInputText::new(if l { InputTextStyle::Paragraph } else { InputTextStyle::Short }, cut(q.clone(), 45), format!("p{i}")).max_length(if l { 1000 } else { 200 }).required(i == 0))
        })
        .collect();
    Ok(CreateModal::new(cm_id(&Cm::IntroModal), "Introduce yourself").components(rows))
}

/// The introduction: the prompts and the member's answers (empty answers are left out).
pub fn intro_embed(name: &str, avatar: &str, prompts_text: &str, answers: &[String]) -> CreateEmbed {
    let qs = parse_prompts(prompts_text).map(|(q, _)| q).unwrap_or_default();
    let mut e = CreateEmbed::new().colour(Tone::Members.colour()).author(CreateEmbedAuthor::new(cut(name.to_string(), 100)).icon_url(avatar)).title(format!("Introducing {}", cut(name.to_string(), 200)));
    let mut any = false;
    for (q, a) in qs.iter().zip(answers) {
        if !a.trim().is_empty() {
            e = e.field(cut(q.clone(), 256), cut(a.trim().to_string(), 1024), false);
            any = true;
        }
    }
    if !any {
        e = e.description("…");
    }
    e
}

pub fn intro_button() -> CreateActionRow {
    CreateActionRow::Buttons(vec![CreateButton::new(cm_id(&Cm::IntroBtn)).label("Write your introduction").style(ButtonStyle::Primary)])
}

// ---- Starboard ----

/// Emoji compared without the variation selector (phone keyboards add it, Discord names often don't).
pub fn norm_emoji(e: &str) -> String {
    e.trim().replace('\u{fe0f}', "")
}

/// Whether everyone can see a channel: the @everyone base permissions with that role's overwrite on the channel applied.
pub fn everyone_can_view(base: Permissions, overwrites: &[PermissionOverwrite], guild: u64) -> bool {
    if base.contains(Permissions::ADMINISTRATOR) {
        return true;
    }
    let mut p = base;
    if let Some(o) = overwrites.iter().find(|o| o.kind == PermissionOverwriteType::Role(guild.into())) {
        p.remove(o.deny);
        p.insert(o.allow);
    }
    p.contains(Permissions::VIEW_CHANNEL)
}

/// Lines kept to `max`, with a closing "and N more" line.
pub fn capped(lines: Vec<String>, max: usize) -> Vec<String> {
    if lines.len() <= max {
        return lines;
    }
    let more = lines.len() - max;
    let mut v: Vec<String> = lines.into_iter().take(max).collect();
    v.push(format!("…and {more} more. The dashboard shows all of them."));
    v
}

/// Another mail may start when fewer than the queue limit are running or waiting.
pub fn mail_admit(in_flight: usize) -> bool {
    in_flight < MAIL_QUEUE_MAX
}

/// A mail needs some text or a file to be worth a DM.
pub fn mail_has_content(text: &str, attachments: usize) -> bool {
    !text.trim().is_empty() || attachments > 0
}

pub fn validate_emoji(e: &str) -> Result<(), UserError> {
    let e = e.trim();
    if e.is_empty() || len(e) > 16 || e.chars().any(|c| c.is_ascii_alphanumeric() || c.is_whitespace() || c == '<' || c == ':') {
        return bad("Use one standard emoji, for example ⭐.");
    }
    Ok(())
}

pub fn validate_threshold(n: i64) -> Result<(), UserError> {
    if (1..=i64::from(STAR_MAX)).contains(&n) { Ok(()) } else { bad("The number of reactions needed is 1 to 25.") }
}

/// Distinct reactors who are not bots and not the message's author.
pub fn star_count(reactors: &[(u64, bool)], author: u64) -> i32 {
    let mut seen = std::collections::HashSet::new();
    reactors.iter().filter(|(id, bot)| !*bot && *id != author && seen.insert(*id)).count() as i32
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StarAct {
    Nothing,
    Post,
    Update,
    Remove,
}

/// What to do with a message's starboard copy given its star count.
pub fn star_action(count: i32, threshold: i32, has_post: bool) -> StarAct {
    match (count >= threshold, has_post) {
        (true, false) => StarAct::Post,
        (true, true) => StarAct::Update,
        (false, true) => StarAct::Remove,
        (false, false) => StarAct::Nothing,
    }
}

pub fn star_header(emoji: &str, count: i32, channel: u64) -> String {
    format!("{emoji} **{count}** <#{channel}>")
}

pub fn star_embed(author: &str, avatar: &str, content: &str, image: Option<&str>) -> CreateEmbed {
    let mut e = CreateEmbed::new().colour(Tone::Panel.colour()).author(CreateEmbedAuthor::new(cut(author.to_string(), 100)).icon_url(avatar));
    if !content.trim().is_empty() {
        e = e.description(cut(content.to_string(), 3500));
    }
    if let Some(i) = image {
        e = e.image(i);
    }
    e
}

// ---- Mail list ----

pub fn mail_embed(author: &str, text: &str, attachment: Option<&str>) -> CreateEmbed {
    let mut body = cut(text.trim().to_string(), 3900);
    if let Some(a) = attachment {
        body.push_str(&format!("\n\nAttachment: {a}"));
    }
    CreateEmbed::new().colour(Tone::Panel.colour()).title("New mail").description(body).footer(CreateEmbedFooter::new(format!("From {author} // /mail unsubscribe in the server to stop these")))
}

pub fn mail_panel() -> (CreateEmbed, Vec<CreateActionRow>) {
    let e = CreateEmbed::new().colour(Tone::Panel.colour()).title("Mail list").description("Subscribe to get the mail posted here as a direct message. You can stop any time.");
    (e, vec![CreateActionRow::Buttons(vec![CreateButton::new(cm_id(&Cm::MailSub)).label("Subscribe").style(ButtonStyle::Primary), CreateButton::new(cm_id(&Cm::MailUnsub)).label("Unsubscribe").style(ButtonStyle::Secondary)])])
}

// ---- Boost messages ----

pub fn validate_boost_text(t: &str) -> Result<(), UserError> {
    if t.trim().is_empty() || len(t) > 500 { bad("The boost message is 1 to 500 characters. {user}, {name}, {count} and {server} are filled in.") } else { Ok(()) }
}

pub fn fill_boost(template: &str, user_mention: &str, name: &str, count: u64, server: &str) -> String {
    cut(template.replace("{user}", user_mention).replace("{name}", name).replace("{count}", &count.to_string()).replace("{server}", server), 1900)
}

// ---- Interaction ids ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cm {
    /// The button on `/announce`'s reply: channel and role (0 for none) are carried along.
    AnnounceBtn(u64, u64),
    AnnounceModal(u64, u64),
    IntroBtn,
    IntroModal,
    MailSub,
    MailUnsub,
}

pub fn cm_id(c: &Cm) -> String {
    match c {
        Cm::AnnounceBtn(ch, r) => format!("en:cm:ab:{ch}:{r}"),
        Cm::AnnounceModal(ch, r) => format!("en:cm:am:{ch}:{r}"),
        Cm::IntroBtn => "en:cm:ib".into(),
        Cm::IntroModal => "en:cm:im".into(),
        Cm::MailSub => "en:cm:ms".into(),
        Cm::MailUnsub => "en:cm:mu".into(),
    }
}

pub fn parse_cm(s: &str) -> Option<Cm> {
    let mut it = s.strip_prefix("en:cm:")?.split(':');
    let head = it.next()?;
    let nums = |it: &mut std::str::Split<'_, char>| -> Option<(u64, u64)> { Some((it.next()?.parse().ok()?, it.next()?.parse().ok()?)) };
    let c = match head {
        "ab" => {
            let (a, b) = nums(&mut it)?;
            Cm::AnnounceBtn(a, b)
        }
        "am" => {
            let (a, b) = nums(&mut it)?;
            Cm::AnnounceModal(a, b)
        }
        "ib" => Cm::IntroBtn,
        "im" => Cm::IntroModal,
        "ms" => Cm::MailSub,
        "mu" => Cm::MailUnsub,
        _ => return None,
    };
    it.next().is_none().then_some(c)
}

/// The pop-up `/announce` opens (carries the channel and the role to ping).
pub fn announce_modal(channel: u64, role: u64) -> CreateModal {
    let t = CreateInputText::new(InputTextStyle::Short, "Title", "t").max_length(256).required(true);
    let b = CreateInputText::new(InputTextStyle::Paragraph, "Message", "b").max_length(4000).required(true);
    let i = CreateInputText::new(InputTextStyle::Short, "Image link (optional)", "i").max_length(500).required(false);
    CreateModal::new(cm_id(&Cm::AnnounceModal(channel, role)), "New announcement").components(vec![CreateActionRow::InputText(t), CreateActionRow::InputText(b), CreateActionRow::InputText(i)])
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(h: u32, m: u32, day: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, day, h, m, 0).unwrap()
    }

    #[test]
    fn announcements_validate_and_target_designated_channels_only() {
        assert!(validate_announcement("", "x", "").is_err() && validate_announcement("t", "", "").is_err() && validate_announcement("t", "b", "ftp://x").is_err());
        assert!(validate_announcement("t", "b", "https://x.test/a.png").is_ok() && validate_announcement(&"t".repeat(257), "b", "").is_err());
        assert_eq!(announce_target(&[7, 8], None).unwrap(), 7);
        assert_eq!(announce_target(&[7, 8], Some(8)).unwrap(), 8);
        assert!(announce_target(&[7, 8], Some(9)).is_err() && announce_target(&[], None).is_err() && announce_target(&[], Some(1)).is_err());
    }

    #[test]
    fn daily_is_due_once_the_hour_comes_and_not_twice() {
        assert_eq!(due_daily(at(8, 59, 13), 0, 9, ""), None);
        assert_eq!(due_daily(at(9, 0, 13), 0, 9, "").as_deref(), Some("2026-12-13"));
        assert_eq!(due_daily(at(9, 30, 13), 0, 9, "2026-12-13"), None, "already posted today");
        assert_eq!(due_daily(at(23, 0, 13), 0, 9, "2026-12-12").as_deref(), Some("2026-12-13"), "late is still today");
        // Server time +10h: 23:30 UTC on the 13th is 09:30 on the 14th.
        assert_eq!(due_daily(at(23, 30, 13), 600, 9, "2026-12-13").as_deref(), Some("2026-12-14"));
    }

    #[test]
    fn weekly_is_due_from_its_weekday_and_hour_for_the_rest_of_the_week() {
        // 2026-12-13 is a Sunday (6); 2026-12-14 is Monday (0).
        assert_eq!(due_weekly(at(9, 0, 14), 0, 0, 10, ""), None, "Monday before 10:00");
        assert_eq!(due_weekly(at(10, 0, 14), 0, 0, 10, "").as_deref(), Some("2026-W51"));
        assert_eq!(due_weekly(at(20, 0, 16), 0, 0, 10, "").as_deref(), Some("2026-W51"), "late in the same week");
        assert_eq!(due_weekly(at(20, 0, 16), 0, 0, 10, "2026-W51"), None);
        assert_eq!(due_weekly(at(12, 0, 13), 0, 0, 10, "2026-W49").as_deref(), Some("2026-W50"), "Sunday still belongs to week 50");
        assert_eq!(due_weekly(at(12, 0, 13), 0, 4, 10, "").as_deref(), Some("2026-W50"), "Friday's slot has passed by Sunday of the same week");
        assert_eq!(due_weekly(at(9, 0, 11), 0, 4, 10, ""), None, "Friday 09:00 is before the Friday 10:00 slot");
    }

    #[test]
    fn next_daily_rolls_to_tomorrow_after_the_hour_or_a_post() {
        let t = |ts: i64| DateTime::<Utc>::from_timestamp(ts, 0).unwrap();
        assert_eq!(t(next_daily(at(8, 0, 13), 0, 9, "")), at(9, 0, 13));
        assert_eq!(t(next_daily(at(10, 0, 13), 0, 9, "")), at(9, 0, 14), "hour passed, a catch-up post is due now but the next regular one is tomorrow");
        assert_eq!(t(next_daily(at(8, 0, 13), 0, 9, "2026-12-13")), at(9, 0, 14));
        assert_eq!(t(next_daily(at(5, 0, 13), 120, 9, "")), at(7, 0, 13), "9:00 server time at +2h is 07:00 UTC");
    }

    #[test]
    fn questions_and_hours_validate() {
        assert!(validate_question("").is_err() && validate_question(&"q".repeat(301)).is_err() && validate_question("ok?").is_ok());
        assert_eq!((validate_kind("daily").ok(), validate_kind("weekly").ok()), (Some("daily"), Some("weekly")));
        assert!(validate_kind("monthly").is_err() && validate_hour(24).is_err() && validate_hour(-1).is_err() && validate_hour(0).is_ok());
    }

    #[test]
    fn intro_pop_up_and_embed() {
        let m = serde_json::to_value(intro_modal("Name\n?About you").unwrap()).unwrap();
        assert_eq!(m["components"].as_array().unwrap().len(), 2);
        assert_eq!(m["components"][1]["components"][0]["style"], 2, "? makes a long answer");
        assert!(intro_modal("").is_err() && intro_modal("a\nb\nc\nd\ne\nf").is_err());
        let e = serde_json::to_value(intro_embed("Mira", "https://x.test/a.png", "Name\nFrom\nInto", &["Mira".into(), "  ".into(), "Pixels".into()])).unwrap();
        assert_eq!(e["fields"].as_array().unwrap().len(), 2, "blank answers are left out");
        assert!(serde_json::to_value(intro_embed("M", "https://x.test/a.png", "Name", &[String::new()])).unwrap()["fields"].is_null());
    }

    #[test]
    fn stars_count_distinct_humans_who_are_not_the_author() {
        assert_eq!(star_count(&[(1, false), (1, false), (2, true), (9, false), (3, false)], 9), 2);
        assert_eq!(star_count(&[], 9), 0);
        assert_eq!(star_action(3, 3, false), StarAct::Post);
        assert_eq!(star_action(4, 3, true), StarAct::Update);
        assert_eq!(star_action(2, 3, true), StarAct::Remove);
        assert_eq!(star_action(2, 3, false), StarAct::Nothing);
        assert!(validate_emoji("⭐").is_ok() && validate_emoji("").is_err() && validate_emoji("a").is_err() && validate_emoji("<:x:1>").is_err() && validate_emoji(":star:").is_err());
        assert!(validate_threshold(0).is_err() && validate_threshold(26).is_err() && validate_threshold(25).is_ok());
        assert_eq!(star_header("⭐", 4, 12), "⭐ **4** <#12>");
    }

    #[test]
    fn emoji_compare_ignores_the_variation_selector() {
        assert_eq!(norm_emoji("⭐\u{fe0f}"), norm_emoji("⭐"));
        assert_eq!(norm_emoji(" ❤\u{fe0f} "), "❤");
    }

    #[test]
    fn private_channels_are_not_public() {
        let view = Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES;
        let deny = PermissionOverwrite { allow: Permissions::empty(), deny: Permissions::VIEW_CHANNEL, kind: PermissionOverwriteType::Role(5.into()) };
        let allow = PermissionOverwrite { allow: Permissions::VIEW_CHANNEL, deny: Permissions::empty(), kind: PermissionOverwriteType::Role(5.into()) };
        let other = PermissionOverwrite { allow: Permissions::empty(), deny: Permissions::VIEW_CHANNEL, kind: PermissionOverwriteType::Role(9.into()) };
        assert!(everyone_can_view(view, &[], 5));
        assert!(!everyone_can_view(view, &[deny], 5), "mod-only chat");
        assert!(everyone_can_view(view, &[other], 5), "another role's deny doesn't hide it from everyone");
        assert!(everyone_can_view(Permissions::SEND_MESSAGES, &[allow], 5), "an allow on the channel makes it visible");
        assert!(!everyone_can_view(Permissions::SEND_MESSAGES, &[], 5));
    }

    #[test]
    fn long_lists_are_capped_and_mail_bursts_limited() {
        let l: Vec<String> = (0..50).map(|i| i.to_string()).collect();
        assert_eq!(capped(l.clone(), 60).len(), 50);
        let c = capped(l, 40);
        assert_eq!(c.len(), 41);
        assert!(c[40].contains("10 more"));
        assert!(mail_admit(0) && mail_admit(1) && !mail_admit(2));
        assert!(!mail_has_content("  ", 0) && mail_has_content("", 1) && mail_has_content("hi", 0));
    }

    #[test]
    fn mail_and_boost_text() {
        let e = serde_json::to_value(mail_embed("Ana", &"x".repeat(5000), Some("https://x.test/f.png"))).unwrap();
        assert!(e["description"].as_str().unwrap().chars().count() <= 4096);
        let (_, rows) = mail_panel();
        assert_eq!(serde_json::to_value(&rows).unwrap()[0]["components"].as_array().unwrap().len(), 2);
        assert_eq!(fill_boost("Thanks {user} ({name}) {count} {server}", "<@1>", "Mira", 14, "Home"), "Thanks <@1> (Mira) 14 Home");
        assert!(validate_boost_text("").is_err() && validate_boost_text(&"x".repeat(501)).is_err() && validate_boost_text("hi {user}").is_ok());
    }

    #[test]
    fn ids_roundtrip() {
        for c in [Cm::AnnounceBtn(123456789012345678, 0), Cm::AnnounceModal(5, 6), Cm::IntroBtn, Cm::IntroModal, Cm::MailSub, Cm::MailUnsub] {
            assert_eq!(parse_cm(&cm_id(&c)), Some(c));
            assert!(cm_id(&c).len() <= 100);
        }
        assert_eq!((parse_cm("en:cm:ab:1"), parse_cm("en:cm:zz"), parse_cm("en:cm:ms:1"), parse_cm("ut:x")), (None, None, None, None));
        let m = serde_json::to_value(announce_modal(1, 2)).unwrap();
        assert_eq!(m["components"].as_array().unwrap().len(), 3);
    }
}
