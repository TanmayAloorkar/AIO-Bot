//! Pure logic for rewards: the level curve, XP cooldowns, milestone roles, validation, ids and the profile, leaderboard, event and spotlight embeds.

use super::store::{Badge, Board, RewardEvent, Stats};
use crate::reply::Tone;
use crate::utility::roles::logic::cut;
use crate::UserError;
use chrono::{DateTime, Duration as Span, NaiveDate, Timelike, Utc};
use poise::serenity_prelude::{ButtonStyle, CreateActionRow, CreateButton, CreateEmbed, CreateEmbedFooter, CreateInputText, CreateModal, InputTextStyle};
use std::collections::HashMap;

pub const MAX_IGNORED: usize = 10;
pub const MAX_MILESTONES: i64 = 15;
pub const MAX_BADGES: i64 = 20;
pub const MAX_POINTS: i64 = 1_000_000;
pub const MAX_BIO: usize = 200;
pub const MAX_LEVEL: i32 = 500;
/// A period never starts a second spotlight sooner than this many days after the last.
pub const SPOTLIGHT_DAYS: [i32; 2] = [7, 30];

fn bad<T>(m: &str) -> Result<T, UserError> {
    Err(UserError(m.into()))
}

fn len(t: &str) -> usize {
    t.chars().count()
}

// ---- The level curve ----

/// XP needed to go from `level` to the next one: 5n² + 50n + 100.
pub fn xp_step(level: i32) -> i64 {
    let n = i64::from(level.max(0));
    5 * n * n + 50 * n + 100
}

/// Total XP at which `level` is reached.
pub fn xp_at(level: i32) -> i64 {
    (0..level.max(0)).map(xp_step).sum()
}

/// The level a total of XP gives.
pub fn level_for(xp: i64) -> i32 {
    let (mut level, mut rest) = (0, xp.max(0));
    while rest >= xp_step(level) && level < MAX_LEVEL {
        rest -= xp_step(level);
        level += 1;
    }
    level
}

/// (XP into the current level, XP the level needs) for a total.
pub fn progress(xp: i64) -> (i64, i64) {
    let l = level_for(xp);
    (xp - xp_at(l), xp_step(l))
}

/// A ten-cell bar for `have` of `need`.
pub fn xp_bar(have: i64, need: i64) -> String {
    let filled = if need <= 0 { 0 } else { ((have.clamp(0, need) as f64 / need as f64) * 10.0).round() as usize };
    format!("{}{}", "▰".repeat(filled), "▱".repeat(10 - filled))
}

// ---- Settings ----

pub fn validate_xp(min: i64, max: i64) -> Result<(), UserError> {
    if !(1..=100).contains(&min) || !(1..=100).contains(&max) || min > max {
        return bad("XP per message is 1 to 100, and the lowest can't be above the highest.");
    }
    Ok(())
}

pub fn validate_cooldown(secs: i64) -> Result<(), UserError> {
    if !(0..=3600).contains(&secs) {
        return bad("The time between XP awards is 0 to 3600 seconds.");
    }
    Ok(())
}

pub fn validate_rep_hours(h: i64) -> Result<(), UserError> {
    if !(0..=168).contains(&h) {
        return bad("The time between reputation is 0 to 168 hours.");
    }
    Ok(())
}

pub fn validate_levelup_text(t: &str) -> Result<(), UserError> {
    let t = t.trim();
    if t.is_empty() || len(t) > 300 {
        return bad("The level-up message is 1 to 300 characters. {user} and {level} are filled in.");
    }
    Ok(())
}

/// The level-up text with the member mention and level filled in.
pub fn fill_levelup(text: &str, user_mention: &str, level: i32) -> String {
    text.replace("{user}", user_mention).replace("{level}", &level.to_string())
}

pub fn validate_milestone_level(l: i64) -> Result<i32, UserError> {
    if !(1..=i64::from(MAX_LEVEL)).contains(&l) {
        return bad("A milestone level is 1 to 500.");
    }
    Ok(l as i32)
}

pub fn validate_ignored(list: &[i64]) -> Result<(), UserError> {
    if list.len() > MAX_IGNORED {
        return bad("Up to 10 channels can be ignored for XP.");
    }
    Ok(())
}

pub fn validate_spotlight(days: i64, hour: i64, metric: &str) -> Result<(), UserError> {
    if !SPOTLIGHT_DAYS.contains(&(days as i32)) {
        return bad("The spotlight runs every 7 or 30 days.");
    }
    if !(0..=23).contains(&hour) {
        return bad("The hour is 0 to 23.");
    }
    if !["xp", "points"].contains(&metric) {
        return bad("The spotlight is picked by xp or points.");
    }
    Ok(())
}

// ---- Earning XP ----

/// A random XP amount from `min..=max` given a roll in `0..1_000_000`.
pub fn roll_xp(min: i32, max: i32, roll: u32) -> i64 {
    let span = (max - min).max(0) as u32 + 1;
    i64::from(min) + i64::from(roll % span)
}

/// Whether a member may earn again: never earned, or the cooldown has passed.
pub fn can_earn(last: Option<DateTime<Utc>>, now: DateTime<Utc>, cooldown_secs: i32) -> bool {
    last.is_none_or(|l| (now - l).num_seconds() >= i64::from(cooldown_secs))
}

// ---- Milestone roles ----

/// The milestone roles a member at `level` should hold, and the ones to take away.
/// Stack: every milestone reached, nothing taken away (a role may have been given another way). Replace: only the highest one
/// reached, and the lower ones already passed are taken away. Level 0 (an XP reset) takes every milestone role away.
pub fn milestone_roles(map: &[(i32, i64)], level: i32, replace: bool) -> (Vec<i64>, Vec<i64>) {
    let top = map.iter().map(|(l, _)| *l).filter(|l| *l <= level).max();
    let (mut keep, mut drop): (Vec<i64>, Vec<i64>) = (vec![], vec![]);
    for (l, r) in map {
        let reached = *l <= level;
        if reached && (!replace || Some(*l) == top) {
            keep.push(*r);
        } else if level == 0 || (replace && reached) {
            drop.push(*r);
        }
    }
    // A role used by two milestones is kept if either keeps it.
    drop.retain(|r| !keep.contains(r));
    keep.sort_unstable();
    keep.dedup();
    drop.sort_unstable();
    drop.dedup();
    (keep, drop)
}

// ---- Points, reputation, badges, profile ----

pub fn validate_amount(n: i64) -> Result<i64, UserError> {
    if !(1..=MAX_POINTS).contains(&n) {
        return bad("The amount is 1 to 1,000,000.");
    }
    Ok(n)
}

pub fn validate_set_amount(n: i64) -> Result<i64, UserError> {
    if !(0..=MAX_POINTS).contains(&n) {
        return bad("A balance is 0 to 1,000,000.");
    }
    Ok(n)
}

pub fn validate_reason(r: &str) -> Result<String, UserError> {
    let r = r.trim();
    if len(r) > 100 {
        return bad("The reason is up to 100 characters.");
    }
    Ok(r.to_string())
}

pub fn validate_bio(b: &str) -> Result<String, UserError> {
    let b = b.trim();
    if len(b) > MAX_BIO {
        return bad("The bio is up to 200 characters.");
    }
    Ok(b.to_string())
}

/// An emoji field: one short token without spaces or pings.
pub fn validate_badge(name: &str, emoji: &str) -> Result<(String, String), UserError> {
    let (name, emoji) = (name.trim(), emoji.trim());
    if name.is_empty() || len(name) > 24 || name.contains(['@', '`', '\n']) {
        return bad("A badge name is 1 to 24 characters.");
    }
    if emoji.is_empty() || len(emoji) > 32 || emoji.contains(char::is_whitespace) || emoji.contains('@') {
        return bad("Give one emoji for the badge.");
    }
    Ok((name.to_string(), emoji.to_string()))
}

/// Text that is shown plainly in an embed: no pings, no markdown headers or code.
pub fn plain(t: &str) -> String {
    t.replace('@', "@\u{200b}").replace('`', "'").replace('\n', " ").replace('[', "\\[").replace(']', "\\]")
}

pub fn parse_minutes(m: i64) -> Result<i64, UserError> {
    if !(1..=1440).contains(&m) {
        return bad("An event check-in stays open 1 to 1440 minutes.");
    }
    Ok(m)
}

pub fn validate_event(name: &str, points: i64, xp: i64) -> Result<String, UserError> {
    let name = name.trim();
    if name.is_empty() || len(name) > 60 {
        return bad("The event name is 1 to 60 characters.");
    }
    if !(0..=MAX_POINTS).contains(&points) || !(0..=100_000).contains(&xp) || (points == 0 && xp == 0) {
        return bad("Give the event some points or XP (points up to 1,000,000, XP up to 100,000).");
    }
    Ok(plain(name))
}

/// "3h 20m", "12m" or "40s" for a wait.
pub fn wait_text(secs: i64) -> String {
    let secs = secs.max(1);
    match (secs / 3600, (secs % 3600) / 60) {
        (0, 0) => format!("{secs}s"),
        (0, m) => format!("{m}m"),
        (h, 0) => format!("{h}h"),
        (h, m) => format!("{h}h {m}m"),
    }
}

/// The badges a member earns on their own.
pub fn auto_badges(booster: bool, joined: Option<DateTime<Utc>>, now: DateTime<Utc>, level: i32, rank: Option<i64>) -> Vec<&'static str> {
    let mut b = vec![];
    if booster {
        b.push("💎 Booster");
    }
    if joined.is_some_and(|j| now - j >= Span::days(365)) {
        b.push("🕰️ Veteran");
    }
    for (l, t) in [(50, "🏆 Level 50"), (25, "🥇 Level 25"), (10, "🥈 Level 10")] {
        if level >= l {
            b.push(t);
            break;
        }
    }
    if rank.is_some_and(|r| r <= 3) {
        b.push("⭐ Top 3");
    }
    b
}

// ---- Embeds ----

pub struct Card<'a> {
    pub name: &'a str,
    pub face: &'a str,
    pub stats: Option<&'a Stats>,
    pub rank: Option<i64>,
    pub points: i64,
    pub rep: i64,
    pub badges: &'a [String],
    pub joined: Option<DateTime<Utc>>,
}

pub fn profile_embed(c: &Card<'_>) -> CreateEmbed {
    let xp = c.stats.map_or(0, |s| s.xp);
    let (have, need) = progress(xp);
    let level = level_for(xp);
    let rank = c.rank.map_or("unranked".to_string(), |r| format!("#{r}"));
    let mut e = CreateEmbed::new().colour(c.stats.and_then(|s| s.colour).map_or(Tone::Members.colour(), |x| x as u32)).title(format!("{} // profile", plain(c.name))).thumbnail(c.face);
    e = e.field("Level", format!("**{level}**\n{} {have}/{need} XP", xp_bar(have, need)), true).field("Rank", rank, true).field("Points", c.points.to_string(), true).field("Reputation", c.rep.to_string(), true);
    e = e.field("Messages", c.stats.map_or(0, |s| s.messages).to_string(), true);
    if let Some(j) = c.joined {
        e = e.field("Joined", format!("<t:{}:D>", j.timestamp()), true);
    }
    e = e.field("Badges", if c.badges.is_empty() { "None yet".to_string() } else { cut(c.badges.join(" · "), 900) }, false);
    if let Some(b) = c.stats.map(|s| s.bio.as_str()).filter(|b| !b.is_empty()) {
        e = e.field("About", plain(b), false);
    }
    e
}

pub fn rank_embed(name: &str, xp: i64, rank: i64) -> CreateEmbed {
    let (have, need) = progress(xp);
    CreateEmbed::new().colour(Tone::Members.colour()).title(format!("{} // rank", plain(name))).description(format!("**Level {}** · #{rank}\n{} {have}/{need} XP · {xp} XP in total", level_for(xp), xp_bar(have, need)))
}

pub fn leaderboard_embed(board: Board, rows: &[(i64, i64)], names: &HashMap<i64, String>) -> CreateEmbed {
    let (title, unit) = match board {
        Board::Xp => ("XP leaderboard", "XP"),
        Board::Points => ("Points leaderboard", "points"),
        Board::Rep => ("Reputation leaderboard", "rep"),
    };
    let lines: Vec<String> = rows
        .iter()
        .enumerate()
        .map(|(i, (u, v))| {
            let who = names.get(u).map_or(format!("<@{u}>"), |n| plain(n));
            let extra = if board == Board::Xp { format!(" · level {}", level_for(*v)) } else { String::new() };
            format!("`{}.` {who} — {v} {unit}{extra}", i + 1)
        })
        .collect();
    CreateEmbed::new().colour(Tone::Members.colour()).title(title).description(if lines.is_empty() { "Nobody here yet.".to_string() } else { lines.join("\n") })
}

pub fn levelup_embed(text: &str) -> CreateEmbed {
    CreateEmbed::new().colour(Tone::Members.colour()).description(text)
}

pub fn spotlight_embed(name: &str, face: &str, value: i64, metric: &str, days: i32) -> CreateEmbed {
    let unit = if metric == "points" { "points" } else { "XP" };
    CreateEmbed::new().colour(Tone::Members.colour()).title("Member spotlight").thumbnail(face).description(format!("**{}** earned the most {unit} in the last {days} days: {value}. Thank you for being here.", plain(name)))
}

// ---- Event check-in ----

pub fn event_embed(e: &RewardEvent) -> CreateEmbed {
    let mut gives = vec![];
    if e.points > 0 {
        gives.push(format!("{} points", e.points));
    }
    if e.xp > 0 {
        gives.push(format!("{} XP", e.xp));
    }
    let mut d = format!("Check in to earn {}.\nEnds <t:{}:R>.", gives.join(" and "), e.ends_at.timestamp());
    if let Some(v) = e.voice_channel {
        d.push_str(&format!("\nYou need to be in <#{v}> when you press the button."));
    }
    CreateEmbed::new().colour(Tone::Members.colour()).title(e.name.clone()).description(d)
}

pub fn event_closed_embed(e: &RewardEvent, count: i64) -> CreateEmbed {
    CreateEmbed::new().colour(Tone::Members.colour()).title(format!("{} (ended)", e.name)).description(format!("{count} member{} checked in.", if count == 1 { "" } else { "s" })).footer(CreateEmbedFooter::new("Check-in is closed"))
}

pub fn event_button(id: i64, disabled: bool) -> CreateActionRow {
    CreateActionRow::Buttons(vec![CreateButton::new(rw_id(&Rw::CheckIn(id))).label("Check in").style(ButtonStyle::Primary).disabled(disabled)])
}

pub fn profile_modal(bio: &str, colour: Option<i32>) -> CreateModal {
    CreateModal::new(rw_id(&Rw::ProfileModal), "Edit your profile").components(vec![
        CreateActionRow::InputText(CreateInputText::new(InputTextStyle::Paragraph, "About you (up to 200 characters)", "bio").max_length(MAX_BIO as u16).required(false).value(bio)),
        CreateActionRow::InputText(CreateInputText::new(InputTextStyle::Short, "Accent colour, like #baa3ff", "colour").max_length(7).required(false).value(colour.map_or(String::new(), |c| format!("#{c:06x}")))),
    ])
}

// ---- Spotlight schedule ----

fn local(now: DateTime<Utc>, offset_mins: i32) -> DateTime<Utc> {
    now + Span::minutes(offset_mins.into())
}

/// The server's date as the spotlight marker.
pub fn today_key(now: DateTime<Utc>, offset_mins: i32) -> String {
    local(now, offset_mins).format("%Y-%m-%d").to_string()
}

/// The marker (the server's date) when a spotlight is due: the hour has come and `days` have passed since the last one. The first one is due at once.
pub fn spotlight_due(now: DateTime<Utc>, offset_mins: i32, hour: i32, days: i32, last: &str) -> Option<String> {
    let l = local(now, offset_mins);
    if (l.hour() as i32) < hour {
        return None;
    }
    let key = l.format("%Y-%m-%d").to_string();
    match NaiveDate::parse_from_str(last, "%Y-%m-%d") {
        Ok(d) if (l.date_naive() - d).num_days() < i64::from(days) => None,
        _ => Some(key),
    }
}

// ---- Ids ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rw {
    CheckIn(i64),
    ProfileEdit,
    ProfileModal,
}

pub fn rw_id(r: &Rw) -> String {
    match r {
        Rw::CheckIn(e) => format!("en:rw:ci:{e}"),
        Rw::ProfileEdit => "en:rw:pe".into(),
        Rw::ProfileModal => "en:rw:pm".into(),
    }
}

pub fn parse_rw(s: &str) -> Option<Rw> {
    let rest = s.strip_prefix("en:rw:")?;
    match rest {
        "pe" => Some(Rw::ProfileEdit),
        "pm" => Some(Rw::ProfileModal),
        _ => rest.strip_prefix("ci:")?.parse().ok().map(Rw::CheckIn),
    }
}

/// Badge labels as shown on a profile: emoji then name.
pub fn badge_lines(b: &[Badge]) -> Vec<String> {
    b.iter().map(|x| format!("{} {}", x.emoji, plain(&x.name))).collect()
}

/// When the spotlight next runs, as text for the panel and dashboard.
pub fn spotlight_next_text(now: DateTime<Utc>, offset_mins: i32, hour: i32, days: i32, last: &str) -> String {
    let l = local(now, offset_mins);
    let base = NaiveDate::parse_from_str(last, "%Y-%m-%d").map_or(l.date_naive(), |d| d + Span::days(days.into()));
    let day = base.max(l.date_naive());
    let day = if day == l.date_naive() && (l.hour() as i32) >= hour && spotlight_due(now, offset_mins, hour, days, last).is_none() { day + Span::days(1) } else { day };
    format!("{} {:02}:00", day.format("%a %d %b"), hour)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(y: i32, m: u32, d: u32, h: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(y, m, d, h, 0, 0).unwrap()
    }

    #[test]
    fn level_curve() {
        assert_eq!((xp_step(0), xp_step(1), xp_step(10)), (100, 155, 1100));
        assert_eq!((xp_at(0), xp_at(1), xp_at(2)), (0, 100, 255));
        assert_eq!((level_for(0), level_for(99), level_for(100), level_for(254), level_for(255)), (0, 0, 1, 1, 2));
        assert_eq!(level_for(-5), 0);
        assert!(level_for(i64::MAX / 2) <= MAX_LEVEL);
        assert_eq!(progress(120), (20, 155));
        for l in [1, 7, 30] {
            assert_eq!(level_for(xp_at(l)), l);
            assert_eq!(level_for(xp_at(l) - 1), l - 1);
        }
        assert_eq!(xp_bar(0, 100), "▱▱▱▱▱▱▱▱▱▱");
        assert_eq!(xp_bar(50, 100), "▰▰▰▰▰▱▱▱▱▱");
        assert_eq!(xp_bar(500, 100), "▰▰▰▰▰▰▰▰▰▰");
        assert_eq!(xp_bar(5, 0), "▱▱▱▱▱▱▱▱▱▱");
    }

    #[test]
    fn xp_rolls_and_cooldown() {
        assert_eq!((roll_xp(15, 25, 0), roll_xp(15, 25, 10), roll_xp(15, 25, 11)), (15, 25, 15));
        assert_eq!(roll_xp(20, 20, 999), 20);
        let t = at(2026, 12, 13, 12);
        assert!(can_earn(None, t, 60) && !can_earn(Some(t), t + Span::seconds(59), 60) && can_earn(Some(t), t + Span::seconds(60), 60));
        assert!(can_earn(Some(t), t, 0));
        assert!(validate_xp(15, 25).is_ok() && validate_xp(30, 20).is_err() && validate_xp(0, 5).is_err() && validate_xp(1, 101).is_err());
        assert!(validate_cooldown(0).is_ok() && validate_cooldown(3601).is_err() && validate_cooldown(-1).is_err());
    }

    #[test]
    fn milestone_roles_stack_and_replace() {
        let map = [(5, 50), (10, 100), (25, 250)];
        // stack never takes roles away (a role may have been given another way); only a reset (level 0) strips them all
        assert_eq!(milestone_roles(&map, 4, false), (vec![], vec![]));
        assert_eq!(milestone_roles(&map, 12, false), (vec![50, 100], vec![]));
        assert_eq!(milestone_roles(&map, 0, false), (vec![], vec![50, 100, 250]));
        // replace takes away only the lower milestones already passed, never ones not reached yet
        assert_eq!(milestone_roles(&map, 12, true), (vec![100], vec![50]));
        assert_eq!(milestone_roles(&map, 99, true), (vec![250], vec![50, 100]));
        assert_eq!(milestone_roles(&map, 4, true), (vec![], vec![]));
        // one role on two milestones is kept while either holds
        assert_eq!(milestone_roles(&[(5, 7), (10, 7)], 5, true), (vec![7], vec![]));
        assert_eq!(milestone_roles(&[(5, 7), (10, 7)], 12, true), (vec![7], vec![]));
        assert_eq!(milestone_roles(&[], 5, false), (vec![], vec![]));
    }

    #[test]
    fn validation() {
        assert!(validate_amount(1).is_ok() && validate_amount(0).is_err() && validate_amount(1_000_001).is_err() && validate_amount(-3).is_err());
        assert!(validate_set_amount(0).is_ok() && validate_set_amount(-1).is_err());
        assert!(validate_reason(&"x".repeat(101)).is_err() && validate_reason("  ok ").unwrap() == "ok");
        assert!(validate_bio(&"x".repeat(201)).is_err() && validate_bio(&"é".repeat(200)).is_ok());
        assert!(validate_badge("Helper", "🤝").is_ok() && validate_badge("", "x").is_err() && validate_badge("a@b", "x").is_err() && validate_badge("ok", "two words").is_err() && validate_badge("ok", "@here").is_err());
        assert!(validate_milestone_level(0).is_err() && validate_milestone_level(501).is_err() && validate_milestone_level(5).unwrap() == 5);
        assert!(validate_ignored(&[1; 10]).is_ok() && validate_ignored(&[1; 11]).is_err());
        assert!(validate_spotlight(7, 12, "xp").is_ok() && validate_spotlight(30, 0, "points").is_ok() && validate_spotlight(10, 12, "xp").is_err() && validate_spotlight(7, 24, "xp").is_err() && validate_spotlight(7, 1, "vibes").is_err());
        assert!(validate_levelup_text("GG {user}").is_ok() && validate_levelup_text(" ").is_err() && validate_levelup_text(&"x".repeat(301)).is_err());
        assert_eq!(fill_levelup("GG {user}, level {level}! {level}", "<@5>", 3), "GG <@5>, level 3! 3");
        assert!(validate_event("Movie", 50, 0).is_ok() && validate_event("Movie", 0, 0).is_err() && validate_event("", 5, 0).is_err() && validate_event("x", -1, 0).is_err());
        assert_eq!(validate_event("@everyone night", 5, 0).unwrap(), "@\u{200b}everyone night");
        assert!(parse_minutes(0).is_err() && parse_minutes(1441).is_err() && parse_minutes(60).is_ok());
    }

    #[test]
    fn waits_read_naturally() {
        assert_eq!((wait_text(0), wait_text(40), wait_text(60), wait_text(720), wait_text(3600), wait_text(12_000), wait_text(86_400)), ("1s".into(), "40s".into(), "1m".into(), "12m".into(), "1h".into(), "3h 20m".into(), "24h".into()));
    }

    #[test]
    fn profile_text_never_pings() {
        assert_eq!(plain("hi @everyone `x`\nnext"), "hi @\u{200b}everyone 'x' next");
        assert_eq!(plain("[free nitro](https://evil.example)"), "\\[free nitro\\](https://evil.example)", "no masked links");
    }

    #[test]
    fn automatic_badges() {
        let now = at(2026, 12, 13, 12);
        assert!(auto_badges(false, None, now, 0, None).is_empty());
        let b = auto_badges(true, Some(now - Span::days(400)), now, 30, Some(2));
        assert_eq!(b, vec!["💎 Booster", "🕰️ Veteran", "🥇 Level 25", "⭐ Top 3"]);
        assert_eq!(auto_badges(false, Some(now - Span::days(364)), now, 10, Some(4)), vec!["🥈 Level 10"]);
    }

    #[test]
    fn spotlight_schedule() {
        // first one is due once the hour has come
        assert_eq!(spotlight_due(at(2026, 12, 13, 11), 0, 12, 7, ""), None);
        assert_eq!(spotlight_due(at(2026, 12, 13, 12), 0, 12, 7, "").as_deref(), Some("2026-12-13"));
        // not again within the period
        assert_eq!(spotlight_due(at(2026, 12, 19, 15), 0, 12, 7, "2026-12-13"), None);
        assert_eq!(spotlight_due(at(2026, 12, 20, 12), 0, 12, 7, "2026-12-13").as_deref(), Some("2026-12-20"));
        assert_eq!(spotlight_due(at(2026, 12, 20, 12), 0, 12, 30, "2026-12-13"), None);
        // the server's offset moves the date
        assert_eq!(spotlight_due(at(2026, 12, 13, 23), 120, 1, 7, "").as_deref(), Some("2026-12-14"));
        // a garbled marker counts as never
        assert!(spotlight_due(at(2026, 12, 13, 12), 0, 12, 7, "junk").is_some());
        assert_eq!(spotlight_next_text(at(2026, 12, 13, 13), 0, 12, 7, "2026-12-13"), "Sun 20 Dec 12:00");
    }

    #[test]
    fn running_the_spotlight_early_marks_today() {
        let now = at(2026, 12, 13, 23);
        assert_eq!(today_key(now, 0), "2026-12-13");
        assert_eq!(today_key(now, 120), "2026-12-14");
        // once marked, the scheduled run does not fire again within the period
        assert_eq!(spotlight_due(at(2026, 12, 14, 13), 0, 12, 7, &today_key(now, 0)), None);
    }

    #[test]
    fn ids_roundtrip() {
        for r in [Rw::CheckIn(42), Rw::ProfileEdit, Rw::ProfileModal] {
            assert_eq!(parse_rw(&rw_id(&r)), Some(r));
            assert!(rw_id(&r).len() <= 100);
        }
        assert_eq!((parse_rw("en:rw:ci:x"), parse_rw("en:cm:ib"), parse_rw("en:rw:zz")), (None, None, None));
    }

    #[test]
    fn embeds_build() {
        let st = Stats { guild_id: 1, user_id: 2, xp: 4310, level: 12, messages: 99, period_xp: 0, bio: "Pixel art @everyone".into(), colour: Some(0xbaa3ff) };
        let badges = vec!["💎 Booster".to_string()];
        let c = Card { name: "Mira", face: "https://x/y.png", stats: Some(&st), rank: Some(3), points: 250, rep: 18, badges: &badges, joined: Some(at(2025, 2, 14, 0)) };
        let v = serde_json::to_value(profile_embed(&c)).unwrap();
        assert_eq!(v["color"], 0xbaa3ff);
        assert!(v["fields"].to_string().contains("@\u{200b}everyone") && !v["fields"].to_string().contains("@everyone"));
        let names: HashMap<i64, String> = [(1, "Mira".to_string())].into();
        let l = serde_json::to_value(leaderboard_embed(Board::Xp, &[(1, 4310), (2, 100)], &names)).unwrap().to_string();
        assert!(l.contains("Mira") && l.contains("<@2>") && l.contains("level"));
        assert!(serde_json::to_value(leaderboard_embed(Board::Rep, &[], &names)).unwrap().to_string().contains("Nobody here yet"));
        let e = RewardEvent { id: 7, guild_id: 1, name: "Movie night".into(), points: 50, xp: 10, channel_id: 3, message_id: None, voice_channel: Some(9), ends_at: at(2026, 12, 13, 14), ended: false };
        let d = serde_json::to_value(event_embed(&e)).unwrap().to_string();
        assert!(d.contains("50 points and 10 XP") && d.contains("<#9>"));
        let btn = serde_json::to_value(vec![event_button(7, false)]).unwrap().to_string();
        assert!(btn.contains("en:rw:ci:7"));
        let m = serde_json::to_value(profile_modal("hi", Some(0xbaa3ff))).unwrap();
        assert_eq!(m["components"].as_array().unwrap().len(), 2);
    }
}
