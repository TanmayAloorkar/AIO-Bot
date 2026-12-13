//! Cores for temporary voice, voice links and backups (shared by slash commands, the panel and the dashboard), plus the slash commands.

use super::logic::{self, MAX_BACKUPS, MAX_CREATORS, MAX_LINKS};
use super::store::{self, Creator, VoiceLink};
use super::{hooks, restore};
use crate::invoker::Invoker;
use crate::moderation::perms::require_manage_server;
use crate::reply::{self, Tone};
use crate::utility::roles::logic::cut;
use crate::{Context, Error, UserError};
use poise::serenity_prelude::{self as serenity, ChannelId, ChannelType, CreateActionRow, CreateEmbed, CreateMessage, EditChannel};

fn gid(inv: &Invoker<'_>) -> i64 {
    inv.guild_id.get() as i64
}

fn refuse<T>(m: &str) -> Result<T, Error> {
    Err(UserError(m.into()).into())
}

/// The kind of a channel in this server, from the cache.
fn kind_in(inv: &Invoker<'_>, channel: i64) -> Option<ChannelType> {
    inv.ctx.cache.guild(inv.guild_id)?.channels.get(&ChannelId::new(channel as u64)).map(|c| c.kind)
}

// ---- Temporary voice ----

pub async fn tempvoice_add_core(inv: &Invoker<'_>, channel: i64, template: &str, limit: i64) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    logic::validate_template(template)?;
    logic::validate_limit(limit)?;
    if kind_in(inv, channel) != Some(ChannelType::Voice) {
        return refuse("Pick a voice channel of this server.");
    }
    let all = store::creators(&inv.data.db, gid(inv)).await?;
    if !all.iter().any(|c| c.channel_id == channel) && all.len() >= MAX_CREATORS {
        return refuse("At most 5 creator channels. Remove one first.");
    }
    store::save_creator(&inv.data.db, &Creator { guild_id: gid(inv), channel_id: channel, template: template.trim().to_string(), user_limit: limit as i32 }, &inv.by()).await?;
    Ok(reply::done(
        Tone::Channels,
        "Creator channel saved",
        &[("Channel", format!("<#{channel}>")), ("Room name", format!("`{}`", template.trim())), ("Member limit", if limit == 0 { "None".into() } else { limit.to_string() })],
        Some("Members who join it get their own room. Empty rooms are deleted after 5 seconds."),
    ))
}

pub async fn tempvoice_remove_core(inv: &Invoker<'_>, channel: i64) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    if !store::remove_creator(&inv.data.db, gid(inv), channel, &inv.by()).await? {
        return refuse("That channel isn't a creator channel.");
    }
    Ok(reply::done(Tone::Channels, "Creator channel removed", &[("Channel", format!("<#{channel}>"))], Some("Rooms that exist now stay until they empty.")))
}

pub async fn tempvoice_view(inv: &Invoker<'_>) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let all = store::creators(&inv.data.db, gid(inv)).await?;
    let rooms = store::rooms(&inv.data.db, gid(inv)).await?;
    let lines: Vec<String> = all.iter().map(|c| format!("<#{}> — `{}`, limit {}", c.channel_id, cut(c.template.clone(), 50), if c.user_limit == 0 { "none".to_string() } else { c.user_limit.to_string() })).collect();
    let intro = format!("{} room{} open now.{}", rooms.len(), if rooms.len() == 1 { "" } else { "s" }, if lines.is_empty() { " No creator channels yet. Add one with /tempvoice add." } else { "" });
    Ok(reply::list(Tone::Channels, "Temporary voice", Some(&intro), &[(&format!("{} of {MAX_CREATORS} creators", all.len()), lines)]))
}

#[derive(Debug, Clone, PartialEq)]
pub enum RoomAct {
    Name(String),
    Limit(i64),
    Lock,
    Unlock,
}

/// A room owner changes their own room (the voice channel they are in now).
pub async fn room_core(inv: &Invoker<'_>, act: RoomAct) -> Result<CreateEmbed, Error> {
    let Some(ch) = hooks::voice_channel_of(inv.ctx, inv.guild_id, inv.user.id) else { return refuse("Join your room first.") };
    let Some(room) = store::room(&inv.data.db, ch.get() as i64).await? else { return refuse("You're not in a temporary room.") };
    if room.owner_id != inv.user.id.get() as i64 {
        return refuse("Only the room's owner can change it.");
    }
    if matches!(act, RoomAct::Name(_) | RoomAct::Limit(_)) && !hooks::edit_budget(ch) {
        return refuse("Discord only allows two renames or limit changes per room every 10 minutes. Try again in a bit.");
    }
    match act {
        RoomAct::Name(n) => {
            let n = n.trim().to_string();
            if n.is_empty() || n.chars().count() > 100 {
                return refuse("The name is 1 to 100 characters.");
            }
            ch.edit(&inv.ctx.http, EditChannel::new().name(&n)).await?;
            Ok(reply::done(Tone::Channels, "Room renamed", &[("Name", n)], None))
        }
        RoomAct::Limit(n) => {
            logic::validate_limit(n)?;
            ch.edit(&inv.ctx.http, EditChannel::new().user_limit(n as u32)).await?;
            Ok(reply::done(Tone::Channels, "Room limit set", &[("Limit", if n == 0 { "None".into() } else { n.to_string() })], None))
        }
        RoomAct::Lock | RoomAct::Unlock => {
            let lock = act == RoomAct::Lock;
            let (current, creator) = inv.ctx.cache.guild(inv.guild_id).map_or_else(Default::default, |g| {
                let ov = |id: i64| g.channels.get(&ChannelId::new(id as u64)).map(|c| c.permission_overwrites.clone()).unwrap_or_default();
                (ov(ch.get() as i64), ov(room.creator_id))
            });
            for o in logic::lock_changes(&current, &creator, inv.guild_id, lock) {
                ch.create_permission(&inv.ctx.http, o).await?;
            }
            Ok(reply::done(Tone::Channels, if lock { "Room locked" } else { "Room unlocked" }, &[], Some(if lock { "People who are already in can stay; nobody new can join." } else { "Anyone who can see the room can join again." })))
        }
    }
}

// ---- Voice links ----

pub async fn voicelink_add_core(inv: &Invoker<'_>, channel: i64, label: &str) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    if !matches!(kind_in(inv, channel), Some(ChannelType::Voice | ChannelType::Stage)) {
        return refuse("Pick a voice channel of this server.");
    }
    if label.chars().count() > 80 {
        return refuse("The label is at most 80 characters.");
    }
    let all = store::links(&inv.data.db, gid(inv)).await?;
    if !all.iter().any(|l| l.channel_id == channel) && all.len() >= MAX_LINKS {
        return refuse("At most 10 voice links. Remove one first.");
    }
    store::save_link(&inv.data.db, &VoiceLink { guild_id: gid(inv), channel_id: channel, label: label.trim().to_string() }, &inv.by()).await?;
    Ok(reply::done(Tone::Channels, "Voice link saved", &[("Channel", format!("<#{channel}>")), ("Label", if label.trim().is_empty() { "—".into() } else { label.trim().to_string() })], None))
}

pub async fn voicelink_remove_core(inv: &Invoker<'_>, channel: i64) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    if !store::remove_link(&inv.data.db, gid(inv), channel, &inv.by()).await? {
        return refuse("That channel isn't a voice link.");
    }
    Ok(reply::done(Tone::Channels, "Voice link removed", &[("Channel", format!("<#{channel}>"))], None))
}

pub async fn voicelink_list_view(inv: &Invoker<'_>) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let all = store::links(&inv.data.db, gid(inv)).await?;
    let lines: Vec<String> = all.iter().map(|l| format!("<#{}> — {}", l.channel_id, if l.label.is_empty() { "no label".to_string() } else { cut(l.label.clone(), 60) })).collect();
    let intro = lines.is_empty().then_some("No voice links yet. Add one with /voicelink add.");
    Ok(reply::list(Tone::Channels, "Voice links", intro, &[(&format!("{} of {MAX_LINKS}", all.len()), lines)]))
}

/// The link buttons (for everyone).
pub async fn voicelink_show(inv: &Invoker<'_>) -> Result<(CreateEmbed, Vec<CreateActionRow>), Error> {
    let all = store::links(&inv.data.db, gid(inv)).await?;
    let alive: Option<std::collections::HashSet<i64>> = inv.ctx.cache.guild(inv.guild_id).map(|g| g.channels.keys().map(|c| c.get() as i64).collect());
    Ok(logic::link_message(inv.guild_id, &all, alive.as_ref()))
}

pub async fn voicelink_post_core(inv: &Invoker<'_>, channel: i64) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let (e, rows) = voicelink_show(inv).await?;
    if rows.is_empty() {
        return refuse("Add a voice link first.");
    }
    if let Err(err) = ChannelId::new(channel as u64).send_message(&inv.ctx.http, CreateMessage::new().embed(e).components(rows)).await {
        tracing::warn!("voice: posting the voice links failed: {err}");
        return refuse("I couldn't post in that channel. Check my permissions there.");
    }
    Ok(reply::done(Tone::Channels, "Voice links posted", &[("Channel", format!("<#{channel}>"))], None))
}

// ---- Backups ----

pub async fn backup_create_core(inv: &Invoker<'_>, name: &str) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let name = name.trim().to_lowercase();
    logic::validate_backup_name(&name)?;
    let Some(snap) = inv.ctx.cache.guild(inv.guild_id).map(|g| restore::snapshot(&g)) else { return refuse("The server's data isn't loaded yet. Try again in a moment.") };
    let data = logic::encode(&snap)?;
    let counts = (snap.roles.len() as i32, snap.categories.len() as i32, snap.channels.len() as i32);
    if store::create_backup(&inv.data.db, gid(inv), &name, &inv.by(), counts, &data, MAX_BACKUPS).await?.is_none() {
        return refuse("That name is taken, or the server already has 10 backups. Delete one first.");
    }
    Ok(reply::done(
        Tone::Config,
        "Backup saved",
        &[("Name", format!("`{name}`")), ("Saved", logic::counts_text(snap.roles.len(), snap.categories.len(), snap.channels.len()))],
        Some("Messages, members, emoji and server settings aren't saved. Restore with /backup restore."),
    ))
}

pub async fn backup_delete_core(inv: &Invoker<'_>, name: &str) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let name = name.trim().to_lowercase();
    if !store::delete_backup(&inv.data.db, gid(inv), &name, &inv.by()).await? {
        return refuse("There is no backup with that name.");
    }
    Ok(reply::done(Tone::Config, "Backup deleted", &[("Name", format!("`{name}`"))], None))
}

pub async fn backups_view(inv: &Invoker<'_>) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let all = store::backups(&inv.data.db, gid(inv)).await?;
    let lines: Vec<String> = all.iter().map(|b| format!("`{}` — {} · <t:{}:R>", b.name, logic::counts_text(b.roles_n as usize, b.categories_n as usize, b.channels_n as usize), b.created_at.timestamp())).collect();
    let intro = if lines.is_empty() { "No backups yet. Save one with /backup create." } else { "Restore only creates what is missing; it never changes or deletes anything." };
    Ok(reply::list(Tone::Config, "Backups", Some(intro), &[(&format!("{} of {MAX_BACKUPS}", all.len()), lines)]))
}

pub async fn backup_info_core(inv: &Invoker<'_>, name: &str) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let Some(b) = store::get_backup(&inv.data.db, gid(inv), &name.trim().to_lowercase()).await? else { return refuse("There is no backup with that name.") };
    Ok(reply::done(
        Tone::Config,
        &format!("Backup: {}", b.name),
        &[("Contains", logic::counts_text(b.roles_n as usize, b.categories_n as usize, b.channels_n as usize)), ("Saved by", format!("<@{}>", b.created_by)), ("Saved", format!("<t:{}:f>", b.created_at.timestamp())), ("Size", format!("{} KB", b.data.len() / 1024 + 1))],
        None,
    ))
}

// ---- Slash commands ----

fn choices(names: Vec<String>) -> serenity::CreateAutocompleteResponse {
    serenity::CreateAutocompleteResponse::new().set_choices(names.into_iter().map(|n| serenity::AutocompleteChoice::new(n.clone(), n)).collect())
}

async fn backup_names(ctx: Context<'_>, partial: &str) -> serenity::CreateAutocompleteResponse {
    let g = ctx.guild_id().map_or(0, |g| g.get() as i64);
    let p = partial.to_lowercase();
    choices(store::backups(&ctx.data().db, g).await.unwrap_or_default().into_iter().filter(|b| b.name.contains(&p)).map(|b| b.name).take(25).collect())
}

fn here(ctx: Context<'_>) -> i64 {
    ctx.channel_id().get() as i64
}

/// Staff: temporary voice channels.
#[poise::command(slash_command, guild_only, subcommands("tv_add", "tv_remove", "tv_list"), default_member_permissions = "MANAGE_GUILD", rename = "tempvoice")]
pub async fn tempvoice(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Make a voice channel a creator: joining it opens a room.
#[poise::command(slash_command, guild_only, rename = "add")]
async fn tv_add(
    ctx: Context<'_>,
    #[description = "The voice channel people join"]
    #[channel_types("Voice")]
    channel: serenity::GuildChannel,
    #[description = "Room name; {user} and {number} are filled in (default {user}'s room)"] template: Option<String>,
    #[description = "Member limit, 0 for none"] limit: Option<i64>,
) -> Result<(), Error> {
    reply::send(ctx, tempvoice_add_core(&Invoker::from_poise(ctx)?, channel.id.get() as i64, &template.unwrap_or_else(|| "{user}'s room".into()), limit.unwrap_or(0)).await?).await
}

/// Stop a channel from making rooms.
#[poise::command(slash_command, guild_only, rename = "remove")]
async fn tv_remove(ctx: Context<'_>, #[description = "The creator channel"] #[channel_types("Voice")] channel: serenity::GuildChannel) -> Result<(), Error> {
    reply::send(ctx, tempvoice_remove_core(&Invoker::from_poise(ctx)?, channel.id.get() as i64).await?).await
}

/// Show the creators and how many rooms are open.
#[poise::command(slash_command, guild_only, rename = "list")]
async fn tv_list(ctx: Context<'_>) -> Result<(), Error> {
    reply::send(ctx, tempvoice_view(&Invoker::from_poise(ctx)?).await?).await
}

/// Change your own temporary room.
#[poise::command(slash_command, guild_only, subcommands("room_name", "room_limit", "room_lock", "room_unlock"), rename = "room")]
pub async fn room(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Rename your room.
#[poise::command(slash_command, guild_only, rename = "name")]
async fn room_name(ctx: Context<'_>, #[description = "New name"] name: String) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, room_core(&Invoker::from_poise(ctx)?, RoomAct::Name(name)).await?).await
}

/// Set how many people fit in your room.
#[poise::command(slash_command, guild_only, rename = "limit")]
async fn room_limit(ctx: Context<'_>, #[description = "0 for no limit"] limit: i64) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, room_core(&Invoker::from_poise(ctx)?, RoomAct::Limit(limit)).await?).await
}

/// Stop new people joining your room.
#[poise::command(slash_command, guild_only, rename = "lock")]
async fn room_lock(ctx: Context<'_>) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, room_core(&Invoker::from_poise(ctx)?, RoomAct::Lock).await?).await
}

/// Let people join your room again.
#[poise::command(slash_command, guild_only, rename = "unlock")]
async fn room_unlock(ctx: Context<'_>) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, room_core(&Invoker::from_poise(ctx)?, RoomAct::Unlock).await?).await
}

/// Buttons that jump into voice channels.
#[poise::command(slash_command, guild_only, subcommands("vl_show", "vl_add", "vl_remove", "vl_list", "vl_post"), rename = "voicelink")]
pub async fn voicelink(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Show the voice links.
#[poise::command(slash_command, guild_only, rename = "show")]
async fn vl_show(ctx: Context<'_>) -> Result<(), Error> {
    let (e, rows) = voicelink_show(&Invoker::from_poise(ctx)?).await?;
    ctx.send(poise::CreateReply::default().embed(e).components(rows).ephemeral(true)).await?;
    Ok(())
}

/// Staff: add a voice link.
#[poise::command(slash_command, guild_only, rename = "add", default_member_permissions = "MANAGE_GUILD")]
async fn vl_add(ctx: Context<'_>, #[description = "Voice channel"] #[channel_types("Voice", "Stage")] channel: serenity::GuildChannel, #[description = "Button label"] label: Option<String>) -> Result<(), Error> {
    reply::send(ctx, voicelink_add_core(&Invoker::from_poise(ctx)?, channel.id.get() as i64, &label.unwrap_or_default()).await?).await
}

/// Staff: remove a voice link.
#[poise::command(slash_command, guild_only, rename = "remove", default_member_permissions = "MANAGE_GUILD")]
async fn vl_remove(ctx: Context<'_>, #[description = "Voice channel"] #[channel_types("Voice", "Stage")] channel: serenity::GuildChannel) -> Result<(), Error> {
    reply::send(ctx, voicelink_remove_core(&Invoker::from_poise(ctx)?, channel.id.get() as i64).await?).await
}

/// Staff: list the voice links.
#[poise::command(slash_command, guild_only, rename = "list", default_member_permissions = "MANAGE_GUILD")]
async fn vl_list(ctx: Context<'_>) -> Result<(), Error> {
    reply::send(ctx, voicelink_list_view(&Invoker::from_poise(ctx)?).await?).await
}

/// Staff: post the voice links in a channel.
#[poise::command(slash_command, guild_only, rename = "post", default_member_permissions = "MANAGE_GUILD")]
async fn vl_post(ctx: Context<'_>, #[description = "Channel (default: here)"] #[channel_types("Text", "News")] channel: Option<serenity::GuildChannel>) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, voicelink_post_core(&Invoker::from_poise(ctx)?, channel.map_or(here(ctx), |c| c.id.get() as i64)).await?).await
}

/// Staff: save and restore the server's roles, categories and channels.
#[poise::command(slash_command, guild_only, subcommands("bk_create", "bk_list", "bk_info", "bk_delete", "bk_restore"), default_member_permissions = "MANAGE_GUILD", rename = "backup")]
pub async fn backup(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Save the server's roles, categories and channels now.
#[poise::command(slash_command, guild_only, rename = "create")]
async fn bk_create(ctx: Context<'_>, #[description = "Name (lowercase letters, digits, - and _)"] name: String) -> Result<(), Error> {
    reply::send(ctx, backup_create_core(&Invoker::from_poise(ctx)?, &name).await?).await
}

/// List the backups.
#[poise::command(slash_command, guild_only, rename = "list")]
async fn bk_list(ctx: Context<'_>) -> Result<(), Error> {
    reply::send(ctx, backups_view(&Invoker::from_poise(ctx)?).await?).await
}

/// Show what a backup holds.
#[poise::command(slash_command, guild_only, rename = "info")]
async fn bk_info(ctx: Context<'_>, #[description = "Backup"] #[autocomplete = "backup_names"] name: String) -> Result<(), Error> {
    reply::send(ctx, backup_info_core(&Invoker::from_poise(ctx)?, &name).await?).await
}

/// Delete a backup.
#[poise::command(slash_command, guild_only, rename = "delete")]
async fn bk_delete(ctx: Context<'_>, #[description = "Backup"] #[autocomplete = "backup_names"] name: String) -> Result<(), Error> {
    reply::send(ctx, backup_delete_core(&Invoker::from_poise(ctx)?, &name).await?).await
}

/// Administrator: preview a backup and create what is missing, piece by piece.
#[poise::command(slash_command, guild_only, rename = "restore")]
async fn bk_restore(ctx: Context<'_>, #[description = "Backup"] #[autocomplete = "backup_names"] name: String) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    let (e, rows) = restore::start(&Invoker::from_poise(ctx)?, name.trim().to_lowercase().as_str()).await?;
    ctx.send(poise::CreateReply::default().embed(e).components(rows).ephemeral(true)).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_command_has_both_options_and_subcommands() {
        for c in [tempvoice(), room(), voicelink(), backup()] {
            assert!(c.subcommands.is_empty() || c.parameters.is_empty(), "/{} has both", c.name);
            assert!(!c.subcommands.is_empty());
        }
    }

    #[test]
    fn top_level_command_names_are_unique() {
        let mut seen = std::collections::HashSet::new();
        for c in crate::all_commands() {
            assert!(seen.insert(c.name.to_string()), "duplicate command /{}", c.name);
        }
    }

    #[test]
    fn command_names() {
        let names: Vec<String> = [tempvoice(), room(), voicelink(), backup()].iter().map(|c| c.name.to_string()).collect();
        assert_eq!(names, ["tempvoice", "room", "voicelink", "backup"]);
    }
}
