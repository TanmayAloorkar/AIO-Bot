//! Member commands and the cores the panel and dashboard share.

use super::hooks::{count_for, send_goodbye, send_welcome};
use super::render::{counter_name, fmt_count, serverinfo_embed, userinfo_embed, validate, ServerFacts, UserFacts};
use super::store::{self, Counter, MemberSettings};
use crate::invoker::Invoker;
use crate::moderation::perms::{member_facts, require_manage_server};
use crate::reply::{self, Tone};
use crate::{Context, Data, Error, UserError};
use poise::serenity_prelude::{self as serenity, ChannelId, ChannelType, CreateChannel, CreateEmbed, GuildId, PermissionOverwrite, PermissionOverwriteType, Permissions, RoleId, User};

pub const KINDS: [(&str, &str); 4] = [("all", "All members"), ("humans", "Humans"), ("bots", "Bots"), ("boosts", "Boosts")];
pub const MAX_COUNTERS: usize = 5;

pub fn kind_label(k: &str) -> &'static str {
    KINDS.iter().find(|(t, _)| *t == k).map_or("All members", |(_, l)| l)
}

/// `#baa3ff` or `baa3ff` → colour value.
pub fn parse_colour(s: &str) -> Result<i32, UserError> {
    let h = s.trim().trim_start_matches('#');
    // from_str_radix alone would take a leading sign, giving a colour Discord rejects.
    if h.len() != 6 || !h.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(UserError("Give a colour like #baa3ff.".into()));
    }
    Ok(i32::from_str_radix(h, 16).expect("six hex digits"))
}

fn gid(inv: &Invoker<'_>) -> i64 {
    inv.guild_id.get() as i64
}

/// Permissions a role must not carry to be handed out automatically or from a menu.
const STAFF_PERMS: Permissions = Permissions::ADMINISTRATOR
    .union(Permissions::MANAGE_GUILD)
    .union(Permissions::MANAGE_ROLES)
    .union(Permissions::MANAGE_CHANNELS)
    .union(Permissions::MANAGE_MESSAGES)
    .union(Permissions::MANAGE_WEBHOOKS)
    .union(Permissions::MANAGE_NICKNAMES)
    .union(Permissions::MANAGE_THREADS)
    .union(Permissions::KICK_MEMBERS)
    .union(Permissions::BAN_MEMBERS)
    .union(Permissions::MODERATE_MEMBERS)
    .union(Permissions::MENTION_EVERYONE)
    .union(Permissions::VIEW_AUDIT_LOG);

/// True when a role carries no staff permission.
pub fn role_is_safe(perms: Permissions) -> bool {
    !perms.intersects(STAFF_PERMS)
}

/// Auto roles must be real, not managed, and below the bot (it hands them out).
pub(crate) async fn check_roles(inv: &Invoker<'_>, roles: &[i64]) -> Result<(), Error> {
    if roles.is_empty() {
        return Ok(());
    }
    let top = crate::safety::quarantine::bot_top(inv.ctx, inv.guild_id).await?;
    let g = inv.ctx.cache.guild(inv.guild_id).ok_or("guild not in cache")?;
    for r in roles {
        let role = g.roles.get(&RoleId::new(*r as u64)).ok_or_else(|| UserError("That role no longer exists.".into()))?;
        if role.managed || role.id.get() == inv.guild_id.get() {
            return Err(UserError(format!("@{} can't be given out (it's managed by Discord or an integration).", role.name)).into());
        }
        if !role_is_safe(role.permissions) {
            return Err(UserError(format!("@{} has staff permissions, so it can't be handed out automatically or from a menu.", role.name)).into());
        }
        if role.position >= top {
            return Err(UserError(format!("@{} is not below my highest role, so I can't give it.", role.name)).into());
        }
    }
    Ok(())
}

/// Saves new member settings after the same checks every door uses.
pub async fn save_core(inv: &Invoker<'_>, new: MemberSettings) -> Result<MemberSettings, Error> {
    require_manage_server(inv).await?;
    validate(&new)?;
    let old = store::get(&inv.data.db, gid(inv)).await?;
    let added: Vec<i64> = new.autoroles_humans.iter().chain(&new.autoroles_bots).copied().filter(|r| !old.autoroles_humans.contains(r) && !old.autoroles_bots.contains(r)).collect();
    check_roles(inv, &added).await?;
    if (new.welcome_enabled && new.welcome_channel.is_none()) || (new.goodbye_enabled && new.goodbye_channel.is_none()) {
        return Err(UserError("Pick a channel before turning it on.".into()).into());
    }
    store::save(&inv.data.db, &new, &inv.by()).await?;
    Ok(new)
}

/// Loads, applies `f`, saves through [`save_core`].
pub async fn update_core(inv: &Invoker<'_>, f: impl FnOnce(&mut MemberSettings)) -> Result<MemberSettings, Error> {
    let mut s = store::get(&inv.data.db, gid(inv)).await?;
    f(&mut s);
    save_core(inv, s).await
}

fn ch(c: Option<i64>) -> String {
    c.map_or("not set".into(), |c| format!("<#{c}>"))
}

fn on_off(b: bool) -> String {
    if b { "on".into() } else { "off".into() }
}

pub fn welcome_view(s: &MemberSettings) -> CreateEmbed {
    let mut lines = vec![("Welcome", on_off(s.welcome_enabled)), ("Channel", ch(s.welcome_channel)), ("Style", if s.welcome_embed { "embed".into() } else { "plain text".into() })];
    if s.welcome_embed {
        lines.push(("Title", s.welcome_title.clone()));
        lines.push(("Colour", format!("#{:06x}", s.welcome_colour)));
    }
    lines.push(("Message", s.welcome_text.clone()));
    if !s.welcome_button_label.is_empty() {
        lines.push(("Button", format!("{} → {}", s.welcome_button_label, s.welcome_button_url)));
    }
    lines.push(("DM too", on_off(s.welcome_dm)));
    reply::done(Tone::Members, "👋 Welcome", &lines, Some("Variables: {user} {mention} {server} {count} {inviter} {age}"))
}

pub fn goodbye_view(s: &MemberSettings) -> CreateEmbed {
    reply::done(
        Tone::Members,
        "🚪 Goodbye",
        &[("Goodbye", on_off(s.goodbye_enabled)), ("Channel", ch(s.goodbye_channel)), ("Style", if s.goodbye_embed { "embed".into() } else { "plain text".into() }), ("Message", s.goodbye_text.clone())],
        Some("Variables: {user} {server} {count} {inviter} {age}"),
    )
}

fn role_list(ids: &[i64]) -> String {
    if ids.is_empty() { "none".into() } else { ids.iter().map(|r| format!("<@&{r}>")).collect::<Vec<_>>().join(" ") }
}

pub async fn autoroles_view(inv: &Invoker<'_>, s: &MemberSettings) -> Result<CreateEmbed, Error> {
    let verify = crate::safety::store::get_settings(&inv.data.db, gid(inv)).await?.verify_mode;
    let note = (verify != "off").then_some("Verification is on, so people don't get these on join: use Roles given on pass (Safety) instead. Bot roles still apply.");
    Ok(reply::done(Tone::Members, "🎭 Auto roles", &[("For people", role_list(&s.autoroles_humans)), ("For bots", role_list(&s.autoroles_bots))], note))
}

pub async fn test_core(inv: &Invoker<'_>, goodbye: bool) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let s = store::get(&inv.data.db, gid(inv)).await?;
    let name = inv.ctx.cache.guild(inv.guild_id).and_then(|g| g.members.get(&inv.user.id).map(|m| m.display_name().to_string())).unwrap_or_else(|| inv.user.display_name().to_string());
    let r = if goodbye { send_goodbye(inv.ctx, inv.data, &s, inv.guild_id, &inv.user, &name).await } else { send_welcome(inv.ctx, inv.data, &s, inv.guild_id, &inv.user, &name).await };
    r.map_err(UserError)?;
    let (what, c) = if goodbye { ("goodbye", s.goodbye_channel) } else { ("welcome", s.welcome_channel) };
    Ok(reply::done(Tone::Members, &format!("Test {what} sent"), &[("Channel", ch(c))], None))
}

/// What /userinfo shows for `user`, whether or not they're still here.
pub async fn userinfo_facts(ctx: &serenity::Context, data: &Data, guild: GuildId, user: &User) -> UserFacts {
    let member = guild.member(ctx, user.id).await.ok();
    let (roles, perms) = match &member {
        Some(m) => {
            let perms = member_facts(ctx, guild, m).await.map(|f| f.permissions).unwrap_or_else(|_| Permissions::empty());
            let mut rs: Vec<(u16, u64)> = ctx.cache.guild(guild).map_or(vec![], |g| m.roles.iter().filter_map(|r| g.roles.get(r).map(|x| (x.position, r.get()))).collect());
            rs.sort_by_key(|r| std::cmp::Reverse(r.0));
            (rs.into_iter().map(|(_, r)| format!("<@&{r}>")).collect(), perms)
        }
        None => (vec![], Permissions::empty()),
    };
    let inviter = match store::inviter_of(&data.db, guild.get() as i64, user.id.get() as i64).await {
        Ok(Some(i)) => Some(format!("<@{i}>")),
        _ => None,
    };
    UserFacts {
        name: member.as_ref().map_or_else(|| user.display_name().to_string(), |m| m.display_name().to_string()),
        id: user.id.get(),
        avatar: Some(member.as_ref().map_or_else(|| user.face(), |m| m.face())),
        created: *user.id.created_at(),
        joined: member.as_ref().and_then(|m| m.joined_at.map(|j| *j)),
        roles,
        perms,
        boosting_since: member.as_ref().and_then(|m| m.premium_since.map(|t| *t)),
        timed_out_until: member.as_ref().and_then(|m| m.communication_disabled_until.map(|t| *t)),
        inviter,
    }
}

pub fn serverinfo_facts(ctx: &serenity::Context, guild: GuildId) -> Option<ServerFacts> {
    let g = ctx.cache.guild(guild)?;
    let bots = g.members.values().filter(|m| m.user.bot).count() as u64;
    let kind = |k: ChannelType| g.channels.values().filter(|c| c.kind == k).count() as u64;
    Some(ServerFacts {
        name: g.name.to_string(),
        icon: g.icon_url(),
        owner_id: g.owner_id.get(),
        created: *g.id.created_at(),
        humans: g.member_count.saturating_sub(bots),
        bots,
        text: kind(ChannelType::Text) + kind(ChannelType::News),
        voice: kind(ChannelType::Voice) + kind(ChannelType::Stage),
        categories: kind(ChannelType::Category),
        roles: g.roles.len() as u64,
        emojis: g.emojis.len() as u64,
        stickers: g.stickers.len() as u64,
        tier: u8::from(g.premium_tier),
        boosts: g.premium_subscription_count.unwrap_or(0),
        verification: format!("{:?}", g.verification_level),
    })
}

pub async fn invites_core(inv: &Invoker<'_>, user: &User) -> Result<CreateEmbed, Error> {
    let brought = store::invited_by(&inv.data.db, gid(inv), user.id.get() as i64).await?;
    let here = present(inv.ctx, inv.guild_id, &brought);
    Ok(reply::done(Tone::Members, &format!("📨 Invites: {}", user.display_name()), &[("Joined with their invites", fmt_count(brought.len() as u64)), ("Still here", fmt_count(here))], None))
}

fn present(ctx: &serenity::Context, guild: GuildId, ids: &[i64]) -> u64 {
    ctx.cache.guild(guild).map_or(0, |g| ids.iter().filter(|i| g.members.contains_key(&serenity::UserId::new(**i as u64))).count() as u64)
}

/// Top inviters as (inviter, joined, still here).
pub async fn top_rows(inv_ctx: &serenity::Context, data: &Data, guild: GuildId, limit: i64) -> Result<Vec<(i64, u64, u64)>, Error> {
    let top = store::top_inviters(&data.db, guild.get() as i64, limit).await?;
    Ok(top.into_iter().map(|(who, users)| (who, users.len() as u64, present(inv_ctx, guild, &users))).collect())
}

pub async fn invites_top_core(inv: &Invoker<'_>) -> Result<CreateEmbed, Error> {
    let rows = top_rows(inv.ctx, inv.data, inv.guild_id, 10).await?;
    let lines: Vec<String> = rows.iter().enumerate().map(|(i, (who, n, here))| format!("{}. <@{who}> — {} joined, {} still here", i + 1, fmt_count(*n), fmt_count(*here))).collect();
    let intro = lines.is_empty().then_some("No invites tracked yet. Joins are tracked from when the bot started watching invites.");
    Ok(reply::list(Tone::Members, "📨 Top inviters", intro, &[("", lines)]))
}

pub async fn counters_view(inv: &Invoker<'_>) -> Result<CreateEmbed, Error> {
    let list = store::counters(&inv.data.db, gid(inv)).await?;
    let lines: Vec<String> = list.iter().map(|c| format!("<#{}> — {} (`{}`)", c.channel_id, kind_label(&c.kind), c.template)).collect();
    let intro = lines.is_empty().then_some("No count channels yet.");
    Ok(reply::list(Tone::Members, "🔢 Member counts", intro, &[(&format!("{} of {MAX_COUNTERS}", list.len()), lines)]))
}

/// The count channel's name template: default when empty, must hold `{count}`, at most 90 characters.
pub fn counter_template(kind: &str, template: &str) -> Result<String, UserError> {
    if !KINDS.iter().any(|(k, _)| *k == kind) {
        return Err(UserError("Pick what to count: all members, humans, bots or boosts.".into()));
    }
    let t = if template.trim().is_empty() { format!("{}: {{count}}", kind_label(kind)) } else { template.trim().to_string() };
    if !t.contains("{count}") {
        return Err(UserError("The name needs {count} where the number goes, like Members: {count}.".into()));
    }
    if t.chars().count() > 90 {
        return Err(UserError("Keep the name to 90 characters.".into()));
    }
    Ok(t)
}

/// Creates a locked voice channel showing the count, and tracks it.
pub async fn counter_add_core(inv: &Invoker<'_>, kind: &str, template: &str) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let template = counter_template(kind, template)?;
    if store::counters(&inv.data.db, gid(inv)).await?.len() >= MAX_COUNTERS {
        return Err(UserError(format!("At most {MAX_COUNTERS} count channels. Remove one first.")).into());
    }
    let n = count_for(inv.ctx, inv.guild_id, kind).unwrap_or(0);
    let everyone = PermissionOverwrite { allow: Permissions::VIEW_CHANNEL, deny: Permissions::CONNECT, kind: PermissionOverwriteType::Role(RoleId::new(inv.guild_id.get())) };
    let channel = inv
        .guild_id
        .create_channel(&inv.ctx.http, CreateChannel::new(counter_name(&template, n)).kind(ChannelType::Voice).permissions(vec![everyone]).audit_log_reason("Member-count channel"))
        .await
        .map_err(|e| UserError(format!("I couldn't create the channel (I need Manage Channels): {e}")))?;
    store::add_counter(&inv.data.db, gid(inv), &Counter { channel_id: channel.id.get() as i64, kind: kind.into(), template: template.clone() }, &inv.by()).await?;
    Ok(reply::done(Tone::Members, "🔢 Count channel added", &[("Channel", format!("<#{}>", channel.id)), ("Counts", kind_label(kind).into()), ("Name", template)], Some("It updates at most every 10 minutes.")))
}

pub async fn counter_remove_core(inv: &Invoker<'_>, channel: ChannelId, delete: bool) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    if !store::remove_counter(&inv.data.db, gid(inv), channel.get() as i64, &inv.by()).await? {
        return Err(UserError("That channel isn't a count channel.".into()).into());
    }
    if delete {
        let _ = channel.delete(&inv.ctx.http).await;
    }
    Ok(reply::done(Tone::Members, "🔢 Count channel removed", &[("Channel", format!("<#{channel}>")), ("Deleted", if delete { "yes".into() } else { "no, it just stops updating".into() })], None))
}

// ---- Slash commands ----

/// Show info about a member.
#[poise::command(slash_command, guild_only)]
pub async fn userinfo(ctx: Context<'_>, #[description = "Member (you if empty)"] member: Option<User>) -> Result<(), Error> {
    let guild = ctx.guild_id().ok_or("guild only")?;
    let user = member.unwrap_or_else(|| ctx.author().clone());
    let f = userinfo_facts(ctx.serenity_context(), ctx.data(), guild, &user).await;
    ctx.send(poise::CreateReply::default().embed(userinfo_embed(&f, chrono::Utc::now())).allowed_mentions(serenity::CreateAllowedMentions::new())).await?;
    Ok(())
}

/// Show info about this server.
#[poise::command(slash_command, guild_only)]
pub async fn serverinfo(ctx: Context<'_>) -> Result<(), Error> {
    let guild = ctx.guild_id().ok_or("guild only")?;
    let f = serverinfo_facts(ctx.serenity_context(), guild).ok_or_else(|| UserError("I can't see this server's details yet. Try again in a moment.".into()))?;
    ctx.send(poise::CreateReply::default().embed(serverinfo_embed(&f, chrono::Utc::now())).allowed_mentions(serenity::CreateAllowedMentions::new())).await?;
    Ok(())
}

/// Who joined with whose invite.
#[poise::command(slash_command, guild_only, subcommands("invites_count", "invites_top"))]
pub async fn invites(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// How many people joined with a member's invites.
#[poise::command(slash_command, guild_only, rename = "count")]
async fn invites_count(ctx: Context<'_>, #[description = "Member (you if empty)"] member: Option<User>) -> Result<(), Error> {
    let user = member.unwrap_or_else(|| ctx.author().clone());
    reply::send(ctx, invites_core(&Invoker::from_poise(ctx)?, &user).await?).await
}

/// The top 10 inviters.
#[poise::command(slash_command, guild_only, rename = "top")]
async fn invites_top(ctx: Context<'_>) -> Result<(), Error> {
    reply::send(ctx, invites_top_core(&Invoker::from_poise(ctx)?).await?).await
}

#[derive(Debug, Clone, Copy, poise::ChoiceParameter)]
pub enum Style {
    #[name = "embed"]
    Embed,
    #[name = "plain text"]
    Plain,
}

/// Welcome new members.
#[poise::command(slash_command, guild_only, subcommands("welcome_view_cmd", "welcome_set", "welcome_toggle", "welcome_test"), default_member_permissions = "MANAGE_GUILD")]
pub async fn welcome(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Show the welcome settings.
#[poise::command(slash_command, guild_only, rename = "view")]
async fn welcome_view_cmd(ctx: Context<'_>) -> Result<(), Error> {
    let inv = Invoker::from_poise(ctx)?;
    require_manage_server(&inv).await?;
    reply::send(ctx, welcome_view(&store::get(&ctx.data().db, gid(&inv)).await?)).await
}

/// Change the welcome. Use "none" to clear the image or the button.
#[allow(clippy::too_many_arguments)]
#[poise::command(slash_command, guild_only, rename = "set")]
async fn welcome_set(
    ctx: Context<'_>,
    #[description = "Channel to post in"]
    #[channel_types("Text", "News")]
    channel: Option<serenity::GuildChannel>,
    #[description = "Message ({user} {mention} {server} {count} {inviter} {age})"] message: Option<String>,
    #[description = "Embed title"] title: Option<String>,
    #[description = "Embed or plain text"] style: Option<Style>,
    #[description = "Embed colour, like #baa3ff"] colour: Option<String>,
    #[description = "Image link, or none"] image: Option<String>,
    #[description = "Button label, or none"] button_label: Option<String>,
    #[description = "Button link"] button_url: Option<String>,
    #[description = "Also DM the member"] dm: Option<bool>,
) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    let colour = colour.map(|c| parse_colour(&c)).transpose()?;
    let clear = |v: String| if v.trim().eq_ignore_ascii_case("none") { String::new() } else { v.trim().to_string() };
    let s = update_core(&Invoker::from_poise(ctx)?, |s| {
        if let Some(c) = channel {
            s.welcome_channel = Some(c.id.get() as i64);
        }
        if let Some(m) = message {
            s.welcome_text = m.replace("\\n", "\n");
        }
        if let Some(t) = title {
            s.welcome_title = t;
        }
        if let Some(st) = style {
            s.welcome_embed = matches!(st, Style::Embed);
        }
        if let Some(c) = colour {
            s.welcome_colour = c;
        }
        if let Some(i) = image {
            s.welcome_image = clear(i);
        }
        if let Some(l) = button_label {
            s.welcome_button_label = clear(l);
            if s.welcome_button_label.is_empty() {
                s.welcome_button_url.clear();
            }
        }
        if let Some(u) = button_url {
            s.welcome_button_url = clear(u);
        }
        if let Some(d) = dm {
            s.welcome_dm = d;
        }
    })
    .await?;
    reply::send(ctx, welcome_view(&s)).await
}

/// Turn the welcome on or off.
#[poise::command(slash_command, guild_only, rename = "toggle")]
async fn welcome_toggle(ctx: Context<'_>, #[description = "On or off"] on: bool) -> Result<(), Error> {
    let s = update_core(&Invoker::from_poise(ctx)?, |s| s.welcome_enabled = on).await?;
    reply::send(ctx, welcome_view(&s)).await
}

/// Send the welcome for yourself, to check how it looks.
#[poise::command(slash_command, guild_only, rename = "test")]
async fn welcome_test(ctx: Context<'_>) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, test_core(&Invoker::from_poise(ctx)?, false).await?).await
}

/// Say goodbye when members leave.
#[poise::command(slash_command, guild_only, subcommands("goodbye_view_cmd", "goodbye_set", "goodbye_toggle", "goodbye_test"), default_member_permissions = "MANAGE_GUILD")]
pub async fn goodbye(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Show the goodbye settings.
#[poise::command(slash_command, guild_only, rename = "view")]
async fn goodbye_view_cmd(ctx: Context<'_>) -> Result<(), Error> {
    let inv = Invoker::from_poise(ctx)?;
    require_manage_server(&inv).await?;
    reply::send(ctx, goodbye_view(&store::get(&ctx.data().db, gid(&inv)).await?)).await
}

/// Change the goodbye.
#[poise::command(slash_command, guild_only, rename = "set")]
async fn goodbye_set(
    ctx: Context<'_>,
    #[description = "Channel to post in"]
    #[channel_types("Text", "News")]
    channel: Option<serenity::GuildChannel>,
    #[description = "Message ({user} {server} {count} {inviter} {age})"] message: Option<String>,
    #[description = "Embed or plain text"] style: Option<Style>,
) -> Result<(), Error> {
    let s = update_core(&Invoker::from_poise(ctx)?, |s| {
        if let Some(c) = channel {
            s.goodbye_channel = Some(c.id.get() as i64);
        }
        if let Some(m) = message {
            s.goodbye_text = m.replace("\\n", "\n");
        }
        if let Some(st) = style {
            s.goodbye_embed = matches!(st, Style::Embed);
        }
    })
    .await?;
    reply::send(ctx, goodbye_view(&s)).await
}

/// Turn the goodbye on or off.
#[poise::command(slash_command, guild_only, rename = "toggle")]
async fn goodbye_toggle(ctx: Context<'_>, #[description = "On or off"] on: bool) -> Result<(), Error> {
    let s = update_core(&Invoker::from_poise(ctx)?, |s| s.goodbye_enabled = on).await?;
    reply::send(ctx, goodbye_view(&s)).await
}

/// Send the goodbye for yourself, to check how it looks.
#[poise::command(slash_command, guild_only, rename = "test")]
async fn goodbye_test(ctx: Context<'_>) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, test_core(&Invoker::from_poise(ctx)?, true).await?).await
}

#[derive(Debug, Clone, Copy, poise::ChoiceParameter)]
pub enum Who {
    #[name = "people"]
    People,
    #[name = "bots"]
    Bots,
}

/// Roles given to everyone who joins.
#[poise::command(slash_command, guild_only, subcommands("autoroles_add", "autoroles_remove", "autoroles_list"), default_member_permissions = "MANAGE_GUILD")]
pub async fn autoroles(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Give a role to everyone who joins.
#[poise::command(slash_command, guild_only, rename = "add")]
async fn autoroles_add(ctx: Context<'_>, #[description = "Role"] role: serenity::Role, #[description = "People or bots"] r#for: Who) -> Result<(), Error> {
    let inv = Invoker::from_poise(ctx)?;
    let id = role.id.get() as i64;
    let s = update_core(&inv, |s| {
        let list = if matches!(r#for, Who::Bots) { &mut s.autoroles_bots } else { &mut s.autoroles_humans };
        if !list.contains(&id) {
            list.push(id);
        }
    })
    .await?;
    reply::send(ctx, autoroles_view(&inv, &s).await?).await
}

/// Stop giving a role on join.
#[poise::command(slash_command, guild_only, rename = "remove")]
async fn autoroles_remove(ctx: Context<'_>, #[description = "Role"] role: serenity::Role) -> Result<(), Error> {
    let inv = Invoker::from_poise(ctx)?;
    let id = role.id.get() as i64;
    let s = update_core(&inv, |s| {
        s.autoroles_humans.retain(|r| *r != id);
        s.autoroles_bots.retain(|r| *r != id);
    })
    .await?;
    reply::send(ctx, autoroles_view(&inv, &s).await?).await
}

/// Show the auto roles.
#[poise::command(slash_command, guild_only, rename = "list")]
async fn autoroles_list(ctx: Context<'_>) -> Result<(), Error> {
    let inv = Invoker::from_poise(ctx)?;
    require_manage_server(&inv).await?;
    let s = store::get(&ctx.data().db, gid(&inv)).await?;
    reply::send(ctx, autoroles_view(&inv, &s).await?).await
}

#[derive(Debug, Clone, Copy, poise::ChoiceParameter)]
pub enum Kind {
    #[name = "all members"]
    All,
    #[name = "humans"]
    Humans,
    #[name = "bots"]
    Bots,
    #[name = "boosts"]
    Boosts,
}

impl Kind {
    fn token(self) -> &'static str {
        match self {
            Kind::All => "all",
            Kind::Humans => "humans",
            Kind::Bots => "bots",
            Kind::Boosts => "boosts",
        }
    }
}

/// Voice channels whose name shows a live count.
#[poise::command(slash_command, guild_only, subcommands("membercount_add", "membercount_remove", "membercount_list"), default_member_permissions = "MANAGE_GUILD")]
pub async fn membercount(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Create a count channel.
#[poise::command(slash_command, guild_only, rename = "add")]
async fn membercount_add(ctx: Context<'_>, #[description = "What to count"] kind: Kind, #[description = "Name, with {count} for the number"] name: Option<String>) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, counter_add_core(&Invoker::from_poise(ctx)?, kind.token(), name.as_deref().unwrap_or("")).await?).await
}

/// Stop updating a count channel.
#[poise::command(slash_command, guild_only, rename = "remove")]
async fn membercount_remove(
    ctx: Context<'_>,
    #[description = "The count channel"]
    #[channel_types("Voice")]
    channel: serenity::GuildChannel,
    #[description = "Also delete the channel"] delete: Option<bool>,
) -> Result<(), Error> {
    reply::send(ctx, counter_remove_core(&Invoker::from_poise(ctx)?, channel.id, delete.unwrap_or(true)).await?).await
}

/// Show the count channels.
#[poise::command(slash_command, guild_only, rename = "list")]
async fn membercount_list(ctx: Context<'_>) -> Result<(), Error> {
    let inv = Invoker::from_poise(ctx)?;
    require_manage_server(&inv).await?;
    reply::send(ctx, counters_view(&inv).await?).await
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_colour_accepts_hex() {
        assert_eq!(parse_colour("#baa3ff").unwrap(), 0xbaa3ff);
        assert_eq!(parse_colour("BAA3FF").unwrap(), 0xbaa3ff);
        assert!(parse_colour("purple").is_err());
        assert!(parse_colour("#1234567").is_err());
        assert!(parse_colour("-abcde").is_err() && parse_colour("+abcde").is_err());
        assert_eq!(parse_colour("#ffffff").unwrap(), 0xffffff);
    }

    #[test]
    fn counter_template_checked() {
        assert_eq!(counter_template("humans", " ").unwrap(), "Humans: {count}");
        assert!(counter_template("all", "Members").is_err());
        assert!(counter_template("all", &format!("{{count}}{}", "x".repeat(95))).is_err());
        assert!(counter_template("nope", "").is_err());
    }

    #[test]
    fn staff_permission_roles_are_refused() {
        assert!(role_is_safe(Permissions::SEND_MESSAGES | Permissions::ATTACH_FILES));
        assert!(!role_is_safe(Permissions::ADMINISTRATOR));
        assert!(!role_is_safe(Permissions::SEND_MESSAGES | Permissions::BAN_MEMBERS));
        assert!(!role_is_safe(Permissions::MANAGE_ROLES) && !role_is_safe(Permissions::MENTION_EVERYONE));
    }

    #[test]
    fn counter_kind_tokens() {
        assert_eq!(KINDS.iter().map(|k| k.0).collect::<Vec<_>>(), ["all", "humans", "bots", "boosts"]);
        assert_eq!(kind_label("humans"), "Humans");
    }
}
