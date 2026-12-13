//! Live behaviour: suggestion votes, form pop-ups, ticket buttons, ticket close, and the AFK message hook.

use super::logic::{self, Fm, Tk};
use super::store::{self, Form, Suggestion, Ticket};
use crate::reply;
use crate::Data;
use chrono::Utc;
use poise::serenity_prelude::{
    self as serenity, ChannelId, ChannelType, ComponentInteraction, CreateAllowedMentions, CreateAttachment, CreateChannel, CreateInteractionResponse, CreateInteractionResponseFollowup,
    CreateInteractionResponseMessage, CreateMessage, EditMessage, GetMessages, GuildId, Message, MessageId, ModalInteraction, Permissions, UserId,
};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::RwLock;

type Res = Result<(), crate::Error>;

// ---- AFK ----

struct AfkCache {
    enabled: bool,
    users: HashSet<i64>,
}

static AFK: RwLock<Option<std::sync::Arc<AfkCache>>> = RwLock::const_new(None);
static AFK_GEN: AtomicU64 = AtomicU64::new(0);
static AFK_REPLIED: LazyLock<Mutex<HashMap<u64, Instant>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// Drops the AFK cache; the next message reloads it. Call after any AFK or settings change.
pub async fn invalidate_afk() {
    AFK_GEN.fetch_add(1, Ordering::SeqCst);
    *AFK.write().await = None;
}

async fn afk_cache(data: &Data) -> Option<std::sync::Arc<AfkCache>> {
    if let Some(c) = AFK.read().await.clone() {
        return Some(c);
    }
    let start = AFK_GEN.load(Ordering::SeqCst);
    let gid = data.home_guild.get() as i64;
    let enabled = store::settings(&data.db, gid).await.map(|s| s.afk_enabled).map_err(|e| tracing::warn!("community: loading settings failed: {e}")).ok()?;
    let users: HashSet<i64> = store::all_afk_users(&data.db, gid).await.map_err(|e| tracing::warn!("community: loading AFK failed: {e}")).ok()?.into_iter().collect();
    let c = std::sync::Arc::new(AfkCache { enabled, users });
    let mut slot = AFK.write().await;
    if AFK_GEN.load(Ordering::SeqCst) == start {
        *slot = Some(c.clone());
    }
    Some(c)
}

/// Who among `mentioned` is away.
pub fn away_among(mentioned: &[i64], away: &HashSet<i64>, author: i64) -> Vec<i64> {
    let mut v: Vec<i64> = mentioned.iter().copied().filter(|u| *u != author && away.contains(u)).collect();
    v.sort_unstable();
    v.dedup();
    v
}

pub async fn on_message(ctx: &serenity::Context, data: &Data, msg: &Message) {
    if msg.author.bot || msg.guild_id != Some(data.home_guild) {
        return;
    }
    let Some(c) = afk_cache(data).await else { return };
    if c.users.is_empty() {
        return;
    }
    let gid = data.home_guild.get() as i64;
    let author = msg.author.id.get() as i64;
    if c.users.contains(&author) {
        match store::clear_afk(&data.db, gid, author).await {
            Ok(Some(_)) => {
                invalidate_afk().await;
                if let Ok(m) = msg.channel_id.send_message(&ctx.http, CreateMessage::new().content(format!("Welcome back, {}. Your AFK is cleared.", msg.author.name)).allowed_mentions(CreateAllowedMentions::new())).await {
                    let (http, ch) = (ctx.http.clone(), msg.channel_id);
                    tokio::spawn(async move {
                        tokio::time::sleep(Duration::from_secs(10)).await;
                        let _ = ch.delete_message(&http, m.id).await;
                    });
                }
            }
            Ok(None) => {}
            Err(e) => tracing::warn!("community: clearing AFK failed: {e}"),
        }
    }
    // Members already away still clear when they post even if staff switched AFK off; replies only while it's on.
    if !c.enabled {
        return;
    }
    let mentioned: Vec<i64> = msg.mentions.iter().map(|u| u.id.get() as i64).collect();
    let away = away_among(&mentioned, &c.users, author);
    if away.is_empty() {
        return;
    }
    {
        let mut m = AFK_REPLIED.lock().expect("lock");
        if !logic::cooldown_ok(m.get(&msg.channel_id.get()).copied(), Instant::now()) {
            return;
        }
        m.insert(msg.channel_id.get(), Instant::now());
    }
    let rows = match store::afks_of(&data.db, gid, &away).await {
        Ok(r) => r,
        Err(e) => return tracing::warn!("community: loading AFK failed: {e}"),
    };
    let Some(embed) = logic::afk_embed(&rows.into_iter().map(|a| (a.user_id, a.reason, a.since)).collect::<Vec<_>>()) else { return };
    let reply = CreateMessage::new().embed(embed).reference_message(msg).allowed_mentions(CreateAllowedMentions::new());
    if let Err(e) = msg.channel_id.send_message(&ctx.http, reply).await {
        tracing::warn!("community: AFK reply failed: {e}");
    }
}

// ---- Suggestions ----

/// Rebuilds a suggestion's message from the stored suggestion and votes.
pub async fn refresh_suggestion(ctx: &serenity::Context, data: &Data, s: &Suggestion) {
    let Some(m) = s.message_id else { return };
    let (up, down) = store::suggestion_counts(&data.db, s.id).await.unwrap_or((0, 0));
    let author = UserId::new(s.user_id as u64).to_user(ctx).await.map_or_else(|_| "a member".to_string(), |u| u.name);
    let decider = match s.decided_by {
        Some(d) => UserId::new(d as u64).to_user(ctx).await.ok().map(|u| u.name),
        None => None,
    };
    let edit = EditMessage::new().embed(logic::suggestion_embed(s, &author, decider.as_deref())).components(logic::suggestion_components(s, up, down));
    if let Err(e) = ChannelId::new(s.channel_id as u64).edit_message(&ctx.http, MessageId::new(m as u64), edit).await {
        tracing::warn!("community: updating suggestion {} failed: {e}", s.id);
    }
}

// ---- Tickets ----

/// May this member close a ticket: its owner, a staff role, or Manage Server.
pub fn can_close(t: &Ticket, user: i64, member_roles: &[i64], staff_roles: &[i64], manage_server: bool) -> bool {
    t.user_id == user || manage_server || member_roles.iter().any(|r| staff_roles.contains(r))
}

/// Creates the ticket's private channel and posts the welcome message. On a failure after the ticket row exists, closes it again.
pub async fn create_ticket(ctx: &serenity::Context, data: &Data, guild: GuildId, user: UserId, subject: &str) -> Result<(i64, ChannelId), crate::Error> {
    let g = guild.get() as i64;
    let s = store::settings(&data.db, g).await?;
    if !s.tickets_enabled {
        return Err(crate::UserError("Tickets are turned off.".into()).into());
    }
    let Some(category) = s.tickets_category else { return Err(crate::UserError("Staff haven't chosen a ticket category yet.".into()).into()) };
    logic::validate_subject(subject)?;
    let Some(id) = store::open_ticket(&data.db, g, user.get() as i64, subject.trim(), s.tickets_max_open).await? else {
        return Err(crate::UserError(format!("You already have {} open ticket{}. Close it first.", s.tickets_max_open, if s.tickets_max_open == 1 { "" } else { "s" })).into());
    };
    let mut made: Option<ChannelId> = None;
    let built = async {
        let bot = ctx.cache.current_user().id;
        let create = CreateChannel::new(logic::ticket_channel_name(id)).kind(ChannelType::Text).category(ChannelId::new(category as u64)).topic(format!("Ticket #{id}: {}", crate::utility::roles::logic::cut(subject.trim().to_string(), 200))).permissions(logic::overwrites(guild, bot, user, &s.tickets_staff_roles));
        let ch = guild.create_channel(&ctx.http, create).await?;
        made = Some(ch.id);
        store::set_ticket_channel(&data.db, id, ch.id.get() as i64).await?;
        let t = store::get_ticket(&data.db, id).await?.ok_or_else(|| crate::UserError("The ticket vanished.".into()))?;
        let (embed, rows) = logic::ticket_welcome(&t);
        ch.id.send_message(&ctx.http, CreateMessage::new().content(format!("<@{}>", user.get())).embed(embed).components(rows).allowed_mentions(CreateAllowedMentions::new().users([user]))).await?;
        Ok::<_, crate::Error>(ch.id)
    }
    .await;
    match built {
        Ok(ch) => Ok((id, ch)),
        Err(e) => {
            let _ = store::close_ticket(&data.db, id, 0, "could not be created").await;
            if let Some(ch) = made {
                // Don't leave a channel the member can see but no ticket owns.
                let _ = ch.delete(&ctx.http).await;
            }
            tracing::warn!("community: creating ticket channel failed: {e}");
            Err(crate::UserError("I couldn't create the ticket channel. Staff need to give me Manage Channels in the ticket category.".into()).into())
        }
    }
}

/// Closes an open ticket: marks it, writes the transcript to the log channel, deletes the channel after 10 seconds.
/// `Ok(false)` when it was already closed.
pub async fn close_ticket_flow(ctx: &serenity::Context, data: &Data, t: &Ticket, by: UserId, reason: &str) -> Result<bool, crate::Error> {
    let Some(closed) = store::close_ticket(&data.db, t.id, by.get() as i64, reason).await? else { return Ok(false) };
    let Some(ch) = closed.channel_id.map(|c| ChannelId::new(c as u64)) else { return Ok(true) };
    let s = store::settings(&data.db, closed.guild_id).await?;
    let closer = by.to_user(ctx).await.map_or_else(|_| format!("user {}", by.get()), |u| u.name);
    if let Some(log) = s.tickets_log_channel {
        let mut lines: Vec<(chrono::DateTime<Utc>, String, String)> = vec![];
        let mut before: Option<MessageId> = None;
        for _ in 0..logic::TRANSCRIPT_MAX {
            let mut q = GetMessages::new().limit(100);
            if let Some(b) = before {
                q = q.before(b);
            }
            let Ok(page) = ch.messages(&ctx.http, q).await else { break };
            if page.is_empty() {
                break;
            }
            before = page.last().map(|m| m.id);
            let n = page.len();
            for m in page {
                let mut text = m.content.clone();
                for a in &m.attachments {
                    text.push_str(&format!(" [file: {}]", a.url));
                }
                if text.is_empty() && !m.embeds.is_empty() {
                    text = "[embed]".into();
                }
                lines.push((m.timestamp.to_utc(), m.author.name.clone(), text.replace('\n', "\n    ")));
            }
            if n < 100 {
                break;
            }
        }
        lines.reverse();
        let body = logic::cap_bytes(logic::transcript_text(&closed, &closer, &lines), 7_000_000);
        let msg = CreateMessage::new().embed(logic::ticket_log_embed(&closed, &closer, lines.len())).add_file(CreateAttachment::bytes(body.into_bytes(), format!("{}.txt", logic::ticket_channel_name(closed.id)))).allowed_mentions(CreateAllowedMentions::new());
        if let Err(e) = ChannelId::new(log as u64).send_message(&ctx.http, msg).await {
            tracing::warn!("community: posting the transcript failed: {e}");
        }
    }
    let _ = ch.send_message(&ctx.http, CreateMessage::new().embed(reply::done(reply::Tone::Panel, "Ticket closed", &[("Closed by", closer)], Some("This channel is deleted in 10 seconds."))).allowed_mentions(CreateAllowedMentions::new())).await;
    let http = ctx.http.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(10)).await;
        let _ = ch.delete(&http).await;
    });
    Ok(true)
}

/// A deleted ticket channel closes its ticket.
pub async fn on_channel_delete(data: &Data, channel: &serenity::GuildChannel) {
    match store::ticket_by_channel(&data.db, channel.id.get() as i64).await {
        Ok(Some(t)) => {
            let _ = store::close_ticket(&data.db, t.id, 0, "channel deleted").await;
        }
        Ok(None) => {}
        Err(e) => tracing::warn!("community: closing a ticket of a deleted channel failed: {e}"),
    }
}

// ---- Interactions ----

pub async fn handle(ctx: &serenity::Context, data: &Data, interaction: &serenity::Interaction) {
    let res = match interaction {
        serenity::Interaction::Component(ci) if ci.guild_id == Some(data.home_guild) && ci.data.custom_id.starts_with("su:") => on_vote(ctx, data, ci).await,
        serenity::Interaction::Component(ci) if ci.guild_id == Some(data.home_guild) && ci.data.custom_id.starts_with("fm:") => on_form_button(ctx, data, ci).await,
        serenity::Interaction::Component(ci) if ci.guild_id == Some(data.home_guild) && ci.data.custom_id.starts_with("tk:") => on_ticket_button(ctx, data, ci).await,
        serenity::Interaction::Modal(mi) if mi.guild_id == Some(data.home_guild) && mi.data.custom_id.starts_with("fm:") => on_form_submit(ctx, data, mi).await,
        serenity::Interaction::Modal(mi) if mi.guild_id == Some(data.home_guild) && mi.data.custom_id.starts_with("tk:") => on_ticket_submit(ctx, data, mi).await,
        _ => return,
    };
    if let Err(e) = res {
        tracing::error!("community interaction failed: {e:?}");
    }
}

fn refusal(text: &str) -> CreateInteractionResponse {
    CreateInteractionResponse::Message(CreateInteractionResponseMessage::new().embed(reply::refused(text, false)).ephemeral(true))
}

async fn quarantined(data: &Data, user: UserId) -> bool {
    crate::safety::store::quarantine_get(&data.db, data.home_guild.get() as i64, user.get() as i64).await.map(|q| q.is_some()).unwrap_or(true)
}

async fn followup(ctx: &serenity::Context, mi: &ModalInteraction, e: serenity::CreateEmbed) -> Res {
    mi.create_followup(&ctx.http, CreateInteractionResponseFollowup::new().embed(e).ephemeral(true).allowed_mentions(CreateAllowedMentions::new())).await?;
    Ok(())
}

fn refused_or_generic(e: &crate::Error) -> serenity::CreateEmbed {
    match e.downcast_ref::<crate::UserError>() {
        Some(u) => reply::refused(&u.0, false),
        None => {
            tracing::error!("community action failed: {e:?}");
            reply::refused("Something went wrong. Try again in a moment.", false)
        }
    }
}

async fn on_vote(ctx: &serenity::Context, data: &Data, ci: &ComponentInteraction) -> Res {
    let Some((id, v)) = logic::parse_su(&ci.data.custom_id) else { return Ok(ci.create_response(&ctx.http, refusal("This button is out of date.")).await?) };
    if quarantined(data, ci.user.id).await {
        return Ok(ci.create_response(&ctx.http, refusal("You can't vote while you're in quarantine.")).await?);
    }
    let Some(s) = store::get_suggestion(&data.db, id).await?.filter(|s| s.guild_id == data.home_guild.get() as i64) else { return Ok(ci.create_response(&ctx.http, refusal("This suggestion no longer exists.")).await?) };
    let Some((up, down)) = store::vote(&data.db, id, ci.user.id.get() as i64, v).await? else { return Ok(ci.create_response(&ctx.http, refusal("This suggestion has been decided; voting is closed.")).await?) };
    // Re-read: staff may have decided it meanwhile, and the message must show that.
    let s = store::get_suggestion(&data.db, id).await?.unwrap_or(s);
    let author = UserId::new(s.user_id as u64).to_user(ctx).await.map_or_else(|_| "a member".to_string(), |u| u.name);
    let decider = match s.decided_by {
        Some(d) => UserId::new(d as u64).to_user(ctx).await.ok().map(|u| u.name),
        None => None,
    };
    let msg = CreateInteractionResponseMessage::new().embed(logic::suggestion_embed(&s, &author, decider.as_deref())).components(logic::suggestion_components(&s, up, down)).allowed_mentions(CreateAllowedMentions::new());
    ci.create_response(&ctx.http, CreateInteractionResponse::UpdateMessage(msg)).await?;
    Ok(())
}

/// Checks a form can be filled in by this member now.
async fn fillable(data: &Data, id: i64, user: UserId) -> Result<Form, crate::Error> {
    let f = store::get_form(&data.db, id).await?.filter(|f| f.guild_id == data.home_guild.get() as i64).ok_or_else(|| crate::UserError("This form no longer exists.".into()))?;
    if !f.enabled {
        return Err(crate::UserError("This form is turned off.".into()).into());
    }
    if f.once && store::has_responded(&data.db, f.id, user.get() as i64).await? {
        return Err(crate::UserError("You've already filled this form in.".into()).into());
    }
    Ok(f)
}

async fn on_form_button(ctx: &serenity::Context, data: &Data, ci: &ComponentInteraction) -> Res {
    let Some(Fm::Open(id)) = logic::parse_fm(&ci.data.custom_id) else { return Ok(ci.create_response(&ctx.http, refusal("This button is out of date.")).await?) };
    if quarantined(data, ci.user.id).await {
        return Ok(ci.create_response(&ctx.http, refusal("You can't use forms while you're in quarantine.")).await?);
    }
    let r = match fillable(data, id, ci.user.id).await {
        Ok(f) => CreateInteractionResponse::Modal(logic::form_modal(&f)),
        Err(e) => CreateInteractionResponse::Message(CreateInteractionResponseMessage::new().embed(refused_or_generic(&e)).ephemeral(true)),
    };
    ci.create_response(&ctx.http, r).await?;
    Ok(())
}

async fn on_form_submit(ctx: &serenity::Context, data: &Data, mi: &ModalInteraction) -> Res {
    mi.defer_ephemeral(&ctx.http).await?;
    let Some(Fm::Submit(id)) = logic::parse_fm(&mi.data.custom_id) else { return followup(ctx, mi, reply::refused("This pop-up is out of date.", false)).await };
    let out = async {
        let f = fillable(data, id, mi.user.id).await?;
        let answers = crate::panel::flows::modal_values(mi);
        if answers.len() != f.questions.len() {
            return Err(crate::UserError("The form changed while you were filling it in. Open it again.".into()).into());
        }
        if !store::add_response(&data.db, &f, mi.user.id.get() as i64, &answers).await? {
            return Err(crate::UserError("You've already filled this form in.".into()).into());
        }
        let msg = CreateMessage::new().embed(logic::response_embed(&f, mi.user.id.get() as i64, &answers)).allowed_mentions(CreateAllowedMentions::new());
        if let Err(e) = ChannelId::new(f.channel_id as u64).send_message(&ctx.http, msg).await {
            tracing::warn!("community: posting form answers failed: {e}");
        }
        Ok::<_, crate::Error>(reply::done(reply::Tone::Panel, "Sent", &[("Form", f.title)], Some("Thank you. Staff will read your answers.")))
    }
    .await;
    followup(ctx, mi, out.unwrap_or_else(|e| refused_or_generic(&e))).await
}

async fn on_ticket_button(ctx: &serenity::Context, data: &Data, ci: &ComponentInteraction) -> Res {
    match logic::parse_tk(&ci.data.custom_id) {
        Some(Tk::Open) => {
            let gid = data.home_guild.get() as i64;
            let r = if quarantined(data, ci.user.id).await {
                refusal("You can't open tickets while you're in quarantine.")
            } else {
                match store::settings(&data.db, gid).await {
                    Ok(s) if s.tickets_enabled && s.tickets_category.is_some() => CreateInteractionResponse::Modal(logic::ticket_modal()),
                    Ok(_) => refusal("Tickets aren't available right now."),
                    Err(e) => return Err(e.into()),
                }
            };
            ci.create_response(&ctx.http, r).await?;
        }
        Some(Tk::Close(id)) => {
            ci.defer_ephemeral(&ctx.http).await?;
            let out = async {
                let t = store::get_ticket(&data.db, id).await?.filter(|t| t.guild_id == data.home_guild.get() as i64).ok_or_else(|| crate::UserError("This ticket no longer exists.".into()))?;
                let s = store::settings(&data.db, t.guild_id).await?;
                let (roles, manage) = ci.member.as_ref().map_or((vec![], false), |m| (m.roles.iter().map(|r| r.get() as i64).collect(), m.permissions.is_some_and(|p| p.contains(Permissions::MANAGE_GUILD) || p.contains(Permissions::ADMINISTRATOR))));
                if !can_close(&t, ci.user.id.get() as i64, &roles, &s.tickets_staff_roles, manage) {
                    return Err(crate::UserError("Only the ticket's owner or staff can close it.".into()).into());
                }
                if !close_ticket_flow(ctx, data, &t, ci.user.id, "").await? {
                    return Err(crate::UserError("This ticket is already closed.".into()).into());
                }
                Ok::<_, crate::Error>(reply::done(reply::Tone::Panel, "Closing the ticket", &[], None))
            }
            .await;
            ci.create_followup(&ctx.http, CreateInteractionResponseFollowup::new().embed(out.unwrap_or_else(|e| refused_or_generic(&e))).ephemeral(true).allowed_mentions(CreateAllowedMentions::new())).await?;
        }
        _ => ci.create_response(&ctx.http, refusal("This button is out of date.")).await?,
    }
    Ok(())
}

async fn on_ticket_submit(ctx: &serenity::Context, data: &Data, mi: &ModalInteraction) -> Res {
    mi.defer_ephemeral(&ctx.http).await?;
    if logic::parse_tk(&mi.data.custom_id) != Some(Tk::Submit) {
        return followup(ctx, mi, reply::refused("This pop-up is out of date.", false)).await;
    }
    let out = async {
        if quarantined(data, mi.user.id).await {
            return Err(crate::UserError("You can't open tickets while you're in quarantine.".into()).into());
        }
        let subject = crate::panel::flows::modal_values(mi).into_iter().next().unwrap_or_default();
        let (_, ch) = create_ticket(ctx, data, data.home_guild, mi.user.id, &subject).await?;
        Ok::<_, crate::Error>(reply::done(reply::Tone::Panel, "Ticket opened", &[("Channel", format!("<#{}>", ch.get()))], None))
    }
    .await;
    followup(ctx, mi, out.unwrap_or_else(|e| refused_or_generic(&e))).await
}


#[cfg(test)]
mod tests {
    use super::*;

    fn ticket() -> Ticket {
        Ticket { id: 1, guild_id: 1, user_id: 5, channel_id: Some(2), subject: "s".into(), status: "open".into(), closed_by: None, close_reason: String::new(), created_at: Utc::now(), closed_at: None }
    }

    #[test]
    fn who_may_close_a_ticket() {
        let t = ticket();
        assert!(can_close(&t, 5, &[], &[], false), "owner");
        assert!(can_close(&t, 9, &[30], &[30, 31], false), "staff role");
        assert!(can_close(&t, 9, &[], &[], true), "manage server");
        assert!(!can_close(&t, 9, &[40], &[30], false), "anyone else");
    }

    #[test]
    fn away_members_are_found_once_and_never_the_author() {
        let away: HashSet<i64> = [5, 6].into_iter().collect();
        assert_eq!(away_among(&[6, 5, 6, 7], &away, 5), vec![6]);
        assert!(away_among(&[7], &away, 1).is_empty());
    }
}
