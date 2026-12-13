//! Pure logic for scheduling: server time, quiet hours, run times, birthdays, polls and the messages built from them.

use super::store::{AutoMessage, Birthday, Poll, ScheduleSettings};
use crate::reply::Tone;
use crate::utility::roles::logic::{cut, valid_name};
use crate::UserError;
use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveDateTime, Timelike, Utc};
use poise::serenity_prelude::{ButtonStyle, CreateActionRow, CreateAllowedMentions, CreateButton, CreateEmbed, CreateEmbedFooter, CreateMessage};

pub const MAX_AUTO: usize = 20;
pub const MAX_REMINDERS: usize = 25;
pub const MAX_POLLS: usize = 10;
pub const MAX_OPTIONS: usize = 10;

fn bad<T>(m: &str) -> Result<T, UserError> {
    Err(UserError(m.into()))
}

fn len(t: &str) -> usize {
    t.chars().count()
}

// ---- Server time ----

pub fn valid_offset(mins: i32) -> bool {
    (-720..=840).contains(&mins)
}

pub fn server_time(now: DateTime<Utc>, offset_mins: i32) -> NaiveDateTime {
    (now + Duration::minutes(offset_mins.into())).naive_utc()
}

pub fn minute_of_day(now: DateTime<Utc>, offset_mins: i32) -> i32 {
    let t = server_time(now, offset_mins);
    (t.hour() * 60 + t.minute()) as i32
}

pub fn fmt_hhmm(m: i32) -> String {
    format!("{:02}:{:02}", m / 60, m % 60)
}

/// `HH:MM` (or `H:MM`) to minutes after midnight.
pub fn parse_hhmm(s: &str) -> Result<i32, UserError> {
    let err = || UserError("Give a time like 09:30 (24-hour).".into());
    let (h, m) = s.trim().split_once(':').ok_or_else(err)?;
    let (h, m): (i32, i32) = (h.parse().map_err(|_| err())?, m.parse().map_err(|_| err())?);
    if (0..24).contains(&h) && (0..60).contains(&m) { Ok(h * 60 + m) } else { Err(err()) }
}

/// Quiet hours are on and the server clock is inside the window (which may cross midnight). Equal start and end is an empty window.
pub fn in_quiet(s: &ScheduleSettings, now: DateTime<Utc>) -> bool {
    if !s.quiet_enabled || s.quiet_start == s.quiet_end {
        return false;
    }
    let m = minute_of_day(now, s.utc_offset_mins);
    if s.quiet_start < s.quiet_end { (s.quiet_start..s.quiet_end).contains(&m) } else { m >= s.quiet_start || m < s.quiet_end }
}

// ---- Auto messages ----

/// The schedule fields from a kind (`every` or `daily`) and its value (minutes, or HH:MM).
pub fn parse_schedule(kind: &str, value: &str) -> Result<(Option<i32>, Option<i32>), UserError> {
    match kind {
        "every" => {
            let m: i32 = value.trim().parse().map_err(|_| UserError("Give the minutes between posts, like 360.".into()))?;
            if (5..=10_080).contains(&m) { Ok((Some(m), None)) } else { bad("Every 5 to 10,080 minutes (a week).") }
        }
        "daily" => Ok((None, Some(parse_hhmm(value)?))),
        _ => bad("A schedule is every N minutes or daily at a time."),
    }
}

/// The next run strictly after `after`.
pub fn next_run(every: Option<i32>, daily: Option<i32>, after: DateTime<Utc>, offset_mins: i32) -> DateTime<Utc> {
    if let Some(e) = every {
        return after + Duration::minutes(e.into());
    }
    let at = i64::from(daily.unwrap_or(0));
    let local = server_time(after, offset_mins);
    let mut day = local.date();
    loop {
        let candidate = day.and_hms_opt(0, 0, 0).expect("midnight") + Duration::minutes(at);
        let utc = candidate.and_utc() - Duration::minutes(offset_mins.into());
        if utc > after {
            return utc;
        }
        day = day.succ_opt().expect("date in range");
    }
}

pub fn validate_auto(a: &AutoMessage) -> Result<(), UserError> {
    if !valid_name(&a.name) {
        return bad("Names use lowercase letters, digits, - and _ (up to 32).");
    }
    if a.text.trim().is_empty() || len(&a.text) > if a.embed { 4096 } else { 2000 } || len(&a.title) > 256 {
        return bad("The message can't be empty and is at most 2,000 characters (4,096 in an embed, titles 256).");
    }
    match (a.every_mins, a.daily_at) {
        (Some(e), None) if (5..=10_080).contains(&e) => Ok(()),
        (None, Some(d)) if (0..1440).contains(&d) => Ok(()),
        _ => bad("Pick one schedule: every 5 to 10,080 minutes, or daily at a time."),
    }
}

/// The post: never pings anyone.
pub fn auto_message(a: &AutoMessage) -> CreateMessage {
    let m = CreateMessage::new().allowed_mentions(CreateAllowedMentions::new());
    if a.embed {
        let mut e = CreateEmbed::new().colour(Tone::Panel.colour()).description(cut(a.text.clone(), 4096));
        if !a.title.is_empty() {
            e = e.title(cut(a.title.clone(), 256));
        }
        m.embed(e)
    } else {
        m.content(cut(a.text.clone(), 2000))
    }
}

pub fn describe_schedule(a: &AutoMessage) -> String {
    match (a.every_mins, a.daily_at) {
        (Some(e), _) if e % 1440 == 0 => format!("Every {} day{}", e / 1440, if e == 1440 { "" } else { "s" }),
        (Some(e), _) if e % 60 == 0 => format!("Every {} hour{}", e / 60, if e == 60 { "" } else { "s" }),
        (Some(e), _) => format!("Every {e} minutes"),
        (None, Some(d)) => format!("Daily at {}", fmt_hhmm(d)),
        _ => "Not scheduled".into(),
    }
}

// ---- Reminders ----

pub fn validate_reminder_text(t: &str) -> Result<(), UserError> {
    if t.trim().is_empty() || len(t) > 500 { bad("The reminder is 1 to 500 characters.") } else { Ok(()) }
}

pub fn reminder_embed(text: &str, set_at: DateTime<Utc>) -> CreateEmbed {
    CreateEmbed::new().colour(Tone::Panel.colour()).title("⏰ Reminder").description(format!("You asked me <t:{}:R>:\n{}", set_at.timestamp(), cut(text.to_string(), 1500)))
}

// ---- Birthdays ----

/// Whether `month`/`day` can be a birthday (29 February is allowed).
pub fn valid_date(month: i16, day: i16) -> bool {
    NaiveDate::from_ymd_opt(2000, month as u32, day as u32).is_some()
}

/// A 29 February birthday counts as 28 February in years without a 29th.
pub fn birthday_today(month: i16, day: i16, today: NaiveDate) -> bool {
    let leap = NaiveDate::from_ymd_opt(today.year(), 2, 29).is_some();
    let (m, d) = if month == 2 && day == 29 && !leap { (2, 28) } else { (month, day) };
    today.month() as i16 == m && today.day() as i16 == d
}

/// The year to claim when it's time to announce: their day in server time with the announce hour reached, or the
/// day before (held by quiet hours past midnight, or the bot was down), and that year's isn't done.
pub fn birthday_due(b: &Birthday, s: &ScheduleSettings, now: DateTime<Utc>) -> Option<i32> {
    let local = server_time(now, s.utc_offset_mins);
    let today = local.date();
    if birthday_today(b.month, b.day, today) && local.hour() as i32 >= s.birthday_hour && b.announced_year != Some(today.year()) {
        return Some(today.year());
    }
    let yesterday = today.pred_opt()?;
    (birthday_today(b.month, b.day, yesterday) && b.announced_year != Some(yesterday.year())).then_some(yesterday.year())
}

/// A poll that has ended, or whose end time has passed (the scheduler closes it up to 30 s later).
pub fn poll_closed(p: &Poll, now: DateTime<Utc>) -> bool {
    p.ended || p.ends_at.is_some_and(|e| e <= now)
}

/// The birthday role of an earlier day is due to be taken back.
pub fn role_expired(b: &Birthday, today: NaiveDate) -> bool {
    b.role_given_on.is_some_and(|d| d < today)
}

/// (user, month, day, days from `today`) for the next `n` birthdays, soonest first.
pub fn next_birthdays(list: &[Birthday], today: NaiveDate, n: usize) -> Vec<(i64, i16, i16, i64)> {
    let mut v: Vec<(i64, i16, i16, i64)> = list
        .iter()
        .map(|b| {
            let mut days = 0;
            for y in [today.year(), today.year() + 1, today.year() + 2, today.year() + 3, today.year() + 4] {
                let (m, d) = if b.month == 2 && b.day == 29 && NaiveDate::from_ymd_opt(y, 2, 29).is_none() { (2, 28) } else { (b.month, b.day) };
                if let Some(date) = NaiveDate::from_ymd_opt(y, m as u32, d as u32).filter(|d| *d >= today) {
                    days = (date - today).num_days();
                    break;
                }
            }
            (b.user_id, b.month, b.day, days)
        })
        .collect();
    v.sort_by_key(|x| (x.3, x.0));
    v.truncate(n);
    v
}

pub fn fill_birthday(text: &str, user: &str, mention: &str, server: &str) -> String {
    text.replace("{server}", server).replace("{mention}", mention).replace("{user}", user)
}

pub fn month_name(m: i16) -> &'static str {
    ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"].get((m - 1) as usize).copied().unwrap_or("?")
}

// ---- Polls ----

/// Options from lines or `|`-separated text: 2 to 10, each 1 to 80 characters, no repeats.
pub fn parse_options(raw: &str) -> Result<Vec<String>, UserError> {
    let opts: Vec<String> = raw.split(['\n', '|']).map(|o| o.trim().to_string()).filter(|o| !o.is_empty()).collect();
    if !(2..=MAX_OPTIONS).contains(&opts.len()) {
        return bad("A poll has 2 to 10 options, one per line (or separated by |).");
    }
    if opts.iter().any(|o| len(o) > 80) {
        return bad("Each option is at most 80 characters.");
    }
    for (i, o) in opts.iter().enumerate() {
        if opts[..i].iter().any(|p| p.to_lowercase() == o.to_lowercase()) {
            return bad("Two options are the same.");
        }
    }
    Ok(opts)
}

pub fn validate_poll(question: &str, kind: &str, minutes: Option<i64>) -> Result<(), UserError> {
    if question.trim().is_empty() || len(question) > 256 {
        return bad("The question is 1 to 256 characters.");
    }
    if !["single", "multiple", "ranked"].contains(&kind) {
        return bad("A poll is single choice, multiple choice or ranked.");
    }
    if minutes.is_some_and(|m| !(1..=43_200).contains(&m)) {
        return bad("A poll lasts 1 minute to 30 days.");
    }
    Ok(())
}

/// A member's choices after pressing option `pressed`. Single: replaces (pressing it again clears). Multiple: toggles. Ranked: adds to the end, or removes it and moves later ranks up.
pub fn apply_vote(kind: &str, current: &[i32], pressed: i32, options: usize) -> Vec<i32> {
    if pressed < 0 || pressed as usize >= options {
        return current.to_vec();
    }
    match kind {
        "single" => if current == [pressed] { vec![] } else { vec![pressed] },
        _ => {
            if current.contains(&pressed) {
                current.iter().copied().filter(|c| *c != pressed).collect()
            } else {
                let mut v = current.to_vec();
                v.push(pressed);
                v
            }
        }
    }
}

/// Per option: votes (single, multiple) or Borda points (ranked: first choice earns n−1, last 0, unranked 0).
pub fn tally(kind: &str, options: usize, votes: &[(i64, Vec<i32>)]) -> Vec<u32> {
    let mut t = vec![0u32; options];
    for (_, choices) in votes {
        for (rank, c) in choices.iter().enumerate() {
            let Some(slot) = t.get_mut(*c as usize) else { continue };
            *slot += if kind == "ranked" { (options.saturating_sub(1 + rank)) as u32 } else { 1 };
        }
    }
    t
}

pub fn bar(count: u32, max: u32) -> String {
    let filled = if max == 0 { 0 } else { ((count as f64 / max as f64) * 10.0).round() as usize };
    format!("{}{}", "▰".repeat(filled), "▱".repeat(10 - filled))
}

fn kind_label(kind: &str) -> &'static str {
    match kind {
        "multiple" => "Multiple choice",
        "ranked" => "Ranked choice",
        _ => "Single choice",
    }
}

/// The poll message body: each option with its count (or points) and percentage as text, and a bar.
pub fn poll_embed(p: &Poll, votes: &[(i64, Vec<i32>)]) -> CreateEmbed {
    let t = tally(&p.kind, p.options.len(), votes);
    let total: u32 = t.iter().sum();
    let max = t.iter().copied().max().unwrap_or(0);
    let unit = if p.kind == "ranked" { "pts" } else { "votes" };
    let mut lines: Vec<String> = vec![];
    if p.ended {
        lines.push("**Final result**".into());
    } else if let Some(e) = p.ends_at {
        lines.push(format!("Ends <t:{}:R>", e.timestamp()));
    }
    for (i, o) in p.options.iter().enumerate() {
        let pct = if total == 0 { 0 } else { (f64::from(t[i]) * 100.0 / f64::from(total)).round() as u32 };
        let mut line = format!("**{}** — {} {unit} ({pct}%)\n{}", o, t[i], bar(t[i], max));
        if p.ended && !p.anonymous && p.kind != "ranked" {
            let who: Vec<String> = votes.iter().filter(|(_, c)| c.contains(&(i as i32))).take(10).map(|(u, _)| format!("<@{u}>")).collect();
            if !who.is_empty() {
                line.push_str(&format!("\n{}", who.join(" ")));
            }
        }
        lines.push(line);
    }
    let mut footer = vec![kind_label(&p.kind).to_string()];
    if p.anonymous {
        footer.push("anonymous".into());
    }
    footer.push(format!("{} voter{}", votes.len(), if votes.len() == 1 { "" } else { "s" }));
    if p.kind == "ranked" && !p.ended {
        footer.push("press options in order of preference".into());
    }
    let title = format!("📊 {}{}", cut(p.question.clone(), 240), if p.ended { " (ended)" } else { "" });
    CreateEmbed::new().colour(Tone::Panel.colour()).title(title).description(cut(lines.join("\n"), 4096)).footer(CreateEmbedFooter::new(footer.join(" · ")))
}

/// One button per option plus "Clear my vote"; none once ended.
pub fn poll_components(p: &Poll) -> Vec<CreateActionRow> {
    if p.ended {
        return vec![];
    }
    let mut buttons: Vec<CreateButton> = p.options.iter().enumerate().map(|(i, o)| CreateButton::new(format!("pl:v:{}:{i}", p.id)).label(cut(o.clone(), 80)).style(ButtonStyle::Secondary)).collect();
    buttons.push(CreateButton::new(format!("pl:c:{}", p.id)).label("Clear my vote").style(ButtonStyle::Primary));
    buttons.chunks(5).map(|c| CreateActionRow::Buttons(c.to_vec())).collect()
}

pub fn poll_message(p: &Poll, votes: &[(i64, Vec<i32>)]) -> CreateMessage {
    let m = CreateMessage::new().embed(poll_embed(p, votes)).allowed_mentions(CreateAllowedMentions::new());
    let rows = poll_components(p);
    if rows.is_empty() { m } else { m.components(rows) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(h: u32, m: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 13, h, m, 0).unwrap()
    }

    fn settings() -> ScheduleSettings {
        ScheduleSettings {
            guild_id: 1, utc_offset_mins: 0, quiet_enabled: true, quiet_start: 23 * 60, quiet_end: 8 * 60, birthday_enabled: true, birthday_channel: Some(1), birthday_role: None,
            birthday_hour: 9, birthday_text: "x".into(),
        }
    }

    fn auto() -> AutoMessage {
        AutoMessage {
            id: 1, guild_id: 1, name: "a".into(), channel_id: 1, text: "hi".into(), embed: false, title: String::new(), every_mins: Some(60), daily_at: None, delete_previous: false,
            quiet: true, enabled: true, next_run: at(0, 0), last_message_id: None,
        }
    }

    fn poll(kind: &str) -> Poll {
        Poll { id: 4, guild_id: 1, channel_id: 1, message_id: None, question: "Day?".into(), options: vec!["Fri".into(), "Sat".into(), "Sun".into()], kind: kind.into(), anonymous: false, ends_at: None, ended: false, created_by: 1 }
    }

    #[test]
    fn server_time_offset() {
        assert!(valid_offset(-720) && valid_offset(840) && !valid_offset(841) && !valid_offset(-721));
        assert_eq!(minute_of_day(at(23, 30), 60), 30, "wraps past midnight");
        assert_eq!(minute_of_day(at(0, 10), -30), 23 * 60 + 40);
        assert_eq!(parse_hhmm(" 9:05 ").unwrap(), 545);
        assert!(parse_hhmm("24:00").is_err() && parse_hhmm("9").is_err() && parse_hhmm("12:60").is_err() && parse_hhmm("ab:cd").is_err());
        assert_eq!(fmt_hhmm(545), "09:05");
    }

    #[test]
    fn quiet_window_crosses_midnight() {
        let s = settings();
        assert!(in_quiet(&s, at(23, 0)) && in_quiet(&s, at(2, 0)) && in_quiet(&s, at(7, 59)));
        assert!(!in_quiet(&s, at(8, 0)) && !in_quiet(&s, at(12, 0)) && !in_quiet(&s, at(22, 59)));
        let mut day = settings();
        day.quiet_start = 13 * 60;
        day.quiet_end = 14 * 60;
        assert!(in_quiet(&day, at(13, 30)) && !in_quiet(&day, at(14, 0)));
        let mut off = settings();
        off.quiet_enabled = false;
        assert!(!in_quiet(&off, at(2, 0)));
        let mut empty = settings();
        empty.quiet_end = empty.quiet_start;
        assert!(!in_quiet(&empty, at(23, 0)));
        let mut shifted = settings();
        shifted.utc_offset_mins = 120;
        assert!(in_quiet(&shifted, at(21, 30)), "21:30 UTC is 23:30 server time");
    }

    #[test]
    fn next_run_every_and_daily() {
        assert_eq!(next_run(Some(90), None, at(10, 0), 0), at(11, 30));
        assert_eq!(next_run(None, Some(9 * 60), at(8, 0), 0), at(9, 0));
        assert_eq!(next_run(None, Some(9 * 60), at(9, 0), 0), at(9, 0) + Duration::days(1), "strictly after");
        assert_eq!(next_run(None, Some(9 * 60), at(10, 0), 0), at(9, 0) + Duration::days(1));
        assert_eq!(next_run(None, Some(9 * 60), at(6, 0), 180), at(6, 0) + Duration::days(1), "09:00 at +03:00 is 06:00 UTC, which is not after 06:00");
        assert_eq!(next_run(None, Some(9 * 60), at(5, 0), 180), at(6, 0));
        assert_eq!(next_run(None, Some(30), at(23, 0), 120), at(22, 30) + Duration::days(1), "00:30 at +02:00");
        assert_eq!(parse_schedule("every", "360").unwrap(), (Some(360), None));
        assert_eq!(parse_schedule("daily", "09:30").unwrap(), (None, Some(570)));
        assert!(parse_schedule("every", "4").is_err() && parse_schedule("every", "10081").is_err() && parse_schedule("every", "x").is_err() && parse_schedule("hourly", "1").is_err());
    }

    #[test]
    fn validate_auto_rules() {
        assert!(validate_auto(&auto()).is_ok());
        let mut a = auto();
        a.name = "Bad Name".into();
        assert!(validate_auto(&a).is_err());
        let mut a = auto();
        a.every_mins = None;
        assert!(validate_auto(&a).is_err(), "needs a schedule");
        a.every_mins = Some(60);
        a.daily_at = Some(5);
        assert!(validate_auto(&a).is_err(), "not both");
        let mut a = auto();
        a.text = " ".into();
        assert!(validate_auto(&a).is_err());
        a.text = "x".repeat(2001);
        assert!(validate_auto(&a).is_err());
        a.embed = true;
        assert!(validate_auto(&a).is_ok());
        assert_eq!(describe_schedule(&auto()), "Every 1 hour");
        let mut d = auto();
        d.every_mins = None;
        d.daily_at = Some(570);
        assert_eq!(describe_schedule(&d), "Daily at 09:30");
    }

    #[test]
    fn auto_message_never_pings() {
        let mut a = auto();
        a.text = "@everyone <@&5> <@7>".into();
        let v = serde_json::to_value(auto_message(&a)).unwrap();
        assert_eq!(v["allowed_mentions"]["parse"], serde_json::json!([]));
        assert!(v["allowed_mentions"].get("users").is_none_or(|u| u.as_array().is_none_or(|a| a.is_empty())));
    }

    #[test]
    fn birthday_today_leap() {
        let d = |y, m, dd| NaiveDate::from_ymd_opt(y, m, dd).unwrap();
        assert!(birthday_today(3, 14, d(2026, 3, 14)) && !birthday_today(3, 14, d(2026, 3, 15)));
        assert!(birthday_today(2, 29, d(2028, 2, 29)), "leap year");
        assert!(birthday_today(2, 29, d(2026, 2, 28)) && !birthday_today(2, 29, d(2026, 3, 1)), "28 February otherwise");
        assert!(valid_date(2, 29) && !valid_date(2, 30) && !valid_date(4, 31) && !valid_date(13, 1) && !valid_date(1, 0));
        assert_eq!(month_name(12), "December");
    }

    #[test]
    fn birthday_due_rules() {
        let s = settings();
        let mut b = Birthday { guild_id: 1, user_id: 5, month: 12, day: 13, announced_year: None, role_given_on: None };
        assert_eq!(birthday_due(&b, &s, at(8, 59)), None, "before the hour");
        assert!(birthday_due(&b, &s, at(9, 0)).is_some() && birthday_due(&b, &s, at(23, 0)).is_some(), "any time after the hour that day");
        b.announced_year = Some(2026);
        assert_eq!(birthday_due(&b, &s, at(10, 0)), None, "once a year");
        b.announced_year = Some(2025);
        assert_eq!(birthday_due(&b, &s, at(10, 0)), Some(2026));
        let mut late = settings();
        late.utc_offset_mins = 180;
        assert_eq!(birthday_due(&Birthday { announced_year: None, ..b.clone() }, &late, at(5, 0)), None, "08:00 server time is before 09:00");
        let next_day = Utc.with_ymd_and_hms(2026, 12, 14, 8, 0, 0).unwrap();
        assert_eq!(birthday_due(&Birthday { announced_year: None, ..b.clone() }, &s, next_day), Some(2026), "held past midnight by quiet hours, goes out the next day");
        assert_eq!(birthday_due(&Birthday { announced_year: Some(2026), ..b.clone() }, &s, next_day), None);
        let new_year = Birthday { month: 12, day: 31, announced_year: None, ..b.clone() };
        assert_eq!(birthday_due(&new_year, &s, Utc.with_ymd_and_hms(2027, 1, 1, 8, 0, 0).unwrap()), Some(2026), "year of the birthday, not of today");
        let g = Birthday { role_given_on: NaiveDate::from_ymd_opt(2026, 12, 12), ..b.clone() };
        assert!(role_expired(&g, NaiveDate::from_ymd_opt(2026, 12, 13).unwrap()) && !role_expired(&g, NaiveDate::from_ymd_opt(2026, 12, 12).unwrap()));
        assert!(!role_expired(&b, NaiveDate::from_ymd_opt(2026, 12, 13).unwrap()));
    }

    #[test]
    fn poll_closed_by_flag_or_time() {
        let mut p = poll("single");
        assert!(!poll_closed(&p, at(12, 0)));
        p.ends_at = Some(at(11, 59));
        assert!(poll_closed(&p, at(12, 0)), "end time passed, tick not yet run");
        p.ends_at = Some(at(12, 30));
        assert!(!poll_closed(&p, at(12, 0)));
        p.ended = true;
        assert!(poll_closed(&p, at(12, 0)));
    }

    #[test]
    fn next_birthdays_sorted_and_wrap() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 13).unwrap();
        let b = |u, m, d| Birthday { guild_id: 1, user_id: u, month: m, day: d, announced_year: None, role_given_on: None };
        let got = next_birthdays(&[b(1, 1, 5), b(2, 12, 13), b(3, 12, 20), b(4, 2, 29)], today, 3);
        assert_eq!(got.iter().map(|x| (x.0, x.3)).collect::<Vec<_>>(), vec![(2, 0), (3, 7), (1, 23)]);
        assert_eq!(next_birthdays(&[b(4, 2, 29)], today, 1)[0].3, (NaiveDate::from_ymd_opt(2027, 2, 28).unwrap() - today).num_days());
    }

    #[test]
    fn parse_options_rules() {
        assert_eq!(parse_options("A | B\nC").unwrap(), vec!["A", "B", "C"]);
        assert!(parse_options("only one").is_err() && parse_options("").is_err());
        assert!(parse_options(&(0..11).map(|i| i.to_string()).collect::<Vec<_>>().join("|")).is_err());
        assert!(parse_options("a | A").is_err(), "repeat");
        assert!(parse_options(&format!("a|{}", "x".repeat(81))).is_err());
        assert!(validate_poll("Q?", "ranked", Some(60)).is_ok());
        assert!(validate_poll(" ", "single", None).is_err() && validate_poll("Q", "weird", None).is_err() && validate_poll("Q", "single", Some(0)).is_err() && validate_poll("Q", "single", Some(43_201)).is_err());
    }

    #[test]
    fn apply_vote_per_kind() {
        assert_eq!(apply_vote("single", &[], 1, 3), vec![1]);
        assert_eq!(apply_vote("single", &[0], 1, 3), vec![1], "replaces");
        assert!(apply_vote("single", &[1], 1, 3).is_empty(), "same again clears");
        assert_eq!(apply_vote("multiple", &[0], 2, 3), vec![0, 2]);
        assert_eq!(apply_vote("multiple", &[0, 2], 0, 3), vec![2]);
        assert_eq!(apply_vote("ranked", &[2], 0, 3), vec![2, 0], "order of pressing is the ranking");
        assert_eq!(apply_vote("ranked", &[2, 0, 1], 0, 3), vec![2, 1], "later ranks move up");
        assert_eq!(apply_vote("single", &[0], 9, 3), vec![0], "unknown option ignored");
    }

    #[test]
    fn tally_single_multi_ranked() {
        let v = vec![(1, vec![0]), (2, vec![0, 1]), (3, vec![2])];
        assert_eq!(tally("single", 3, &v), vec![2, 1, 1]);
        assert_eq!(tally("multiple", 3, &v), vec![2, 1, 1]);
        let r = vec![(1, vec![2, 0, 1]), (2, vec![2]), (3, vec![0, 2])];
        assert_eq!(tally("ranked", 3, &r), vec![1 + 2, 0, 2 + 2 + 1], "Borda: first earns 2, second 1, third 0; a partial ranking leaves the rest at 0");
        assert_eq!(tally("single", 2, &[(1, vec![7])]), vec![0, 0], "bad index ignored");
    }

    #[test]
    fn poll_embed_text_percent() {
        let votes = vec![(1, vec![0]), (2, vec![0]), (3, vec![1])];
        let v = serde_json::to_value(poll_embed(&poll("single"), &votes)).unwrap();
        let d = v["description"].as_str().unwrap();
        assert!(d.contains("**Fri** — 2 votes (67%)") && d.contains("**Sat** — 1 votes (33%)") && d.contains("**Sun** — 0 votes (0%)"), "{d}");
        assert!(v["footer"]["text"].as_str().unwrap().contains("Single choice") && v["footer"]["text"].as_str().unwrap().contains("3 voters"));
        let mut e = poll("single");
        e.ended = true;
        let v = serde_json::to_value(poll_embed(&e, &votes)).unwrap();
        let d = v["description"].as_str().unwrap();
        assert!(d.contains("Final result") && d.contains("<@1> <@2>") && v["title"].as_str().unwrap().ends_with("(ended)"), "{d}");
        e.anonymous = true;
        let d = serde_json::to_value(poll_embed(&e, &votes)).unwrap()["description"].as_str().unwrap().to_string();
        assert!(!d.contains("<@"), "anonymous never shows voters: {d}");
        let r = serde_json::to_value(poll_embed(&poll("ranked"), &[(1, vec![1, 0])])).unwrap();
        assert!(r["description"].as_str().unwrap().contains("pts"));
        assert_eq!(bar(0, 0), "▱▱▱▱▱▱▱▱▱▱");
        assert_eq!(bar(5, 10), "▰▰▰▰▰▱▱▱▱▱");
    }

    #[test]
    fn poll_components_buttons() {
        let rows = serde_json::to_value(poll_components(&poll("single"))).unwrap();
        let ids: Vec<&str> = rows.as_array().unwrap().iter().flat_map(|r| r["components"].as_array().unwrap()).filter_map(|c| c["custom_id"].as_str()).collect();
        assert_eq!(ids, ["pl:v:4:0", "pl:v:4:1", "pl:v:4:2", "pl:c:4"]);
        let mut ten = poll("single");
        ten.options = (0..10).map(|i| i.to_string()).collect();
        let rows = serde_json::to_value(poll_components(&ten)).unwrap();
        assert_eq!(rows.as_array().unwrap().len(), 3);
        let mut e = poll("single");
        e.ended = true;
        assert!(poll_components(&e).is_empty());
    }

    #[test]
    fn reminder_and_birthday_text() {
        assert!(validate_reminder_text("call mum").is_ok() && validate_reminder_text("").is_err() && validate_reminder_text(&"x".repeat(501)).is_err());
        assert_eq!(fill_birthday("{mention} of {server} ({user})", "Nova", "<@7>", "S"), "<@7> of S (Nova)");
        let v = serde_json::to_value(reminder_embed("call mum", at(10, 0))).unwrap();
        assert!(v["description"].as_str().unwrap().contains("call mum") && v["description"].as_str().unwrap().contains("<t:"));
    }
}
