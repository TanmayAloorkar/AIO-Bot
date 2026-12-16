//! Pure builders for member messages and info embeds.

use super::store::MemberSettings;
use crate::reply::Tone;
use crate::UserError;
use chrono::{DateTime, Utc};
use poise::serenity_prelude::{CreateActionRow, CreateAllowedMentions, CreateButton, CreateEmbed, CreateMessage, Permissions, UserId};
use std::time::{Duration, Instant};

/// Values for `{user}` `{mention}` `{server}` `{count}` `{inviter}` `{age}`.
pub struct Vars {
    pub user: String,
    pub mention: String,
    pub server: String,
    pub count: u64,
    pub inviter: Option<String>,
    pub age: String,
    /// The member's avatar link, for the welcome thumbnail.
    pub avatar: String,
}

pub fn fill(text: &str, v: &Vars) -> String {
    // Member-chosen values (name, inviter) go in last so they can't inject other placeholders.
    text.replace("{server}", &v.server)
        .replace("{count}", &fmt_count(v.count))
        .replace("{age}", &v.age)
        .replace("{mention}", &v.mention)
        .replace("{inviter}", v.inviter.as_deref().unwrap_or("unknown"))
        .replace("{user}", &v.user)
}

/// 1235 → "1,235".
pub fn fmt_count(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// "3 years", "5 months", "12 days", "4 hours", "2 minutes".
pub fn ago(then: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let d = (now - then).num_seconds().max(0);
    let (n, unit) = match d {
        0..3600 => (d / 60, "minute"),
        3600..86_400 => (d / 3600, "hour"),
        86_400..2_592_000 => (d / 86_400, "day"),
        2_592_000..31_536_000 => (d / 2_592_000, "month"),
        _ => (d / 31_536_000, "year"),
    };
    format!("{n} {unit}{}", if n == 1 { "" } else { "s" })
}

fn web_url(u: &str) -> bool {
    u.starts_with("https://") || u.starts_with("http://")
}

/// Discord's limits and safe links, checked before saving.
pub fn validate(s: &MemberSettings) -> Result<(), UserError> {
    let bad = |m: &str| Err(UserError(m.into()));
    let len = |t: &str| t.chars().count();
    if len(&s.welcome_title) > 256 {
        return bad("The welcome title can be at most 256 characters.");
    }
    if s.welcome_text.trim().is_empty() || s.goodbye_text.trim().is_empty() {
        return bad("Welcome and goodbye messages can't be empty.");
    }
    // 4,000 rather than Discord's 4,096 so the panel's edit pop-up can hold it.
    if len(&s.welcome_text) > if s.welcome_embed { 4000 } else { 2000 } || len(&s.goodbye_text) > 2000 {
        return bad("That message is too long (2,000 characters, or 4,000 in an embed).");
    }
    if len(&s.welcome_footer) > 2048 {
        return bad("The welcome footer can be at most 2,048 characters.");
    }
    if len(&s.welcome_image) > 400 || len(&s.welcome_button_url) > 400 {
        return bad("Links can be at most 400 characters.");
    }
    if s.autoroles_humans.len() > 25 || s.autoroles_bots.len() > 25 {
        return bad("At most 25 auto roles each for people and for bots.");
    }
    if !s.welcome_image.is_empty() && !web_url(&s.welcome_image) {
        return bad("The image must be a web link starting with https://.");
    }
    match (s.welcome_button_label.trim().is_empty(), s.welcome_button_url.trim().is_empty()) {
        (true, true) => {}
        (false, false) if len(&s.welcome_button_label) <= 80 && web_url(&s.welcome_button_url) => {}
        (false, false) => return bad("The button needs a label of up to 80 characters and a link starting with https://."),
        _ => return bad("A welcome button needs both a label and a link."),
    }
    Ok(())
}

fn cut(t: String, max: usize) -> String {
    if t.chars().count() > max { t.chars().take(max).collect() } else { t }
}

fn only(user: u64) -> CreateAllowedMentions {
    CreateAllowedMentions::new().users([UserId::new(user)])
}

/// The welcome as posted: an embed with the member pinged above it, or plain text. Pings only the member.
pub fn welcome_message(s: &MemberSettings, v: &Vars, user: u64) -> CreateMessage {
    let mut m = CreateMessage::new().allowed_mentions(only(user));
    if s.welcome_embed {
        let mut e = CreateEmbed::new().colour(s.welcome_colour as u32).title(cut(fill(&s.welcome_title, v), 256)).description(cut(fill(&s.welcome_text, v), 4096));
        if !s.welcome_image.is_empty() {
            e = e.image(&s.welcome_image);
        }
        if s.welcome_thumbnail && !v.avatar.is_empty() {
            e = e.thumbnail(&v.avatar);
        }
        if !s.welcome_footer.trim().is_empty() {
            e = e.footer(poise::serenity_prelude::CreateEmbedFooter::new(cut(fill(&s.welcome_footer, v), 2048)));
        } else if let Some(i) = &v.inviter {
            e = e.footer(poise::serenity_prelude::CreateEmbedFooter::new(format!("Invited by {i}")));
        }
        m = m.content(&v.mention).embed(e);
    } else {
        m = m.content(cut(fill(&s.welcome_text, v), 2000));
    }
    if !s.welcome_button_label.is_empty() && !s.welcome_button_url.is_empty() {
        m = m.components(vec![CreateActionRow::Buttons(vec![CreateButton::new_link(&s.welcome_button_url).label(&s.welcome_button_label)])]);
    }
    m
}

/// The goodbye: pings nobody (the member has left).
pub fn goodbye_message(s: &MemberSettings, v: &Vars) -> CreateMessage {
    let text = cut(fill(&s.goodbye_text, v), 2000);
    let m = CreateMessage::new().allowed_mentions(CreateAllowedMentions::new());
    if s.goodbye_embed { m.embed(CreateEmbed::new().colour(Tone::Members.colour()).description(text)) } else { m.content(text) }
}

const KEY_PERMS: [(Permissions, &str); 8] = [
    (Permissions::ADMINISTRATOR, "Administrator"),
    (Permissions::MANAGE_GUILD, "Manage server"),
    (Permissions::MANAGE_ROLES, "Manage roles"),
    (Permissions::MANAGE_CHANNELS, "Manage channels"),
    (Permissions::BAN_MEMBERS, "Ban members"),
    (Permissions::KICK_MEMBERS, "Kick members"),
    (Permissions::MODERATE_MEMBERS, "Time out members"),
    (Permissions::MANAGE_MESSAGES, "Manage messages"),
];

pub struct UserFacts {
    pub name: String,
    pub id: u64,
    pub avatar: Option<String>,
    pub created: DateTime<Utc>,
    /// `None` when they aren't in the server.
    pub joined: Option<DateTime<Utc>>,
    /// Role mentions, highest first.
    pub roles: Vec<String>,
    pub perms: Permissions,
    pub boosting_since: Option<DateTime<Utc>>,
    pub timed_out_until: Option<DateTime<Utc>>,
    pub inviter: Option<String>,
}

fn date(at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    format!("<t:{}:D> · {} ago", at.timestamp(), ago(at, now))
}

pub fn userinfo_embed(f: &UserFacts, now: DateTime<Utc>) -> CreateEmbed {
    let mut e = CreateEmbed::new().colour(Tone::Members.colour()).title(format!("👤 {}", f.name)).description(format!("<@{}> · `{}`", f.id, f.id)).field("Account created", date(f.created, now), true);
    if let Some(a) = &f.avatar {
        e = e.thumbnail(a);
    }
    let Some(joined) = f.joined else {
        return e.field("In the server", "No", true);
    };
    e = e.field("Joined", date(joined, now), true).field("Invited by", f.inviter.clone().unwrap_or_else(|| "unknown".into()), true);
    let mut shown: Vec<String> = f.roles.iter().take(20).cloned().collect();
    if f.roles.len() > 20 {
        shown.push(format!("+{} more", f.roles.len() - 20));
    }
    e = e.field(format!("Roles ({})", f.roles.len()), if shown.is_empty() { "None".into() } else { shown.join(" ") }, false);
    let perms: Vec<&str> = if f.perms.contains(Permissions::ADMINISTRATOR) { vec!["Administrator"] } else { KEY_PERMS.iter().filter(|(p, _)| f.perms.contains(*p)).map(|(_, n)| *n).collect() };
    e = e.field("Key permissions", if perms.is_empty() { "None special".into() } else { perms.join(", ") }, false);
    if let Some(b) = f.boosting_since {
        e = e.field("Boosting since", date(b, now), true);
    }
    if let Some(t) = f.timed_out_until.filter(|t| *t > now) {
        e = e.field("Timed out until", format!("<t:{}:f>", t.timestamp()), true);
    }
    e
}

pub struct ServerFacts {
    pub name: String,
    pub icon: Option<String>,
    pub owner_id: u64,
    pub created: DateTime<Utc>,
    pub humans: u64,
    pub bots: u64,
    pub text: u64,
    pub voice: u64,
    pub categories: u64,
    pub roles: u64,
    pub emojis: u64,
    pub stickers: u64,
    pub tier: u8,
    pub boosts: u64,
    pub verification: String,
}

pub fn serverinfo_embed(f: &ServerFacts, now: DateTime<Utc>) -> CreateEmbed {
    let mut e = CreateEmbed::new()
        .colour(Tone::Members.colour())
        .title(format!("🏠 {}", f.name))
        .description(format!("Owner: <@{}>", f.owner_id))
        .field("Created", date(f.created, now), true)
        .field("Members", format!("{} · {} humans · {} bots", fmt_count(f.humans + f.bots), fmt_count(f.humans), fmt_count(f.bots)), true)
        .field("Channels", format!("{} text · {} voice · {} categories", f.text, f.voice, f.categories), false)
        .field("Roles", fmt_count(f.roles), true)
        .field("Emojis", format!("{} · {} stickers", f.emojis, f.stickers), true)
        .field("Boosts", format!("Level {} · {} boosts", f.tier, f.boosts), true)
        .field("Verification", &f.verification, true);
    if let Some(i) = &f.icon {
        e = e.thumbnail(i);
    }
    e
}

/// A count channel's name: the template with `{count}` filled, at most 100 characters.
pub fn counter_name(template: &str, count: u64) -> String {
    template.replace("{count}", &fmt_count(count)).chars().take(100).collect()
}

/// Rename only when the name changes and the channel wasn't renamed in the last 10 minutes
/// (Discord allows 2 renames per 10 minutes per channel).
pub fn should_rename(last: Option<Instant>, now: Instant, old: &str, new: &str) -> bool {
    old != new && last.is_none_or(|l| now.duration_since(l) >= Duration::from_secs(600))
}


#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn vars() -> Vars {
        Vars { user: "Nova".into(), mention: "<@7>".into(), server: "Scarlms".into(), count: 1235, inviter: None, age: "3 years".into(), avatar: String::new() }
    }

    fn settings() -> MemberSettings {
        MemberSettings {
            guild_id: 1, welcome_enabled: true, welcome_channel: Some(2), welcome_embed: true, welcome_title: "Hi {user}".into(), welcome_text: "{mention} #{count} via {inviter}".into(),
            welcome_colour: 0xae9eff, welcome_image: String::new(), welcome_button_label: String::new(), welcome_button_url: String::new(), welcome_dm: false, welcome_thumbnail: false, welcome_footer: String::new(),
            goodbye_enabled: true, goodbye_channel: Some(2), goodbye_embed: false, goodbye_text: "{user} left".into(), autoroles_humans: vec![], autoroles_bots: vec![],
        }
    }

    #[test]
    fn fill_replaces_all_vars() {
        assert_eq!(fill("{user} {mention} {server} {count} {inviter} {age}", &vars()), "Nova <@7> Scarlms 1,235 unknown 3 years");
    }

    #[test]
    fn fmt_count_separators() {
        assert_eq!((fmt_count(0), fmt_count(999), fmt_count(1235), fmt_count(1_234_567)), ("0".into(), "999".into(), "1,235".into(), "1,234,567".into()));
    }

    #[test]
    fn validate_limits_and_urls() {
        assert!(validate(&settings()).is_ok());
        let mut s = settings();
        s.welcome_button_label = "Rules".into();
        assert!(validate(&s).unwrap_err().0.contains("link"));
        s.welcome_button_url = "javascript:alert(1)".into();
        assert!(validate(&s).is_err());
        s.welcome_button_url = "https://x.y/r".into();
        assert!(validate(&s).is_ok());
        s.welcome_title = "x".repeat(257);
        assert!(validate(&s).unwrap_err().0.contains("256"));
        let mut s = settings();
        s.welcome_text = "x".repeat(4001);
        assert!(validate(&s).is_err(), "pop-up holds at most 4000");
        let mut s = settings();
        s.welcome_image = format!("https://{}", "x".repeat(400));
        assert!(validate(&s).is_err());
        let mut s = settings();
        s.welcome_button_label = "R".into();
        s.welcome_button_url = format!("https://{}", "x".repeat(400));
        assert!(validate(&s).is_err());
        let mut s = settings();
        s.autoroles_humans = (0..26).collect();
        assert!(validate(&s).unwrap_err().0.contains("25"));
    }

    #[test]
    fn welcome_mentions_only_member() {
        let mut s = settings();
        s.welcome_text = "@everyone <@&5> hi {mention}".into();
        let v = serde_json::to_value(welcome_message(&s, &vars(), 7)).unwrap();
        assert_eq!(v["allowed_mentions"]["users"], serde_json::json!(["7"]));
        assert_eq!(v["allowed_mentions"]["parse"], serde_json::json!([]));
        assert_eq!(v["content"], "<@7>");
        let g = serde_json::to_value(goodbye_message(&s, &vars())).unwrap();
        assert_eq!(g["content"], "Nova left");
        assert_eq!(g["allowed_mentions"]["parse"], serde_json::json!([]));
    }

    #[test]
    fn filled_text_is_cut_to_discord_limits() {
        let mut s = settings();
        s.welcome_embed = false;
        s.welcome_text = "{user}".into();
        let mut v = vars();
        v.user = "n".repeat(3000);
        let m = serde_json::to_value(welcome_message(&s, &v, 7)).unwrap();
        assert_eq!(m["content"].as_str().unwrap().chars().count(), 2000);
        s.welcome_embed = true;
        s.welcome_title = "{user}".into();
        let m = serde_json::to_value(welcome_message(&s, &v, 7)).unwrap();
        assert_eq!(m["embeds"][0]["title"].as_str().unwrap().chars().count(), 256);
        s.goodbye_text = "{user}".into();
        let g = serde_json::to_value(goodbye_message(&s, &v)).unwrap();
        assert_eq!(g["content"].as_str().unwrap().chars().count(), 2000);
    }

    #[test]
    fn userinfo_lists_key_perms_and_caps_roles() {
        let now = chrono::Utc.with_ymd_and_hms(2026, 12, 13, 0, 0, 0).unwrap();
        let f = UserFacts {
            name: "Nova".into(), id: 7, avatar: None, created: chrono::Utc.with_ymd_and_hms(2021, 3, 4, 0, 0, 0).unwrap(), joined: Some(now),
            roles: (0..25).map(|i| format!("<@&{i}>")).collect(), perms: poise::serenity_prelude::Permissions::KICK_MEMBERS | poise::serenity_prelude::Permissions::SEND_MESSAGES,
            boosting_since: None, timed_out_until: None, inviter: Some("Kai".into()),
        };
        let v = serde_json::to_value(userinfo_embed(&f, now)).unwrap().to_string();
        assert!(v.contains("Kick members") && !v.contains("Send messages"), "{v}");
        assert!(v.contains("+5 more") && v.contains("Roles (25)") && v.contains("Kai"), "{v}");
    }

    #[test]
    fn serverinfo_counts() {
        let now = chrono::Utc.with_ymd_and_hms(2026, 12, 13, 0, 0, 0).unwrap();
        let f = ServerFacts { name: "Scarlms".into(), icon: None, owner_id: 1, created: now, humans: 1201, bots: 34, text: 42, voice: 8, categories: 9, roles: 37, emojis: 61, stickers: 12, tier: 2, boosts: 9, verification: "Medium".into() };
        let v = serde_json::to_value(serverinfo_embed(&f, now)).unwrap().to_string();
        assert!(v.contains("1,235") && v.contains("1,201 humans") && v.contains("Level 2"), "{v}");
    }

    #[test]
    fn rename_throttled() {
        let t = std::time::Instant::now();
        let ten = std::time::Duration::from_secs(600);
        assert!(should_rename(None, t, "Members: 1", "Members: 2"));
        assert!(!should_rename(None, t, "Members: 2", "Members: 2"));
        assert!(!should_rename(Some(t), t + ten / 2, "a", "b"));
        assert!(should_rename(Some(t), t + ten, "a", "b"));
        assert_eq!(counter_name("Members: {count}", 1235), "Members: 1,235");
    }
}
