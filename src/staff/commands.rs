//! `/reply`, `/anon-reply`, `/modmail close|block|unblock|history`, `/snippet add|remove|list`, `/standby`, `/status`, `/handoff`.
//! Each has a `*_core` (or flow) the panel reuses.
use super::ids::StatusKind;
use super::modmail::{self, NOT_TICKET};
use super::{standby, status};
use super::store::{self, SnippetFull};
use crate::invoker::Invoker;
use crate::moderation::perms::{authorize, authorize_view};
use crate::reply::{self, Tone};
use crate::{Context, Data, Error, UserError};
use poise::serenity_prelude::{self as serenity, Attachment, ChannelId, CreateEmbed, Permissions, User};

fn ue(s: impl Into<String>) -> Error {
    UserError(s.into()).into()
}

/// Sends a reply in the ticket that owns `channel`.
pub async fn reply_core(ctx: &serenity::Context, data: &Data, channel: ChannelId, staff: &User, text: &str, file: Option<Attachment>, anon: bool) -> Result<CreateEmbed, Error> {
    let t = store::ticket_by_channel(&data.db, channel.get() as i64).await?.ok_or_else(|| ue(NOT_TICKET))?;
    modmail::send_reply(ctx, data, &t, staff, text, file, anon).await?;
    Ok(modmail::reply_sent(anon))
}

async fn reply_cmd_inner(ctx: Context<'_>, text: String, file: Option<Attachment>, anon: bool) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, reply_core(ctx.serenity_context(), ctx.data(), ctx.channel_id(), ctx.author(), &text, file, anon).await?).await
}

/// Reply to the member in this ticket, with your name.
#[poise::command(slash_command, guild_only, rename = "reply")]
pub async fn reply_cmd(
    ctx: Context<'_>,
    #[description = "What to send"]
    #[max_length = 4000]
    text: String,
    #[description = "A file to send"] file: Option<Attachment>,
) -> Result<(), Error> {
    reply_cmd_inner(ctx, text, file, false).await
}

/// Reply to the member in this ticket as "Staff".
#[poise::command(slash_command, guild_only, rename = "anon-reply")]
pub async fn anon_reply(
    ctx: Context<'_>,
    #[description = "What to send"]
    #[max_length = 4000]
    text: String,
    #[description = "A file to send"] file: Option<Attachment>,
) -> Result<(), Error> {
    reply_cmd_inner(ctx, text, file, true).await
}

/// Modmail tickets.
#[poise::command(slash_command, guild_only, subcommands("modmail_close", "modmail_block", "modmail_unblock", "modmail_history"))]
pub async fn modmail(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Close this ticket.
#[poise::command(slash_command, guild_only, rename = "close")]
async fn modmail_close(
    ctx: Context<'_>,
    #[description = "Why (sent to the member)"]
    #[max_length = 1000]
    reason: Option<String>,
) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    let (sctx, data) = (ctx.serenity_context(), ctx.data());
    let t = store::ticket_by_channel(&data.db, ctx.channel_id().get() as i64).await?.ok_or_else(|| ue(NOT_TICKET))?;
    modmail::check_close(sctx, data, ctx.author().id, t.number).await?;
    // Answer first: this channel is about to be deleted, so a later error can only be logged.
    reply::send(ctx, modmail::closing(t.number as u32)).await?;
    if let Err(e) = modmail::close(sctx, data, t.number, ctx.author().id.get() as i64, reason).await {
        tracing::error!("/modmail close of ticket #{} failed: {e:?}", t.number);
    }
    Ok(())
}

/// Block a user from modmail (closes their open ticket).
#[poise::command(slash_command, guild_only, rename = "block")]
async fn modmail_block(ctx: Context<'_>, #[description = "Who to block"] user: User) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, modmail::block_core(&Invoker::from_poise(ctx)?, user.id).await?).await
}

/// Let a blocked user use modmail again.
#[poise::command(slash_command, guild_only, rename = "unblock")]
async fn modmail_unblock(ctx: Context<'_>, #[description = "Who to unblock"] user: User) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, modmail::unblock_core(&Invoker::from_poise(ctx)?, user.id).await?).await
}

/// A member's past modmail tickets.
#[poise::command(slash_command, guild_only, rename = "history")]
async fn modmail_history(ctx: Context<'_>, #[description = "Whose tickets"] user: User) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, modmail::history_core(ctx.serenity_context(), ctx.data(), ctx.author().id, user.id).await?).await
}

pub async fn snippet_add_core(inv: &Invoker<'_>, name: &str, body: &str) -> Result<CreateEmbed, Error> {
    authorize(inv, Permissions::MANAGE_MESSAGES, None).await?;
    let (name, body) = (name.trim(), body.trim());
    if name.is_empty() || name.chars().count() > 100 {
        return Err(ue("Snippet names are 1 to 100 characters."));
    }
    if body.is_empty() || body.chars().count() > 4000 {
        return Err(ue("Snippet text is 1 to 4000 characters."));
    }
    match store::snippet_set(&inv.data.db, inv.guild_id.get() as i64, name, body).await? {
        Ok(()) => Ok(reply::done(Tone::Panel, "Snippet saved", &[("Name", name.to_string())], None)),
        Err(SnippetFull) => Err(ue("There are already 25 snippets. Remove one first.")),
    }
}

pub async fn snippet_remove_core(inv: &Invoker<'_>, name: &str) -> Result<CreateEmbed, Error> {
    authorize(inv, Permissions::MANAGE_MESSAGES, None).await?;
    if !store::snippet_remove(&inv.data.db, inv.guild_id.get() as i64, name.trim()).await? {
        return Err(ue(format!("No snippet is named {}.", name.trim())));
    }
    Ok(reply::done(Tone::Panel, "Snippet removed", &[("Name", name.trim().to_string())], None))
}

pub async fn snippet_list_core(inv: &Invoker<'_>) -> Result<CreateEmbed, Error> {
    authorize_view(inv, Permissions::MANAGE_MESSAGES, None).await?;
    let all = store::snippets(&inv.data.db, inv.guild_id.get() as i64).await?;
    if all.is_empty() {
        return Ok(reply::list(Tone::Panel, "Snippets", Some("No snippets yet. Add one with /snippet add."), &[]));
    }
    let groups: Vec<(&str, Vec<String>)> = all.iter().map(|(n, b)| (n.as_str(), vec![b.clone()])).collect();
    Ok(reply::list(Tone::Panel, &format!("Snippets ({}/25)", all.len()), None, &groups))
}

/// Saved modmail replies.
#[poise::command(slash_command, guild_only, subcommands("snippet_add", "snippet_remove", "snippet_list"))]
pub async fn snippet(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Save a snippet (same name replaces it).
#[poise::command(slash_command, guild_only, rename = "add")]
async fn snippet_add(
    ctx: Context<'_>,
    #[description = "Snippet name"]
    #[max_length = 100]
    name: String,
    #[description = "Text it sends"]
    #[max_length = 4000]
    text: String,
) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, snippet_add_core(&Invoker::from_poise(ctx)?, &name, &text).await?).await
}

/// Remove a snippet.
#[poise::command(slash_command, guild_only, rename = "remove")]
async fn snippet_remove(ctx: Context<'_>, #[description = "Snippet name"] name: String) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, snippet_remove_core(&Invoker::from_poise(ctx)?, &name).await?).await
}

/// List the snippets.
#[poise::command(slash_command, guild_only, rename = "list")]
async fn snippet_list(ctx: Context<'_>) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, snippet_list_core(&Invoker::from_poise(ctx)?).await?).await
}

/// Standby mode for sub-staff.
#[poise::command(slash_command, guild_only, subcommands("standby_on", "standby_off", "standby_unblock"))]
pub async fn standby(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Go on Standby.
#[poise::command(slash_command, guild_only, rename = "on")]
async fn standby_on(
    ctx: Context<'_>,
    #[description = "Why you're on Standby"]
    #[max_length = 500]
    reason: String,
    #[description = "How long, like 30m or 2h (default 1h)"] duration: Option<String>,
    #[description = "Who to start it for (Manage Server only)"] member: Option<User>,
) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    let mins = duration.as_deref().map(|d| crate::duration::parse_duration(d).map(|d| d.num_minutes())).transpose()?;
    let inv = Invoker::from_poise(ctx)?;
    let who = member.map_or(inv.user.id, |u| u.id);
    reply::send(ctx, standby::start(&inv, who, mins, reason).await?).await
}

/// End your Standby.
#[poise::command(slash_command, guild_only, rename = "off")]
async fn standby_off(ctx: Context<'_>) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, standby::off(&Invoker::from_poise(ctx)?).await?).await
}

/// Let a blocked member use Standby again.
#[poise::command(slash_command, guild_only, rename = "unblock")]
async fn standby_unblock(ctx: Context<'_>, #[description = "Who to unblock"] member: User) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, standby::unblock(&Invoker::from_poise(ctx)?, member.id).await?).await
}

/// Your staff status, shown on the status board.
#[poise::command(slash_command, guild_only, subcommands("status_available", "status_busy", "status_unavailable"))]
pub async fn status(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

async fn status_inner(ctx: Context<'_>, kind: StatusKind, note: Option<String>) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, status::set(&Invoker::from_poise(ctx)?, kind, note.as_deref()).await?).await
}

/// Mark yourself available (shows the open handoff notes).
#[poise::command(slash_command, guild_only, rename = "available")]
async fn status_available(
    ctx: Context<'_>,
    #[description = "A short note, like \"till 11pm\""]
    #[max_length = 60]
    note: Option<String>,
) -> Result<(), Error> {
    status_inner(ctx, StatusKind::Available, note).await
}

/// Mark yourself busy.
#[poise::command(slash_command, guild_only, rename = "busy")]
async fn status_busy(
    ctx: Context<'_>,
    #[description = "A short note, like \"in a game\""]
    #[max_length = 60]
    note: Option<String>,
) -> Result<(), Error> {
    status_inner(ctx, StatusKind::Busy, note).await
}

/// Mark yourself unavailable.
#[poise::command(slash_command, guild_only, rename = "unavailable")]
async fn status_unavailable(
    ctx: Context<'_>,
    #[description = "A short note"]
    #[max_length = 60]
    note: Option<String>,
) -> Result<(), Error> {
    status_inner(ctx, StatusKind::Unavailable, note).await
}

/// Handoff notes between shifts.
#[poise::command(slash_command, guild_only, subcommands("handoff_add", "handoff_resolve", "handoff_list"))]
pub async fn handoff(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Leave a note for the next shift.
#[poise::command(slash_command, guild_only, rename = "add")]
async fn handoff_add(
    ctx: Context<'_>,
    #[description = "The note"]
    #[max_length = 500]
    note: String,
) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, status::handoff_add(&Invoker::from_poise(ctx)?, &note).await?).await
}

/// Mark a handoff note as done.
#[poise::command(slash_command, guild_only, rename = "resolve")]
async fn handoff_resolve(
    ctx: Context<'_>,
    #[description = "The note's number"]
    #[min = 1]
    id: i32,
) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, status::handoff_resolve(&Invoker::from_poise(ctx)?, id).await?).await
}

/// The open handoff notes.
#[poise::command(slash_command, guild_only, rename = "list")]
async fn handoff_list(ctx: Context<'_>) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, status::handoff_list(&Invoker::from_poise(ctx)?).await?).await
}
