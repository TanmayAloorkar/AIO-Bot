//! Pure logic for roles & responses: matching, variables, role toggling, message builders, limits.

use super::store::{Menu, MenuRole, Response, Sticky};
use crate::reply::Tone;
use crate::utility::members::commands::parse_colour;
use crate::UserError;
use poise::serenity_prelude::{
    ButtonStyle, ChannelId, CreateActionRow, CreateAllowedMentions, CreateButton, CreateEmbed, CreateEmbedAuthor, CreateEmbedFooter, CreateMessage, CreateSelectMenu, CreateSelectMenuKind,
    CreateSelectMenuOption, EditMessage, MessageId, ReactionType, UserId,
};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const MAX_MENU_ROLES: usize = 25;
pub const MAX_MENUS: usize = 20;
pub const MAX_RESPONSES: usize = 100;
pub const MAX_STICKIES: usize = 20;

fn bad<T>(m: &str) -> Result<T, UserError> {
    Err(UserError(m.into()))
}

fn len(t: &str) -> usize {
    t.chars().count()
}

pub fn cut(t: String, max: usize) -> String {
    if len(&t) > max { t.chars().take(max).collect() } else { t }
}

fn web_url(u: &str) -> bool {
    u.starts_with("https://") || u.starts_with("http://")
}

/// Names of commands, tags and menus: lowercase letters, digits, `_` and `-`, up to 32.
pub fn valid_name(s: &str) -> bool {
    !s.is_empty() && len(s) <= 32 && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

/// The text after the trigger when `content` triggers `r` (for a command: its arguments), else `None`. Tags never match a message.
pub fn matches(r: &Response, content: &str, prefix: &str) -> Option<String> {
    if !r.enabled {
        return None;
    }
    let c = content.trim();
    let t = r.trigger.to_lowercase();
    match r.kind.as_str() {
        "command" => {
            let body = c.strip_prefix(prefix)?;
            let (name, args) = body.split_once(char::is_whitespace).unwrap_or((body, ""));
            (name.to_lowercase() == t).then(|| args.trim().to_string())
        }
        "keyword" => {
            let lc = c.to_lowercase();
            let hit = match r.matching.as_str() {
                "exact" => lc == t,
                "starts" => lc.starts_with(&t),
                _ => lc.match_indices(&t).any(|(i, m)| {
                    let before = lc[..i].chars().next_back().is_none_or(|ch| !ch.is_alphanumeric());
                    let after = lc[i + m.len()..].chars().next().is_none_or(|ch| !ch.is_alphanumeric());
                    before && after
                }),
            };
            hit.then(String::new)
        }
        _ => None,
    }
}

/// Channel and role limits of a response (empty list = no limit).
pub fn allowed(r: &Response, channel: i64, member_roles: &[i64]) -> bool {
    (r.channels.is_empty() || r.channels.contains(&channel)) && (r.roles.is_empty() || r.roles.iter().any(|x| member_roles.contains(x)))
}

pub struct RVars {
    pub user: String,
    pub mention: String,
    pub server: String,
    pub channel: String,
    pub args: String,
}

pub fn fill(text: &str, v: &RVars) -> String {
    // What the member typed goes in last so it can't inject other placeholders.
    text.replace("{server}", &v.server).replace("{channel}", &v.channel).replace("{mention}", &v.mention).replace("{user}", &v.user).replace("{args}", &v.args)
}

/// Roles to add and remove when someone picks `picked` from a menu holding `menu`. Each pick toggles; mode `one` takes only the first pick and swaps out the menu's other roles.
pub fn toggle(have: &[i64], menu: &[i64], picked: &[i64], mode: &str) -> (Vec<i64>, Vec<i64>) {
    let mut picks: Vec<i64> = vec![];
    for p in picked {
        if menu.contains(p) && !picks.contains(p) {
            picks.push(*p);
        }
    }
    if mode == "one" {
        picks.truncate(1);
    }
    let (mut add, mut remove) = (vec![], vec![]);
    for r in &picks {
        if have.contains(r) { remove.push(*r) } else { add.push(*r) }
    }
    if mode == "one" && !add.is_empty() {
        remove.extend(menu.iter().filter(|r| have.contains(r) && !add.contains(r)));
    }
    (add, remove)
}

/// An emoji Discord will accept: a Unicode emoji (not plain text like `abc` or `:smile:`) or a custom one (`<:name:id>`).
pub fn parse_emoji(s: &str) -> Option<ReactionType> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    let e = ReactionType::try_from(s).ok()?;
    if let ReactionType::Unicode(u) = &e {
        let texty = u.chars().any(|c| c.is_ascii_alphabetic() || c == ':' || c.is_whitespace());
        if texty || u.is_ascii() {
            return None;
        }
    }
    Some(e)
}

/// The menu message: an embed, plus buttons or a select. Reaction menus have no components.
pub fn menu_parts(m: &Menu, rs: &[MenuRole], names: &[(i64, String)]) -> (CreateEmbed, Vec<CreateActionRow>) {
    let name = |id: i64| names.iter().find(|(i, _)| *i == id).map_or_else(|| "deleted role".to_string(), |(_, n)| n.clone());
    let mut e = CreateEmbed::new().colour(Tone::Panel.colour());
    if !m.title.is_empty() {
        e = e.title(cut(m.title.clone(), 256));
    }
    if !m.text.is_empty() {
        e = e.description(cut(m.text.clone(), 4096));
    }
    let mut rows: Vec<CreateActionRow> = vec![];
    match m.kind.as_str() {
        "buttons" => {
            let buttons: Vec<CreateButton> = rs
                .iter()
                .take(MAX_MENU_ROLES)
                .map(|r| {
                    let b = CreateButton::new(format!("rr:b:{}:{}", m.id, r.role_id)).label(cut(name(r.role_id), 80)).style(ButtonStyle::Secondary);
                    match parse_emoji(&r.emoji) {
                        Some(e) => b.emoji(e),
                        None => b,
                    }
                })
                .collect();
            rows = buttons.chunks(5).map(|c| CreateActionRow::Buttons(c.to_vec())).collect();
        }
        "select" => {
            let options: Vec<CreateSelectMenuOption> = rs
                .iter()
                .take(MAX_MENU_ROLES)
                .map(|r| {
                    let o = CreateSelectMenuOption::new(cut(name(r.role_id), 100), r.role_id.to_string());
                    match parse_emoji(&r.emoji) {
                        Some(e) => o.emoji(e),
                        None => o,
                    }
                })
                .collect();
            let max = if m.mode == "one" { 1 } else { options.len().clamp(1, MAX_MENU_ROLES) as u8 };
            let menu = CreateSelectMenu::new(format!("rr:s:{}", m.id), CreateSelectMenuKind::String { options }).placeholder("Choose roles").min_values(1).max_values(max);
            rows = vec![CreateActionRow::SelectMenu(menu)];
        }
        _ => {}
    }
    (e, rows)
}

pub fn menu_message(m: &Menu, rs: &[MenuRole], names: &[(i64, String)]) -> CreateMessage {
    let (e, rows) = menu_parts(m, rs, names);
    let msg = CreateMessage::new().embed(e).allowed_mentions(CreateAllowedMentions::new());
    if rows.is_empty() { msg } else { msg.components(rows) }
}

pub fn menu_edit(m: &Menu, rs: &[MenuRole], names: &[(i64, String)]) -> EditMessage {
    let (e, rows) = menu_parts(m, rs, names);
    EditMessage::new().embed(e).components(rows)
}

pub fn validate_menu(m: &Menu, rs: &[MenuRole]) -> Result<(), UserError> {
    if !valid_name(&m.name) {
        return bad("Menu names use lowercase letters, digits, - and _ (up to 32).");
    }
    if !["buttons", "select", "reactions"].contains(&m.kind.as_str()) {
        return bad("A menu is buttons, a select or reactions.");
    }
    if !["any", "one"].contains(&m.mode.as_str()) {
        return bad("The mode is any number of roles, or only one.");
    }
    if rs.is_empty() || rs.len() > MAX_MENU_ROLES {
        return bad("A menu needs 1 to 25 roles.");
    }
    if len(&m.title) > 256 || len(&m.text) > 4096 {
        return bad("The title is at most 256 characters and the message 4,096.");
    }
    if m.title.trim().is_empty() && m.text.trim().is_empty() {
        return bad("Give the menu a title or a message.");
    }
    if rs.iter().any(|r| !r.emoji.trim().is_empty() && parse_emoji(&r.emoji).is_none()) {
        return bad("One of the emoji isn't a real emoji. Use an emoji character or a custom emoji from this server.");
    }
    for (i, r) in rs.iter().enumerate() {
        if rs[..i].iter().any(|o| o.role_id == r.role_id) {
            return bad("A role is in the menu twice.");
        }
    }
    if m.kind == "reactions" {
        let mut seen: Vec<String> = vec![];
        for r in rs {
            let Some(e) = parse_emoji(&r.emoji) else { return bad("Every role in a reaction menu needs an emoji.") };
            let key = e.to_string();
            if seen.contains(&key) {
                return bad("Each role in a reaction menu needs its own emoji.");
            }
            seen.push(key);
        }
    }
    Ok(())
}

pub fn validate_response(r: &Response) -> Result<(), UserError> {
    if !["command", "keyword", "tag"].contains(&r.kind.as_str()) {
        return bad("A response is a command, an auto response or a tag.");
    }
    if !["contains", "exact", "starts"].contains(&r.matching.as_str()) {
        return bad("Matching is contains, exact or starts with.");
    }
    let t = r.trigger.trim();
    if t.is_empty() || len(t) > 64 {
        return bad("The trigger is 1 to 64 characters.");
    }
    if r.kind != "keyword" && !valid_name(t) {
        return bad("Command and tag names use lowercase letters, digits, - and _ (up to 32).");
    }
    if r.text.trim().is_empty() {
        return bad("The reply can't be empty.");
    }
    if len(&r.text) > if r.embed { 4096 } else { 2000 } || len(&r.title) > 256 {
        return bad("That reply is too long (2,000 characters, or 4,096 in an embed; titles 256).");
    }
    if !(0..=3600).contains(&r.cooldown_secs) {
        return bad("The cooldown is 0 to 3,600 seconds.");
    }
    if r.channels.len() > 25 || r.roles.len() > 25 {
        return bad("At most 25 channels and 25 roles.");
    }
    Ok(())
}

/// The reply to a trigger. Pings only `author`; `reply_to` is (channel, message).
pub fn reply_message(r: &Response, v: &RVars, author: u64, reply_to: Option<(u64, u64)>) -> CreateMessage {
    let mut m = CreateMessage::new().allowed_mentions(CreateAllowedMentions::new().users([UserId::new(author)]).replied_user(true));
    if r.embed {
        let mut e = CreateEmbed::new().colour(r.colour as u32).description(cut(fill(&r.text, v), 4096));
        if !r.title.is_empty() {
            e = e.title(cut(fill(&r.title, v), 256));
        }
        m = m.embed(e);
    } else {
        m = m.content(cut(fill(&r.text, v), 2000));
    }
    if let Some((c, id)) = reply_to {
        m = m.reference_message((ChannelId::new(c), MessageId::new(id)));
    }
    m
}

pub fn sticky_message(s: &Sticky) -> CreateMessage {
    let m = CreateMessage::new().allowed_mentions(CreateAllowedMentions::new());
    if s.embed {
        let mut e = CreateEmbed::new().colour(s.colour as u32).description(cut(s.text.clone(), 4096));
        if !s.title.is_empty() {
            e = e.title(cut(s.title.clone(), 256));
        }
        m.embed(e)
    } else {
        m.content(cut(s.text.clone(), 2000))
    }
}

#[derive(Default, Clone, Debug)]
pub struct EmbedInput {
    pub title: String,
    pub description: String,
    pub colour: String,
    pub image: String,
    pub thumbnail: String,
    pub footer: String,
    pub author: String,
    pub button_label: String,
    pub button_url: String,
    /// Plain text above the embed.
    pub content: String,
    /// Makes the title a link.
    pub title_url: String,
    pub author_icon: String,
    pub author_url: String,
    pub footer_icon: String,
    /// Shows the time it was posted in the footer.
    pub timestamp: bool,
    pub fields: Vec<EmbedField>,
}

pub const MAX_EMBED_FIELDS: usize = 5;

#[derive(Default, Clone, Debug, PartialEq)]
pub struct EmbedField {
    pub name: String,
    pub value: String,
    pub inline: bool,
}

pub fn validate_embed(i: &EmbedInput) -> Result<(), UserError> {
    if i.title.trim().is_empty() && i.description.trim().is_empty() {
        return bad("An embed needs a title or a description.");
    }
    if len(&i.title) > 256 || len(&i.description) > 4096 || len(&i.footer) > 2048 || len(&i.author) > 256 || len(&i.content) > 2000 {
        return bad("Too long: message 2,000, title 256, description 4,096, footer 2,048, author 256.");
    }
    if i.fields.len() > MAX_EMBED_FIELDS || i.fields.iter().any(|f| f.name.trim().is_empty() || f.value.trim().is_empty() || len(&f.name) > 256 || len(&f.value) > 1024) {
        return bad("Each field needs a name (up to 256 characters) and a value (up to 1,024). At most 5 fields.");
    }
    if !i.author_icon.is_empty() && i.author.is_empty() || !i.footer_icon.is_empty() && i.footer.is_empty() || !i.author_url.is_empty() && i.author.is_empty() || !i.title_url.is_empty() && i.title.is_empty() {
        return bad("An icon or link for the author, footer or title needs that part's text too.");
    }
    for u in [&i.image, &i.thumbnail, &i.button_url, &i.title_url, &i.author_icon, &i.author_url, &i.footer_icon] {
        if !u.is_empty() && (!web_url(u) || len(u) > 400) {
            return bad("Links must start with https:// and be at most 400 characters.");
        }
    }
    if i.button_label.is_empty() != i.button_url.is_empty() || len(&i.button_label) > 80 {
        return bad("A button needs both a label (up to 80 characters) and a link.");
    }
    if !i.colour.trim().is_empty() {
        parse_colour(&i.colour)?;
    }
    Ok(())
}

fn build_embed(i: &EmbedInput) -> CreateEmbed {
    let colour = if i.colour.trim().is_empty() { Tone::Panel.colour() } else { parse_colour(&i.colour).map_or(Tone::Panel.colour(), |c| c as u32) };
    let mut e = CreateEmbed::new().colour(colour);
    if !i.title.is_empty() {
        e = e.title(&i.title);
        if !i.title_url.is_empty() {
            e = e.url(&i.title_url);
        }
    }
    if !i.description.is_empty() {
        e = e.description(&i.description);
    }
    if !i.image.is_empty() {
        e = e.image(&i.image);
    }
    if !i.thumbnail.is_empty() {
        e = e.thumbnail(&i.thumbnail);
    }
    if !i.footer.is_empty() {
        let mut f = CreateEmbedFooter::new(&i.footer);
        if !i.footer_icon.is_empty() {
            f = f.icon_url(&i.footer_icon);
        }
        e = e.footer(f);
    }
    if !i.author.is_empty() {
        let mut a = CreateEmbedAuthor::new(&i.author);
        if !i.author_icon.is_empty() {
            a = a.icon_url(&i.author_icon);
        }
        if !i.author_url.is_empty() {
            a = a.url(&i.author_url);
        }
        e = e.author(a);
    }
    for f in &i.fields {
        e = e.field(&f.name, &f.value, f.inline);
    }
    if i.timestamp {
        e = e.timestamp(poise::serenity_prelude::Timestamp::now());
    }
    e
}

fn button_row(i: &EmbedInput) -> Vec<CreateActionRow> {
    if i.button_label.is_empty() { vec![] } else { vec![CreateActionRow::Buttons(vec![CreateButton::new_link(&i.button_url).label(&i.button_label)])] }
}

pub fn embed_message(i: &EmbedInput) -> Result<CreateMessage, UserError> {
    validate_embed(i)?;
    let mut m = CreateMessage::new().embed(build_embed(i)).allowed_mentions(CreateAllowedMentions::new());
    if !i.content.is_empty() {
        m = m.content(&i.content);
    }
    let rows = button_row(i);
    Ok(if rows.is_empty() { m } else { m.components(rows) })
}

pub fn embed_edit(i: &EmbedInput) -> Result<EditMessage, UserError> {
    validate_embed(i)?;
    // Without a button the message's components stay as they are (a menu keeps its buttons).
    let mut e = EditMessage::new().embed(build_embed(i));
    if !i.content.is_empty() {
        e = e.content(&i.content);
    }
    let rows = button_row(i);
    Ok(if rows.is_empty() { e } else { e.components(rows) })
}

/// Per (response, channel) cooldowns, in memory.
#[derive(Default)]
pub struct Cooldowns(Mutex<HashMap<(i64, u64), Instant>>);

impl Cooldowns {
    /// True (and starts the cooldown) when the response may fire now.
    pub fn ready(&self, response: i64, channel: u64, secs: i32, now: Instant) -> bool {
        if secs <= 0 {
            return true;
        }
        let mut m = self.0.lock().expect("lock");
        if m.get(&(response, channel)).is_some_and(|last| now.duration_since(*last) < Duration::from_secs(secs as u64)) {
            return false;
        }
        m.insert((response, channel), now);
        true
    }
}

/// (guild, channel, message) from a Discord message link.
pub fn parse_message_link(s: &str) -> Option<(u64, u64, u64)> {
    let s = s.trim().strip_prefix("https://")?;
    let (host, path) = s.split_once('/')?;
    if !["discord.com", "ptb.discord.com", "canary.discord.com", "discordapp.com"].contains(&host) {
        return None;
    }
    let path = path.split(['?', '#']).next()?;
    let mut p = path.strip_prefix("channels/")?.split('/');
    Some((p.next()?.parse().ok()?, p.next()?.parse().ok()?, p.next()?.parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utility::roles::store::{Menu, MenuRole, Response, Sticky};

    fn resp(kind: &str, trigger: &str, matching: &str) -> Response {
        Response {
            id: 1, guild_id: 1, kind: kind.into(), trigger: trigger.into(), matching: matching.into(), text: "hi".into(), embed: false, title: String::new(), colour: 0xbaa3ff,
            reply: true, delete_trigger: false, cooldown_secs: 5, channels: vec![], roles: vec![], enabled: true, uses: 0,
        }
    }

    fn menu(kind: &str, mode: &str) -> Menu {
        Menu { id: 3, guild_id: 1, name: "m".into(), kind: kind.into(), mode: mode.into(), channel_id: Some(9), message_id: None, title: "Pick".into(), text: "Press".into() }
    }

    fn mroles(n: i64) -> Vec<MenuRole> {
        (0..n).map(|i| MenuRole { role_id: 100 + i, emoji: String::new() }).collect()
    }

    #[test]
    fn names() {
        assert!(valid_name("rules") && valid_name("a_b-2"));
        assert!(!valid_name("") && !valid_name("Rules") && !valid_name("a b") && !valid_name(&"x".repeat(33)));
    }

    #[test]
    fn matches_kinds() {
        let c = resp("command", "rules", "contains");
        assert_eq!(matches(&c, "!rules  extra words", "!").as_deref(), Some("extra words"));
        assert_eq!(matches(&c, "!RULES", "!").as_deref(), Some(""));
        assert_eq!(matches(&c, "!rulesx", "!"), None);
        assert_eq!(matches(&c, "rules", "!"), None);
        let k = resp("keyword", "rules", "contains");
        assert!(matches(&k, "what are the Rules here?", "!").is_some());
        assert!(matches(&k, "bulldozers", "!").is_none() && matches(&resp("keyword", "dozer", "contains"), "bulldozer", "!").is_none(), "whole words only");
        assert!(matches(&resp("keyword", "hello", "exact"), " Hello ", "!").is_some());
        assert!(matches(&resp("keyword", "hello", "exact"), "hello there", "!").is_none());
        assert!(matches(&resp("keyword", "hello", "starts"), "hello there", "!").is_some());
        assert!(matches(&resp("tag", "faq", "contains"), "!faq faq", "!").is_none(), "tags only by /tag");
        let mut off = resp("keyword", "rules", "contains");
        off.enabled = false;
        assert!(matches(&off, "rules", "!").is_none());
    }

    #[test]
    fn allowed_by_channel_and_role() {
        let mut r = resp("keyword", "x", "contains");
        assert!(allowed(&r, 5, &[1]));
        r.channels = vec![5];
        assert!(allowed(&r, 5, &[]) && !allowed(&r, 6, &[]));
        r.roles = vec![9];
        assert!(!allowed(&r, 5, &[1]) && allowed(&r, 5, &[1, 9]));
    }

    #[test]
    fn fill_vars() {
        let v = RVars { user: "Nova".into(), mention: "<@7>".into(), server: "S".into(), channel: "<#9>".into(), args: "{user}".into() };
        assert_eq!(fill("{user} {mention} {server} {channel} [{args}]", &v), "Nova <@7> S <#9> [{user}]");
    }

    #[test]
    fn toggle_any_and_one() {
        let menu = [1, 2, 3];
        assert_eq!(toggle(&[], &menu, &[2], "any"), (vec![2], vec![]));
        assert_eq!(toggle(&[2], &menu, &[2], "any"), (vec![], vec![2]));
        assert_eq!(toggle(&[1], &menu, &[2, 3], "any"), (vec![2, 3], vec![]));
        assert_eq!(toggle(&[1, 9], &menu, &[2], "one"), (vec![2], vec![1]), "only this menu's roles are swapped");
        assert_eq!(toggle(&[2], &menu, &[2], "one"), (vec![], vec![2]));
        assert_eq!(toggle(&[], &menu, &[8], "any"), (vec![], vec![]), "roles outside the menu are ignored");
        assert_eq!(toggle(&[], &menu, &[2, 3], "one"), (vec![2], vec![]), "one takes only the first pick");
    }

    #[test]
    fn menu_components_buttons_select_limits() {
        let names = |n: i64| (0..n).map(|i| (100 + i, format!("Role {i}"))).collect::<Vec<_>>();
        let v = serde_json::to_value(menu_message(&menu("buttons", "any"), &mroles(25), &names(25))).unwrap();
        let rows = v["components"].as_array().unwrap();
        assert_eq!(rows.len(), 5);
        assert!(rows.iter().all(|r| r["components"].as_array().unwrap().len() == 5));
        assert_eq!(rows[0]["components"][0]["custom_id"], "rr:b:3:100");
        let v = serde_json::to_value(menu_message(&menu("select", "any"), &mroles(25), &names(25))).unwrap();
        let sel = &v["components"][0]["components"][0];
        assert_eq!((sel["custom_id"].as_str(), sel["options"].as_array().unwrap().len(), sel["max_values"].as_u64()), (Some("rr:s:3"), 25, Some(25)));
        let v = serde_json::to_value(menu_message(&menu("select", "one"), &mroles(3), &names(3))).unwrap();
        assert_eq!(v["components"][0]["components"][0]["max_values"], 1);
        let v = serde_json::to_value(menu_message(&menu("reactions", "any"), &mroles(3), &names(3))).unwrap();
        assert!(v["components"].as_array().is_none_or(|c| c.is_empty()));
        assert_eq!(v["embeds"][0]["title"], "Pick");
    }

    #[test]
    fn validate_menu_rules() {
        assert!(validate_menu(&menu("buttons", "any"), &mroles(2)).is_ok());
        assert!(validate_menu(&menu("buttons", "any"), &mroles(0)).is_err());
        assert!(validate_menu(&menu("buttons", "any"), &mroles(26)).is_err());
        assert!(validate_menu(&menu("sparkles", "any"), &mroles(2)).is_err());
        assert!(validate_menu(&menu("buttons", "many"), &mroles(2)).is_err());
        let mut m = menu("buttons", "any");
        m.name = "Bad Name".into();
        assert!(validate_menu(&m, &mroles(2)).is_err());
        let mut r = mroles(2);
        assert!(validate_menu(&menu("reactions", "any"), &r).unwrap_err().0.contains("emoji"));
        r[0].emoji = "🎨".into();
        r[1].emoji = "🎮".into();
        assert!(validate_menu(&menu("reactions", "any"), &r).is_ok());
        r[1].emoji = "🎨".into();
        assert!(validate_menu(&menu("reactions", "any"), &r).is_err(), "same emoji twice");
    }

    #[test]
    fn emoji_must_look_like_emoji() {
        assert!(parse_emoji("🎨").is_some() && parse_emoji("1️⃣").is_some());
        assert!(parse_emoji("<:name:123456789012345678>").is_some());
        assert!(parse_emoji("abc").is_none() && parse_emoji(":smile:").is_none() && parse_emoji("").is_none() && parse_emoji("1").is_none());
        let mut r = mroles(2);
        r[0].emoji = "abc".into();
        assert!(validate_menu(&menu("buttons", "any"), &r).is_err(), "bad emoji refused for buttons too");
        let mut m = menu("buttons", "any");
        m.title.clear();
        m.text.clear();
        assert!(validate_menu(&m, &mroles(2)).is_err(), "needs a title or message");
    }

    #[test]
    fn embed_edit_keeps_components_without_a_button() {
        let plain = EmbedInput { title: "T".into(), ..Default::default() };
        assert!(serde_json::to_value(embed_edit(&plain).unwrap()).unwrap().get("components").is_none_or(|c| c.is_null()));
        let with = EmbedInput { title: "T".into(), button_label: "Go".into(), button_url: "https://x.y".into(), ..Default::default() };
        assert!(serde_json::to_value(embed_edit(&with).unwrap()).unwrap()["components"].is_array());
    }

    #[test]
    fn embed_extras_are_checked_and_built() {
        let base = EmbedInput { title: "T".into(), ..Default::default() };
        let f = |n: &str, v: &str| EmbedField { name: n.into(), value: v.into(), inline: true };
        assert!(validate_embed(&EmbedInput { fields: vec![f("a", "b")], ..base.clone() }).is_ok());
        assert!(validate_embed(&EmbedInput { fields: vec![f("a", "")], ..base.clone() }).is_err(), "a field needs a value");
        assert!(validate_embed(&EmbedInput { fields: (0..6).map(|_| f("a", "b")).collect(), ..base.clone() }).is_err(), "at most 5");
        assert!(validate_embed(&EmbedInput { author_icon: "https://x.test/a.png".into(), ..base.clone() }).is_err(), "icon needs author text");
        assert!(validate_embed(&EmbedInput { content: "x".repeat(2001), ..base.clone() }).is_err());
        let full = EmbedInput { content: "hi".into(), title_url: "https://x.test".into(), footer: "F".into(), footer_icon: "https://x.test/f.png".into(), timestamp: true, fields: vec![f("a", "b")], ..base };
        let v = serde_json::to_value(embed_message(&full).unwrap()).unwrap();
        assert_eq!(v["content"], "hi");
        let e = &v["embeds"][0];
        assert!(e["url"] == "https://x.test" && e["fields"][0]["inline"] == true && e["timestamp"].is_string() && e["footer"]["icon_url"] == "https://x.test/f.png", "{e}");
    }

    #[test]
    fn validate_response_rules() {
        assert!(validate_response(&resp("command", "rules", "contains")).is_ok());
        assert!(validate_response(&resp("command", "Rules!", "contains")).is_err());
        assert!(validate_response(&resp("keyword", "two words", "contains")).is_ok(), "keywords may hold spaces");
        assert!(validate_response(&resp("keyword", &"x".repeat(65), "contains")).is_err());
        let mut r = resp("tag", "faq", "contains");
        r.text = " ".into();
        assert!(validate_response(&r).is_err());
        r.text = "x".repeat(2001);
        assert!(validate_response(&r).is_err());
        r.embed = true;
        assert!(validate_response(&r).is_ok());
        r.cooldown_secs = 3601;
        assert!(validate_response(&r).is_err());
        assert!(validate_response(&resp("nope", "faq", "contains")).is_err());
        assert!(validate_response(&resp("keyword", "faq", "regex")).is_err());
    }

    #[test]
    fn reply_pings_only_author_and_cuts() {
        let mut r = resp("keyword", "x", "contains");
        r.text = "@everyone <@&5> {user}".into();
        let v = RVars { user: "n".repeat(3000), mention: "<@7>".into(), server: "S".into(), channel: "c".into(), args: String::new() };
        let m = serde_json::to_value(reply_message(&r, &v, 7, Some((9, 55)))).unwrap();
        assert_eq!(m["allowed_mentions"]["parse"], serde_json::json!([]));
        assert_eq!(m["allowed_mentions"]["replied_user"], true);
        assert_eq!(m["content"].as_str().unwrap().chars().count(), 2000);
        assert_eq!(m["message_reference"]["message_id"], "55");
        r.embed = true;
        r.title = "T".into();
        let m = serde_json::to_value(reply_message(&r, &v, 7, None)).unwrap();
        assert_eq!(m["embeds"][0]["title"], "T");
        assert!(m["content"].is_null());
    }

    #[test]
    fn sticky_text_and_embed() {
        let s = Sticky { guild_id: 1, channel_id: 2, text: "Read".into(), embed: false, title: String::new(), colour: 1, message_id: None };
        assert_eq!(serde_json::to_value(sticky_message(&s)).unwrap()["content"], "Read");
        let e = Sticky { embed: true, title: "Rules".into(), ..s };
        let v = serde_json::to_value(sticky_message(&e)).unwrap();
        assert_eq!((v["embeds"][0]["title"].as_str(), v["embeds"][0]["description"].as_str()), (Some("Rules"), Some("Read")));
    }

    #[test]
    fn validate_embed_rules() {
        let ok = EmbedInput { title: "T".into(), ..Default::default() };
        assert!(validate_embed(&ok).is_ok());
        assert!(validate_embed(&EmbedInput::default()).is_err(), "needs a title or description");
        assert!(validate_embed(&EmbedInput { title: "x".repeat(257), ..Default::default() }).is_err());
        assert!(validate_embed(&EmbedInput { description: "x".repeat(4097), ..Default::default() }).is_err());
        assert!(validate_embed(&EmbedInput { title: "T".into(), image: "ftp://x".into(), ..Default::default() }).is_err());
        assert!(validate_embed(&EmbedInput { title: "T".into(), button_label: "Go".into(), ..Default::default() }).is_err());
        assert!(validate_embed(&EmbedInput { title: "T".into(), colour: "nope".into(), ..Default::default() }).is_err());
        let full = EmbedInput { title: "T".into(), description: "D".into(), colour: "#112233".into(), footer: "F".into(), author: "A".into(), button_label: "Go".into(), button_url: "https://x.y".into(), ..Default::default() };
        let v = serde_json::to_value(embed_message(&full).unwrap()).unwrap();
        assert_eq!((v["embeds"][0]["color"].as_u64(), v["embeds"][0]["footer"]["text"].as_str()), (Some(0x112233), Some("F")));
        assert_eq!(v["components"][0]["components"][0]["url"], "https://x.y");
    }

    #[test]
    fn cooldown_blocks_until_elapsed() {
        let c = Cooldowns::default();
        let t = std::time::Instant::now();
        assert!(c.ready(1, 5, 5, t));
        assert!(!c.ready(1, 5, 5, t + std::time::Duration::from_secs(4)));
        assert!(c.ready(1, 6, 5, t), "per channel");
        assert!(c.ready(1, 5, 5, t + std::time::Duration::from_secs(5)));
        assert!(c.ready(2, 5, 0, t) && c.ready(2, 5, 0, t), "zero means no cooldown");
    }

    #[test]
    fn message_links() {
        assert_eq!(parse_message_link("https://discord.com/channels/1/2/3"), Some((1, 2, 3)));
        assert_eq!(parse_message_link(" https://ptb.discord.com/channels/10/20/30 "), Some((10, 20, 30)));
        assert_eq!(parse_message_link("https://discordapp.com/channels/1/2/3?x=1"), Some((1, 2, 3)));
        assert_eq!(parse_message_link("https://evil.com/channels/1/2/3"), None);
        assert_eq!(parse_message_link("https://discord.com/channels/@me/2/3"), None);
    }
}
