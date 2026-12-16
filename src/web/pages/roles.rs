//! Utility › Roles & responses: role menus, custom commands, auto respond, tags, sticky notes and the embedder.

use super::form::{area, channel_select, chosen, field, group, int, num, on, picked, picker, row, select, switch, text, text_channels};
use super::permissions::{assignable_roles, pickable_roles};
use super::tabbed::{self, Fields, TabbedPage, View};
use super::Names;
use crate::invoker::Invoker;
use crate::utility::roles::commands as rc;
use crate::utility::roles::logic::{EmbedField, EmbedInput, MAX_EMBED_FIELDS};
use crate::utility::roles::store::{self, Menu, MenuRole, Response};
use crate::web::auth::Staff;
use crate::web::html::{esc, NavItem};
use crate::web::WebState;
use crate::UserError;
use axum::extract::{Query, State};
use axum::response::Response as HttpResponse;
use axum::Form;

pub struct RolesPage;

fn fail<T>(m: &str) -> Result<T, crate::Error> {
    Err(UserError(m.into()).into())
}

/// A table that scrolls sideways on a phone; `head` marks right-aligned number columns.
pub fn table(head: &[(&str, bool)], rows: &[Vec<String>]) -> String {
    let th: String = head.iter().map(|(t, n)| format!(r#"<th{}>{t}</th>"#, if *n { r#" class="num""# } else { "" })).collect();
    let body: String = rows.iter().map(|r| format!("<tr>{}</tr>", r.iter().enumerate().map(|(i, c)| format!(r#"<td{}>{c}</td>"#, if head.get(i).is_some_and(|h| h.1) { r#" class="num""# } else { "" })).collect::<String>())).collect();
    format!(r#"<div class="tscroll"><table class="log"><thead><tr>{th}</tr></thead><tbody>{body}</tbody></table></div>"#)
}

fn rm_toggle(name: &str) -> String {
    format!(r#"<label class="btn ghost rm"><input type="checkbox" name="{name}" value="1"><span class="off">Remove</span><span class="on">Undo</span></label>"#)
}

fn edit_link(tab: &str, id: i64) -> String {
    format!(r#"<a class="btn ghost" href="/roles?tab={tab}&amp;edit={id}">Edit</a>"#)
}

pub fn excerpt(t: &str) -> String {
    let short: String = t.chars().take(60).collect();
    esc(&if t.chars().count() > 60 { format!("{short}…") } else { short })
}

/// The label of a role's emoji field. Role names are chosen by anyone with Manage Roles, so they are escaped.
pub fn emoji_label(role: &str) -> String {
    format!("Emoji for @{}", esc(role))
}

/// The blank field slots of the embedder: name, value and an Inline tick for each.
fn embed_fields() -> String {
    (0..MAX_EMBED_FIELDS)
        .map(|i| format!(r#"<div class="fgrid">{}{}</div>{}"#, field(&format!("f{i}n"), &format!("Field {} name", i + 1), &text(&format!("f{i}n"), &format!("f{i}n"), "")), field(&format!("f{i}v"), &format!("Field {} value", i + 1), &area(&format!("f{i}v"), &format!("f{i}v"), "", 2)), switch(&format!("f{i}i"), "Inline", "", false)))
        .collect()
}

/// The embedder's fields from the form; a slot with neither name nor value is skipped.
pub fn embed_fields_from(form: &Fields) -> Vec<EmbedField> {
    (0..MAX_EMBED_FIELDS)
        .map(|i| EmbedField { name: form.get(&format!("f{i}n")).map_or(String::new(), |v| v.trim().to_string()), value: form.get(&format!("f{i}v")).map_or(String::new(), |v| v.replace("\r\n", "\n").trim().to_string()), inline: on(form, &format!("f{i}i")) })
        .filter(|f| !(f.name.is_empty() && f.value.is_empty()))
        .collect()
}

pub fn hidden(id: i64) -> String {
    format!(r#"<input type="hidden" name="id" value="{id}">"#)
}

pub fn opts(items: &[(&str, &str)]) -> Vec<(String, String)> {
    items.iter().map(|(v, l)| (v.to_string(), l.to_string())).collect()
}

fn response_kind(tab: &str) -> &'static str {
    match tab {
        "commands" => "command",
        "tags" => "tag",
        _ => "keyword",
    }
}

fn blank_response(kind: &str) -> Response {
    Response {
        id: 0, guild_id: 0, kind: kind.into(), trigger: String::new(), matching: "contains".into(), text: String::new(), embed: false, title: String::new(), colour: 0xbaa3ff,
        reply: kind != "tag", delete_trigger: false, cooldown_secs: if kind == "tag" { 0 } else { 5 }, channels: vec![], roles: vec![], enabled: true, uses: 0,
    }
}

impl TabbedPage for RolesPage {
    const PATH: &'static str = "/roles";
    const TITLE: &'static str = "Roles & responses";
    const SUB: &'static str = "Role menus, custom commands, auto responses, tags, sticky notes and the embedder.";
    const NAV: NavItem = NavItem::Roles;
    const AREA: &'static str = "Roles & responses";
    const TABS: &'static [(&'static str, &'static str)] = &[("menus", "Role menus"), ("commands", "Custom commands"), ("keywords", "Auto respond"), ("tags", "Tags"), ("stickies", "Sticky notes"), ("embedder", "Embedder")];

    async fn view(staff: &Staff, state: &WebState, tab: &'static str, q: &Fields) -> Result<View, crate::Error> {
        let gid = staff.bot.data.home_guild.get() as i64;
        let names = Names::of(staff);
        let chans = text_channels(staff);
        let edit: Option<i64> = q.get("edit").and_then(|v| v.parse().ok());
        Ok(match tab {
            "menus" => {
                let menus = store::menus(&state.db, gid).await?;
                let mut rows = vec![];
                for m in &menus {
                    let n = store::menu_roles(&state.db, m.id).await?.len();
                    let ch = m.channel_id.and_then(|c| names.channels.get(&c)).map_or("not set".to_string(), |c| format!("#{c}"));
                    rows.push(vec![esc(&m.name), esc(&ch), esc(&m.kind), n.to_string(), edit_link("menus", m.id), rm_toggle(&format!("rmv:{}", m.id))]);
                }
                let list = if rows.is_empty() { r#"<p class="sub">No role menus yet.</p>"#.to_string() } else { table(&[("Menu", false), ("Channel", false), ("Kind", false), ("Roles", true), ("", false), ("Remove", false)], &rows) };
                let cur = match edit {
                    Some(id) => store::get_menu(&state.db, gid, id).await?,
                    None => None,
                };
                let (m, roles) = match &cur {
                    Some(m) => (m.clone(), store::menu_roles(&state.db, m.id).await?),
                    None => (Menu { id: 0, guild_id: gid, name: String::new(), kind: "buttons".into(), mode: "any".into(), channel_id: None, message_id: None, title: String::new(), text: String::new() }, vec![]),
                };
                let ids: Vec<i64> = roles.iter().map(|r| r.role_id).collect();
                let emoji: String = roles.iter().map(|r| field(&format!("em{}", r.role_id), &emoji_label(&names.role(r.role_id)), &text(&format!("em{}", r.role_id), &format!("em:{}", r.role_id), &r.emoji))).collect();
                let form = hidden(m.id)
                    + &field("mn", "Name (lowercase letters, digits, - and _)", &text("mn", "mn", &m.name))
                    + &field("mk", "Kind", &select("mk", "mk", &opts(&[("buttons", "Buttons"), ("select", "Select menu"), ("reactions", "Reactions")]), &m.kind))
                    + &field("mm", "Mode", &select("mm", "mm", &opts(&[("any", "Any number of roles"), ("one", "Only one role")]), &m.mode))
                    + &field("mc", "Channel", &channel_select("mc", "mc", &chans, m.channel_id, "#"))
                    + &field("mt", "Title", &text("mt", "mt", &m.title))
                    + &field("mx", "Message", &area("mx", "mx", &m.text, 3))
                    + &group("mr", "Roles (only roles below the bot are listed)", &picker("mr", &assignable_roles(staff), &ids, "@"))
                    + &emoji
                    + &field("emnew", "Emoji for the role you are adding (needed for reactions, optional on buttons and selects)", &text("emnew", "em:new", ""))
                    + &switch("post", "Post or update the message after saving", "Reaction menus get their reactions too.", false);
                View {
                    html: row("Role menus", "Messages members use to get roles. Pressing a button again removes the role.", Some(&format!("{} of 20 menus.", menus.len())), &list)
                        + &row(if cur.is_some() { "Edit menu" } else { "Add a menu" }, "Leave the name empty to change nothing here. Buttons and selects need no emoji; reaction menus need one per role.", None, &form),
                    shown: format!("{menus:?}|{cur:?}|{roles:?}"),
                    editable: true,
                }
            }
            "commands" | "keywords" | "tags" => {
                let kind = response_kind(tab);
                let all = store::responses(&state.db, gid).await?;
                let rs: Vec<&Response> = all.iter().filter(|r| r.kind == kind).collect();
                let rows: Vec<Vec<String>> = rs
                    .iter()
                    .map(|r| vec![format!("<code>{}</code>", esc(&r.trigger)), excerpt(&r.text), r.uses.to_string(), r.cooldown_secs.to_string(), if r.enabled { "On".into() } else { "Off".into() }, edit_link(tab, r.id), rm_toggle(&format!("rmv:{}", r.id))])
                    .collect();
                let list = if rows.is_empty() { r#"<p class="sub">None yet.</p>"#.to_string() } else { table(&[("Trigger", false), ("Reply", false), ("Uses", true), ("Cooldown", true), ("State", false), ("", false), ("Remove", false)], &rows) };
                let cur = edit.and_then(|id| rs.iter().find(|r| r.id == id)).map(|r| (*r).clone()).unwrap_or_else(|| blank_response(kind));
                let prefix = store::prefix(&state.db, gid).await?;
                let var_help = if kind == "command" { "{user} {mention} {server} {channel} {args}" } else { "{user} {mention} {server} {channel}" };
                let mut form = hidden(cur.id) + &field("tg", if kind == "keyword" { "Words that trigger it" } else { "Name" }, &text("tg", "tg", &cur.trigger));
                if kind == "keyword" {
                    form += &field("mt", "The message", &select("mt", "mt", &opts(&[("contains", "Contains the words"), ("exact", "Is exactly"), ("starts", "Starts with")]), &cur.matching));
                }
                form += &field("tx", &format!("Reply ({var_help})"), &area("tx", "tx", &cur.text, 4));
                form += &switch("eb", "Send as an embed", "", cur.embed);
                form += &field("ti", "Embed title", &text("ti", "ti", &cur.title));
                form += &field("co", "Embed colour", &text("co", "co", &rc::colour_text(cur.colour)));
                if kind != "tag" {
                    form += &switch("rp", "Reply to the message", "", cur.reply);
                    form += &field("cd", "Seconds between uses per channel", &num("cd", "cd", cur.cooldown_secs.into(), "seconds"));
                }
                if kind == "command" {
                    form += &switch("dl", "Delete the message that used it", "", cur.delete_trigger);
                }
                form += &switch("en", "Turned on", "", cur.enabled);
                form += &group("ch", "Only in these channels (none = everywhere)", &picker("ch", &chans, &cur.channels, "#"));
                form += &group("ro", "Only for these roles (none = everyone)", &picker("ro", &pickable_roles(staff), &cur.roles, "@"));
                let prefix_row = if kind == "command" { row("Command prefix", "Members type the prefix and the name, like !rules. 1 to 3 symbols.", None, &field("pf", "Prefix", &text("pf", "pf", &prefix))) } else { String::new() };
                let note = match kind {
                    "tag" => "Members post a tag with /tag. Anyone can use them.",
                    "keyword" => "Sent when a message matches. Never sent for other bots.",
                    _ => "Sent when a message starts with the prefix and the name.",
                };
                View {
                    html: prefix_row
                        + &row(rc::kind_title(kind), note, Some(&format!("{} of 100 responses used.", all.len())), &list)
                        + &row(if cur.id != 0 { "Edit" } else { "Add or replace" }, "Leave the trigger empty to change nothing here. A trigger that already exists is replaced.", None, &form),
                    shown: format!("{all:?}|{prefix}|{}", cur.id),
                    editable: true,
                }
            }
            "stickies" => {
                let ss = store::stickies(&state.db, gid).await?;
                let rows: Vec<Vec<String>> = ss
                    .iter()
                    .map(|s| vec![esc(&names.channels.get(&s.channel_id).map_or("deleted".to_string(), |c| format!("#{c}"))), excerpt(&s.text), edit_link("stickies", s.channel_id), rm_toggle(&format!("rmv:{}", s.channel_id))])
                    .collect();
                let list = if rows.is_empty() { r#"<p class="sub">No sticky notes yet.</p>"#.to_string() } else { table(&[("Channel", false), ("Note", false), ("", false), ("Remove", false)], &rows) };
                let cur = edit.and_then(|c| ss.iter().find(|s| s.channel_id == c));
                let form = field("sc", "Channel", &channel_select("sc", "sc", &chans, cur.map(|s| s.channel_id), "#"))
                    + &field("stx", "Note", &area("stx", "stx", cur.map_or("", |s| s.text.as_str()), 4))
                    + &switch("seb", "Send as an embed", "", cur.is_some_and(|s| s.embed))
                    + &field("sti", "Embed title", &text("sti", "sti", cur.map_or("", |s| s.title.as_str())));
                View {
                    html: row("Sticky notes", "Kept at the bottom of a channel; reposted 3 seconds after the last message.", Some(&format!("{} of 20 sticky notes.", ss.len())), &list)
                        + &row("Set a note", "Leave the note empty to change nothing here. Saving a channel that has one replaces it.", None, &form),
                    shown: format!("{ss:?}"),
                    editable: true,
                }
            }
            _ => View {
                html: row(
                    "Message embedder",
                    "Posts an embed in a channel. Fill the message link instead to edit an embed the bot posted. Leave everything empty to send nothing. Pings never fire from an embed.",
                    None,
                    &(field("ec", "Channel (to post)", &channel_select("ec", "ec", &chans, None, "#"))
                        + &field("el", "Message link (to edit)", &text("el", "el", ""))),
                ) + &row(
                    "Message and body",
                    "Optional text above the embed, then the embed's own title and description.",
                    None,
                    &(field("cn", "Text above the embed", &area("cn", "cn", "", 2))
                        + &field("et", "Title", &text("et", "et", ""))
                        + &field("etu", "Title link (makes the title clickable)", &text("etu", "etu", ""))
                        + &field("ed", "Description", &area("ed", "ed", "", 5))
                        + &field("eo", "Colour, like #baa3ff", &text("eo", "eo", ""))
                        + &switch("ets", "Show the time it was posted", "", false)),
                ) + &row(
                    "Images",
                    "Links to pictures. The large image sits under the text, the small one in the corner.",
                    None,
                    &(field("ei", "Large image link", &text("ei", "ei", "")) + &field("eh", "Small image link", &text("eh", "eh", ""))),
                ) + &row(
                    "Author and footer",
                    "A line above the title and a line at the bottom, each with an optional icon. Author also takes a link.",
                    None,
                    &(field("ea", "Author name", &text("ea", "ea", ""))
                        + &field("eai", "Author icon link", &text("eai", "eai", ""))
                        + &field("eau", "Author link", &text("eau", "eau", ""))
                        + &field("ef", "Footer text", &text("ef", "ef", ""))
                        + &field("efi", "Footer icon link", &text("efi", "efi", ""))),
                ) + &row("Fields", "Up to five name and value pairs shown in a grid. Tick Inline to put fields side by side. A field needs both a name and a value.", None, &embed_fields())
                + &row(
                    "Link button",
                    "One button under the message that opens a link.",
                    None,
                    &(field("eb", "Button label", &text("eb", "eb", "")) + &field("eu", "Button link", &text("eu", "eu", ""))),
                ),
                shown: String::new(),
                editable: true,
            },
        })
    }

    async fn save(staff: &Staff, state: &WebState, inv: &Invoker<'_>, tab: &'static str, _q: &Fields, form: &Fields, done: &mut Vec<String>) -> Result<(), crate::Error> {
        let gid = staff.bot.data.home_guild.get() as i64;
        let chans = text_channels(staff);
        let get = |k: &str| form.get(k).map(|v| v.trim().to_string()).unwrap_or_default();
        let target = int(form, "id").unwrap_or(0);
        match tab {
            "menus" => {
                let mut removed_target = false;
                for m in store::menus(&state.db, gid).await? {
                    if on(form, &format!("rmv:{}", m.id)) {
                        let _ = rc::menu_delete_core(inv, m.id).await?;
                        removed_target |= m.id == target;
                        done.push(format!("Role menu deleted: {}", m.name));
                    }
                }
                let name = get("mn");
                if name.is_empty() || removed_target {
                    return Ok(());
                }
                let old = if target != 0 { store::get_menu(&state.db, gid, target).await?.ok_or_else(|| UserError("That menu no longer exists.".into()))? } else { Menu { id: 0, guild_id: gid, name: String::new(), kind: String::new(), mode: String::new(), channel_id: None, message_id: None, title: String::new(), text: String::new() } };
                let old_roles = if target != 0 { store::menu_roles(&state.db, target).await? } else { vec![] };
                let old_ids: Vec<i64> = old_roles.iter().map(|r| r.role_id).collect();
                let ids = picked(form, "mr", &assignable_roles(staff), &old_ids);
                let new_ids: Vec<i64> = ids.iter().copied().filter(|i| !old_ids.contains(i)).collect();
                let mut roles: Vec<MenuRole> = old_roles
                    .iter()
                    .filter(|r| ids.contains(&r.role_id))
                    .map(|r| MenuRole { role_id: r.role_id, emoji: form.get(&format!("em:{}", r.role_id)).map_or_else(|| r.emoji.clone(), |e| e.trim().to_string()) })
                    .collect();
                for (i, id) in new_ids.iter().enumerate() {
                    roles.push(MenuRole { role_id: *id, emoji: if i == 0 { get("em:new") } else { String::new() } });
                }
                let menu = Menu {
                    id: target,
                    guild_id: gid,
                    name: rc::normalize_trigger(&name),
                    kind: get("mk"),
                    mode: get("mm"),
                    channel_id: chosen(form, "mc", &chans, old.channel_id),
                    message_id: old.message_id,
                    title: get("mt"),
                    text: form.get("mx").map(|t| t.replace("\r\n", "\n").trim().to_string()).unwrap_or_default(),
                };
                let (id, saved) = rc::menu_save_core(inv, menu, roles).await?;
                done.push(format!("Role menu saved: {}", saved.name));
                if on(form, "post") {
                    let _ = rc::menu_post_core(inv, id).await?;
                    done.push(format!("Role menu posted: {}", saved.name));
                }
            }
            "commands" | "keywords" | "tags" => {
                let kind = response_kind(tab);
                let mut removed_target = false;
                for r in store::responses(&state.db, gid).await?.into_iter().filter(|r| r.kind == kind) {
                    if on(form, &format!("rmv:{}", r.id)) {
                        rc::response_delete_core(inv, r.id).await?;
                        removed_target |= r.id == target;
                        done.push(format!("Removed: {}", r.trigger));
                    }
                }
                if kind == "command" {
                    let pf = get("pf");
                    if !pf.is_empty() && pf != store::prefix(&state.db, gid).await? {
                        let _ = rc::set_prefix_core(inv, &pf).await?;
                        done.push(format!("Command prefix: {pf}"));
                    }
                }
                let trigger = get("tg");
                if trigger.is_empty() || removed_target {
                    return Ok(());
                }
                let old = if target != 0 { store::get_response(&state.db, gid, target).await?.ok_or_else(|| UserError("That one no longer exists.".into()))? } else { blank_response(kind) };
                let r = Response {
                    id: target,
                    guild_id: gid,
                    kind: kind.into(),
                    trigger,
                    matching: if kind == "keyword" { get("mt") } else { "contains".into() },
                    text: form.get("tx").map(|t| t.replace("\r\n", "\n")).unwrap_or_default(),
                    embed: on(form, "eb"),
                    title: get("ti"),
                    colour: rc::colour_value(&get("co"))?,
                    reply: if kind == "tag" { false } else { on(form, "rp") },
                    delete_trigger: kind == "command" && on(form, "dl"),
                    cooldown_secs: if kind == "tag" { 0 } else { int(form, "cd").unwrap_or(5).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32 },
                    channels: picked(form, "ch", &chans, &old.channels),
                    roles: picked(form, "ro", &pickable_roles(staff), &old.roles),
                    enabled: on(form, "en"),
                    uses: old.uses,
                };
                let label = r.trigger.clone();
                rc::response_save_core(inv, r).await?;
                done.push(format!("Saved: {label}"));
            }
            "stickies" => {
                for s in store::stickies(&state.db, gid).await? {
                    if on(form, &format!("rmv:{}", s.channel_id)) {
                        let _ = rc::sticky_delete_core(inv, s.channel_id).await?;
                        done.push(format!("Sticky note removed: <#{}>", s.channel_id));
                    }
                }
                let note = form.get("stx").map(|t| t.replace("\r\n", "\n")).unwrap_or_default();
                if note.trim().is_empty() {
                    return Ok(());
                }
                let Some(ch) = chosen(form, "sc", &chans, None) else { return fail("Pick a channel for the sticky note.") };
                if store::stickies(&state.db, gid).await?.iter().any(|s| s.channel_id == ch) && on(form, &format!("rmv:{ch}")) {
                    return Ok(());
                }
                let _ = rc::sticky_save_core(inv, ch, &note, on(form, "seb"), &get("sti")).await?;
                done.push(format!("Sticky note set: <#{ch}>"));
            }
            _ => {
                let input = EmbedInput { title: get("et"), description: form.get("ed").map(|t| t.replace("\r\n", "\n").trim().to_string()).unwrap_or_default(), colour: get("eo"), image: get("ei"), thumbnail: get("eh"), footer: get("ef"), author: get("ea"), button_label: get("eb"), button_url: get("eu"), content: form.get("cn").map(|t| t.replace("\r\n", "\n").trim().to_string()).unwrap_or_default(), title_url: get("etu"), author_icon: get("eai"), author_url: get("eau"), footer_icon: get("efi"), timestamp: on(form, "ets"), fields: embed_fields_from(form) };
                let link = get("el");
                let empty = input.title.is_empty() && input.description.is_empty() && link.is_empty();
                if empty {
                    return Ok(());
                }
                if link.is_empty() {
                    let Some(ch) = chosen(form, "ec", &chans, None) else { return fail("Pick a channel to post in.") };
                    let _ = rc::embed_send_core(inv, ch, &input).await?;
                    done.push(format!("Embed posted in <#{ch}>"));
                } else {
                    let _ = rc::embed_edit_core(inv, &link, &input).await?;
                    done.push("Embed edited".into());
                }
            }
        }
        Ok(())
    }
}

pub async fn get(staff: Staff, State(state): State<WebState>, Query(q): Query<Fields>) -> HttpResponse {
    tabbed::get::<RolesPage>(&staff, &state, &q).await
}

pub async fn post(staff: Staff, State(state): State<WebState>, Query(q): Query<Fields>, Form(form): Form<Fields>) -> HttpResponse {
    tabbed::post::<RolesPage>(&staff, &state, &q, &form).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_escape_and_align_numbers() {
        let t = table(&[("Menu", false), ("Roles", true)], &[vec![esc("<b>x</b>"), "3".into()]]);
        assert!(t.contains("&lt;b&gt;x&lt;/b&gt;") && !t.contains("<b>x"), "{t}");
        assert!(t.contains(r#"<th class="num">Roles</th>"#) && t.contains(r#"<td class="num">3</td>"#), "{t}");
        assert!(t.starts_with(r#"<div class="tscroll">"#));
    }

    #[test]
    fn emoji_label_escapes_role_names() {
        let l = emoji_label("<input name=rmv:1 value=1>");
        assert!(!l.contains("<input") && l.contains("&lt;input"), "{l}");
    }

    #[test]
    fn excerpt_cuts_and_escapes() {
        assert_eq!(excerpt("<a>"), "&lt;a&gt;");
        assert!(excerpt(&"x".repeat(80)).ends_with('…'));
        assert_eq!(response_kind("commands"), "command");
        assert_eq!(response_kind("tags"), "tag");
        assert_eq!(response_kind("keywords"), "keyword");
    }
}
