//! Pure staff rules: appeal eligibility, standby limits, permissions, board text.

use crate::moderation::cases::{Case, CaseKind};
use crate::moderation::perms::{can_moderate, MemberFacts};
use crate::settings::GuildSettings;
use crate::staff::store::{StaffSettings, Ticket};
use chrono::{DateTime, Duration, Utc};
use poise::serenity_prelude::Permissions;

pub const RETENTION_DAYS: i64 = 30;
pub const KICK_APPEAL_DAYS: i64 = 30;
pub const STANDBY_TIMEOUT_CAP_SECS: i64 = 3600;
pub const EXTEND_MINS: i64 = 30;
pub const WARN_BEFORE_MINS: i64 = 5;
pub const OFFLINE_MINS: i64 = 15;
pub const NOTE_MAX: usize = 60;
pub const HANDOFF_MAX: usize = 500;

#[derive(Debug, Clone, PartialEq)]
pub struct AppealCandidate {
    pub case_number: i32,
    pub kind: CaseKind,
    pub created_at: DateTime<Utc>,
    pub reason: Option<String>,
}

pub fn appealable(
    cases: &[Case],
    now: DateTime<Utc>,
    still_banned: bool,
    timed_out_until: Option<DateTime<Utc>>,
    pending: &[i32],
    denials: &[(i32, DateTime<Utc>)],
    cooldown_days: i32,
) -> Vec<AppealCandidate> {
    let live = || cases.iter().filter(|c| c.removed_at.is_none());
    let newest_timeout = live().filter(|c| c.kind == CaseKind::Timeout).map(|c| c.created_at).max();
    let cooldown = Duration::days(cooldown_days as i64);
    let mut out: Vec<AppealCandidate> = live()
        .filter(|c| !pending.contains(&c.case_number))
        .filter(|c| !denials.iter().any(|(n, at)| *n == c.case_number && *at > now - cooldown))
        .filter(|c| match c.kind {
            CaseKind::Ban | CaseKind::Tempban => still_banned,
            CaseKind::Kick => c.created_at > now - Duration::days(KICK_APPEAL_DAYS),
            CaseKind::Timeout => Some(c.created_at) == newest_timeout && timed_out_until.is_some_and(|u| u > now),
            _ => false,
        })
        .map(|c| AppealCandidate { case_number: c.case_number, kind: c.kind, created_at: c.created_at, reason: c.reason.clone() })
        .collect();
    out.sort_by_key(|a| std::cmp::Reverse(a.created_at));
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StandbyCmd { Warn, Timeout, Untimeout, Kick, Ban, Tempban, Unban, Purge, VoiceMute, VoiceDisconnect, VoiceMove, Nick }

impl StandbyCmd {
    pub const ALL: [StandbyCmd; 12] = [
        Self::Warn, Self::Timeout, Self::Untimeout, Self::Kick, Self::Ban, Self::Tempban,
        Self::Unban, Self::Purge, Self::VoiceMute, Self::VoiceDisconnect, Self::VoiceMove, Self::Nick,
    ];

    pub fn token(self) -> &'static str {
        match self {
            Self::Warn => "warn",
            Self::Timeout => "timeout",
            Self::Untimeout => "untimeout",
            Self::Kick => "kick",
            Self::Ban => "ban",
            Self::Tempban => "tempban",
            Self::Unban => "unban",
            Self::Purge => "purge",
            Self::VoiceMute => "voice_mute",
            Self::VoiceDisconnect => "voice_disconnect",
            Self::VoiceMove => "voice_move",
            Self::Nick => "nick",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.token() == s)
    }
}

fn is_admin(m: &MemberFacts) -> bool {
    m.is_owner || m.permissions.contains(Permissions::ADMINISTRATOR)
}

fn holds(m: &MemberFacts, roles: &[i64]) -> bool {
    m.role_ids.iter().any(|r| roles.contains(&(*r as i64)))
}

pub fn is_substaff_only(m: &MemberFacts, gs: &GuildSettings, ss: &StaffSettings) -> bool {
    holds(m, &ss.substaff_roles) && !is_admin(m) && !holds(m, &gs.mod_roles)
}

/// Callers must pass the effective timeout seconds for `Timeout`; `None` means the command is not a timeout.
pub fn standby_allows(cmd: StandbyCmd, allowed: &[String], active: bool, timeout_secs: Option<i64>) -> bool {
    active
        && allowed.iter().any(|a| a == cmd.token())
        && (cmd != StandbyCmd::Timeout || timeout_secs.is_none_or(|s| s <= STANDBY_TIMEOUT_CAP_SECS))
}

/// `None` when the extension would pass the session cap.
pub fn extend_to(started: DateTime<Utc>, ends: DateTime<Utc>, max_mins: i32) -> Option<DateTime<Utc>> {
    let next = ends + Duration::minutes(EXTEND_MINS);
    (next <= started + Duration::minutes(max_mins as i64)).then_some(next)
}

pub fn can_handle_modmail(m: &MemberFacts, ss: &StaffSettings) -> bool {
    is_admin(m) || holds(m, &ss.modmail_roles)
}

pub fn can_view_ticket(m: &MemberFacts, ss: &StaffSettings, assigned: Option<i64>) -> bool {
    can_handle_modmail(m, ss) || assigned == Some(m.user_id as i64)
}

/// Spec §13: modmail roles and admins close any ticket; the assigned mod may also close their Open one.
pub fn can_close(m: &MemberFacts, ss: &StaffSettings, t: &Ticket) -> bool {
    can_handle_modmail(m, ss) || (t.status == "open" && t.opened_by == Some(m.user_id as i64))
}

pub fn can_decide_appeal(m: &MemberFacts, gs: &GuildSettings, ss: &StaffSettings, kind: CaseKind) -> bool {
    let required = match kind {
        CaseKind::Ban | CaseKind::Tempban => Permissions::BAN_MEMBERS,
        CaseKind::Kick => Permissions::KICK_MEMBERS,
        _ => Permissions::MODERATE_MEMBERS,
    };
    can_handle_modmail(m, ss) && !is_substaff_only(m, gs, ss) && can_moderate(m, gs, required)
}

pub fn is_staff(m: &MemberFacts, gs: &GuildSettings, ss: &StaffSettings) -> bool {
    is_admin(m) || holds(m, &gs.mod_roles) || holds(m, &ss.substaff_roles)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Audience { Modmail, Staff }

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ping { Users(Vec<i64>), Roles(Vec<i64>) }

pub fn ping_targets(available: &[(i64, Vec<i64>)], audience: Audience, ss: &StaffSettings, gs: &GuildSettings) -> Ping {
    let users: Vec<i64> = available
        .iter()
        .filter(|(_, roles)| audience == Audience::Staff || roles.iter().any(|r| ss.modmail_roles.contains(r)))
        .map(|(u, _)| *u)
        .collect();
    if !users.is_empty() {
        return Ping::Users(users);
    }
    Ping::Roles(match audience {
        Audience::Modmail => ss.modmail_roles.clone(),
        Audience::Staff => gs.mod_roles.clone(),
    })
}

/// `(start, end, has_prev, has_next)` for a zero-based page.
pub fn page(items_len: usize, page: usize, per: usize) -> (usize, usize, bool, bool) {
    let start = (page * per).min(items_len);
    let end = (start + per).min(items_len);
    (start, end, page > 0, end < items_len)
}

pub fn upload_limit(premium_tier: u8) -> u64 {
    const MIB: u64 = 1024 * 1024;
    match premium_tier {
        0 | 1 => 10 * MIB,
        2 => 50 * MIB,
        _ => 100 * MIB,
    }
}

#[derive(Debug, Clone, Default)]
pub struct BoardData {
    pub available: Vec<(i64, Option<String>)>,
    pub busy: Vec<(i64, Option<String>)>,
    pub unavailable: Vec<(i64, Option<String>)>,
    /// (user, ends_at, reason)
    pub standby: Vec<(i64, DateTime<Utc>, Option<String>)>,
    pub waiting_tickets: usize,
    pub waiting_appeals: usize,
    /// Link to the oldest waiting card and when it was opened.
    pub oldest: Option<(String, DateTime<Utc>)>,
    /// (id, text, author, created_at), newest first.
    pub notes: Vec<(i64, String, i64, DateTime<Utc>)>,
    pub notes_total: usize,
}

const BOARD_NOTES: usize = 5;

fn ago(from: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let m = (now - from).num_minutes().max(0);
    match m {
        0 => "just now".into(),
        1..=59 => format!("{m}m ago"),
        60..=1439 => format!("{}h ago", m / 60),
        _ => format!("{}d ago", m / 1440),
    }
}

// Caps keep the description under Discord's 4096 characters at worst case (test `board_render_caps_large_data`).
const BOARD_MEMBERS: usize = 8;
const BOARD_STANDBY: usize = 5;
const BOARD_NOTE_CHARS: usize = 100;
const BOARD_REASON_CHARS: usize = 50;

fn cut(s: &str, max: usize) -> String {
    if s.chars().count() <= max { s.to_string() } else { format!("{}…", s.chars().take(max).collect::<String>()) }
}

/// The first `max` lines, then "...and N more" for the rest of `total`.
fn capped(mut lines: Vec<String>, max: usize, total: usize, sep: &str) -> String {
    lines.truncate(max);
    let hidden = total.saturating_sub(lines.len());
    if hidden > 0 {
        lines.push(format!("...and {hidden} more"));
    }
    lines.join(sep)
}

fn members(list: &[(i64, Option<String>)]) -> String {
    if list.is_empty() {
        return "none".into();
    }
    let lines = list
        .iter()
        .take(BOARD_MEMBERS)
        .map(|(u, n)| match n {
            Some(n) => format!("<@{u}> \"{n}\""),
            None => format!("<@{u}>"),
        })
        .collect();
    capped(lines, BOARD_MEMBERS, list.len(), " · ")
}

pub fn render_board(d: &BoardData, now: DateTime<Utc>) -> (String, String) {
    let mut s = vec![
        format!("**🟢 Available**
{}", members(&d.available)),
        format!("**🟡 Busy**
{}", members(&d.busy)),
        format!("**⚫ Unavailable**
{}", members(&d.unavailable)),
    ];
    let standby = if d.standby.is_empty() {
        "none".into()
    } else {
        let lines = d
            .standby
            .iter()
            .take(BOARD_STANDBY)
            .map(|(u, ends, why)| {
                let why = why.as_ref().map(|w| format!(" · \"{}\"", cut(w, BOARD_REASON_CHARS))).unwrap_or_default();
                format!("<@{u}> · ends <t:{}:R>{why}", ends.timestamp())
            })
            .collect();
        capped(lines, BOARD_STANDBY, d.standby.len(), "
")
    };
    s.push(format!("**⏱️ On Standby**
{standby}"));
    let mut waiting = format!("{} modmail · {} appeal", d.waiting_tickets, d.waiting_appeals);
    if let Some((url, at)) = &d.oldest {
        waiting += &format!(" · oldest [{}]({url})", ago(*at, now).replace(" ago", ""));
    }
    s.push(format!("**📬 Waiting**
{waiting}"));
    let notes = if d.notes.is_empty() {
        "none".into()
    } else {
        let lines = d.notes.iter().take(BOARD_NOTES).map(|(id, text, by, at)| format!("**#{id}** {} (<@{by}>, {})", cut(text, BOARD_NOTE_CHARS), ago(*at, now))).collect();
        capped(lines, BOARD_NOTES, d.notes_total, "
")
    };
    s.push(format!("**📝 Handoff notes ({} open)**
{notes}", d.notes_total));
    s.push(format!("Updated <t:{}:R>", now.timestamp()));
    ("Staff status".into(), s.join("

"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoardOutcome { Edited, NeedsRepost }

pub fn board_outcome(edit_err_is_unknown_message: bool) -> BoardOutcome {
    if edit_err_is_unknown_message { BoardOutcome::NeedsRepost } else { BoardOutcome::Edited }
}

/// Refusal when modmail or appeals are turned on before their channels exist.
pub const SET_CHANNELS_FIRST: &str = "Set the modmail channel and ticket category first.";

/// Turning modmail or appeals on needs the modmail channel and the ticket category (spec §9).
pub fn toggle_check(ss: &StaffSettings, on: bool) -> Result<(), &'static str> {
    if on && (ss.modmail_channel.is_none() || ss.ticket_category.is_none()) {
        return Err(SET_CHANNELS_FIRST);
    }
    Ok(())
}

/// Refusal when the Standby role or sub-staff roles change while sessions run.
pub const STANDBY_LOCKED: &str = "End the active Standby sessions before changing the Standby role or sub-staff roles.";

/// A session's limits come from who counts as sub-staff and which role it holds: both stay fixed while one runs.
pub fn standby_settings_locked(active_sessions: usize) -> Result<(), &'static str> {
    if active_sessions > 0 { Err(STANDBY_LOCKED) } else { Ok(()) }
}

/// The Discord permission each Standby command needs.
pub fn standby_cmd_perm(cmd: StandbyCmd) -> Permissions {
    use StandbyCmd::*;
    match cmd {
        Warn | Timeout | Untimeout => Permissions::MODERATE_MEMBERS,
        Purge => Permissions::MANAGE_MESSAGES,
        VoiceMute => Permissions::MUTE_MEMBERS,
        VoiceDisconnect | VoiceMove => Permissions::MOVE_MEMBERS,
        Kick => Permissions::KICK_MEMBERS,
        Ban | Tempban | Unban => Permissions::BAN_MEMBERS,
        Nick => Permissions::MANAGE_NICKNAMES,
    }
}

/// Moderation permissions the Standby role holds that none of the allowed commands need.
pub fn standby_role_excess(role: Permissions, allowed: &[String]) -> Permissions {
    let all: Permissions = StandbyCmd::ALL.iter().map(|c| standby_cmd_perm(*c)).fold(Permissions::empty(), |a, b| a | b);
    let needed = allowed.iter().filter_map(|t| StandbyCmd::parse(t)).map(standby_cmd_perm).fold(Permissions::empty(), |a, b| a | b);
    (role & all) - needed
}

/// Parses a comma- or space-separated list of Standby command tokens, deduplicated, in order.
pub fn parse_standby_commands(input: &str) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = vec![];
    for t in input.split([',', ' ']).map(str::trim).filter(|t| !t.is_empty()) {
        let t = t.to_lowercase();
        if StandbyCmd::parse(&t).is_none() {
            let known: Vec<&str> = StandbyCmd::ALL.iter().map(|c| c.token()).collect();
            return Err(format!("Unknown command `{t}`. Use: {}.", known.join(", ")));
        }
        if !out.contains(&t) {
            out.push(t);
        }
    }
    Ok(out)
}

/// What the health check knows about the staff tools.
#[derive(Debug, Clone, Copy)]
pub struct StaffHealth {
    pub modmail_on: bool,
    pub no_modmail_roles: bool,
    pub modmail_channel_missing: bool,
    pub staff_channel_missing: bool,
    pub category_no_manage: bool,
    pub standby_role_above_bot: bool,
    pub standby_excess: Permissions,
    pub presence_ok: bool,
}

/// Health check problems for the staff tools (spec §9).
pub fn staff_health(h: &StaffHealth) -> Vec<crate::safety::logic::HealthLine> {
    use crate::safety::logic::{FixPage, Health::Warn};
    let mut v = vec![];
    if h.modmail_on && h.no_modmail_roles {
        v.push((Warn, "Modmail roles".into(), "Modmail is on but no modmail role is set".into(), Some(FixPage::Staff)));
    }
    if h.modmail_channel_missing || h.staff_channel_missing {
        v.push((Warn, "Staff channels".into(), "Modmail/staff channel missing".into(), Some(FixPage::Staff)));
    }
    if h.modmail_on && h.category_no_manage {
        v.push((Warn, "Ticket category".into(), "Bot lacks Manage Channels in the ticket category".into(), Some(FixPage::Staff)));
    }
    if h.standby_role_above_bot {
        v.push((Warn, "Standby role".into(), "Standby role is above the bot's highest role".into(), Some(FixPage::Staff)));
    }
    if !h.standby_excess.is_empty() {
        v.push((Warn, "Standby role".into(), format!("Standby role has more permissions than the allowed commands need ({})", h.standby_excess.get_permission_names().join(", ")), Some(FixPage::Staff)));
    }
    if !h.presence_ok {
        v.push((Warn, "Presence".into(), "Presence Intent is off: auto-unavailable disabled".into(), Some(FixPage::DiscordPortal)));
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standby_role_excess_map() {
        let allowed = vec!["warn".to_string(), "purge".to_string()];
        let role = Permissions::MODERATE_MEMBERS | Permissions::MANAGE_MESSAGES | Permissions::BAN_MEMBERS;
        assert_eq!(standby_role_excess(role, &allowed), Permissions::BAN_MEMBERS);
        assert_eq!(standby_role_excess(Permissions::MODERATE_MEMBERS, &allowed), Permissions::empty());
        let voice = vec!["voice_move".to_string()];
        assert_eq!(standby_role_excess(Permissions::MOVE_MEMBERS | Permissions::MUTE_MEMBERS, &voice), Permissions::MUTE_MEMBERS);
        assert_eq!(standby_role_excess(Permissions::MANAGE_NICKNAMES, &["nick".to_string()]), Permissions::empty());
    }

    #[test]
    fn standby_settings_lock_while_active() {
        assert_eq!(standby_settings_locked(0), Ok(()));
        assert_eq!(standby_settings_locked(2), Err(STANDBY_LOCKED));
    }

    #[test]
    fn toggle_needs_channels() {
        let mut ss = StaffSettings::defaults(1);
        assert_eq!(toggle_check(&ss, true), Err(SET_CHANNELS_FIRST));
        assert_eq!(toggle_check(&ss, false), Ok(()));
        ss.modmail_channel = Some(5);
        assert_eq!(toggle_check(&ss, true), Err(SET_CHANNELS_FIRST));
        ss.ticket_category = Some(6);
        assert_eq!(toggle_check(&ss, true), Ok(()));
    }

    #[test]
    fn parse_standby_commands_tokens() {
        assert_eq!(parse_standby_commands("warn, timeout purge"), Ok(vec!["warn".into(), "timeout".into(), "purge".into()]));
        assert_eq!(parse_standby_commands("warn,warn"), Ok(vec!["warn".into()]));
        assert!(parse_standby_commands("warn, fly").unwrap_err().contains("fly"));
    }

    #[test]
    fn staff_health_lines() {
        let ok = StaffHealth { modmail_on: true, no_modmail_roles: false, modmail_channel_missing: false, staff_channel_missing: false, category_no_manage: false, standby_role_above_bot: false, standby_excess: Permissions::empty(), presence_ok: true };
        assert!(staff_health(&ok).is_empty());
        let bad = StaffHealth { no_modmail_roles: true, modmail_channel_missing: true, staff_channel_missing: true, category_no_manage: true, standby_role_above_bot: true, standby_excess: Permissions::BAN_MEMBERS, presence_ok: false, ..ok };
        let texts: Vec<String> = staff_health(&bad).into_iter().map(|(_, l, t, _)| format!("{l} {t}")).collect();
        let all = texts.join("|");
        for want in ["Modmail is on but no modmail role is set", "Modmail/staff channel missing", "Bot lacks Manage Channels in the ticket category", "Standby role is above the bot's highest role", "Standby role has more permissions than the allowed commands need", "Presence Intent is off: auto-unavailable disabled"] {
            assert!(all.contains(want), "{want} in {all}");
        }
        // Modmail off: modmail lines don't apply.
        let off = StaffHealth { modmail_on: false, ..bad };
        assert!(!staff_health(&off).iter().any(|(_, _, t, _)| t.contains("no modmail role")));
    }
    use crate::moderation::cases::Actor;
    use chrono::TimeZone;

    fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 8, 12, 0, 0).unwrap()
    }
    fn days(d: i64) -> Duration {
        Duration::days(d)
    }
    fn case(n: i32, kind: CaseKind, age: Duration) -> Case {
        Case {
            guild_id: 1,
            case_number: n,
            kind,
            target_id: 2,
            actor: Actor::System,
            reason: None,
            duration_secs: None,
            created_at: now() - age,
            expires_at: None,
            dm_failed: false,
            via_standby: false,
            removed_at: None,
            removed_by: None,
        }
    }
    fn nums(v: &[AppealCandidate]) -> Vec<i32> {
        v.iter().map(|c| c.case_number).collect()
    }
    fn mf(id: u64, roles: &[u64], perms: Permissions, owner: bool) -> MemberFacts {
        MemberFacts { user_id: id, is_owner: owner, permissions: perms, role_ids: roles.to_vec(), top_role_position: 1 }
    }
    fn settings() -> (GuildSettings, StaffSettings) {
        let mut gs = GuildSettings::defaults(1);
        gs.mod_roles = vec![10];
        let mut ss = StaffSettings::defaults(1);
        ss.modmail_roles = vec![20];
        ss.substaff_roles = vec![30];
        (gs, ss)
    }

    #[test]
    fn appealable_rules() {
        let n = now();
        let mut removed = case(1, CaseKind::Ban, days(1));
        removed.removed_at = Some(n);
        let cases = vec![
            removed,
            case(2, CaseKind::Ban, days(2)),
            case(3, CaseKind::Warn, days(1)),
            case(4, CaseKind::Kick, days(5)),
            case(5, CaseKind::Kick, days(40)),
            case(6, CaseKind::Timeout, days(9)),
            case(7, CaseKind::Timeout, days(3)),
            case(8, CaseKind::Tempban, days(4)),
            case(9, CaseKind::Kick, days(6)),
            case(10, CaseKind::Kick, days(7)),
        ];
        let until = Some(n + Duration::hours(1));
        let got = appealable(&cases, n, true, until, &[9], &[(10, n - days(2)), (4, n - days(8))], 7);
        // 1 removed, 3 warn, 5 old kick, 6 older timeout, 9 pending, 10 denied 2d ago < 7d cooldown
        assert_eq!(nums(&got), vec![2, 7, 8, 4]);
        // not banned: ban/tempban gone; timeout expired: gone
        let got = appealable(&cases, n, false, None, &[], &[], 7);
        assert_eq!(nums(&got), vec![4, 9, 10]);
    }

    #[test]
    fn standby_allows_cap() {
        let (_, ss) = settings();
        let a = &ss.standby_commands;
        assert!(standby_allows(StandbyCmd::Timeout, a, true, Some(3600)));
        assert!(!standby_allows(StandbyCmd::Timeout, a, true, Some(3601)));
        assert!(!standby_allows(StandbyCmd::Warn, a, false, None));
        assert!(!standby_allows(StandbyCmd::Kick, a, true, None));
        assert_eq!(StandbyCmd::parse("voice_mute"), Some(StandbyCmd::VoiceMute));
        assert!(StandbyCmd::ALL.iter().all(|c| StandbyCmd::parse(c.token()) == Some(*c)));
    }

    #[test]
    fn substaff_only_cases() {
        let (gs, ss) = settings();
        let none = Permissions::empty();
        assert!(!is_substaff_only(&mf(1, &[30, 10], none, false), &gs, &ss));
        assert!(!is_substaff_only(&mf(1, &[30], Permissions::ADMINISTRATOR, false), &gs, &ss));
        assert!(is_substaff_only(&mf(1, &[30], none, false), &gs, &ss));
    }

    #[test]
    fn extend_cap() {
        let s = now();
        let m = |x| s + Duration::minutes(x);
        assert_eq!(extend_to(s, m(150), 180), Some(m(180)));
        assert_eq!(extend_to(s, m(160), 180), None);
    }

    #[test]
    fn view_and_decide() {
        let (gs, ss) = settings();
        let none = Permissions::empty();
        assert!(can_view_ticket(&mf(5, &[], none, false), &ss, Some(5)));
        assert!(can_view_ticket(&mf(6, &[20], none, false), &ss, None));
        assert!(!can_view_ticket(&mf(7, &[], none, false), &ss, Some(5)));
        assert!(!can_decide_appeal(&mf(8, &[30, 20], Permissions::BAN_MEMBERS, false), &gs, &ss, CaseKind::Ban));
        assert!(can_decide_appeal(&mf(9, &[10, 20], Permissions::BAN_MEMBERS, false), &gs, &ss, CaseKind::Ban));
        assert!(!can_decide_appeal(&mf(9, &[20], Permissions::KICK_MEMBERS, false), &gs, &ss, CaseKind::Ban));
        assert!(is_staff(&mf(1, &[30], none, false), &gs, &ss));
        assert!(!is_staff(&mf(1, &[], Permissions::BAN_MEMBERS, false), &gs, &ss));
    }

    #[test]
    fn close_gate() {
        let (_, ss) = settings();
        let none = Permissions::empty();
        let t = |status: &str, opened_by: Option<i64>| Ticket {
            guild_id: 1,
            number: 1,
            member_id: 99,
            kind: "ticket".into(),
            case_number: None,
            status: status.into(),
            opened_by,
            closed_by: None,
            channel_id: None,
            card_channel: None,
            card_message: None,
            sticky_message: None,
            created_at: now(),
            closed_at: None,
            preserved: false,
            purge_at: None,
        };
        let (waiting, open) = (t("waiting", None), t("open", Some(5)));
        let modmail = mf(6, &[20], none, false);
        let admin = mf(8, &[], Permissions::ADMINISTRATOR, false);
        let owner = mf(9, &[], none, true);
        let assigned = mf(5, &[], none, false);
        let stranger = mf(7, &[10, 30], Permissions::MODERATE_MEMBERS, false);
        assert!(can_close(&modmail, &ss, &waiting));
        assert!(can_close(&modmail, &ss, &open));
        assert!(can_close(&admin, &ss, &open) && can_close(&owner, &ss, &open) && can_close(&admin, &ss, &waiting));
        assert!(can_close(&assigned, &ss, &open));
        // The assigned mod of an Open ticket only; a Waiting ticket has none.
        assert!(!can_close(&assigned, &ss, &t("waiting", Some(5))));
        assert!(!can_close(&stranger, &ss, &open) && !can_close(&stranger, &ss, &waiting));
    }

    #[test]
    fn ping_fallbacks() {
        let (gs, ss) = settings();
        assert_eq!(ping_targets(&[], Audience::Modmail, &ss, &gs), Ping::Roles(vec![20]));
        assert_eq!(ping_targets(&[], Audience::Staff, &ss, &gs), Ping::Roles(vec![10]));
        let av = vec![(1, vec![20]), (2, vec![])];
        assert_eq!(ping_targets(&av, Audience::Modmail, &ss, &gs), Ping::Users(vec![1]));
        assert_eq!(ping_targets(&av, Audience::Staff, &ss, &gs), Ping::Users(vec![1, 2]));
        let mut empty = ss.clone();
        empty.modmail_roles = vec![];
        assert_eq!(ping_targets(&[], Audience::Modmail, &empty, &gs), Ping::Roles(vec![]));
    }

    #[test]
    fn page_bounds() {
        assert_eq!(page(26, 1, 25), (25, 26, true, false));
        assert_eq!(page(26, 0, 25), (0, 25, false, true));
        assert_eq!(page(0, 0, 25), (0, 0, false, false));
    }

    #[test]
    fn upload_limits() {
        assert_eq!(upload_limit(0), 10 << 20);
        assert_eq!(upload_limit(1), 10 << 20);
        assert_eq!(upload_limit(2), 50 << 20);
        assert_eq!(upload_limit(3), 100 << 20);
    }

    #[test]
    fn board_render() {
        let n = now();
        let d = BoardData {
            available: vec![(1, Some("till 11pm".into()))],
            standby: vec![(5, n + Duration::minutes(42), Some("spam".into()))],
            unavailable: vec![(2, Some("sick".into()))],
            notes: (1..=7).rev().map(|i| (i, format!("note{i}"), 9, n)).collect(),
            notes_total: 7,
            oldest: Some(("https://discord.com/channels/1/2/3".into(), n - Duration::minutes(90))),
            ..Default::default()
        };
        let (title, desc) = render_board(&d, n);
        assert_eq!(title, "Staff status");
        for h in ["🟢 Available", "🟡 Busy", "⚫ Unavailable", "⏱️ On Standby", "📬 Waiting", "📝 Handoff notes (7 open)"] {
            assert!(desc.contains(h), "{h}");
        }
        assert!(desc.contains("<@2> \"sick\""));
        assert!(desc.contains("<@1> \"till 11pm\""));
        assert!(desc.contains(&format!("<@5> · ends <t:{}:R> · \"spam\"", (n + Duration::minutes(42)).timestamp())));
        assert!(desc.contains("**#7** note7 (<@9>, just now)"));
        assert!(desc.ends_with(&format!("Updated <t:{}:R>", n.timestamp())));
        assert!(desc.contains("note7") && desc.contains("note3"));
        assert!(!desc.contains("note2") && !desc.contains("note1"));
        assert!(desc.contains("...and 2 more"));
        assert!(desc.contains("(https://discord.com/channels/1/2/3)"));
    }

    #[test]
    fn board_render_caps_large_data() {
        let n = now();
        let m = |i: i64| (i64::MAX - i, Some("x".repeat(NOTE_MAX)));
        let d = BoardData {
            available: (0..40).map(m).collect(),
            busy: (0..40).map(m).collect(),
            unavailable: (0..40).map(m).collect(),
            standby: (0..20).map(|i| (i64::MAX - i, n + Duration::minutes(i), Some("r".repeat(500)))).collect(),
            waiting_tickets: 999,
            waiting_appeals: 999,
            oldest: Some((format!("https://discord.com/channels/{0}/{0}/{0}", i64::MAX), n - Duration::days(99))),
            notes: (0..30).map(|i| (i32::MAX as i64 - i, "n".repeat(HANDOFF_MAX), i64::MAX, n - Duration::days(99))).collect(),
            notes_total: 30,
        };
        let (_, desc) = render_board(&d, n);
        assert!(desc.chars().count() <= 4096, "{}", desc.chars().count());
        assert!(desc.contains("...and 32 more"));
        assert!(desc.contains("...and 15 more"));
        assert!(desc.ends_with(&format!("Updated <t:{}:R>", n.timestamp())));
    }

    #[test]
    fn board_message_missing_reposts() {
        assert_eq!(board_outcome(true), BoardOutcome::NeedsRepost);
        assert_eq!(board_outcome(false), BoardOutcome::Edited);
    }
}
