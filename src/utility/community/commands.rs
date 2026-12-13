//! Cores for suggestions, forms, tickets, lists and AFK (shared by slash commands, the panel and the dashboard), plus the slash commands.

use super::hooks;
use super::logic::{self, MAX_FORMS, MAX_ITEMS, MAX_LISTS, MAX_UNDECIDED};
use super::store::{self, Form, MemberList, Suggestion};
use crate::invoker::Invoker;
use crate::moderation::perms::require_manage_server;
use crate::reply::{self, Tone};
use crate::utility::roles::logic::cut;
use crate::{Context, Error, UserError};
use poise::serenity_prelude::{self as serenity, ChannelId, CreateAllowedMentions, CreateEmbed, CreateMessage, PermissionOverwrite, PermissionOverwriteType, Permissions, UserId};

fn gid(inv: &Invoker<'_>) -> i64 {
    inv.guild_id.get() as i64
}

fn refuse<T>(m: &str) -> Result<T, Error> {
    Err(UserError(m.into()).into())
}

fn norm(name: &str) -> String {
    name.trim().to_lowercase()
}

// ---- Suggestions ----

/// Staff: switch suggestions on or off and pick the channel.
pub async fn suggestions_set_core(inv: &Invoker<'_>, enabled: Option<bool>, channel: Option<i64>) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let mut s = store::settings(&inv.data.db, gid(inv)).await?;
    if let Some(e) = enabled {
        s.suggestions_enabled = e;
    }
    if let Some(c) = channel {
        s.suggestions_channel = Some(c);
    }
    if s.suggestions_enabled && s.suggestions_channel.is_none() {
        return refuse("Pick a channel for suggestions first.");
    }
    store::save_settings(&inv.data.db, &s, &inv.by()).await?;
    suggestions_view(inv).await
}

pub async fn suggestions_view(inv: &Invoker<'_>) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let s = store::settings(&inv.data.db, gid(inv)).await?;
    let recent = store::recent_suggestions(&inv.data.db, gid(inv), 8).await?;
    let lines: Vec<String> = recent.iter().map(|r| format!("`#{}` {} — {}", r.id, cut(r.text.clone(), 60), r.status)).collect();
    let e = reply::done(Tone::Config, "Suggestions", &[("State", if s.suggestions_enabled { "On".into() } else { "Off".into() }), ("Channel", s.suggestions_channel.map_or("Not set".into(), |c| format!("<#{c}>")))], Some("Staff decide with /suggestion approve, deny or consider."));
    Ok(if lines.is_empty() { e } else { e.field("Latest", lines.join("\n"), false) })
}

pub async fn suggest_core(inv: &Invoker<'_>, text: &str) -> Result<CreateEmbed, Error> {
    logic::validate_suggestion(text)?;
    let s = store::settings(&inv.data.db, gid(inv)).await?;
    let Some(channel) = s.suggestions_channel.filter(|_| s.suggestions_enabled) else { return refuse("Suggestions aren't open right now.") };
    let user = inv.user.id.get() as i64;
    let Some(id) = store::create_suggestion_limited(&inv.data.db, gid(inv), channel, user, text.trim(), MAX_UNDECIDED).await? else {
        return refuse("You have 5 suggestions waiting for a decision. Wait for staff to decide on one first.");
    };
    let sug = store::get_suggestion(&inv.data.db, id).await?.expect("just created");
    let msg = CreateMessage::new().embed(logic::suggestion_embed(&sug, &inv.user.name, None)).components(logic::suggestion_components(&sug, 0, 0)).allowed_mentions(CreateAllowedMentions::new());
    match ChannelId::new(channel as u64).send_message(&inv.ctx.http, msg).await {
        Ok(m) => store::set_suggestion_message(&inv.data.db, id, m.id.get() as i64).await?,
        Err(e) => {
            store::delete_suggestion(&inv.data.db, id).await?;
            tracing::warn!("community: posting suggestion failed: {e}");
            return refuse("I couldn't post in the suggestions channel. Tell staff to check my permissions there.");
        }
    }
    Ok(reply::done(Tone::Panel, "Suggestion posted", &[("Number", format!("`#{id}`")), ("Channel", format!("<#{channel}>"))], Some("Members vote with the buttons. You'll get a message when staff decide.")))
}

pub async fn suggestion_decide_core(inv: &Invoker<'_>, number: i64, verb: &str, reason: &str) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let Some(status) = logic::status_for(verb) else { return refuse("Decide with approve, deny or consider.") };
    if reason.chars().count() > 500 {
        return refuse("The reason is at most 500 characters.");
    }
    let Some(s) = store::decide_suggestion(&inv.data.db, gid(inv), number, status, reason.trim(), inv.user.id.get() as i64).await? else {
        return refuse("There is no open suggestion with that number (decided ones can't be changed).");
    };
    hooks::refresh_suggestion(inv.ctx, inv.data, &s).await;
    notify_author(inv, &s).await;
    Ok(reply::done(Tone::Config, "Suggestion updated", &[("Number", format!("`#{}`", s.id)), ("Status", s.status.clone())], None))
}

async fn notify_author(inv: &Invoker<'_>, s: &Suggestion) {
    let Ok(dm) = UserId::new(s.user_id as u64).create_dm_channel(&inv.ctx.http).await else { return };
    let e = reply::done(Tone::Panel, &format!("Your suggestion #{} is {}", s.id, s.status), &[("Suggestion", cut(s.text.clone(), 300)), ("Reason", if s.reason.is_empty() { "—".into() } else { s.reason.clone() })], None);
    let _ = dm.send_message(&inv.ctx.http, CreateMessage::new().embed(e)).await;
}

// ---- Forms ----

#[allow(clippy::too_many_arguments)]
pub async fn form_save_core(inv: &Invoker<'_>, id: i64, name: &str, title: &str, questions: &str, channel: i64, once: bool, enabled: bool) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let name = norm(name);
    logic::validate_form(&name, title)?;
    let (qs, long) = logic::parse_questions(questions)?;
    let all = store::forms(&inv.data.db, gid(inv)).await?;
    let old = if id != 0 { all.iter().find(|f| f.id == id) } else { all.iter().find(|f| f.name == name) };
    if id != 0 && old.is_none() {
        return refuse("That form no longer exists.");
    }
    if old.is_none() && all.len() >= MAX_FORMS {
        return refuse("At most 10 forms. Remove one first.");
    }
    if all.iter().any(|f| f.name == name && Some(f.id) != old.map(|o| o.id)) {
        return refuse("Another form already has that name.");
    }
    let f = Form { id: old.map_or(0, |o| o.id), guild_id: gid(inv), name: name.clone(), title: title.trim().to_string(), questions: qs, long_answer: long, channel_id: channel, once, enabled };
    store::save_form(&inv.data.db, &f, &inv.by()).await?;
    Ok(reply::done(Tone::Config, if old.is_some() { "Form updated" } else { "Form added" }, &[("Name", format!("`{name}`")), ("Questions", f.questions.len().to_string()), ("Answers go to", format!("<#{channel}>"))], Some("Post it with /form post, or members use /form fill.")))
}

pub async fn form_delete_core(inv: &Invoker<'_>, name: &str) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let Some(f) = store::form_by_name(&inv.data.db, gid(inv), &norm(name)).await? else { return refuse("There is no form with that name.") };
    store::delete_form(&inv.data.db, gid(inv), f.id, &inv.by()).await?;
    Ok(reply::done(Tone::Config, "Form removed", &[("Name", format!("`{}`", f.name))], Some("Its stored answers are gone too.")))
}

pub async fn forms_view(inv: &Invoker<'_>) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let list = store::forms(&inv.data.db, gid(inv)).await?;
    let mut lines = vec![];
    for f in &list {
        lines.push(format!("`{}` — {} question{}, {} answer{} → <#{}>{}", f.name, f.questions.len(), if f.questions.len() == 1 { "" } else { "s" }, store::response_count(&inv.data.db, f.id).await?, if store::response_count(&inv.data.db, f.id).await? == 1 { "" } else { "s" }, f.channel_id, if f.enabled { "" } else { " (off)" }));
    }
    let intro = lines.is_empty().then_some("No forms yet. Add one with /form create.");
    Ok(reply::list(Tone::Config, "Forms", intro, &[(&format!("{} of {MAX_FORMS}", list.len()), lines)]))
}

pub async fn form_post_core(inv: &Invoker<'_>, name: &str, channel: i64) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let Some(f) = store::form_by_name(&inv.data.db, gid(inv), &norm(name)).await? else { return refuse("There is no form with that name.") };
    let (e, rows) = logic::form_post(&f);
    if let Err(err) = ChannelId::new(channel as u64).send_message(&inv.ctx.http, CreateMessage::new().embed(e).components(rows)).await {
        tracing::warn!("community: posting the form failed: {err}");
        return refuse("I couldn't post in that channel. Check my permissions there.");
    }
    Ok(reply::done(Tone::Config, "Form posted", &[("Form", format!("`{}`", f.name)), ("Channel", format!("<#{channel}>"))], None))
}

/// For `/form fill`: a private message with the form's button (a slash command can't open a pop-up itself).
pub async fn form_fill_view(inv: &Invoker<'_>, name: &str) -> Result<(CreateEmbed, Vec<serenity::CreateActionRow>), Error> {
    let Some(f) = store::form_by_name(&inv.data.db, gid(inv), &norm(name)).await?.filter(|f| f.enabled) else { return refuse("There is no open form with that name.") };
    Ok(logic::form_post(&f))
}

pub async fn form_responses_view(inv: &Invoker<'_>, name: &str) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let Some(f) = store::form_by_name(&inv.data.db, gid(inv), &norm(name)).await? else { return refuse("There is no form with that name.") };
    let rows = store::responses(&inv.data.db, f.id, 5).await?;
    let lines: Vec<String> = rows.iter().map(|r| format!("<@{}> <t:{}:R> — {}", r.user_id, r.created_at.timestamp(), cut(r.answers.join(" / "), 120))).collect();
    let total = store::response_count(&inv.data.db, f.id).await?;
    let intro = lines.is_empty().then_some("No answers yet.");
    Ok(reply::list(Tone::Config, &format!("Answers: {}", f.name), intro, &[(&format!("Latest 5 of {total}"), lines)]))
}

// ---- Tickets ----

#[allow(clippy::too_many_arguments)]
pub async fn tickets_set_core(inv: &Invoker<'_>, enabled: Option<bool>, category: Option<i64>, log_channel: Option<i64>, staff_roles: Option<Vec<i64>>, max_open: Option<i32>) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let mut s = store::settings(&inv.data.db, gid(inv)).await?;
    if let Some(e) = enabled {
        s.tickets_enabled = e;
    }
    if let Some(c) = category {
        s.tickets_category = Some(c);
    }
    if let Some(l) = log_channel {
        s.tickets_log_channel = Some(l);
    }
    if let Some(r) = staff_roles {
        // @everyone would show every ticket to everyone; managed (bot/integration) roles can't be members' staff roles.
        let managed: Vec<i64> = inv.ctx.cache.guild(inv.guild_id).map_or(vec![], |g| g.roles.values().filter(|x| x.managed).map(|x| x.id.get() as i64).collect());
        if r.iter().any(|x| *x == gid(inv) || managed.contains(x)) {
            return refuse("@everyone and bot roles can't be ticket staff roles.");
        }
        s.tickets_staff_roles = r;
    }
    if let Some(m) = max_open {
        if !(1..=5).contains(&m) {
            return refuse("Open tickets per member is 1 to 5.");
        }
        s.tickets_max_open = m;
    }
    if s.tickets_enabled && s.tickets_category.is_none() {
        return refuse("Pick a category for ticket channels first.");
    }
    store::save_settings(&inv.data.db, &s, &inv.by()).await?;
    tickets_view(inv).await
}

pub async fn tickets_view(inv: &Invoker<'_>) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let s = store::settings(&inv.data.db, gid(inv)).await?;
    let open = store::open_tickets(&inv.data.db, gid(inv)).await?;
    let e = reply::done(
        Tone::Config,
        "Tickets",
        &[
            ("State", if s.tickets_enabled { "On".into() } else { "Off".into() }),
            ("Category", s.tickets_category.map_or("Not set".into(), |c| format!("<#{c}>"))),
            ("Log channel", s.tickets_log_channel.map_or("None".into(), |c| format!("<#{c}>"))),
            ("Staff roles", if s.tickets_staff_roles.is_empty() { "None".into() } else { s.tickets_staff_roles.iter().map(|r| format!("<@&{r}>")).collect::<Vec<_>>().join(" ") }),
            ("Per member", format!("{} open at a time", s.tickets_max_open)),
        ],
        Some("Post the panel with /ticket panel."),
    );
    let lines: Vec<String> = open.iter().take(10).map(|t| format!("`#{}` <#{}> — {}", t.id, t.channel_id.unwrap_or(0), cut(t.subject.clone(), 60))).collect();
    let e = if lines.is_empty() { e } else { e.field(format!("Open ({})", open.len()), lines.join("\n"), false) };
    Ok(if s.tickets_staff_roles.is_empty() { e.field("Heads up", "No staff roles are set, so only the member and administrators can see tickets. Pick the staff roles on the dashboard or with /ticket setup.", false) } else { e })
}

pub async fn ticket_panel_core(inv: &Invoker<'_>, channel: i64) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let s = store::settings(&inv.data.db, gid(inv)).await?;
    if s.tickets_category.is_none() {
        return refuse("Pick a category for ticket channels first (/ticket setup).");
    }
    let (e, rows) = logic::ticket_panel();
    if let Err(err) = ChannelId::new(channel as u64).send_message(&inv.ctx.http, CreateMessage::new().embed(e).components(rows)).await {
        tracing::warn!("community: posting the ticket panel failed: {err}");
        return refuse("I couldn't post in that channel. Check my permissions there.");
    }
    Ok(reply::done(Tone::Config, "Ticket panel posted", &[("Channel", format!("<#{channel}>"))], None))
}

/// Everything a ticket command needs: the open ticket of this channel and whether this member may manage it.
async fn ticket_here(inv: &Invoker<'_>, channel: i64) -> Result<(store::Ticket, bool), Error> {
    let Some(t) = store::ticket_by_channel(&inv.data.db, channel).await? else { return refuse("This isn't an open ticket channel.") };
    let s = store::settings(&inv.data.db, gid(inv)).await?;
    let m = inv.guild_id.member(inv.ctx, inv.user.id).await?;
    let staff = m.roles.iter().any(|r| s.tickets_staff_roles.contains(&(r.get() as i64))) || require_manage_server(inv).await.is_ok();
    Ok((t, staff))
}

pub async fn ticket_close_core(inv: &Invoker<'_>, channel: i64, reason: &str) -> Result<CreateEmbed, Error> {
    let (t, staff) = ticket_here(inv, channel).await?;
    if !staff && t.user_id != inv.user.id.get() as i64 {
        return refuse("Only the ticket's owner or staff can close it.");
    }
    if !hooks::close_ticket_flow(inv.ctx, inv.data, &t, inv.user.id, reason.trim()).await? {
        return refuse("This ticket is already closed.");
    }
    Ok(reply::done(Tone::Panel, "Closing the ticket", &[], None))
}

pub async fn ticket_member_core(inv: &Invoker<'_>, channel: i64, user: UserId, add: bool) -> Result<CreateEmbed, Error> {
    let (t, staff) = ticket_here(inv, channel).await?;
    if !staff {
        return refuse("Only staff can add or remove people.");
    }
    if user.get() as i64 == t.user_id {
        return refuse("That's the person who opened the ticket.");
    }
    if user == inv.ctx.cache.current_user().id {
        return refuse("I need access to this channel to close it.");
    }
    let ch = ChannelId::new(channel as u64);
    if add {
        let see = Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES | Permissions::READ_MESSAGE_HISTORY | Permissions::ATTACH_FILES | Permissions::EMBED_LINKS;
        ch.create_permission(&inv.ctx.http, PermissionOverwrite { allow: see, deny: Permissions::empty(), kind: PermissionOverwriteType::Member(user) }).await?;
    } else {
        ch.delete_permission(&inv.ctx.http, PermissionOverwriteType::Member(user)).await?;
    }
    Ok(reply::done(Tone::Panel, if add { "Added to the ticket" } else { "Removed from the ticket" }, &[("Member", format!("<@{}>", user.get()))], None))
}

// ---- Lists ----

pub async fn list_create_core(inv: &Invoker<'_>, name: &str, open: bool) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let name = norm(name);
    if !crate::utility::roles::logic::valid_name(&name) {
        return refuse("Names use lowercase letters, digits, - and _ (up to 32).");
    }
    let all = store::lists(&inv.data.db, gid(inv)).await?;
    if !all.iter().any(|l| l.name == name) && all.len() >= MAX_LISTS {
        return refuse("At most 20 lists. Delete one first.");
    }
    store::save_list(&inv.data.db, &MemberList { id: 0, guild_id: gid(inv), name: name.clone(), open, created_by: inv.user.id.get() as i64 }, &inv.by()).await?;
    Ok(reply::done(Tone::Panel, "List saved", &[("Name", format!("`{name}`")), ("Who edits", if open { "Anyone".into() } else { "Staff".into() })], None))
}

pub async fn list_delete_core(inv: &Invoker<'_>, name: &str) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    if !store::delete_list(&inv.data.db, gid(inv), &norm(name), &inv.by()).await? {
        return refuse("There is no list with that name.");
    }
    Ok(reply::done(Tone::Panel, "List deleted", &[("Name", format!("`{}`", norm(name)))], None))
}

async fn editable_list(inv: &Invoker<'_>, name: &str) -> Result<MemberList, Error> {
    let Some(l) = store::list_by_name(&inv.data.db, gid(inv), &norm(name)).await? else { return refuse("There is no list with that name.") };
    if !l.open {
        require_manage_server(inv).await.map_err(|_| UserError("Only staff can change this list.".into()))?;
    }
    Ok(l)
}

pub async fn list_show_core(inv: &Invoker<'_>, name: &str) -> Result<CreateEmbed, Error> {
    let Some(l) = store::list_by_name(&inv.data.db, gid(inv), &norm(name)).await? else { return refuse("There is no list with that name.") };
    Ok(logic::list_embed(&l, &store::items(&inv.data.db, l.id).await?))
}

pub async fn list_add_core(inv: &Invoker<'_>, name: &str, text: &str) -> Result<CreateEmbed, Error> {
    logic::validate_item(text)?;
    let l = editable_list(inv, name).await?;
    if store::add_item(&inv.data.db, l.id, text.trim(), inv.user.id.get() as i64, MAX_ITEMS).await?.is_none() {
        return refuse("A list holds at most 50 items.");
    }
    list_show_core(inv, &l.name).await
}

/// Marks item `number` done (or not done).
pub async fn list_done_core(inv: &Invoker<'_>, name: &str, number: i64, done: bool) -> Result<CreateEmbed, Error> {
    let l = editable_list(inv, name).await?;
    let items = store::items(&inv.data.db, l.id).await?;
    let Some(it) = logic::item_by_number(&items, number) else { return refuse("There is no item with that number.") };
    store::set_item_done(&inv.data.db, it.id, done).await?;
    list_show_core(inv, &l.name).await
}

pub async fn list_remove_item_core(inv: &Invoker<'_>, name: &str, number: i64) -> Result<CreateEmbed, Error> {
    let l = editable_list(inv, name).await?;
    let items = store::items(&inv.data.db, l.id).await?;
    let Some(it) = logic::item_by_number(&items, number) else { return refuse("There is no item with that number.") };
    store::remove_item(&inv.data.db, it.id).await?;
    list_show_core(inv, &l.name).await
}

pub async fn lists_view(inv: &Invoker<'_>) -> Result<CreateEmbed, Error> {
    let all = store::lists(&inv.data.db, gid(inv)).await?;
    let mut lines = vec![];
    for l in &all {
        let it = store::items(&inv.data.db, l.id).await?;
        lines.push(format!("`{}` — {} item{}, {} done{}", l.name, it.len(), if it.len() == 1 { "" } else { "s" }, it.iter().filter(|i| i.done).count(), if l.open { "" } else { " (staff edit)" }));
    }
    let intro = lines.is_empty().then_some("No lists yet. Staff create them with /list create.");
    Ok(reply::list(Tone::Panel, "Lists", intro, &[(&format!("{} of {MAX_LISTS}", all.len()), lines)]))
}

// ---- AFK ----

pub async fn afk_set_core(inv: &Invoker<'_>, reason: &str) -> Result<CreateEmbed, Error> {
    let s = store::settings(&inv.data.db, gid(inv)).await?;
    if !s.afk_enabled {
        return refuse("AFK is turned off on this server.");
    }
    let r = logic::clean_reason(reason);
    store::set_afk(&inv.data.db, gid(inv), inv.user.id.get() as i64, &r).await?;
    hooks::invalidate_afk().await;
    Ok(reply::done(Tone::Panel, "You're AFK", &[("Reason", if r.is_empty() { "—".into() } else { r })], Some("It clears when you next post. Mentions of you get an \"away\" reply.")))
}

pub async fn afk_clear_core(inv: &Invoker<'_>) -> Result<CreateEmbed, Error> {
    if store::clear_afk(&inv.data.db, gid(inv), inv.user.id.get() as i64).await?.is_none() {
        return refuse("You weren't AFK.");
    }
    hooks::invalidate_afk().await;
    Ok(reply::done(Tone::Panel, "Welcome back", &[], Some("Your AFK is cleared.")))
}

pub async fn afk_enabled_core(inv: &Invoker<'_>, enabled: bool) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let mut s = store::settings(&inv.data.db, gid(inv)).await?;
    s.afk_enabled = enabled;
    store::save_settings(&inv.data.db, &s, &inv.by()).await?;
    hooks::invalidate_afk().await;
    Ok(reply::done(Tone::Config, if enabled { "AFK on" } else { "AFK off" }, &[], None))
}

// ---- Slash commands ----

fn choices(names: Vec<String>) -> serenity::CreateAutocompleteResponse {
    serenity::CreateAutocompleteResponse::new().set_choices(names.into_iter().map(|n| serenity::AutocompleteChoice::new(n.clone(), n)).collect())
}

async fn form_names(ctx: Context<'_>, partial: &str) -> serenity::CreateAutocompleteResponse {
    let g = ctx.guild_id().map_or(0, |g| g.get() as i64);
    let p = partial.to_lowercase();
    choices(store::forms(&ctx.data().db, g).await.unwrap_or_default().into_iter().filter(|f| f.name.contains(&p)).map(|f| f.name).take(25).collect())
}

async fn list_names(ctx: Context<'_>, partial: &str) -> serenity::CreateAutocompleteResponse {
    let g = ctx.guild_id().map_or(0, |g| g.get() as i64);
    let p = partial.to_lowercase();
    choices(store::lists(&ctx.data().db, g).await.unwrap_or_default().into_iter().filter(|l| l.name.contains(&p)).map(|l| l.name).take(25).collect())
}

fn here(ctx: Context<'_>) -> i64 {
    ctx.channel_id().get() as i64
}

/// Make a suggestion for the server.
#[poise::command(slash_command, guild_only)]
pub async fn suggest(ctx: Context<'_>, #[description = "Your suggestion"] text: String) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, suggest_core(&Invoker::from_poise(ctx)?, &text.replace("\\n", "\n")).await?).await
}

/// Staff: decide on suggestions and set them up.
#[poise::command(slash_command, guild_only, subcommands("sug_approve", "sug_deny", "sug_consider", "sug_setup", "sug_list"), default_member_permissions = "MANAGE_GUILD", rename = "suggestion")]
pub async fn suggestion(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Approve a suggestion.
#[poise::command(slash_command, guild_only, rename = "approve")]
async fn sug_approve(ctx: Context<'_>, #[description = "Suggestion number"] number: i64, #[description = "Reason"] reason: Option<String>) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, suggestion_decide_core(&Invoker::from_poise(ctx)?, number, "approve", &reason.unwrap_or_default()).await?).await
}

/// Deny a suggestion.
#[poise::command(slash_command, guild_only, rename = "deny")]
async fn sug_deny(ctx: Context<'_>, #[description = "Suggestion number"] number: i64, #[description = "Reason"] reason: Option<String>) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, suggestion_decide_core(&Invoker::from_poise(ctx)?, number, "deny", &reason.unwrap_or_default()).await?).await
}

/// Mark a suggestion as under consideration.
#[poise::command(slash_command, guild_only, rename = "consider")]
async fn sug_consider(ctx: Context<'_>, #[description = "Suggestion number"] number: i64, #[description = "Reason"] reason: Option<String>) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, suggestion_decide_core(&Invoker::from_poise(ctx)?, number, "consider", &reason.unwrap_or_default()).await?).await
}

/// Turn suggestions on or off and pick their channel.
#[poise::command(slash_command, guild_only, rename = "setup")]
async fn sug_setup(
    ctx: Context<'_>,
    #[description = "Turn suggestions on or off"] enabled: Option<bool>,
    #[description = "Channel the suggestions go to"]
    #[channel_types("Text", "News")]
    channel: Option<serenity::GuildChannel>,
) -> Result<(), Error> {
    reply::send(ctx, suggestions_set_core(&Invoker::from_poise(ctx)?, enabled, channel.map(|c| c.id.get() as i64)).await?).await
}

/// Show the settings and the latest suggestions.
#[poise::command(slash_command, guild_only, rename = "list")]
async fn sug_list(ctx: Context<'_>) -> Result<(), Error> {
    reply::send(ctx, suggestions_view(&Invoker::from_poise(ctx)?).await?).await
}

/// Forms members fill in.
#[poise::command(slash_command, guild_only, subcommands("form_create", "form_remove", "form_list", "form_post", "form_fill", "form_responses"), rename = "form")]
pub async fn form(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Staff: create or replace a form.
#[poise::command(slash_command, guild_only, rename = "create", default_member_permissions = "MANAGE_GUILD")]
#[allow(clippy::too_many_arguments)]
async fn form_create(
    ctx: Context<'_>,
    #[description = "Name (lowercase letters, digits, - and _)"] name: String,
    #[description = "Title (up to 45 characters)"] title: String,
    #[description = "Questions separated by | (up to 5; start one with ? for a long answer)"] questions: String,
    #[description = "Channel the answers go to"]
    #[channel_types("Text", "News")]
    channel: serenity::GuildChannel,
    #[description = "One answer per member"] once: Option<bool>,
) -> Result<(), Error> {
    reply::send(ctx, form_save_core(&Invoker::from_poise(ctx)?, 0, &name, &title, &questions.replace('|', "\n"), channel.id.get() as i64, once.unwrap_or(false), true).await?).await
}

/// Staff: remove a form and its answers.
#[poise::command(slash_command, guild_only, rename = "remove", default_member_permissions = "MANAGE_GUILD")]
async fn form_remove(ctx: Context<'_>, #[description = "Form"] #[autocomplete = "form_names"] name: String) -> Result<(), Error> {
    reply::send(ctx, form_delete_core(&Invoker::from_poise(ctx)?, &name).await?).await
}

/// Staff: list the forms.
#[poise::command(slash_command, guild_only, rename = "list", default_member_permissions = "MANAGE_GUILD")]
async fn form_list(ctx: Context<'_>) -> Result<(), Error> {
    reply::send(ctx, forms_view(&Invoker::from_poise(ctx)?).await?).await
}

/// Staff: post a form's button in a channel.
#[poise::command(slash_command, guild_only, rename = "post", default_member_permissions = "MANAGE_GUILD")]
async fn form_post(
    ctx: Context<'_>,
    #[description = "Form"] #[autocomplete = "form_names"] name: String,
    #[description = "Channel (default: here)"]
    #[channel_types("Text", "News")]
    channel: Option<serenity::GuildChannel>,
) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, form_post_core(&Invoker::from_poise(ctx)?, &name, channel.map_or(here(ctx), |c| c.id.get() as i64)).await?).await
}

/// Fill in a form.
#[poise::command(slash_command, guild_only, rename = "fill")]
async fn form_fill(ctx: Context<'_>, #[description = "Form"] #[autocomplete = "form_names"] name: String) -> Result<(), Error> {
    let (e, rows) = form_fill_view(&Invoker::from_poise(ctx)?, &name).await?;
    ctx.send(poise::CreateReply::default().embed(e).components(rows).ephemeral(true)).await?;
    Ok(())
}

/// Staff: the latest answers of a form.
#[poise::command(slash_command, guild_only, rename = "responses", default_member_permissions = "MANAGE_GUILD")]
async fn form_responses(ctx: Context<'_>, #[description = "Form"] #[autocomplete = "form_names"] name: String) -> Result<(), Error> {
    reply::send(ctx, form_responses_view(&Invoker::from_poise(ctx)?, &name).await?).await
}

/// Support tickets.
#[poise::command(slash_command, guild_only, subcommands("ticket_panel", "ticket_setup", "ticket_close", "ticket_add", "ticket_remove", "ticket_list"), rename = "ticket")]
pub async fn ticket(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Staff: post the "Open a ticket" panel.
#[poise::command(slash_command, guild_only, rename = "panel", default_member_permissions = "MANAGE_GUILD")]
async fn ticket_panel(
    ctx: Context<'_>,
    #[description = "Channel (default: here)"]
    #[channel_types("Text", "News")]
    channel: Option<serenity::GuildChannel>,
) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, ticket_panel_core(&Invoker::from_poise(ctx)?, channel.map_or(here(ctx), |c| c.id.get() as i64)).await?).await
}

/// Staff: ticket settings.
#[poise::command(slash_command, guild_only, rename = "setup", default_member_permissions = "MANAGE_GUILD")]
async fn ticket_setup(
    ctx: Context<'_>,
    #[description = "Turn tickets on or off"] enabled: Option<bool>,
    #[description = "Category for ticket channels"]
    #[channel_types("Category")]
    category: Option<serenity::GuildChannel>,
    #[description = "Channel for transcripts"]
    #[channel_types("Text", "News")]
    log_channel: Option<serenity::GuildChannel>,
    #[description = "A role that sees tickets (replaces the list)"] staff_role: Option<serenity::Role>,
    #[description = "Open tickets per member (1 to 5)"] per_member: Option<i32>,
) -> Result<(), Error> {
    reply::send(
        ctx,
        tickets_set_core(&Invoker::from_poise(ctx)?, enabled, category.map(|c| c.id.get() as i64), log_channel.map(|c| c.id.get() as i64), staff_role.map(|r| vec![r.id.get() as i64]), per_member).await?,
    )
    .await
}

/// Close this ticket.
#[poise::command(slash_command, guild_only, rename = "close")]
async fn ticket_close(ctx: Context<'_>, #[description = "Reason"] reason: Option<String>) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, ticket_close_core(&Invoker::from_poise(ctx)?, here(ctx), &reason.unwrap_or_default()).await?).await
}

/// Staff: add a member to this ticket.
#[poise::command(slash_command, guild_only, rename = "add")]
async fn ticket_add(ctx: Context<'_>, #[description = "Member"] member: serenity::User) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, ticket_member_core(&Invoker::from_poise(ctx)?, here(ctx), member.id, true).await?).await
}

/// Staff: remove a member from this ticket.
#[poise::command(slash_command, guild_only, rename = "remove")]
async fn ticket_remove(ctx: Context<'_>, #[description = "Member"] member: serenity::User) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, ticket_member_core(&Invoker::from_poise(ctx)?, here(ctx), member.id, false).await?).await
}

/// Staff: settings and open tickets.
#[poise::command(slash_command, guild_only, rename = "list", default_member_permissions = "MANAGE_GUILD")]
async fn ticket_list(ctx: Context<'_>) -> Result<(), Error> {
    reply::send(ctx, tickets_view(&Invoker::from_poise(ctx)?).await?).await
}

/// Shared lists.
#[poise::command(slash_command, guild_only, subcommands("l_create", "l_add", "l_done", "l_undo", "l_remove_item", "l_show", "l_all", "l_delete"), rename = "list")]
pub async fn list_root(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Staff: create a list (or change who may edit it).
#[poise::command(slash_command, guild_only, rename = "create", default_member_permissions = "MANAGE_GUILD")]
async fn l_create(ctx: Context<'_>, #[description = "Name (lowercase letters, digits, - and _)"] name: String, #[description = "Anyone can edit (default yes)"] anyone_can_edit: Option<bool>) -> Result<(), Error> {
    reply::send(ctx, list_create_core(&Invoker::from_poise(ctx)?, &name, anyone_can_edit.unwrap_or(true)).await?).await
}

/// Add an item to a list.
#[poise::command(slash_command, guild_only, rename = "add")]
async fn l_add(ctx: Context<'_>, #[description = "List"] #[autocomplete = "list_names"] name: String, #[description = "The item"] item: String) -> Result<(), Error> {
    reply::send(ctx, list_add_core(&Invoker::from_poise(ctx)?, &name, &item).await?).await
}

/// Tick an item off.
#[poise::command(slash_command, guild_only, rename = "done")]
async fn l_done(ctx: Context<'_>, #[description = "List"] #[autocomplete = "list_names"] name: String, #[description = "Item number"] number: i64) -> Result<(), Error> {
    reply::send(ctx, list_done_core(&Invoker::from_poise(ctx)?, &name, number, true).await?).await
}

/// Untick an item.
#[poise::command(slash_command, guild_only, rename = "undo")]
async fn l_undo(ctx: Context<'_>, #[description = "List"] #[autocomplete = "list_names"] name: String, #[description = "Item number"] number: i64) -> Result<(), Error> {
    reply::send(ctx, list_done_core(&Invoker::from_poise(ctx)?, &name, number, false).await?).await
}

/// Remove an item from a list.
#[poise::command(slash_command, guild_only, rename = "remove-item")]
async fn l_remove_item(ctx: Context<'_>, #[description = "List"] #[autocomplete = "list_names"] name: String, #[description = "Item number"] number: i64) -> Result<(), Error> {
    reply::send(ctx, list_remove_item_core(&Invoker::from_poise(ctx)?, &name, number).await?).await
}

/// Show a list.
#[poise::command(slash_command, guild_only, rename = "show")]
async fn l_show(ctx: Context<'_>, #[description = "List"] #[autocomplete = "list_names"] name: String) -> Result<(), Error> {
    reply::send(ctx, list_show_core(&Invoker::from_poise(ctx)?, &name).await?).await
}

/// Show every list.
#[poise::command(slash_command, guild_only, rename = "all")]
async fn l_all(ctx: Context<'_>) -> Result<(), Error> {
    reply::send(ctx, lists_view(&Invoker::from_poise(ctx)?).await?).await
}

/// Staff: delete a list.
#[poise::command(slash_command, guild_only, rename = "delete", default_member_permissions = "MANAGE_GUILD")]
async fn l_delete(ctx: Context<'_>, #[description = "List"] #[autocomplete = "list_names"] name: String) -> Result<(), Error> {
    reply::send(ctx, list_delete_core(&Invoker::from_poise(ctx)?, &name).await?).await
}

/// Tell others you're away, or come back.
#[poise::command(slash_command, guild_only, rename = "afk")]
pub async fn afk_root(ctx: Context<'_>, #[description = "Why you're away"] reason: Option<String>, #[description = "Clear your AFK instead"] clear: Option<bool>) -> Result<(), Error> {
    let inv = Invoker::from_poise(ctx)?;
    let e = if clear.unwrap_or(false) { afk_clear_core(&inv).await? } else { afk_set_core(&inv, &reason.unwrap_or_default()).await? };
    reply::send(ctx, e).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_command_has_both_options_and_subcommands() {
        // Discord (and poise) drop a command's own options when it has subcommands.
        for c in [suggest(), suggestion(), form(), ticket(), list_root(), afk_root()] {
            assert!(c.subcommands.is_empty() || c.parameters.is_empty(), "/{} has both", c.name);
        }
    }

    #[test]
    fn command_names() {
        let cmds = [suggest(), suggestion(), form(), ticket(), list_root(), afk_root()];
        let names: Vec<&str> = cmds.iter().map(|c| &*c.name).collect();
        assert_eq!(names, ["suggest", "suggestion", "form", "ticket", "list", "afk"]);
    }
}
