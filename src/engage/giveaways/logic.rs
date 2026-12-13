//! Pure logic for giveaways: validation, entry requirements, ids and the giveaway embeds and buttons.

use super::store::Giveaway;
use crate::duration::parse_duration;
use crate::engage::rewards::logic::plain;
use crate::reply::Tone;
use crate::UserError;
use chrono::{DateTime, Utc};
use poise::serenity_prelude::{ButtonStyle, CreateActionRow, CreateButton, CreateEmbed, CreateEmbedFooter};

pub const MAX_WINNERS: i64 = 20;
pub const MAX_PRIZE: usize = 100;
pub const MIN_SECS: i64 = 60;
pub const MAX_SECS: i64 = 30 * 86_400;

fn bad<T>(m: &str) -> Result<T, UserError> {
    Err(UserError(m.into()))
}

// ---- Validation ----

pub fn validate_prize(p: &str) -> Result<String, UserError> {
    let p = p.trim();
    if p.is_empty() || p.chars().count() > MAX_PRIZE {
        return bad("The prize is 1 to 100 characters.");
    }
    Ok(plain(p))
}

pub fn validate_winners(n: i64) -> Result<i32, UserError> {
    if !(1..=MAX_WINNERS).contains(&n) {
        return bad("A giveaway has 1 to 20 winners.");
    }
    Ok(n as i32)
}

/// How long a giveaway runs, or how long until it starts, in seconds (1 minute to 30 days).
pub fn parse_span(text: &str) -> Result<i64, UserError> {
    let secs = parse_duration(text)?.num_seconds();
    if !(MIN_SECS..=MAX_SECS).contains(&secs) {
        return bad("Use between 1 minute and 30 days.");
    }
    Ok(secs)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Reqs {
    pub role: Option<i64>,
    pub level: i32,
    pub points: i64,
    pub days: i32,
}

pub fn validate_reqs(role: Option<i64>, level: i64, points: i64, days: i64) -> Result<Reqs, UserError> {
    if !(0..=500).contains(&level) {
        return bad("The minimum level is 0 to 500.");
    }
    if !(0..=1_000_000).contains(&points) {
        return bad("The minimum points is 0 to 1,000,000.");
    }
    if !(0..=3650).contains(&days) {
        return bad("The minimum days in the server is 0 to 3650.");
    }
    Ok(Reqs { role, level: level as i32, points, days: days as i32 })
}

pub fn reqs_of(g: &Giveaway) -> Reqs {
    Reqs { role: g.req_role, level: g.req_level, points: g.req_points, days: g.req_days }
}

// ---- Requirements ----

/// What is known about a member when requirements are checked.
pub struct Facts {
    pub roles: Vec<i64>,
    pub level: i32,
    pub points: i64,
    pub joined: Option<DateTime<Utc>>,
    pub quarantined: bool,
    pub bot: bool,
}

/// The requirements a member doesn't meet, as sentences; empty when they qualify.
/// `role_exists` is false when the required role was deleted: nobody can pass that requirement, and the message says so.
pub fn unmet(r: &Reqs, f: &Facts, now: DateTime<Utc>, role_exists: bool) -> Vec<String> {
    let mut v = vec![];
    if f.bot {
        v.push("Bots can't enter.".to_string());
    }
    if f.quarantined {
        v.push("You can't enter while you are in quarantine.".to_string());
    }
    if let Some(role) = r.role {
        if !role_exists {
            v.push("The required role no longer exists. Ask staff to fix this giveaway.".to_string());
        } else if !f.roles.contains(&role) {
            v.push(format!("You need the <@&{role}> role."));
        }
    }
    if f.level < r.level {
        v.push(format!("You need level {} (you are level {}).", r.level, f.level));
    }
    if f.points < r.points {
        v.push(format!("You need {} points (you have {}).", r.points, f.points));
    }
    if r.days > 0 && f.joined.is_none_or(|j| (now - j).num_days() < i64::from(r.days)) {
        v.push(format!("You need to have been in the server for {} days.", r.days));
    }
    v
}

pub fn req_lines(r: &Reqs) -> Vec<String> {
    let mut v = vec![];
    if let Some(role) = r.role {
        v.push(format!("The <@&{role}> role"));
    }
    if r.level > 0 {
        v.push(format!("Level {} or higher", r.level));
    }
    if r.points > 0 {
        v.push(format!("At least {} points", r.points));
    }
    if r.days > 0 {
        v.push(format!("In the server for {} days", r.days));
    }
    v
}

// ---- Roles of who may run giveaways ----

pub fn can_manage(manage_server: bool, has_manager_role: bool) -> bool {
    manage_server || has_manager_role
}

/// The entry count on the message is refreshed at most every few seconds.
pub fn refresh_due(last: Option<DateTime<Utc>>, now: DateTime<Utc>) -> bool {
    last.is_none_or(|l| (now - l).num_seconds() >= 5)
}

// ---- Embeds ----

fn mentions(ids: &[i64]) -> String {
    ids.iter().map(|u| format!("<@{u}>")).collect::<Vec<_>>().join(", ")
}

pub fn giveaway_embed(g: &Giveaway, entries: i64, winners: &[i64]) -> CreateEmbed {
    let reqs = req_lines(&reqs_of(g));
    let mut d = vec![];
    match g.status.as_str() {
        "scheduled" => d.push(format!("Starts <t:{}:R> and runs for {}.", g.start_at.timestamp(), span_text(g.duration_secs))),
        "running" => d.push(format!("Ends <t:{}:R>. Press Enter to take part.", g.ends_at.timestamp())),
        "ended" => d.push(if winners.is_empty() { "No valid entries, so nobody won.".to_string() } else { format!("Winner{}: {}", if winners.len() == 1 { "" } else { "s" }, mentions(winners)) }),
        _ => d.push("This giveaway was cancelled.".to_string()),
    }
    d.push(format!("**{}** winner{} · {entries} entr{}", g.winners_count, if g.winners_count == 1 { "" } else { "s" }, if entries == 1 { "y" } else { "ies" }));
    if !reqs.is_empty() {
        d.push(format!("**You need:** {}", reqs.join(" · ")));
    }
    d.push(format!("Hosted by <@{}>", g.host_id));
    let title = match g.status.as_str() {
        "ended" => format!("{} (ended)", g.prize),
        "cancelled" => format!("{} (cancelled)", g.prize),
        _ => g.prize.clone(),
    };
    CreateEmbed::new().colour(Tone::Members.colour()).title(title).description(d.join("\n")).footer(CreateEmbedFooter::new(format!("Giveaway {}", g.id)))
}

pub fn span_text(secs: i64) -> String {
    match (secs / 86_400, (secs % 86_400) / 3600, (secs % 3600) / 60) {
        (0, 0, m) => format!("{m} minute{}", if m == 1 { "" } else { "s" }),
        (0, h, 0) => format!("{h} hour{}", if h == 1 { "" } else { "s" }),
        (0, h, m) => format!("{h}h {m}m"),
        (d, 0, 0) => format!("{d} day{}", if d == 1 { "" } else { "s" }),
        (d, h, _) => format!("{d}d {h}h"),
    }
}

pub fn announce_text(prize: &str, winners: &[i64], reroll: bool) -> String {
    if winners.is_empty() {
        return format!("Nobody could be picked for **{prize}**: there were no valid entries.");
    }
    format!("{} {} won **{prize}**{}. Staff will be in touch.", if reroll { "New winner:" } else { "Congratulations" }, mentions(winners), if reroll { " (reroll)" } else { "" })
}

pub fn enter_row(id: i64, disabled: bool) -> Vec<CreateActionRow> {
    vec![CreateActionRow::Buttons(vec![CreateButton::new(gw_id(&Gw::Enter(id))).label("Enter").style(ButtonStyle::Primary).disabled(disabled)])]
}

pub fn leave_row(id: i64) -> Vec<CreateActionRow> {
    vec![CreateActionRow::Buttons(vec![CreateButton::new(gw_id(&Gw::Leave(id))).label("Leave the giveaway").style(ButtonStyle::Secondary)])]
}

// ---- Ids ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gw {
    Enter(i64),
    Leave(i64),
}

pub fn gw_id(g: &Gw) -> String {
    match g {
        Gw::Enter(i) => format!("en:gw:e:{i}"),
        Gw::Leave(i) => format!("en:gw:l:{i}"),
    }
}

pub fn parse_gw(s: &str) -> Option<Gw> {
    let rest = s.strip_prefix("en:gw:")?;
    let (kind, id) = rest.split_once(':')?;
    let id = id.parse().ok()?;
    match kind {
        "e" => Some(Gw::Enter(id)),
        "l" => Some(Gw::Leave(id)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration as Span, TimeZone};

    fn at(d: u32, h: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, d, h, 0, 0).unwrap()
    }

    fn facts() -> Facts {
        Facts { roles: vec![5], level: 6, points: 100, joined: Some(at(1, 0)), quarantined: false, bot: false }
    }

    fn giveaway(status: &str) -> Giveaway {
        Giveaway { id: 12, guild_id: 1, channel_id: 2, message_id: None, prize: "Nitro".into(), winners_count: 2, host_id: 7, start_at: at(13, 12), duration_secs: 7200, ends_at: at(13, 14), status: status.into(), req_role: Some(5), req_level: 5, req_points: 0, req_days: 0 }
    }

    #[test]
    fn validation() {
        assert_eq!(validate_prize("  Nitro @everyone ").unwrap(), "Nitro @\u{200b}everyone");
        assert!(validate_prize("").is_err() && validate_prize(&"x".repeat(101)).is_err() && validate_prize(&"é".repeat(100)).is_ok());
        assert!(validate_winners(1).is_ok() && validate_winners(0).is_err() && validate_winners(21).is_err());
        assert_eq!((parse_span("1m").unwrap(), parse_span("2h").unwrap(), parse_span("30d").unwrap()), (60, 7200, 2_592_000));
        assert!(parse_span("30s").is_err() && parse_span("31d").is_err() && parse_span("soon").is_err());
        assert!(validate_reqs(None, 0, 0, 0).is_ok() && validate_reqs(None, 501, 0, 0).is_err() && validate_reqs(None, 0, -1, 0).is_err() && validate_reqs(None, 0, 0, 3651).is_err());
        assert!(can_manage(true, false) && can_manage(false, true) && !can_manage(false, false));
    }

    #[test]
    fn requirements_explain_themselves() {
        let r = Reqs { role: Some(5), level: 5, points: 50, days: 7 };
        let now = at(13, 12);
        assert!(unmet(&r, &facts(), now, true).is_empty());
        let mut f = facts();
        f.roles = vec![];
        f.level = 2;
        f.points = 10;
        f.joined = Some(now - Span::days(3));
        let u = unmet(&r, &f, now, true);
        assert_eq!(u.len(), 4, "{u:?}");
        assert!(u[0].contains("<@&5>") && u[1].contains("level 5") && u[2].contains("50 points") && u[3].contains("7 days"));
        // unknown join date can't prove the days requirement
        f = facts();
        f.joined = None;
        assert_eq!(unmet(&r, &f, now, true).len(), 1);
        // a deleted required role is stated, not skipped or silently blocking
        assert!(unmet(&r, &facts(), now, false)[0].contains("no longer exists"));
        // no requirements: everyone but bots and the quarantined
        let none = Reqs::default();
        assert!(unmet(&none, &facts(), now, true).is_empty());
        f = facts();
        f.bot = true;
        f.quarantined = true;
        assert_eq!(unmet(&none, &f, now, true).len(), 2);
        assert!(req_lines(&none).is_empty() && req_lines(&r).len() == 4);
    }

    #[test]
    fn refresh_throttle_and_spans() {
        let n = at(13, 12);
        assert!(refresh_due(None, n) && !refresh_due(Some(n), n + Span::seconds(4)) && refresh_due(Some(n), n + Span::seconds(5)));
        assert_eq!((span_text(60), span_text(120), span_text(3600), span_text(5400), span_text(86_400), span_text(90_000)), ("1 minute".into(), "2 minutes".into(), "1 hour".into(), "1h 30m".into(), "1 day".into(), "1d 1h".into()));
    }

    #[test]
    fn embeds_for_every_state() {
        let s = |g: &Giveaway, e, w: &[i64]| serde_json::to_value(giveaway_embed(g, e, w)).unwrap().to_string();
        let run = s(&giveaway("running"), 48, &[]);
        assert!(run.contains("Press Enter") && run.contains("48 entries") && run.contains("You need") && run.contains("<@&5>") && run.contains("Giveaway 12"));
        assert!(s(&giveaway("scheduled"), 0, &[]).contains("Starts <t:"));
        let done = s(&giveaway("ended"), 1, &[9, 10]);
        assert!(done.contains("Winners: <@9>, <@10>") && done.contains("(ended)") && done.contains("1 entry"));
        assert!(s(&giveaway("ended"), 0, &[]).contains("nobody won"));
        assert!(s(&giveaway("cancelled"), 3, &[]).contains("cancelled"));
        assert!(announce_text("Nitro", &[9], false).contains("Congratulations <@9>") && announce_text("Nitro", &[9], true).contains("(reroll)") && announce_text("Nitro", &[], false).contains("no valid entries"));
        assert!(serde_json::to_value(enter_row(12, true)).unwrap().to_string().contains(r#""disabled":true"#));
    }

    #[test]
    fn ids_roundtrip() {
        for g in [Gw::Enter(42), Gw::Leave(7)] {
            assert_eq!(parse_gw(&gw_id(&g)), Some(g));
            assert!(gw_id(&g).len() <= 100);
        }
        assert_eq!((parse_gw("en:gw:x:1"), parse_gw("en:gw:e:z"), parse_gw("en:rw:ci:1")), (None, None, None));
    }
}
