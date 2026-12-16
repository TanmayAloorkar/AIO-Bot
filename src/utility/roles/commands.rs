//! Cores for role menus, responses, stickies and the embedder (shared by slash commands, panel and dashboard), plus the slash commands.

use super::hooks::{self, invalidate, repost_sticky};
use super::logic::{self, EmbedInput, RVars, MAX_MENUS, MAX_RESPONSES, MAX_STICKIES};
use super::store::{self, Menu, MenuRole, Response, Sticky};
use crate::invoker::Invoker;
use crate::moderation::perms::require_manage_server;
use crate::reply::{self, Tone};
use crate::utility::members::commands::{check_roles, parse_colour};
use crate::{Context, Error, UserError};
use poise::serenity_prelude::{self as serenity, ChannelId, CreateAllowedMentions, CreateEmbed, MessageId};

fn gid(inv: &Invoker<'_>) -> i64 {
    inv.guild_id.get() as i64
}

fn refuse<T>(m: &str) -> Result<T, Error> {
    Err(UserError(m.into()).into())
}

/// Lowercase, trimmed trigger (command and tag names are lowercase; keywords match case-insensitively anyway).
pub fn normalize_trigger(t: &str) -> String {
    t.trim().to_lowercase()
}

/// A command prefix: 1 to 3 characters, no letters, digits or spaces.
pub fn prefix_valid(p: &str) -> bool {
    (1..=3).contains(&p.chars().count()) && p.chars().all(|c| !c.is_alphanumeric() && !c.is_whitespace())
}

pub fn tag_matches(rs: &[Response], partial: &str) -> Vec<String> {
    let p = partial.to_lowercase();
    rs.iter().filter(|r| r.kind == "tag" && r.enabled && r.trigger.contains(&p)).map(|r| r.trigger.clone()).take(25).collect()
}

fn role_names(inv: &Invoker<'_>) -> Vec<(i64, String)> {
    inv.ctx.cache.guild(inv.guild_id).map_or(vec![], |g| g.roles.values().map(|r| (r.id.get() as i64, r.name.to_string())).collect())
}

// ---- Role menus ----

/// Saves a menu and its roles (after checks), returning its id.
pub async fn menu_save_core(inv: &Invoker<'_>, menu: Menu, roles: Vec<MenuRole>) -> Result<(i64, Menu), Error> {
    require_manage_server(inv).await?;
    logic::validate_menu(&menu, &roles)?;
    let all = store::menus(&inv.data.db, gid(inv)).await?;
    if all.iter().any(|m| m.name == menu.name && m.id != menu.id) {
        return refuse("A menu with that name already exists.");
    }
    if menu.id == 0 && all.len() >= MAX_MENUS {
        return refuse("At most 20 menus. Delete one first.");
    }
    let before: Vec<i64> = if menu.id == 0 { vec![] } else { store::menu_roles(&inv.data.db, menu.id).await?.into_iter().map(|r| r.role_id).collect() };
    let added: Vec<i64> = roles.iter().map(|r| r.role_id).filter(|r| !before.contains(r)).collect();
    check_roles(inv, &added).await?;
    let old = if menu.id == 0 { None } else { store::get_menu(&inv.data.db, gid(inv), menu.id).await? };
    let id = store::save_menu(&inv.data.db, &Menu { guild_id: gid(inv), ..menu.clone() }, &roles, &inv.by()).await?;
    // A menu moved to another channel gets posted fresh; the old message would keep working buttons.
    if let Some(o) = old.filter(|o| o.channel_id != menu.channel_id) {
        if let (Some(c), Some(m)) = (o.channel_id, o.message_id) {
            let _ = ChannelId::new(c as u64).delete_message(&inv.ctx.http, MessageId::new(m as u64)).await;
        }
        store::clear_menu_message(&inv.data.db, id).await?;
    }
    invalidate().await;
    Ok((id, Menu { id, guild_id: gid(inv), ..menu }))
}

/// Posts the menu, or edits its message when it still exists. Reaction menus get their reactions.
pub async fn menu_post_core(inv: &Invoker<'_>, id: i64) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let Some(menu) = store::get_menu(&inv.data.db, gid(inv), id).await? else { return refuse("That menu no longer exists.") };
    let Some(channel) = menu.channel_id else { return refuse("Pick a channel for the menu first.") };
    let rs = store::menu_roles(&inv.data.db, id).await?;
    let names = role_names(inv);
    let channel = ChannelId::new(channel as u64);
    let http = &inv.ctx.http;
    let edited = match menu.message_id {
        Some(m) => channel.edit_message(http, MessageId::new(m as u64), logic::menu_edit(&menu, &rs, &names)).await.ok(),
        None => None,
    };
    let message = match edited {
        Some(m) => m,
        None => {
            let m = channel.send_message(http, logic::menu_message(&menu, &rs, &names)).await.map_err(|e| UserError(format!("I couldn't post in <#{channel}>: {e}")))?;
            store::set_menu_message(&inv.data.db, id, m.id.get() as i64).await?;
            // Reaction menus are looked up by message id, so the cache must see the new one even if adding reactions fails below.
            invalidate().await;
            m
        }
    };
    if menu.kind == "reactions" {
        for r in &rs {
            if let Some(e) = logic::parse_emoji(&r.emoji) {
                message.react(http, e).await.map_err(|e| UserError(format!("I couldn't add the reaction for <@&{}>: {e}", r.role_id)))?;
            }
        }
    }
    invalidate().await;
    Ok(reply::done(Tone::Members, "Role menu posted", &[("Menu", menu.name), ("Message", format!("https://discord.com/channels/{}/{}/{}", inv.guild_id, channel, message.id))], None))
}

pub async fn menu_delete_core(inv: &Invoker<'_>, id: i64) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let Some(menu) = store::get_menu(&inv.data.db, gid(inv), id).await? else { return refuse("That menu no longer exists.") };
    store::delete_menu(&inv.data.db, gid(inv), id, &inv.by()).await?;
    if let (Some(c), Some(m)) = (menu.channel_id, menu.message_id) {
        let _ = ChannelId::new(c as u64).delete_message(&inv.ctx.http, MessageId::new(m as u64)).await;
    }
    invalidate().await;
    Ok(reply::done(Tone::Members, "Role menu deleted", &[("Menu", menu.name)], Some("Its message was removed too.")))
}

pub async fn menus_view(inv: &Invoker<'_>) -> Result<CreateEmbed, Error> {
    let ms = store::menus(&inv.data.db, gid(inv)).await?;
    let mut lines = vec![];
    for m in &ms {
        let n = store::menu_roles(&inv.data.db, m.id).await?.len();
        lines.push(format!("**{}** — {}, {} role{}, {}", m.name, m.kind, n, if n == 1 { "" } else { "s" }, m.channel_id.map_or("no channel".into(), |c| format!("<#{c}>"))));
    }
    let intro = lines.is_empty().then_some("No role menus yet. Create one with /rolemenu create.");
    Ok(reply::list(Tone::Members, "🎭 Role menus", intro, &[(&format!("{} of {MAX_MENUS}", ms.len()), lines)]))
}

// ---- Responses ----

pub fn kind_title(kind: &str) -> &'static str {
    match kind {
        "command" => "Custom commands",
        "tag" => "Tags",
        _ => "Auto responses",
    }
}

pub async fn response_save_core(inv: &Invoker<'_>, mut r: Response) -> Result<i64, Error> {
    require_manage_server(inv).await?;
    r.guild_id = gid(inv);
    r.trigger = normalize_trigger(&r.trigger);
    r.text = r.text.trim().to_string();
    logic::validate_response(&r)?;
    let all = store::responses(&inv.data.db, gid(inv)).await?;
    if all.iter().any(|o| o.kind == r.kind && o.trigger == r.trigger && o.id != r.id) {
        return refuse("There is already one with that trigger.");
    }
    if r.id == 0 && all.len() >= MAX_RESPONSES {
        return refuse("At most 100 responses. Remove one first.");
    }
    let id = store::save_response(&inv.data.db, &r, &inv.by()).await?;
    invalidate().await;
    Ok(id)
}

pub async fn response_delete_core(inv: &Invoker<'_>, id: i64) -> Result<(), Error> {
    require_manage_server(inv).await?;
    if !store::delete_response(&inv.data.db, gid(inv), id, &inv.by()).await? {
        return refuse("That one no longer exists.");
    }
    invalidate().await;
    Ok(())
}

pub async fn set_prefix_core(inv: &Invoker<'_>, prefix: &str) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    if !prefix_valid(prefix) {
        return refuse("The prefix is 1 to 3 symbols, like ! or ?, with no letters, digits or spaces.");
    }
    store::set_prefix(&inv.data.db, gid(inv), prefix, &inv.by()).await?;
    invalidate().await;
    Ok(reply::done(Tone::Members, "Command prefix changed", &[("Prefix", format!("`{prefix}`"))], None))
}

pub async fn responses_view(inv: &Invoker<'_>, kind: &str) -> Result<CreateEmbed, Error> {
    let rs: Vec<Response> = store::responses(&inv.data.db, gid(inv)).await?.into_iter().filter(|r| r.kind == kind).collect();
    let prefix = store::prefix(&inv.data.db, gid(inv)).await?;
    let lines: Vec<String> = rs
        .iter()
        .map(|r| {
            let shown = if kind == "command" { format!("{prefix}{}", r.trigger) } else { r.trigger.clone() };
            format!("`{shown}`{} — {} use{}", if r.enabled { "" } else { " (off)" }, r.uses, if r.uses == 1 { "" } else { "s" })
        })
        .collect();
    let intro = lines.is_empty().then_some("None yet.");
    Ok(reply::list(Tone::Members, kind_title(kind), intro, &[("", lines)]))
}

// ---- Stickies ----

pub async fn sticky_save_core(inv: &Invoker<'_>, channel: i64, text: &str, embed: bool, title: &str) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    if text.trim().is_empty() || text.chars().count() > if embed { 4096 } else { 2000 } || title.chars().count() > 256 {
        return refuse("The note can't be empty, and is at most 2,000 characters (4,096 in an embed).");
    }
    let all = store::stickies(&inv.data.db, gid(inv)).await?;
    if all.len() >= MAX_STICKIES && !all.iter().any(|s| s.channel_id == channel) {
        return refuse("At most 20 sticky notes. Remove one first.");
    }
    let s = Sticky { guild_id: gid(inv), channel_id: channel, text: text.trim().to_string(), embed, title: title.trim().to_string(), colour: 0xbaa3ff, message_id: None };
    store::save_sticky(&inv.data.db, &s, &inv.by()).await?;
    invalidate().await;
    repost_sticky(inv.ctx, inv.data, ChannelId::new(channel as u64)).await;
    Ok(reply::done(Tone::Members, "Sticky note set", &[("Channel", format!("<#{channel}>"))], Some("It's reposted 3 seconds after the last message in the channel.")))
}

pub async fn sticky_delete_core(inv: &Invoker<'_>, channel: i64) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let old = store::get_sticky(&inv.data.db, channel).await?;
    if !store::delete_sticky(&inv.data.db, gid(inv), channel, &inv.by()).await? {
        return refuse("That channel has no sticky note.");
    }
    if let Some(m) = old.and_then(|s| s.message_id) {
        let _ = ChannelId::new(channel as u64).delete_message(&inv.ctx.http, MessageId::new(m as u64)).await;
    }
    invalidate().await;
    Ok(reply::done(Tone::Members, "Sticky note removed", &[("Channel", format!("<#{channel}>"))], None))
}

pub async fn stickies_view(inv: &Invoker<'_>) -> Result<CreateEmbed, Error> {
    let ss = store::stickies(&inv.data.db, gid(inv)).await?;
    let lines: Vec<String> = ss.iter().map(|s| format!("<#{}> — {}", s.channel_id, s.text.chars().take(60).collect::<String>())).collect();
    let intro = lines.is_empty().then_some("No sticky notes yet.");
    Ok(reply::list(Tone::Members, "📌 Sticky notes", intro, &[(&format!("{} of {MAX_STICKIES}", ss.len()), lines)]))
}

// ---- Embedder ----

pub async fn embed_send_core(inv: &Invoker<'_>, channel: i64, input: &EmbedInput) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let msg = logic::embed_message(input)?;
    let m = ChannelId::new(channel as u64).send_message(&inv.ctx.http, msg).await.map_err(|e| UserError(format!("I couldn't post in <#{channel}>: {e}")))?;
    Ok(reply::done(Tone::Members, "Embed sent", &[("Message", format!("https://discord.com/channels/{}/{}/{}", inv.guild_id, channel, m.id))], None))
}

/// Edits an embed the bot posted, by message link.
pub async fn embed_edit_core(inv: &Invoker<'_>, link: &str, input: &EmbedInput) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let Some((g, c, m)) = logic::parse_message_link(link) else { return refuse("That isn't a Discord message link.") };
    if g != inv.guild_id.get() {
        return refuse("That message is in another server.");
    }
    let edit = logic::embed_edit(input)?;
    // The bot is in other servers too: the channel must belong to this one.
    match ChannelId::new(c).to_channel(&inv.ctx.http).await {
        Ok(serenity::Channel::Guild(gc)) if gc.guild_id == inv.guild_id => {}
        _ => return refuse("That message isn't in this server."),
    }
    let mut msg = ChannelId::new(c).message(&inv.ctx.http, MessageId::new(m)).await.map_err(|_| UserError("I couldn't find that message.".into()))?;
    if msg.author.id != inv.ctx.cache.current_user().id {
        return refuse("I can only edit messages I posted.");
    }
    msg.edit(&inv.ctx.http, edit).await.map_err(|e| UserError(format!("I couldn't edit it: {e}")))?;
    Ok(reply::done(Tone::Members, "Embed edited", &[("Message", link.trim().to_string())], None))
}

/// A stored colour as form text.
pub fn colour_text(c: i32) -> String {
    format!("#{c:06x}")
}

/// Form colour text to a stored value; empty means the bot's colour.
pub fn colour_value(s: &str) -> Result<i32, UserError> {
    if s.trim().is_empty() { Ok(0xbaa3ff) } else { parse_colour(s) }
}

// ---- Slash commands ----

#[derive(Debug, Clone, Copy, poise::ChoiceParameter)]
pub enum MenuKind {
    #[name = "buttons"]
    Buttons,
    #[name = "select menu"]
    Select,
    #[name = "reactions"]
    Reactions,
}

impl MenuKind {
    fn token(self) -> &'static str {
        match self {
            MenuKind::Buttons => "buttons",
            MenuKind::Select => "select",
            MenuKind::Reactions => "reactions",
        }
    }
}

#[derive(Debug, Clone, Copy, poise::ChoiceParameter)]
pub enum MenuMode {
    #[name = "any number of roles"]
    Any,
    #[name = "only one role"]
    One,
}

#[derive(Debug, Clone, Copy, poise::ChoiceParameter)]
pub enum MatchKind {
    #[name = "contains the words"]
    Contains,
    #[name = "is exactly"]
    Exact,
    #[name = "starts with"]
    Starts,
}

impl MatchKind {
    fn token(self) -> &'static str {
        match self {
            MatchKind::Contains => "contains",
            MatchKind::Exact => "exact",
            MatchKind::Starts => "starts",
        }
    }
}

fn choices(names: Vec<String>) -> serenity::CreateAutocompleteResponse {
    serenity::CreateAutocompleteResponse::new().set_choices(names.into_iter().map(|n| serenity::AutocompleteChoice::new(n.clone(), n)).collect())
}

async fn menu_names(ctx: Context<'_>, partial: &str) -> serenity::CreateAutocompleteResponse {
    let gid = ctx.guild_id().map_or(0, |g| g.get() as i64);
    let p = partial.to_lowercase();
    choices(store::menus(&ctx.data().db, gid).await.unwrap_or_default().into_iter().filter(|m| m.name.contains(&p)).map(|m| m.name).take(25).collect())
}

async fn find_menu(inv: &Invoker<'_>, name: &str) -> Result<Menu, Error> {
    match store::menu_by_name(&inv.data.db, gid(inv), name).await? {
        Some(m) => Ok(m),
        None => refuse("There is no menu with that name."),
    }
}

/// Role menus: buttons, selects or reactions that give roles.
#[poise::command(slash_command, guild_only, subcommands("rolemenu_create", "rolemenu_add", "rolemenu_remove", "rolemenu_post", "rolemenu_delete", "rolemenu_list"), default_member_permissions = "MANAGE_GUILD")]
pub async fn rolemenu(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Create a menu with its first role.
#[allow(clippy::too_many_arguments)]
#[poise::command(slash_command, guild_only, rename = "create")]
async fn rolemenu_create(
    ctx: Context<'_>,
    #[description = "Name (lowercase letters, digits, - and _)"] name: String,
    #[description = "Buttons, select menu or reactions"] kind: MenuKind,
    #[description = "How many roles a member can hold from it"] mode: MenuMode,
    #[description = "Channel to post it in"]
    #[channel_types("Text", "News")]
    channel: serenity::GuildChannel,
    #[description = "First role"] role: serenity::Role,
    #[description = "Emoji for it (needed for reactions)"] emoji: Option<String>,
    #[description = "Embed title"] title: Option<String>,
    #[description = "Message text"] text: Option<String>,
) -> Result<(), Error> {
    let inv = Invoker::from_poise(ctx)?;
    let menu = Menu {
        id: 0,
        guild_id: gid(&inv),
        name: normalize_trigger(&name),
        kind: kind.token().into(),
        mode: if matches!(mode, MenuMode::One) { "one".into() } else { "any".into() },
        channel_id: Some(channel.id.get() as i64),
        message_id: None,
        title: title.unwrap_or_default(),
        text: text.unwrap_or_default(),
    };
    let (_, m) = menu_save_core(&inv, menu, vec![MenuRole { role_id: role.id.get() as i64, emoji: emoji.unwrap_or_default().trim().into() }]).await?;
    reply::send(ctx, reply::done(Tone::Members, "Role menu created", &[("Menu", m.name)], Some("Add more roles with /rolemenu add, then /rolemenu post."))).await
}

/// Add a role to a menu.
#[poise::command(slash_command, guild_only, rename = "add")]
async fn rolemenu_add(
    ctx: Context<'_>,
    #[description = "Menu"]
    #[autocomplete = "menu_names"]
    menu: String,
    #[description = "Role"] role: serenity::Role,
    #[description = "Emoji for it (needed for reactions)"] emoji: Option<String>,
) -> Result<(), Error> {
    let inv = Invoker::from_poise(ctx)?;
    let m = find_menu(&inv, &menu).await?;
    let mut rs = store::menu_roles(&inv.data.db, m.id).await?;
    let id = role.id.get() as i64;
    let e = emoji.unwrap_or_default().trim().to_string();
    match rs.iter_mut().find(|r| r.role_id == id) {
        Some(r) => r.emoji = e,
        None => rs.push(MenuRole { role_id: id, emoji: e }),
    }
    menu_save_core(&inv, m, rs).await?;
    reply::send(ctx, reply::done(Tone::Members, "Role added to the menu", &[("Role", format!("<@&{id}>"))], Some("Run /rolemenu post to update the message."))).await
}

/// Remove a role from a menu.
#[poise::command(slash_command, guild_only, rename = "remove")]
async fn rolemenu_remove(
    ctx: Context<'_>,
    #[description = "Menu"]
    #[autocomplete = "menu_names"]
    menu: String,
    #[description = "Role"] role: serenity::Role,
) -> Result<(), Error> {
    let inv = Invoker::from_poise(ctx)?;
    let m = find_menu(&inv, &menu).await?;
    let id = role.id.get() as i64;
    let mut rs = store::menu_roles(&inv.data.db, m.id).await?;
    if rs.len() <= 1 {
        return refuse("A menu needs at least one role. Use /rolemenu delete to remove the whole menu.");
    }
    rs.retain(|r| r.role_id != id);
    menu_save_core(&inv, m, rs).await?;
    reply::send(ctx, reply::done(Tone::Members, "Role removed from the menu", &[("Role", format!("<@&{id}>"))], Some("Run /rolemenu post to update the message."))).await
}

/// Post the menu in its channel, or update its message.
#[poise::command(slash_command, guild_only, rename = "post")]
async fn rolemenu_post(
    ctx: Context<'_>,
    #[description = "Menu"]
    #[autocomplete = "menu_names"]
    menu: String,
) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    let inv = Invoker::from_poise(ctx)?;
    let m = find_menu(&inv, &menu).await?;
    reply::send(ctx, menu_post_core(&inv, m.id).await?).await
}

/// Delete a menu and its message.
#[poise::command(slash_command, guild_only, rename = "delete")]
async fn rolemenu_delete(
    ctx: Context<'_>,
    #[description = "Menu"]
    #[autocomplete = "menu_names"]
    menu: String,
) -> Result<(), Error> {
    let inv = Invoker::from_poise(ctx)?;
    let m = find_menu(&inv, &menu).await?;
    reply::send(ctx, menu_delete_core(&inv, m.id).await?).await
}

/// List the role menus.
#[poise::command(slash_command, guild_only, rename = "list")]
async fn rolemenu_list(ctx: Context<'_>) -> Result<(), Error> {
    let inv = Invoker::from_poise(ctx)?;
    require_manage_server(&inv).await?;
    reply::send(ctx, menus_view(&inv).await?).await
}

#[allow(clippy::too_many_arguments)]
fn new_response(kind: &str, trigger: String, text: String, matching: &str, embed: bool, title: Option<String>, reply_to: bool, delete_trigger: bool, cooldown: Option<i32>) -> Response {
    Response {
        id: 0,
        guild_id: 0,
        kind: kind.into(),
        trigger,
        matching: matching.into(),
        text,
        embed,
        title: title.unwrap_or_default(),
        colour: 0xbaa3ff,
        reply: reply_to,
        delete_trigger,
        cooldown_secs: cooldown.unwrap_or(5),
        channels: vec![],
        roles: vec![],
        enabled: true,
        uses: 0,
    }
}

/// A response with the defaults the panel uses: commands and auto responses reply to the message and wait 5 seconds; tags have no cooldown.
pub(crate) fn quick_response(kind: &str, trigger: &str, text: &str) -> Response {
    new_response(kind, trigger.trim().into(), text.replace("\\n", "\n"), "contains", false, None, kind != "tag", false, Some(if kind == "tag" { 0 } else { 5 }))
}

/// Panel add: replaces only the text of an existing response, keeping its dashboard settings.
pub(crate) async fn upsert_text(inv: &Invoker<'_>, kind: &str, trigger: &str, text: &str) -> Result<(), Error> {
    let mut r = quick_response(kind, trigger, text);
    if let Some(old) = store::response_by_trigger(&inv.data.db, gid(inv), kind, &normalize_trigger(trigger)).await? {
        r = Response { text: r.text, ..old };
    }
    response_save_core(inv, r).await.map(|_| ())
}

/// Add or replace: an existing response with the same kind and trigger is updated.
pub(crate) async fn upsert(inv: &Invoker<'_>, mut r: Response) -> Result<(), Error> {
    if let Some(old) = store::response_by_trigger(&inv.data.db, gid(inv), &r.kind, &normalize_trigger(&r.trigger)).await? {
        r.id = old.id;
        r.channels = old.channels;
        r.roles = old.roles;
    }
    response_save_core(inv, r).await.map(|_| ())
}

async fn remove_by_trigger(inv: &Invoker<'_>, kind: &str, trigger: &str) -> Result<(), Error> {
    match store::response_by_trigger(&inv.data.db, gid(inv), kind, &normalize_trigger(trigger)).await? {
        Some(r) => response_delete_core(inv, r.id).await,
        None => refuse("There is nothing with that trigger."),
    }
}

/// Custom commands, used with the prefix (default !).
#[poise::command(slash_command, guild_only, rename = "command", subcommands("command_add", "command_remove", "command_list", "command_prefix"), default_member_permissions = "MANAGE_GUILD")]
pub async fn command_root(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Add or replace a custom command.
#[allow(clippy::too_many_arguments)]
#[poise::command(slash_command, guild_only, rename = "add")]
async fn command_add(
    ctx: Context<'_>,
    #[description = "Name, used as the prefix + name"] name: String,
    #[description = "Reply ({user} {mention} {server} {channel} {args})"] reply: String,
    #[description = "Send as an embed"] embed: Option<bool>,
    #[description = "Embed title"] title: Option<String>,
    #[description = "Reply to the message (default on)"] reply_to: Option<bool>,
    #[description = "Delete the message that used it"] delete_message: Option<bool>,
    #[description = "Seconds between uses per channel (default 5)"] cooldown: Option<i32>,
) -> Result<(), Error> {
    let inv = Invoker::from_poise(ctx)?;
    upsert(&inv, new_response("command", name, reply.replace("\\n", "\n"), "contains", embed.unwrap_or(false), title, reply_to.unwrap_or(true), delete_message.unwrap_or(false), cooldown)).await?;
    reply::send(ctx, responses_view(&inv, "command").await?).await
}

/// Remove a custom command.
#[poise::command(slash_command, guild_only, rename = "remove")]
async fn command_remove(ctx: Context<'_>, #[description = "Name"] name: String) -> Result<(), Error> {
    let inv = Invoker::from_poise(ctx)?;
    remove_by_trigger(&inv, "command", &name).await?;
    reply::send(ctx, responses_view(&inv, "command").await?).await
}

/// List the custom commands.
#[poise::command(slash_command, guild_only, rename = "list")]
async fn command_list(ctx: Context<'_>) -> Result<(), Error> {
    let inv = Invoker::from_poise(ctx)?;
    require_manage_server(&inv).await?;
    reply::send(ctx, responses_view(&inv, "command").await?).await
}

/// Change the prefix custom commands use.
#[poise::command(slash_command, guild_only, rename = "prefix")]
async fn command_prefix(ctx: Context<'_>, #[description = "1 to 3 symbols, like ! or ?"] prefix: String) -> Result<(), Error> {
    reply::send(ctx, set_prefix_core(&Invoker::from_poise(ctx)?, prefix.trim()).await?).await
}

/// Replies sent when a message contains certain words.
#[poise::command(slash_command, guild_only, subcommands("autorespond_add", "autorespond_remove", "autorespond_list"), default_member_permissions = "MANAGE_GUILD")]
pub async fn autorespond(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Add or replace an auto response.
#[allow(clippy::too_many_arguments)]
#[poise::command(slash_command, guild_only, rename = "add")]
async fn autorespond_add(
    ctx: Context<'_>,
    #[description = "Words or phrase to react to"] trigger: String,
    #[description = "Reply ({user} {mention} {server} {channel})"] reply: String,
    #[description = "How the message must match (default: contains the words)"] matching: Option<MatchKind>,
    #[description = "Send as an embed"] embed: Option<bool>,
    #[description = "Embed title"] title: Option<String>,
    #[description = "Reply to the message (default on)"] reply_to: Option<bool>,
    #[description = "Seconds between replies per channel (default 5)"] cooldown: Option<i32>,
) -> Result<(), Error> {
    let inv = Invoker::from_poise(ctx)?;
    let m = matching.unwrap_or(MatchKind::Contains).token();
    upsert(&inv, new_response("keyword", trigger, reply.replace("\\n", "\n"), m, embed.unwrap_or(false), title, reply_to.unwrap_or(true), false, cooldown)).await?;
    reply::send(ctx, responses_view(&inv, "keyword").await?).await
}

/// Remove an auto response.
#[poise::command(slash_command, guild_only, rename = "remove")]
async fn autorespond_remove(ctx: Context<'_>, #[description = "Its trigger"] trigger: String) -> Result<(), Error> {
    let inv = Invoker::from_poise(ctx)?;
    remove_by_trigger(&inv, "keyword", &trigger).await?;
    reply::send(ctx, responses_view(&inv, "keyword").await?).await
}

/// List the auto responses.
#[poise::command(slash_command, guild_only, rename = "list")]
async fn autorespond_list(ctx: Context<'_>) -> Result<(), Error> {
    let inv = Invoker::from_poise(ctx)?;
    require_manage_server(&inv).await?;
    reply::send(ctx, responses_view(&inv, "keyword").await?).await
}

async fn tag_names(ctx: Context<'_>, partial: &str) -> serenity::CreateAutocompleteResponse {
    choices(match hooks::cached(ctx.data()).await {
        Some(c) => tag_matches(&c.responses, partial),
        None => vec![],
    })
}

/// Post a saved tag in this channel.
#[poise::command(slash_command, guild_only)]
pub async fn tag(
    ctx: Context<'_>,
    #[description = "Tag name"]
    #[autocomplete = "tag_names"]
    name: String,
) -> Result<(), Error> {
    let guild = ctx.guild_id().ok_or("guild only")?;
    let Some(r) = store::response_by_trigger(&ctx.data().db, guild.get() as i64, "tag", &normalize_trigger(&name)).await?.filter(|r| r.enabled) else {
        return reply::send(ctx, reply::refused("There is no tag with that name. /tags list shows them.", false)).await;
    };
    let roles: Vec<i64> = ctx.author_member().await.map(|m| m.roles.iter().map(|x| x.get() as i64).collect()).unwrap_or_default();
    if !logic::allowed(&r, ctx.channel_id().get() as i64, &roles) {
        return reply::send(ctx, reply::refused("That tag can't be used here or by you.", false)).await;
    }
    let vars = RVars {
        user: ctx.author().display_name().to_string(),
        mention: format!("<@{}>", ctx.author().id),
        server: ctx.serenity_context().cache.guild(guild).map_or_else(String::new, |g| g.name.to_string()),
        channel: format!("<#{}>", ctx.channel_id()),
        args: String::new(),
    };
    let mut out = poise::CreateReply::default().allowed_mentions(CreateAllowedMentions::new().users([ctx.author().id]));
    if r.embed {
        let mut e = CreateEmbed::new().colour(r.colour as u32).description(logic::cut(logic::fill(&r.text, &vars), 4096));
        if !r.title.is_empty() {
            e = e.title(logic::cut(logic::fill(&r.title, &vars), 256));
        }
        out = out.embed(e);
    } else {
        out = out.content(logic::cut(logic::fill(&r.text, &vars), 2000));
    }
    ctx.send(out).await?;
    store::bump_uses(&ctx.data().db, r.id).await?;
    Ok(())
}

/// Manage tags: saved snippets members post with /tag.
#[poise::command(slash_command, guild_only, rename = "tags", subcommands("tags_list", "tags_add", "tags_remove"))]
pub async fn tags(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// List the tags.
#[poise::command(slash_command, guild_only, rename = "list")]
async fn tags_list(ctx: Context<'_>) -> Result<(), Error> {
    reply::send(ctx, responses_view(&Invoker::from_poise(ctx)?, "tag").await?).await
}

/// Add or replace a tag.
#[poise::command(slash_command, guild_only, rename = "add", default_member_permissions = "MANAGE_GUILD")]
async fn tags_add(
    ctx: Context<'_>,
    #[description = "Name"] name: String,
    #[description = "Text ({user} {mention} {server} {channel})"] text: String,
    #[description = "Send as an embed"] embed: Option<bool>,
    #[description = "Embed title"] title: Option<String>,
) -> Result<(), Error> {
    let inv = Invoker::from_poise(ctx)?;
    upsert(&inv, new_response("tag", name, text.replace("\\n", "\n"), "contains", embed.unwrap_or(false), title, false, false, Some(0))).await?;
    reply::send(ctx, responses_view(&inv, "tag").await?).await
}

/// Remove a tag.
#[poise::command(slash_command, guild_only, rename = "remove", default_member_permissions = "MANAGE_GUILD")]
async fn tags_remove(
    ctx: Context<'_>,
    #[description = "Name"]
    #[autocomplete = "tag_names"]
    name: String,
) -> Result<(), Error> {
    let inv = Invoker::from_poise(ctx)?;
    remove_by_trigger(&inv, "tag", &name).await?;
    reply::send(ctx, responses_view(&inv, "tag").await?).await
}

/// Sticky notes: a message kept at the bottom of a channel.
#[poise::command(slash_command, guild_only, subcommands("sticky_set", "sticky_remove", "sticky_list"), default_member_permissions = "MANAGE_GUILD")]
pub async fn sticky(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Set the sticky note of a channel.
#[poise::command(slash_command, guild_only, rename = "set")]
async fn sticky_set(
    ctx: Context<'_>,
    #[description = "Channel"]
    #[channel_types("Text", "News")]
    channel: serenity::GuildChannel,
    #[description = "The note"] text: String,
    #[description = "Send as an embed"] embed: Option<bool>,
    #[description = "Embed title"] title: Option<String>,
) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, sticky_save_core(&Invoker::from_poise(ctx)?, channel.id.get() as i64, &text.replace("\\n", "\n"), embed.unwrap_or(false), &title.unwrap_or_default()).await?).await
}

/// Remove a channel's sticky note.
#[poise::command(slash_command, guild_only, rename = "remove")]
async fn sticky_remove(
    ctx: Context<'_>,
    #[description = "Channel"]
    #[channel_types("Text", "News")]
    channel: serenity::GuildChannel,
) -> Result<(), Error> {
    reply::send(ctx, sticky_delete_core(&Invoker::from_poise(ctx)?, channel.id.get() as i64).await?).await
}

/// List the sticky notes.
#[poise::command(slash_command, guild_only, rename = "list")]
async fn sticky_list(ctx: Context<'_>) -> Result<(), Error> {
    let inv = Invoker::from_poise(ctx)?;
    require_manage_server(&inv).await?;
    reply::send(ctx, stickies_view(&inv).await?).await
}

/// Post or edit embeds.
#[poise::command(slash_command, guild_only, subcommands("embed_send", "embed_edit"), default_member_permissions = "MANAGE_GUILD")]
pub async fn embed(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn input(
    title: Option<String>,
    description: Option<String>,
    colour: Option<String>,
    image: Option<String>,
    thumbnail: Option<String>,
    footer: Option<String>,
    author: Option<String>,
    button_label: Option<String>,
    button_url: Option<String>,
) -> EmbedInput {
    let t = |o: Option<String>| o.unwrap_or_default().trim().to_string();
    EmbedInput {
        title: t(title),
        description: description.unwrap_or_default().replace("\\n", "\n").trim().to_string(),
        colour: t(colour),
        image: t(image),
        thumbnail: t(thumbnail),
        footer: t(footer),
        author: t(author),
        button_label: t(button_label),
        button_url: t(button_url),
        ..Default::default()
    }
}

/// Post an embed in a channel.
#[allow(clippy::too_many_arguments)]
#[poise::command(slash_command, guild_only, rename = "send")]
async fn embed_send(
    ctx: Context<'_>,
    #[description = "Channel"]
    #[channel_types("Text", "News")]
    channel: serenity::GuildChannel,
    #[description = "Title"] title: Option<String>,
    #[description = "Description (\\n for a new line)"] description: Option<String>,
    #[description = "Colour, like #baa3ff"] colour: Option<String>,
    #[description = "Image link"] image: Option<String>,
    #[description = "Small image link"] thumbnail: Option<String>,
    #[description = "Footer"] footer: Option<String>,
    #[description = "Author line"] author: Option<String>,
    #[description = "Link button label"] button_label: Option<String>,
    #[description = "Link button URL"] button_url: Option<String>,
) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    let i = input(title, description, colour, image, thumbnail, footer, author, button_label, button_url);
    reply::send(ctx, embed_send_core(&Invoker::from_poise(ctx)?, channel.id.get() as i64, &i).await?).await
}

/// Edit an embed the bot posted.
#[allow(clippy::too_many_arguments)]
#[poise::command(slash_command, guild_only, rename = "edit")]
async fn embed_edit(
    ctx: Context<'_>,
    #[description = "Link to the message"] message_link: String,
    #[description = "Title"] title: Option<String>,
    #[description = "Description (\\n for a new line)"] description: Option<String>,
    #[description = "Colour, like #baa3ff"] colour: Option<String>,
    #[description = "Image link"] image: Option<String>,
    #[description = "Small image link"] thumbnail: Option<String>,
    #[description = "Footer"] footer: Option<String>,
    #[description = "Author line"] author: Option<String>,
    #[description = "Link button label"] button_label: Option<String>,
    #[description = "Link button URL"] button_url: Option<String>,
) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    let i = input(title, description, colour, image, thumbnail, footer, author, button_label, button_url);
    reply::send(ctx, embed_edit_core(&Invoker::from_poise(ctx)?, &message_link, &i).await?).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resp(trigger: &str, enabled: bool, kind: &str) -> Response {
        let mut r = new_response(kind, trigger.into(), "x".into(), "contains", false, None, false, false, None);
        r.enabled = enabled;
        r
    }

    #[test]
    fn tag_autocomplete_filters() {
        let rs = vec![resp("faq", true, "tag"), resp("fair", true, "tag"), resp("rules", true, "tag"), resp("faq-old", false, "tag"), resp("fab", true, "command")];
        assert_eq!(tag_matches(&rs, "fa"), vec!["faq", "fair"]);
        assert_eq!(tag_matches(&rs, "RUL"), vec!["rules"]);
        assert!(tag_matches(&rs, "zzz").is_empty());
    }

    #[test]
    fn triggers_and_prefixes() {
        assert_eq!(normalize_trigger("  Rules "), "rules");
        assert!(prefix_valid("!") && prefix_valid("?!") && prefix_valid("$$$"));
        assert!(!prefix_valid("") && !prefix_valid("ab") && !prefix_valid("!!!!") && !prefix_valid("a") && !prefix_valid("1") && !prefix_valid("! "));
        assert_eq!(colour_value("").unwrap(), 0xbaa3ff);
        assert!(colour_value("zzz").is_err());
        assert_eq!(colour_text(0xbaa3ff), "#baa3ff");
    }
}
