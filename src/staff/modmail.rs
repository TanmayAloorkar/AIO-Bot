//! Modmail: member DMs become tickets, staff open a private channel, replies go back by DM (spec §4.1–4.3).
use super::ids::{BarBtn, StaffId};
use super::logic::{can_handle_modmail, is_staff, upload_limit, Audience};
use super::store::{self, MsgKind, NewFile, Ticket, TicketStatus};
use super::{status, sticky};
use crate::moderation::cases;
use crate::moderation::perms::{is_absent, member_facts};
use crate::reply::{BAR, RELAY_MEMBER, RELAY_STAFF};
use crate::{settings, Data, Error, UserError};
use poise::serenity_prelude::{
    self as serenity, Attachment, ButtonStyle, ChannelId, ChannelType, ComponentInteraction, ComponentInteractionDataKind, CreateActionRow, CreateAllowedMentions,
    CreateAttachment, CreateButton, CreateChannel, CreateEmbed, CreateEmbedAuthor, CreateMessage, EditMessage, GuildChannel, GuildId, Message, MessageId,
    PermissionOverwrite, PermissionOverwriteType, Permissions, ReactionType, RoleId, User, UserId,
};

const MIB: u64 = 1024 * 1024;
pub const NOT_TICKET: &str = "Use this in a ticket channel.";
const DM_FAILED: &str = "I couldn't DM the member (DMs closed?)";

fn ue(s: impl Into<String>) -> Error {
    UserError(s.into()).into()
}

fn cut(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

fn plural(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

// ---- pure builders ----

/// What the ticket card shows (spec §4.1).
#[derive(Debug, Clone)]
pub struct CardInfo {
    pub number: i32,
    pub member_id: u64,
    pub username: String,
    /// Unix seconds; `None` when the member is no longer in the server.
    pub joined: Option<i64>,
    pub created: i64,
    pub past_cases: usize,
    pub past_tickets: usize,
    pub status: String,
    pub first_message: String,
    pub messages: usize,
    pub files: usize,
}

pub fn card_embed(c: &CardInfo) -> CreateEmbed {
    let joined = c.joined.map_or_else(|| "not in the server".to_string(), |t| format!("<t:{t}:R>"));
    let first = if c.first_message.trim().is_empty() { "*(no text)*".to_string() } else { cut(&c.first_message, 1000) };
    let d = format!(
        "**Member** <@{id}> ({name}) · {id}\n**Joined** {joined}\n**Account** created <t:{created}:R>\n**Past cases** {cases} · past tickets {tickets}\n**Status** {status}\n\n**First message**\n{first}\n📎 {files} · {msgs}",
        id = c.member_id,
        name = c.username,
        created = c.created,
        cases = c.past_cases,
        tickets = c.past_tickets,
        status = c.status,
        files = plural(c.files, "file"),
        msgs = plural(c.messages, "message"),
    );
    CreateEmbed::new().colour(BAR).title(format!("New modmail · #{}", c.number)).description(d)
}

pub fn card_buttons(number: i32) -> Vec<CreateActionRow> {
    let n = number as u32;
    let b = |id: StaffId, label: &str, style: ButtonStyle| CreateButton::new(id.encode()).label(label).style(style);
    vec![CreateActionRow::Buttons(vec![
        b(StaffId::CardOpen(n), "Open", ButtonStyle::Success),
        b(StaffId::CardHistory(n), "History", ButtonStyle::Secondary),
        b(StaffId::CardBlock(n), "Block", ButtonStyle::Danger),
        b(StaffId::CardClose(n), "Close", ButtonStyle::Secondary),
    ])]
}

pub fn bar_rows(number: i32) -> Vec<CreateActionRow> {
    let n = number as u32;
    let b = |btn: BarBtn, label: &str, style: ButtonStyle| CreateButton::new(StaffId::Bar(btn, n).encode()).label(label).style(style);
    vec![
        CreateActionRow::Buttons(vec![
            b(BarBtn::Reply, "Reply", ButtonStyle::Primary),
            b(BarBtn::Anon, "Anon reply", ButtonStyle::Secondary),
            b(BarBtn::AddStaff, "Add staff", ButtonStyle::Secondary),
            b(BarBtn::Transfer, "Transfer", ButtonStyle::Secondary),
            b(BarBtn::Snippets, "Snippets", ButtonStyle::Secondary),
        ]),
        CreateActionRow::Buttons(vec![b(BarBtn::Close, "Close", ButtonStyle::Danger)]),
    ]
}

pub fn bar_message(number: i32) -> CreateMessage {
    // A small embed keeps the bar a styled message; the buttons are the point.
    let e = CreateEmbed::new().colour(BAR).description(format!("Ticket #{number}"));
    CreateMessage::new().embed(e).components(bar_rows(number))
}

/// `ticket-<n>-<name>` with the name reduced to Discord's channel-name characters.
pub fn ticket_channel_name(name: &str, number: i32) -> String {
    let mut slug = String::new();
    for c in name.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() || c == '_' {
            slug.push(c);
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let base = format!("ticket-{number}");
    match slug.trim_matches('-') {
        "" => base,
        s => cut(&format!("{base}-{s}"), 100).trim_end_matches('-').to_string(),
    }
}

/// The member's DM copy of a reply. Anonymous shows "Staff" with the server icon and nothing of the sender.
pub fn reply_dm_embed(staff_name: &str, staff_avatar: Option<String>, guild_icon: Option<String>, text: &str, anon: bool) -> CreateEmbed {
    let (name, icon) = if anon { ("Staff", guild_icon) } else { (staff_name, staff_avatar) };
    let mut a = CreateEmbedAuthor::new(name);
    if let Some(i) = icon {
        a = a.icon_url(i);
    }
    CreateEmbed::new().colour(RELAY_STAFF).author(a).description(cut(text, 4096))
}

/// Green relay of a member message. `files` is (name, url, is_image): the first image is shown, the rest are links.
pub fn member_relay_embed(name: &str, avatar: Option<String>, content: &str, files: &[(String, String, bool)]) -> CreateEmbed {
    let mut a = CreateEmbedAuthor::new(name);
    if let Some(i) = avatar {
        a = a.icon_url(i);
    }
    let mut e = CreateEmbed::new().colour(RELAY_MEMBER).author(a);
    let shown = files.iter().position(|f| f.2);
    if let Some(i) = shown {
        e = e.image(&files[i].1);
    }
    let mut body: Vec<String> = Vec::new();
    if !content.trim().is_empty() {
        body.push(content.to_string());
    }
    body.extend(files.iter().enumerate().filter(|(i, _)| Some(*i) != shown).map(|(_, (n, u, _))| format!("📎 [{n}]({u})")));
    if !body.is_empty() {
        e = e.description(cut(&body.join("\n"), 4096));
    }
    e
}

/// Pink relay in the ticket channel after a reply reached the member.
pub fn staff_relay_embed(name: &str, text: &str, anon: bool, file: Option<(&str, &str)>) -> CreateEmbed {
    let how = if anon { "sent anonymously" } else { "sent to member" };
    let mut d = cut(text, 3800);
    if let Some((n, u)) = file {
        d.push_str(&format!("\n📎 [{n}]({u})"));
    }
    CreateEmbed::new().colour(RELAY_STAFF).title(format!("{name} · {how}")).description(d)
}

pub fn too_big(limit: u64) -> String {
    format!("That file is too big to send (limit {} MB).", limit / MIB)
}

fn sent_to_staff() -> CreateEmbed {
    CreateEmbed::new().colour(BAR).title("Message sent to staff").description("A staff member will reply here. Everything you send in this DM goes to them.")
}

fn opened_by(user: i64) -> String {
    format!("Opened by <@{user}>")
}

fn header_embed(number: i32, member_name: &str, opener: UserId) -> CreateEmbed {
    CreateEmbed::new().colour(BAR).title(format!("Ticket #{number} · @{member_name}")).description(format!(
        "Opened by <@{opener}>. Member messages show up here. Reply with **/reply** or **/anon-reply**. Plain messages stay internal."
    ))
}

fn is_image(a: &Attachment) -> bool {
    a.content_type.as_deref().is_some_and(|c| c.starts_with("image/")) || a.dimensions().is_some()
}

fn allow_member(u: UserId) -> PermissionOverwrite {
    let allow = Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES | Permissions::READ_MESSAGE_HISTORY | Permissions::ATTACH_FILES;
    PermissionOverwrite { allow, deny: Permissions::empty(), kind: PermissionOverwriteType::Member(u) }
}

fn allow_role(r: RoleId) -> PermissionOverwrite {
    PermissionOverwrite { kind: PermissionOverwriteType::Role(r), ..allow_member(UserId::new(1)) }
}

/// Refuses unless the ticket is still Waiting.
fn check_waiting(t: &Ticket) -> Result<(), Error> {
    match TicketStatus::parse(&t.status) {
        Some(TicketStatus::Waiting) => Ok(()),
        Some(TicketStatus::Open) => Err(ue(format!("Already opened by <@{}>.", t.opened_by.unwrap_or_default()))),
        _ => Err(ue("That ticket is closed.")),
    }
}

/// Modmail staff, or the mod who holds the ticket; staff merely added to the channel can't take it.
fn transfer_allowed(handles_modmail: bool, assigned: Option<i64>, presser: i64) -> bool {
    handles_modmail || assigned == Some(presser)
}

fn check_open(t: &Ticket) -> Result<ChannelId, Error> {
    match t.channel_id {
        Some(c) if t.status == "open" => Ok(ChannelId::new(c as u64)),
        _ => Err(ue("That ticket isn't open.")),
    }
}

// ---- the card ----

async fn card_info(ctx: &serenity::Context, data: &Data, t: &Ticket, status: String) -> Result<CardInfo, Error> {
    let gid = GuildId::new(t.guild_id as u64);
    let uid = UserId::new(t.member_id as u64);
    let (username, joined) = match gid.member(ctx, uid).await {
        Ok(m) => (m.user.name.clone(), m.joined_at.map(|j| j.unix_timestamp())),
        Err(e) if is_absent(&e) => (uid.to_user(ctx).await.map_or_else(|_| uid.to_string(), |u| u.name), None),
        Err(e) => return Err(e.into()),
    };
    let past_cases = cases::history(&data.db, t.guild_id, t.member_id, false).await?.len();
    let past_tickets = store::history(&data.db, t.guild_id, t.member_id).await?.iter().filter(|x| x.kind == "ticket" && x.number < t.number).count();
    let msgs = store::messages(&data.db, t.guild_id, t.number).await?;
    let member: Vec<_> = msgs.iter().filter(|(m, _)| m.kind == MsgKind::Member).collect();
    Ok(CardInfo {
        number: t.number,
        member_id: uid.get(),
        username,
        joined,
        created: uid.created_at().unix_timestamp(),
        past_cases,
        past_tickets,
        status,
        first_message: member.first().map(|(m, _)| m.content.clone()).unwrap_or_default(),
        messages: member.len(),
        files: member.iter().map(|(_, f)| f.len()).sum(),
    })
}

/// Re-renders the card with `status`. No card yet: nothing to edit.
pub async fn edit_card(ctx: &serenity::Context, data: &Data, t: &Ticket, status: String) -> Result<(), Error> {
    let (Some(ch), Some(m)) = (t.card_channel, t.card_message) else { return Ok(()) };
    let info = card_info(ctx, data, t, status).await?;
    ChannelId::new(ch as u64).edit_message(&ctx.http, MessageId::new(m as u64), EditMessage::new().embed(card_embed(&info))).await?;
    Ok(())
}

async fn post_card(ctx: &serenity::Context, data: &Data, t: &Ticket, channel: i64) -> Result<(), Error> {
    let info = card_info(ctx, data, t, "Waiting".into()).await?;
    let (content, mentions) = status::ping(ctx, data, GuildId::new(t.guild_id as u64), Audience::Modmail).await;
    let mut m = CreateMessage::new().embed(card_embed(&info)).components(card_buttons(t.number)).allowed_mentions(mentions);
    if !content.is_empty() {
        m = m.content(content);
    }
    let sent = ChannelId::new(channel as u64).send_message(&ctx.http, m).await?;
    store::set_card(&data.db, t.guild_id, t.number, channel, sent.id.get() as i64).await?;
    Ok(())
}

// ---- incoming messages ----

/// A member DM (spec §4.1). Failures are logged.
pub async fn on_dm(ctx: &serenity::Context, data: &Data, msg: &Message) {
    if let Err(e) = dm_inner(ctx, data, msg).await {
        tracing::error!("modmail DM from {} failed: {e:?}", msg.author.id);
    }
}

async fn dm_inner(ctx: &serenity::Context, data: &Data, msg: &Message) -> Result<(), Error> {
    let gid = data.home_guild;
    let g = gid.get() as i64;
    let ss = store::get_settings(&data.db, g).await?;
    // Modmail off (or no card channel): DMs get no reply.
    let Some(card_channel) = ss.modmail_channel.filter(|_| ss.modmail_enabled) else { return Ok(()) };
    match gid.member(ctx, msg.author.id).await {
        Ok(_) => {}
        Err(e) if is_absent(&e) => return Ok(()),
        Err(e) => return Err(e.into()),
    }
    let uid = msg.author.id.get() as i64;
    match store::blocked(&data.db, g, uid).await? {
        Some(true) => return Ok(()),
        Some(false) => {
            // Marked first: one notice per block even if the DM fails.
            store::mark_block_notified(&data.db, g, uid).await?;
            let e = CreateEmbed::new().colour(BAR).title("You can't use modmail on this server");
            msg.channel_id.send_message(&ctx.http, CreateMessage::new().embed(e)).await?;
            return Ok(());
        }
        None => {}
    }
    let files: Vec<NewFile> = msg
        .attachments
        .iter()
        .map(|a| NewFile {
            name: a.filename.clone(),
            size: a.size as i64,
            content_type: a.content_type.clone(),
            dm: Some((msg.channel_id.get() as i64, msg.id.get() as i64, a.id.get() as i64)),
        })
        .collect();
    let (t, created) = store::open_or_append(&data.db, g, uid, &msg.content, &files).await?;
    if created || (t.status == "waiting" && t.card_message.is_none()) {
        // No card yet (new ticket, or an earlier post failed): post it; the receipt follows only a posted card, so the next DM retries.
        post_card(ctx, data, &t, card_channel).await?;
        if let Err(e) = msg.channel_id.send_message(&ctx.http, CreateMessage::new().embed(sent_to_staff())).await {
            tracing::warn!("modmail receipt DM failed: {e}");
        }
        Ok(())
    } else if t.status == "open" {
        relay_member(ctx, data, &t, &msg.author, &msg.content, &msg.attachments).await?;
        msg.react(ctx, ReactionType::Unicode("✅".into())).await?;
        Ok(())
    } else {
        edit_card(ctx, data, &t, "Waiting".into()).await
    }
}

/// A plain staff message in a ticket channel: stored as internal, never sent to the member.
pub async fn on_internal(ctx: &serenity::Context, data: &Data, msg: &Message) {
    let res = async {
        let Some(t) = store::ticket_by_channel(&data.db, msg.channel_id.get() as i64).await? else { return Ok(()) };
        if t.status != "open" {
            return Ok(());
        }
        let files: Vec<NewFile> = msg.attachments.iter().map(|a| NewFile { name: a.filename.clone(), size: a.size as i64, content_type: a.content_type.clone(), dm: None }).collect();
        store::add_message(&data.db, t.guild_id, t.number, msg.author.id.get() as i64, MsgKind::Internal, &msg.content, &files).await?;
        sticky::bump(ctx, data, &t);
        Ok::<_, Error>(())
    }
    .await;
    if let Err(e) = res {
        tracing::error!("storing internal ticket message failed: {e:?}");
    }
}

/// Relays a member message into the ticket channel, then bumps the bar.
pub async fn relay_member(ctx: &serenity::Context, data: &Data, t: &Ticket, author: &User, content: &str, attachments: &[Attachment]) -> Result<(), Error> {
    post_member_relay(ctx, t, author, content, attachments).await?;
    sticky::bump(ctx, data, t);
    Ok(())
}

async fn post_member_relay(ctx: &serenity::Context, t: &Ticket, author: &User, content: &str, attachments: &[Attachment]) -> Result<(), Error> {
    let Some(ch) = t.channel_id else { return Ok(()) };
    let files: Vec<(String, String, bool)> = attachments.iter().map(|a| (a.filename.clone(), a.url.clone(), is_image(a))).collect();
    let e = member_relay_embed(&author.name, Some(author.face()), content, &files);
    ChannelId::new(ch as u64).send_message(&ctx.http, CreateMessage::new().embed(e).allowed_mentions(CreateAllowedMentions::new())).await?;
    Ok(())
}

// ---- Open ----

/// The card's Open button (spec §4.2). Replies privately to the presser.
pub async fn open(ctx: &serenity::Context, data: &Data, ci: &ComponentInteraction, number: u32) -> Result<CreateEmbed, Error> {
    let gid = ci.guild_id.ok_or_else(|| ue("Use this in the server."))?;
    let member = ci.member.as_ref().ok_or_else(|| ue("Use this in the server."))?;
    let g = gid.get() as i64;
    let ss = store::get_settings(&data.db, g).await?;
    if !can_handle_modmail(&member_facts(ctx, gid, member).await?, &ss) {
        return Err(ue("Only modmail staff can open tickets."));
    }
    let gone = || ue("That ticket no longer exists.");
    let t = store::ticket(&data.db, g, number as i32).await?.ok_or_else(gone)?;
    check_waiting(&t)?;
    let category = ss.ticket_category.ok_or_else(|| ue("No ticket category is set. Set one in the Staff settings."))?;
    let member_user = UserId::new(t.member_id as u64).to_user(ctx).await?;
    let mut overwrites = vec![
        PermissionOverwrite { allow: Permissions::empty(), deny: Permissions::VIEW_CHANNEL, kind: PermissionOverwriteType::Role(RoleId::new(gid.get())) },
        allow_member(ci.user.id),
        allow_member(ctx.cache.current_user().id),
    ];
    overwrites.extend(ss.modmail_roles.iter().map(|r| allow_role(RoleId::new(*r as u64))));
    let create = CreateChannel::new(ticket_channel_name(&member_user.name, t.number)).kind(ChannelType::Text).category(ChannelId::new(category as u64)).permissions(overwrites);
    let ch = gid.create_channel(&ctx.http, create).await?;
    if !store::set_open(&data.db, g, t.number, ci.user.id.get() as i64, ch.id.get() as i64).await? {
        // Someone else opened it first: drop our channel and say who.
        if let Err(e) = ch.id.delete(&ctx.http).await {
            tracing::warn!("deleting duplicate ticket channel failed: {e}");
        }
        check_waiting(&store::ticket(&data.db, g, t.number).await?.ok_or_else(gone)?)?;
        return Err(ue("That ticket is no longer waiting."));
    }
    let t = Ticket { status: "open".into(), opened_by: Some(ci.user.id.get() as i64), channel_id: Some(ch.id.get() as i64), ..t };
    // The ticket is open now: channel posts that fail are logged, and the card still moves to "Opened by".
    if let Err(e) = post_channel_start(ctx, data, &t, &member_user, ci.user.id).await {
        tracing::error!("ticket #{} channel setup failed: {e:?}", t.number);
    }
    if let Err(e) = edit_card(ctx, data, &t, opened_by(ci.user.id.get() as i64)).await {
        tracing::warn!("ticket card update failed: {e:?}");
    }
    Ok(CreateEmbed::new().colour(BAR).title(format!("Ticket #{} opened", t.number)).description(format!("<#{}>", ch.id)))
}

/// Header, the Waiting backlog in order, then the bar. A failed header or relay is logged and skipped.
async fn post_channel_start(ctx: &serenity::Context, data: &Data, t: &Ticket, member_user: &User, opener: UserId) -> Result<(), Error> {
    let Some(ch) = t.channel_id.map(|c| ChannelId::new(c as u64)) else { return Ok(()) };
    if let Err(e) = ch.send_message(&ctx.http, CreateMessage::new().embed(header_embed(t.number, &member_user.name, opener))).await {
        tracing::error!("ticket #{} header failed: {e}", t.number);
    }
    for (m, files) in store::messages(&data.db, t.guild_id, t.number).await?.into_iter().filter(|(m, _)| m.kind == MsgKind::Member) {
        let (attachments, missing) = backlog_files(ctx, &files).await;
        let content = if missing.is_empty() { m.content } else { format!("{}\n{}", m.content, missing.join("\n")) };
        if let Err(e) = post_member_relay(ctx, t, member_user, &content, &attachments).await {
            tracing::error!("ticket #{} backlog relay failed: {e:?}", t.number);
        }
    }
    sticky::post(ctx, data, t).await
}

/// Unknown Message (10008) or 404: the DM message is gone.
fn is_unknown_message(e: &serenity::Error) -> bool {
    matches!(e, serenity::Error::Http(serenity::HttpError::UnsuccessfulRequest(r)) if r.error.code == 10008 || r.status_code.as_u16() == 404)
}

/// Fresh attachments for a stored member message (they live in the DM). A deleted DM gives "no longer available" lines.
async fn backlog_files(ctx: &serenity::Context, files: &[store::StoredFile]) -> (Vec<Attachment>, Vec<String>) {
    let Some((c, m, _)) = files.first().and_then(|f| f.dm) else { return (vec![], vec![]) };
    match ChannelId::new(c as u64).message(ctx, MessageId::new(m as u64)).await {
        Ok(msg) => (msg.attachments, vec![]),
        Err(e) => {
            // Any other failure is logged; the open still goes on with the file marked unavailable.
            if !is_unknown_message(&e) {
                tracing::warn!("fetching DM message {m} for the backlog failed: {e}");
            }
            (vec![], files.iter().map(|f| format!("📎 {} (no longer available)", f.name)).collect())
        }
    }
}

// ---- replies ----

/// Sends `text` (and `file`) to the member's DM, stores it with the DM ids, then posts the pink relay (spec §4.3).
pub async fn send_reply(ctx: &serenity::Context, data: &Data, t: &Ticket, staff: &User, text: &str, file: Option<Attachment>, anon: bool) -> Result<(), Error> {
    let ch = check_open(t)?;
    let gid = GuildId::new(t.guild_id as u64);
    let (tier, icon) = ctx.cache.guild(gid).map_or((0, None), |g| (u8::from(g.premium_tier), g.icon_url()));
    let mut dm = CreateMessage::new().embed(reply_dm_embed(&staff.name, Some(staff.face()), icon, text, anon));
    if let Some(a) = &file {
        let limit = upload_limit(tier);
        if a.size as u64 > limit {
            return Err(ue(too_big(limit)));
        }
        dm = dm.add_file(CreateAttachment::bytes(a.download().await?, a.filename.clone()));
    }
    let sent = UserId::new(t.member_id as u64).direct_message(ctx, dm).await.map_err(|e| {
        tracing::warn!("modmail reply DM failed: {e}");
        ue(DM_FAILED)
    })?;
    let files: Vec<NewFile> = file
        .iter()
        .zip(sent.attachments.first())
        .map(|(a, s)| NewFile {
            name: a.filename.clone(),
            size: a.size as i64,
            content_type: a.content_type.clone(),
            dm: Some((sent.channel_id.get() as i64, sent.id.get() as i64, s.id.get() as i64)),
        })
        .collect();
    let kind = if anon { MsgKind::AnonReply } else { MsgKind::Reply };
    store::add_message(&data.db, t.guild_id, t.number, staff.id.get() as i64, kind, text, &files).await?;
    let link = sent.attachments.first().map(|s| (s.filename.as_str(), s.url.as_str()));
    ch.send_message(&ctx.http, CreateMessage::new().embed(staff_relay_embed(&staff.name, text, anon, link)).allowed_mentions(CreateAllowedMentions::new())).await?;
    sticky::bump(ctx, data, t);
    Ok(())
}

pub fn reply_sent(anon: bool) -> CreateEmbed {
    CreateEmbed::new().colour(BAR).title(if anon { "Anonymous reply sent" } else { "Reply sent" })
}

// ---- bar: add staff / transfer ----

/// A staff pick from the bar's user select: adds overwrites, or transfers the ticket.
pub async fn pick_staff(ctx: &serenity::Context, data: &Data, ci: &ComponentInteraction, btn: BarBtn, number: u32) -> Result<CreateEmbed, Error> {
    let gid = ci.guild_id.ok_or_else(|| ue("Use this in the server."))?;
    let ComponentInteractionDataKind::UserSelect { values } = &ci.data.kind else { return Err(ue("Pick a staff member.")) };
    let g = gid.get() as i64;
    let t = store::ticket(&data.db, g, number as i32).await?.ok_or_else(|| ue("That ticket no longer exists."))?;
    let ch = check_open(&t)?;
    let ss = store::get_settings(&data.db, g).await?;
    let gs = settings::get_or_create(&data.db, g).await?;
    if btn == BarBtn::Transfer {
        let presser = ci.member.as_ref().ok_or_else(|| ue("Use this in the server."))?;
        let handles = can_handle_modmail(&member_facts(ctx, gid, presser).await?, &ss);
        if !transfer_allowed(handles, t.opened_by, ci.user.id.get() as i64) {
            return Err(ue("Only the ticket's mod or modmail staff can transfer it."));
        }
    }
    let mut picked = Vec::new();
    for &u in values {
        let m = match gid.member(ctx, u).await {
            Ok(m) => m,
            Err(e) if is_absent(&e) => return Err(ue("That user is not in this server.")),
            Err(e) => return Err(e.into()),
        };
        if !is_staff(&member_facts(ctx, gid, &m).await?, &gs, &ss) {
            return Err(ue(format!("{} isn't staff.", m.user.name)));
        }
        picked.push(u);
    }
    let Some(&first) = picked.first() else { return Err(ue("Pick a staff member.")) };
    if btn != BarBtn::Transfer {
        for &u in &picked {
            ch.create_permission(&ctx.http, allow_member(u)).await?;
        }
        let who: Vec<String> = picked.iter().map(|u| format!("<@{u}>")).collect();
        return Ok(CreateEmbed::new().colour(BAR).title("Staff added").description(who.join(", ")));
    }
    let old = t.opened_by;
    if old == Some(first.get() as i64) {
        return Err(ue("They already have this ticket."));
    }
    store::set_assigned(&data.db, g, t.number, first.get() as i64).await?;
    ch.create_permission(&ctx.http, allow_member(first)).await?;
    if let Some(o) = old {
        // The old overwrite may already be gone; the transfer still stands.
        if let Err(e) = ch.delete_permission(&ctx.http, PermissionOverwriteType::Member(UserId::new(o as u64))).await {
            tracing::warn!("removing previous ticket holder's overwrite failed: {e}");
        }
    }
    let status = match old {
        Some(o) => format!("{} (transferred from <@{o}>)", opened_by(first.get() as i64)),
        None => opened_by(first.get() as i64),
    };
    if let Err(e) = edit_card(ctx, data, &t, status).await {
        tracing::warn!("ticket card update failed: {e:?}");
    }
    Ok(CreateEmbed::new().colour(BAR).title("Ticket transferred").description(format!("<@{first}> now has ticket #{}.", t.number)))
}

/// Stops the bar for a deleted channel; an open ticket whose channel was deleted closes as "unknown" (closed_by 0).
pub async fn on_channel_delete(_ctx: &serenity::Context, data: &Data, channel: &GuildChannel) {
    data.staff.sticky.lock().expect("sticky lock").remove(&channel.id.get());
    let res = async {
        if let Some(t) = store::ticket_by_channel(&data.db, channel.id.get() as i64).await? {
            store::close(&data.db, t.guild_id, t.number, 0, TicketStatus::Closed, chrono::Utc::now()).await?;
        }
        Ok::<_, Error>(())
    }
    .await;
    if let Err(e) = res {
        tracing::error!("closing ticket for deleted channel {} failed: {e:?}", channel.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info() -> CardInfo {
        CardInfo {
            number: 42,
            member_id: 1180,
            username: "riya".into(),
            joined: Some(1_700_000_000),
            created: 1_600_000_000,
            past_cases: 0,
            past_tickets: 1,
            status: "Waiting".into(),
            first_message: "hi, someone keeps spamming me".into(),
            messages: 1,
            files: 1,
        }
    }

    #[test]
    fn card_fields() {
        let v = serde_json::to_value(card_embed(&info())).unwrap();
        assert_eq!(v["title"], "New modmail · #42");
        assert_eq!(v["color"], crate::reply::BAR);
        let d = v["description"].as_str().unwrap();
        assert!(d.contains("**Member** <@1180> (riya) · 1180"), "{d}");
        assert!(d.contains("**Joined** <t:1700000000:R>"), "{d}");
        assert!(d.contains("**Account** created <t:1600000000:R>"), "{d}");
        assert!(d.contains("**Past cases** 0 · past tickets 1"), "{d}");
        assert!(d.lines().any(|l| l == "**Status** Waiting"), "{d}");
        assert!(d.contains("**First message**\nhi, someone keeps spamming me"), "{d}");
        assert!(d.contains("📎 1 file · 1 message"), "{d}");
        let opened = CardInfo { status: "Opened by <@7>".into(), joined: None, files: 2, messages: 3, ..info() };
        let d = serde_json::to_value(card_embed(&opened)).unwrap()["description"].as_str().unwrap().to_string();
        assert!(d.lines().any(|l| l == "**Status** Opened by <@7>"), "{d}");
        assert!(d.contains("**Joined** not in the server"), "{d}");
        assert!(d.contains("📎 2 files · 3 messages"), "{d}");
    }

    #[test]
    fn card_buttons_open_history_block_close() {
        let v = serde_json::to_value(card_buttons(42)).unwrap();
        let b = v[0]["components"].as_array().unwrap();
        let labels: Vec<&str> = b.iter().map(|x| x["label"].as_str().unwrap()).collect();
        assert_eq!(labels, ["Open", "History", "Block", "Close"]);
        assert_eq!(b[0]["custom_id"], "st:co:42");
        assert_eq!(b[0]["style"], 3);
        assert_eq!(b[2]["style"], 4);
    }

    #[test]
    fn ticket_channel_names() {
        assert_eq!(ticket_channel_name("Riya ✨", 42), "ticket-42-riya");
        assert_eq!(ticket_channel_name("a.b__c", 1), "ticket-1-a-b__c");
        assert_eq!(ticket_channel_name("✨✨", 7), "ticket-7");
        assert!(ticket_channel_name(&"x".repeat(300), 1).chars().count() <= 100);
    }

    #[test]
    fn anon_reply_embed_has_no_name() {
        let named = serde_json::to_value(reply_dm_embed("kai", Some("https://cdn/kai.png".into()), Some("https://cdn/guild.png".into()), "Thanks", false)).unwrap();
        assert_eq!(named["author"]["name"], "kai");
        assert_eq!(named["description"], "Thanks");
        assert_eq!(named["color"], crate::reply::RELAY_STAFF);
        let anon = serde_json::to_value(reply_dm_embed("kai", Some("https://cdn/kai.png".into()), Some("https://cdn/guild.png".into()), "Thanks", true)).unwrap();
        let s = anon.to_string();
        assert!(!s.contains("kai"), "{s}");
        assert_eq!(anon["author"]["name"], "Staff");
        assert_eq!(anon["author"]["icon_url"], "https://cdn/guild.png");
    }

    #[test]
    fn relay_embed_first_image_rest_links() {
        let files = [
            ("a.png".to_string(), "https://cdn/a.png".to_string(), true),
            ("b.pdf".to_string(), "https://cdn/b.pdf".to_string(), false),
            ("c.png".to_string(), "https://cdn/c.png".to_string(), true),
        ];
        let v = serde_json::to_value(member_relay_embed("riya", None, "hello", &files)).unwrap();
        assert_eq!(v["color"], crate::reply::RELAY_MEMBER);
        assert_eq!(v["author"]["name"], "riya");
        assert_eq!(v["image"]["url"], "https://cdn/a.png");
        let d = v["description"].as_str().unwrap();
        assert!(d.starts_with("hello"));
        assert!(d.contains("[b.pdf](https://cdn/b.pdf)") && d.contains("[c.png](https://cdn/c.png)") && !d.contains("a.png"), "{d}");
        // A file-only DM still has a body.
        let v = serde_json::to_value(member_relay_embed("riya", None, "", &files[1..2])).unwrap();
        assert_eq!(v["description"], "📎 [b.pdf](https://cdn/b.pdf)");
    }

    #[test]
    fn staff_relay_titles() {
        let v = serde_json::to_value(staff_relay_embed("kai", "hey", false, None)).unwrap();
        assert_eq!(v["title"], "kai · sent to member");
        assert_eq!(v["color"], crate::reply::RELAY_STAFF);
        let v = serde_json::to_value(staff_relay_embed("kai", "hey", true, Some(("f.txt", "https://cdn/f.txt")))).unwrap();
        assert_eq!(v["title"], "kai · sent anonymously");
        assert_eq!(v["description"], "hey\n📎 [f.txt](https://cdn/f.txt)");
    }

    #[test]
    fn bar_rows_labels() {
        let v = serde_json::to_value(bar_rows(9)).unwrap();
        let labels: Vec<&str> = v.as_array().unwrap().iter().flat_map(|r| r["components"].as_array().unwrap()).map(|b| b["label"].as_str().unwrap()).collect();
        assert_eq!(labels, ["Reply", "Anon reply", "Add staff", "Transfer", "Snippets", "Close"]);
        assert_eq!(v[0]["components"][0]["custom_id"], "st:b:r:9");
    }

    #[test]
    fn transfer_gate() {
        assert!(transfer_allowed(true, Some(1), 9));
        assert!(transfer_allowed(false, Some(9), 9));
        assert!(!transfer_allowed(false, Some(1), 9));
        assert!(!transfer_allowed(false, None, 9));
    }

    #[test]
    fn too_big_text() {
        assert_eq!(too_big(10 * 1024 * 1024), "That file is too big to send (limit 10 MB).");
    }
}
