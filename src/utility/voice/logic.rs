//! Pure logic for voice: room names and permissions, voice-link buttons, and backups (snapshot, diff, restore plan, preview, buttons).

use super::store::VoiceLink;
use crate::reply::Tone;
use crate::utility::roles::logic::{cut, valid_name};
use crate::UserError;
use poise::serenity_prelude::{ButtonStyle, CreateActionRow, CreateButton, CreateEmbed, CreateEmbedFooter, GuildId, PermissionOverwrite, PermissionOverwriteType, Permissions, UserId};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::time::Duration;

pub const MAX_CREATORS: usize = 5;
pub const MAX_ROOMS: usize = 50;
pub const MAX_LINKS: usize = 10;
pub const MAX_BACKUPS: i64 = 10;
pub const RESTORE_CAP: usize = 100;
pub const RESTORE_TTL_SECS: i64 = 900;
pub const ROOM_COOLDOWN: Duration = Duration::from_secs(10);
pub const ROOM_EMPTY_DELAY: Duration = Duration::from_secs(5);
pub const MAX_BACKUP_BYTES: usize = 1_000_000;

fn bad<T>(m: &str) -> Result<T, UserError> {
    Err(UserError(m.into()))
}

fn len(t: &str) -> usize {
    t.chars().count()
}

// ---- Temporary rooms ----

pub fn validate_template(t: &str) -> Result<(), UserError> {
    if t.trim().is_empty() || len(t) > 50 { bad("The room name template is 1 to 50 characters. Use {user} and {number}.") } else { Ok(()) }
}

pub fn validate_limit(n: i64) -> Result<(), UserError> {
    if (0..=99).contains(&n) { Ok(()) } else { bad("The member limit is 0 (none) to 99.") }
}

/// The room's name from a template; `{user}` is the member's name, `{number}` the room's number.
pub fn room_name(template: &str, user: &str, number: usize) -> String {
    let user: String = user.chars().filter(|c| !c.is_control()).collect();
    let name = template.replace("{user}", user.trim()).replace("{number}", &number.to_string());
    let name = cut(name.trim().to_string(), 100);
    if name.is_empty() { "Room".to_string() } else { name }
}

/// What the owner may do in their own room: manage that channel and always connect.
pub fn owner_permissions() -> Permissions {
    Permissions::MANAGE_CHANNELS | Permissions::CONNECT | Permissions::VIEW_CHANNEL
}

/// The creator channel's overwrites plus the owner's own (replacing any earlier one for them), so the room keeps its category's access.
pub fn room_overwrites(creator: &[PermissionOverwrite], owner: UserId) -> Vec<PermissionOverwrite> {
    let mut v: Vec<PermissionOverwrite> = creator.iter().filter(|o| o.kind != PermissionOverwriteType::Member(owner)).cloned().collect();
    v.push(PermissionOverwrite { allow: owner_permissions(), deny: Permissions::empty(), kind: PermissionOverwriteType::Member(owner) });
    v
}

/// The role overwrites that change when a room is locked (nobody new can connect: @everyone is denied and role allows of Connect are
/// taken away) or unlocked (the Connect allows the creator channel gave roles come back). Only the Connect bit is touched.
pub fn lock_changes(current: &[PermissionOverwrite], creator: &[PermissionOverwrite], guild: GuildId, locked: bool) -> Vec<PermissionOverwrite> {
    let everyone = PermissionOverwriteType::Role(guild.get().into());
    let mut out = vec![];
    for o in current.iter().filter(|o| matches!(o.kind, PermissionOverwriteType::Role(_))) {
        let mut n = o.clone();
        if o.kind == everyone {
            n.allow.remove(Permissions::CONNECT);
            n.deny.remove(Permissions::CONNECT);
            if locked {
                n.deny.insert(Permissions::CONNECT);
            }
        } else if locked {
            n.allow.remove(Permissions::CONNECT);
        } else if creator.iter().any(|c| c.kind == o.kind && c.allow.contains(Permissions::CONNECT)) {
            n.allow.insert(Permissions::CONNECT);
        }
        if n != *o {
            out.push(n);
        }
    }
    if locked && !current.iter().any(|o| o.kind == everyone) {
        out.push(PermissionOverwrite { allow: Permissions::empty(), deny: Permissions::CONNECT, kind: everyone });
    }
    out
}

/// Discord allows two renames per channel per ten minutes (limit edits share the budget); `ages` is how long ago each recent edit was.
pub fn edits_allowed(ages: &[Duration]) -> bool {
    ages.iter().filter(|a| **a < Duration::from_secs(600)).count() < 2
}

/// Whether a member may start another room (`since` is the time since their last one).
pub fn cooldown_ok(since: Option<Duration>) -> bool {
    since.is_none_or(|d| d >= ROOM_COOLDOWN)
}

// ---- Voice links ----

/// The "Voice links" message: link buttons for the channels that still exist (`alive` of `None` keeps every one), five per row.
pub fn link_message(guild: GuildId, links: &[VoiceLink], alive: Option<&HashSet<i64>>) -> (CreateEmbed, Vec<CreateActionRow>) {
    let shown: Vec<&VoiceLink> = links.iter().filter(|l| alive.is_none_or(|a| a.contains(&l.channel_id))).take(MAX_LINKS).collect();
    let (title, text) = if shown.is_empty() { ("Voice links", "No voice links are set up yet.") } else { ("Voice links", "Press a button to jump in.") };
    let e = CreateEmbed::new().colour(Tone::Panel.colour()).title(title).description(text);
    let rows = shown
        .chunks(5)
        .map(|c| {
            CreateActionRow::Buttons(
                c.iter()
                    .map(|l| {
                        let label = if l.label.trim().is_empty() { "Voice channel".to_string() } else { cut(l.label.trim().to_string(), 80) };
                        CreateButton::new_link(format!("https://discord.com/channels/{}/{}", guild.get(), l.channel_id)).label(label)
                    })
                    .collect(),
            )
        })
        .collect();
    (e, rows)
}

// ---- Backups ----

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Text,
    Voice,
    News,
    Stage,
    Forum,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SRole {
    pub name: String,
    pub colour: u32,
    pub hoist: bool,
    pub mentionable: bool,
    pub permissions: u64,
}

/// An overwrite on a role, by role name (`@everyone` for the base role).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SOverwrite {
    pub role: String,
    pub allow: u64,
    pub deny: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SCategory {
    pub name: String,
    #[serde(default)]
    pub overwrites: Vec<SOverwrite>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SChannel {
    pub name: String,
    pub kind: Kind,
    #[serde(default)]
    pub topic: String,
    #[serde(default)]
    pub nsfw: bool,
    #[serde(default)]
    pub slowmode: u16,
    #[serde(default)]
    pub bitrate: u32,
    #[serde(default)]
    pub user_limit: u32,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub overwrites: Vec<SOverwrite>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Snapshot {
    #[serde(default)]
    pub roles: Vec<SRole>,
    #[serde(default)]
    pub categories: Vec<SCategory>,
    #[serde(default)]
    pub channels: Vec<SChannel>,
}

pub fn validate_backup_name(name: &str) -> Result<(), UserError> {
    if valid_name(name) { Ok(()) } else { bad("Backup names use lowercase letters, digits, - and _ (up to 32).") }
}

pub fn encode(s: &Snapshot) -> Result<String, UserError> {
    let t = serde_json::to_string(s).map_err(|_| UserError("Couldn't save the backup.".into()))?;
    if t.len() > MAX_BACKUP_BYTES { bad("This server is too big for one backup (over 1 MB).") } else { Ok(t) }
}

pub fn decode(t: &str) -> Result<Snapshot, UserError> {
    serde_json::from_str(t).map_err(|_| UserError("This backup can't be read.".into()))
}

/// Names that exist in the server now, lowercase.
#[derive(Default, Debug, Clone)]
pub struct Existing {
    pub roles: Vec<String>,
    pub categories: Vec<String>,
    pub channels: Vec<(String, Kind)>,
}

impl Existing {
    pub fn new(roles: Vec<String>, categories: Vec<String>, channels: Vec<(String, Kind)>) -> Self {
        Self { roles: roles.iter().map(|r| r.to_lowercase()).collect(), categories: categories.iter().map(|c| c.to_lowercase()).collect(), channels: channels.into_iter().map(|(n, k)| (n.to_lowercase(), k)).collect() }
    }
}

/// What a restore would create: the items missing from the server, and how many are there already.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Plan {
    pub roles: Vec<SRole>,
    pub categories: Vec<SCategory>,
    pub channels: Vec<SChannel>,
    pub have: (usize, usize, usize),
}

/// Splits `items` into (missing, present count). Two saved items with the same key need two live ones to count as present.
fn missing<T: Clone, K: std::hash::Hash + Eq>(items: &[T], key: impl Fn(&T) -> K, live: impl IntoIterator<Item = K>) -> (Vec<T>, usize) {
    let mut left: HashMap<K, usize> = HashMap::new();
    for k in live {
        *left.entry(k).or_default() += 1;
    }
    let mut out = vec![];
    let mut have = 0;
    for it in items {
        match left.get_mut(&key(it)) {
            Some(n) if *n > 0 => {
                *n -= 1;
                have += 1;
            }
            _ => out.push(it.clone()),
        }
    }
    (out, have)
}

pub fn plan(s: &Snapshot, now: &Existing) -> Plan {
    let (roles, hr) = missing(&s.roles, |r| r.name.to_lowercase(), now.roles.iter().cloned());
    let (categories, hc) = missing(&s.categories, |c| c.name.to_lowercase(), now.categories.iter().cloned());
    let (channels, hh) = missing(&s.channels, |c| (c.name.to_lowercase(), c.kind), now.channels.iter().cloned());
    Plan { roles, categories, channels, have: (hr, hc, hh) }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Piece {
    Roles,
    Categories,
    Channels,
}

/// The pieces the member has switched on (all off by default).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Selection {
    pub roles: bool,
    pub categories: bool,
    pub channels: bool,
}

impl Selection {
    pub fn mask(self) -> u8 {
        u8::from(self.roles) | u8::from(self.categories) << 1 | u8::from(self.channels) << 2
    }

    pub fn from_mask(m: u8) -> Self {
        Self { roles: m & 1 != 0, categories: m & 2 != 0, channels: m & 4 != 0 }
    }

    pub fn toggle(self, p: Piece) -> Self {
        let mut s = self;
        match p {
            Piece::Roles => s.roles = !s.roles,
            Piece::Categories => s.categories = !s.categories,
            Piece::Channels => s.channels = !s.channels,
        }
        s
    }
}

/// What one Apply creates: the selected pieces, roles first, at most `cap` items; `left` is how many selected items wait for another run.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Chosen {
    pub roles: Vec<SRole>,
    pub categories: Vec<SCategory>,
    pub channels: Vec<SChannel>,
    pub left: usize,
}

impl Chosen {
    pub fn total(&self) -> usize {
        self.roles.len() + self.categories.len() + self.channels.len()
    }
}

pub fn chosen(p: &Plan, sel: Selection, cap: usize) -> Chosen {
    let mut room = cap;
    let mut take = |n: usize| {
        let t = n.min(room);
        room -= t;
        t
    };
    let mut c = Chosen::default();
    let mut all = 0;
    if sel.roles {
        all += p.roles.len();
        c.roles = p.roles[..take(p.roles.len())].to_vec();
    }
    if sel.categories {
        all += p.categories.len();
        c.categories = p.categories[..take(p.categories.len())].to_vec();
    }
    if sel.channels {
        all += p.channels.len();
        c.channels = p.channels[..take(p.channels.len())].to_vec();
    }
    c.left = all - c.total();
    // Each new role lands at the bottom, so the highest goes first and the saved order comes out right.
    c.roles.reverse();
    c
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// "2 roles, 1 category and 6 channels" (empty when nothing is chosen).
pub fn counts_text(roles: usize, categories: usize, channels: usize) -> String {
    let parts: Vec<String> = [(roles, "role", "roles"), (categories, "category", "categories"), (channels, "channel", "channels")].iter().filter(|(n, ..)| *n > 0).map(|(n, a, b)| plural(*n, a, b)).collect();
    match parts.len() {
        0 => String::new(),
        1 => parts[0].clone(),
        _ => format!("{} and {}", parts[..parts.len() - 1].join(", "), parts[parts.len() - 1]),
    }
}

fn names(items: &[String]) -> String {
    let shown: Vec<String> = items.iter().take(15).map(|n| format!("`{}`", cut(n.clone(), 40))).collect();
    let more = items.len().saturating_sub(15);
    format!("{}{}", shown.join(", "), if more > 0 { format!(" and {more} more") } else { String::new() })
}

fn piece_line(label: &str, missing: &[String], have: usize, on: bool) -> String {
    let mark = if on { "✓ " } else { "" };
    if missing.is_empty() {
        format!("{mark}**{label}** — none missing ({have} already there)")
    } else {
        format!("{mark}**{label}** — {} missing: {} ({have} already there)", missing.len(), names(missing))
    }
}

/// The restore preview: what is missing per piece, what is chosen, and that nothing existing is touched.
pub fn preview_embed(name: &str, p: &Plan, sel: Selection) -> CreateEmbed {
    let c = chosen(p, sel, RESTORE_CAP);
    let will = counts_text(c.roles.len(), c.categories.len(), c.channels.len());
    let mut d = vec![
        piece_line("Roles", &p.roles.iter().map(|r| r.name.clone()).collect::<Vec<_>>(), p.have.0, sel.roles),
        piece_line("Categories", &p.categories.iter().map(|r| r.name.clone()).collect::<Vec<_>>(), p.have.1, sel.categories),
        piece_line("Channels", &p.channels.iter().map(|r| r.name.clone()).collect::<Vec<_>>(), p.have.2, sel.channels),
        String::new(),
        "Nothing that exists is changed or deleted. Restore only creates what is missing.".to_string(),
    ];
    d.push(if will.is_empty() { "Pick the pieces to create, then press Apply.".to_string() } else { format!("Apply will create {will}.") });
    if c.left > 0 {
        d.push(format!("{} more wait for another run (100 items at a time).", c.left));
    }
    CreateEmbed::new().colour(Tone::Config.colour()).title(format!("💾 Restore preview: {name}")).description(cut(d.join("\n"), 4000)).footer(CreateEmbedFooter::new("Expires in 15 minutes."))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Toggle(Piece),
    Apply,
    Cancel,
}

/// The id of a restore button: which backup, which pieces are on, and when it stops working.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bk {
    pub act: Act,
    pub id: i64,
    pub mask: u8,
    pub exp: i64,
}

impl Bk {
    pub fn encode(self) -> String {
        let a = match self.act {
            Act::Toggle(Piece::Roles) => "r",
            Act::Toggle(Piece::Categories) => "c",
            Act::Toggle(Piece::Channels) => "h",
            Act::Apply => "a",
            Act::Cancel => "x",
        };
        format!("bk:{a}:{}:{}:{}", self.id, self.mask, self.exp)
    }

    pub fn parse(s: &str) -> Option<Self> {
        let mut it = s.strip_prefix("bk:")?.split(':');
        let act = match it.next()? {
            "r" => Act::Toggle(Piece::Roles),
            "c" => Act::Toggle(Piece::Categories),
            "h" => Act::Toggle(Piece::Channels),
            "a" => Act::Apply,
            "x" => Act::Cancel,
            _ => return None,
        };
        let (id, mask, exp) = (it.next()?.parse().ok()?, it.next()?.parse::<u8>().ok()?, it.next()?.parse().ok()?);
        if it.next().is_some() || mask > 7 {
            return None;
        }
        Some(Self { act, id, mask, exp })
    }

    pub fn expired(self, now: i64) -> bool {
        now > self.exp
    }
}

/// The preview's buttons: three piece toggles, then Apply and Cancel.
pub fn restore_components(id: i64, sel: Selection, exp: i64, p: &Plan) -> Vec<CreateActionRow> {
    let m = sel.mask();
    let toggle = |piece: Piece, label: &str, on: bool, n: usize| {
        let b = Bk { act: Act::Toggle(piece), id, mask: m, exp };
        CreateButton::new(b.encode()).label(if on { format!("{label} ✓") } else { label.to_string() }).style(if on { ButtonStyle::Success } else { ButtonStyle::Secondary }).disabled(n == 0)
    };
    let c = chosen(p, sel, RESTORE_CAP);
    let text = counts_text(c.roles.len(), c.categories.len(), c.channels.len());
    let apply = CreateButton::new(Bk { act: Act::Apply, id, mask: m, exp }.encode())
        .label(if text.is_empty() { "Apply".to_string() } else { cut(format!("Apply: create {text}"), 80) })
        .style(ButtonStyle::Primary)
        .disabled(c.total() == 0);
    vec![
        CreateActionRow::Buttons(vec![toggle(Piece::Roles, "Roles", sel.roles, p.roles.len()), toggle(Piece::Categories, "Categories", sel.categories, p.categories.len()), toggle(Piece::Channels, "Channels", sel.channels, p.channels.len())]),
        CreateActionRow::Buttons(vec![apply, CreateButton::new(Bk { act: Act::Cancel, id, mask: m, exp }.encode()).label("Cancel").style(ButtonStyle::Secondary)]),
    ]
}

/// Saved overwrites as live ones; roles that aren't in `roles` (lowercase name to id, `@everyone` included) are left out.
pub fn map_overwrites(saved: &[SOverwrite], roles: &HashMap<String, u64>) -> Vec<PermissionOverwrite> {
    saved
        .iter()
        .filter_map(|o| {
            let id = roles.get(&o.role.to_lowercase())?;
            Some(PermissionOverwrite { allow: Permissions::from_bits_truncate(o.allow), deny: Permissions::from_bits_truncate(o.deny), kind: PermissionOverwriteType::Role((*id).into()) })
        })
        .collect()
}

/// One restored (or failed) item for the result report.
#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub kind: &'static str,
    pub name: String,
    pub error: Option<String>,
}

fn with_more(lines: &[String], max: usize) -> String {
    let mut t = lines.iter().take(max).cloned().collect::<Vec<_>>().join("\n");
    if lines.len() > max {
        t.push_str(&format!("\n…and {} more", lines.len() - max));
    }
    t
}

pub fn result_embed(name: &str, outcomes: &[Outcome], left: usize) -> CreateEmbed {
    let made: Vec<String> = outcomes.iter().filter(|o| o.error.is_none()).map(|o| format!("{} `{}`", o.kind, cut(o.name.clone(), 60))).collect();
    let failed: Vec<String> = outcomes.iter().filter_map(|o| o.error.as_ref().map(|e| format!("{} `{}` — {}", o.kind, cut(o.name.clone(), 60), cut(e.clone(), 120)))).collect();
    let mut groups: Vec<(&str, Vec<String>)> = vec![];
    if !made.is_empty() {
        groups.push(("Created", vec![with_more(&made, 40)]));
    }
    if !failed.is_empty() {
        groups.push(("Skipped", vec![with_more(&failed, 12)]));
    }
    let intro = if left > 0 { format!("{left} more are still missing. Run /backup restore again for the rest.") } else { "Done. Nothing that existed was changed.".to_string() };
    crate::reply::list(Tone::Config, &format!("💾 Restored: {name}"), Some(&intro), &groups)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn role(n: &str) -> SRole {
        SRole { name: n.into(), colour: 0, hoist: false, mentionable: false, permissions: 0 }
    }

    fn chan(n: &str, k: Kind) -> SChannel {
        SChannel { name: n.into(), kind: k, topic: String::new(), nsfw: false, slowmode: 0, bitrate: 0, user_limit: 0, category: None, overwrites: vec![] }
    }

    #[test]
    fn room_names_fill_the_template() {
        assert_eq!(room_name("{user}'s room", "Ana", 1), "Ana's room");
        assert_eq!(room_name("Quiet {number}", "x", 3), "Quiet 3");
        assert_eq!(room_name("{user}", "  \n ", 1), "Room");
        assert_eq!(room_name(&"a".repeat(80), &"b".repeat(80), 1).chars().count(), 80);
        assert_eq!(room_name("{user}{user}", &"b".repeat(80), 1).chars().count(), 100);
        assert!(validate_template("").is_err() && validate_template(&"x".repeat(51)).is_err() && validate_template("{user}").is_ok());
        assert!(validate_limit(-1).is_err() && validate_limit(100).is_err() && validate_limit(0).is_ok());
    }

    #[test]
    fn owner_overwrite_is_added_once_and_keeps_the_rest() {
        let everyone = PermissionOverwrite { allow: Permissions::empty(), deny: Permissions::VIEW_CHANNEL, kind: PermissionOverwriteType::Role(1.into()) };
        let old_owner = PermissionOverwrite { allow: Permissions::empty(), deny: Permissions::CONNECT, kind: PermissionOverwriteType::Member(UserId::new(7)) };
        let v = room_overwrites(&[everyone.clone(), old_owner], UserId::new(7));
        assert_eq!(v.len(), 2);
        assert_eq!(v[0], everyone);
        assert_eq!(v[1].allow, owner_permissions());
        assert!(!owner_permissions().contains(Permissions::MANAGE_ROLES) && !owner_permissions().contains(Permissions::MOVE_MEMBERS));
    }

    fn role_ov(id: u64, allow: Permissions, deny: Permissions) -> PermissionOverwrite {
        PermissionOverwrite { allow, deny, kind: PermissionOverwriteType::Role(id.into()) }
    }

    #[test]
    fn lock_stops_role_allows_too_and_unlock_restores_them() {
        let creator = vec![role_ov(5, Permissions::empty(), Permissions::VIEW_CHANNEL), role_ov(9, Permissions::VIEW_CHANNEL | Permissions::CONNECT, Permissions::empty())];
        let room = creator.clone();
        let locked = lock_changes(&room, &creator, GuildId::new(5), true);
        let ev = locked.iter().find(|o| o.kind == PermissionOverwriteType::Role(5.into())).unwrap();
        assert!(ev.deny.contains(Permissions::CONNECT | Permissions::VIEW_CHANNEL));
        let verified = locked.iter().find(|o| o.kind == PermissionOverwriteType::Role(9.into())).unwrap();
        assert_eq!(verified.allow, Permissions::VIEW_CHANNEL, "only the Connect bit goes");
        let after: Vec<PermissionOverwrite> = vec![ev.clone(), verified.clone()];
        let open = lock_changes(&after, &creator, GuildId::new(5), false);
        let ev2 = open.iter().find(|o| o.kind == PermissionOverwriteType::Role(5.into())).unwrap();
        assert_eq!(ev2.deny, Permissions::VIEW_CHANNEL);
        assert!(open.iter().find(|o| o.kind == PermissionOverwriteType::Role(9.into())).unwrap().allow.contains(Permissions::CONNECT));
        assert_eq!(lock_changes(&[], &[], GuildId::new(5), true)[0].deny, Permissions::CONNECT, "adds @everyone when the room has none");
        assert!(lock_changes(&room, &creator, GuildId::new(5), false).is_empty(), "unlocking an open room changes nothing");
    }

    #[test]
    fn renames_and_limits_share_a_two_per_ten_minutes_budget() {
        assert!(edits_allowed(&[]) && edits_allowed(&[Duration::from_secs(5)]));
        assert!(!edits_allowed(&[Duration::from_secs(5), Duration::from_secs(60)]));
        assert!(edits_allowed(&[Duration::from_secs(5), Duration::from_secs(700)]));
    }

    #[test]
    fn roles_are_created_highest_first_so_the_order_survives() {
        let p = Plan { roles: vec![role("low"), role("mid"), role("high")], ..Default::default() };
        let c = chosen(&p, Selection::default().toggle(Piece::Roles), 100);
        assert_eq!(c.roles.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["high", "mid", "low"]);
    }

    #[test]
    fn links_become_url_buttons_five_per_row_without_dead_channels() {
        let links: Vec<VoiceLink> = (1..=7).map(|i| VoiceLink { guild_id: 1, channel_id: i, label: if i == 2 { String::new() } else { format!("L{i}") } }).collect();
        let (_, rows) = link_message(GuildId::new(1), &links, None);
        let v = serde_json::to_value(&rows).unwrap();
        assert_eq!(v.as_array().unwrap().len(), 2);
        assert_eq!(v[0]["components"].as_array().unwrap().len(), 5);
        assert_eq!(v[0]["components"][1]["label"], "Voice channel");
        assert_eq!(v[0]["components"][0]["url"], "https://discord.com/channels/1/1");
        let alive: HashSet<i64> = [1, 3].into();
        let (_, rows) = link_message(GuildId::new(1), &links, Some(&alive));
        assert_eq!(serde_json::to_value(&rows).unwrap()[0]["components"].as_array().unwrap().len(), 2);
        assert!(link_message(GuildId::new(1), &[], None).1.is_empty());
    }

    #[test]
    fn snapshots_roundtrip_and_cap() {
        let s = Snapshot { roles: vec![role("Mod")], categories: vec![SCategory { name: "Chat".into(), overwrites: vec![SOverwrite { role: "@everyone".into(), allow: 0, deny: 1024 }] }], channels: vec![chan("general", Kind::Text)] };
        assert_eq!(decode(&encode(&s).unwrap()).unwrap(), s);
        assert_eq!(decode("{}").unwrap(), Snapshot::default());
        assert!(decode("nope").is_err());
        let big = Snapshot { channels: (0..6000).map(|i| chan(&format!("channel-number-{i}-{}", "x".repeat(60)), Kind::Text)).collect(), ..Default::default() };
        assert!(encode(&big).is_err());
        assert!(validate_backup_name("Bad Name").is_err() && validate_backup_name("weekly-1").is_ok());
    }

    #[test]
    fn plan_lists_only_what_is_missing_and_counts_duplicates() {
        let s = Snapshot { roles: vec![role("Mod"), role("Host")], categories: vec![SCategory { name: "Chat".into(), overwrites: vec![] }], channels: vec![chan("Lounge", Kind::Voice), chan("lounge", Kind::Voice), chan("lounge", Kind::Text)] };
        let now = Existing::new(vec!["mod".into()], vec![], vec![("LOUNGE".into(), Kind::Voice)]);
        let p = plan(&s, &now);
        assert_eq!(p.roles.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["Host"]);
        assert_eq!(p.categories.len(), 1);
        assert_eq!(p.channels.len(), 2, "one voice 'lounge' is there, the second and the text one are missing");
        assert_eq!(p.have, (1, 0, 1));
        assert!(plan(&s, &Existing::new(vec!["mod".into(), "host".into()], vec!["chat".into()], vec![("lounge".into(), Kind::Voice), ("lounge".into(), Kind::Voice), ("lounge".into(), Kind::Text)])).roles.is_empty());
    }

    #[test]
    fn chosen_follows_the_selection_and_the_cap() {
        let p = Plan { roles: (0..3).map(|i| role(&format!("r{i}"))).collect(), categories: vec![], channels: (0..4).map(|i| chan(&format!("c{i}"), Kind::Text)).collect(), have: (0, 0, 0) };
        assert_eq!(chosen(&p, Selection::default(), 100).total(), 0);
        let s = Selection::default().toggle(Piece::Roles).toggle(Piece::Channels);
        assert_eq!((chosen(&p, s, 100).total(), chosen(&p, s, 100).left), (7, 0));
        let c = chosen(&p, s, 5);
        assert_eq!((c.roles.len(), c.channels.len(), c.left), (3, 2, 2), "roles come first");
        assert_eq!(Selection::from_mask(s.mask()), s);
        assert!(!s.toggle(Piece::Roles).roles);
    }

    #[test]
    fn overwrites_map_by_role_name_and_skip_unknown() {
        let roles: HashMap<String, u64> = [("@everyone".to_string(), 1), ("mod".to_string(), 9)].into();
        let saved = vec![SOverwrite { role: "@everyone".into(), allow: 0, deny: Permissions::VIEW_CHANNEL.bits() }, SOverwrite { role: "Mod".into(), allow: Permissions::VIEW_CHANNEL.bits(), deny: 0 }, SOverwrite { role: "gone".into(), allow: 1, deny: 0 }];
        let v = map_overwrites(&saved, &roles);
        assert_eq!(v.len(), 2);
        assert_eq!(v[1].kind, PermissionOverwriteType::Role(9.into()));
        assert!(cooldown_ok(None) && cooldown_ok(Some(ROOM_COOLDOWN)) && !cooldown_ok(Some(Duration::from_secs(2))));
    }

    #[test]
    fn counts_read_naturally() {
        assert_eq!(counts_text(0, 0, 0), "");
        assert_eq!(counts_text(1, 0, 0), "1 role");
        assert_eq!(counts_text(2, 1, 0), "2 roles and 1 category");
        assert_eq!(counts_text(2, 1, 6), "2 roles, 1 category and 6 channels");
    }

    #[test]
    fn restore_ids_roundtrip_and_expire() {
        for act in [Act::Toggle(Piece::Roles), Act::Toggle(Piece::Categories), Act::Toggle(Piece::Channels), Act::Apply, Act::Cancel] {
            let b = Bk { act, id: 42, mask: 5, exp: 1_800_000_000 };
            assert_eq!(Bk::parse(&b.encode()), Some(b));
            assert!(b.encode().len() <= 100);
        }
        assert_eq!((Bk::parse("bk:a:1:9:5"), Bk::parse("bk:z:1:1:5"), Bk::parse("bk:a:1:1"), Bk::parse("bk:a:1:1:5:6"), Bk::parse("ut:x")), (None, None, None, None, None));
        let b = Bk { act: Act::Apply, id: 1, mask: 0, exp: 100 };
        assert!(!b.expired(100) && b.expired(101));
    }

    #[test]
    fn preview_buttons_say_what_apply_does() {
        let p = Plan { roles: vec![role("Host")], categories: vec![SCategory { name: "Events".into(), overwrites: vec![] }], channels: vec![], have: (3, 0, 9) };
        let off = serde_json::to_value(restore_components(1, Selection::default(), 5, &p)).unwrap();
        assert_eq!(off[1]["components"][0]["label"], "Apply");
        assert_eq!(off[1]["components"][0]["disabled"], true);
        assert_eq!(off[0]["components"][2]["disabled"], true, "no channel is missing");
        let on = serde_json::to_value(restore_components(1, Selection::from_mask(3), 5, &p)).unwrap();
        assert_eq!(on[1]["components"][0]["label"], "Apply: create 1 role and 1 category");
        assert_eq!(on[0]["components"][0]["label"], "Roles ✓");
        let d = serde_json::to_value(preview_embed("weekly", &p, Selection::from_mask(1))).unwrap();
        let text = d["description"].as_str().unwrap();
        assert!(text.contains("Nothing that exists is changed") && text.contains("Apply will create 1 role.") && text.contains("`Host`"));
    }

    #[test]
    fn result_embed_never_has_empty_fields() {
        let out = vec![Outcome { kind: "role", name: "Host".into(), error: None }, Outcome { kind: "channel", name: "x".into(), error: Some("Missing Permissions".into()) }];
        let v = serde_json::to_value(result_embed("w", &out, 3)).unwrap();
        assert_eq!(v["fields"].as_array().unwrap().len(), 2);
        assert!(v["description"].as_str().unwrap().contains("3 more"));
        assert!(serde_json::to_value(result_embed("w", &[], 0)).unwrap()["fields"].is_null());
        let many: Vec<Outcome> = (0..60).map(|i| Outcome { kind: "channel", name: format!("c{i}"), error: None }).collect();
        let v = serde_json::to_value(result_embed("w", &many, 0)).unwrap();
        assert!(v["fields"][0]["value"].as_str().unwrap().ends_with("…and 20 more"));
    }
}
