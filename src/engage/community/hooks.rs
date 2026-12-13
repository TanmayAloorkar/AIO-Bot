//! Live behaviour: question posting, starboard, mail list, boost thanks and the pop-up/button interactions.

use super::commands as cc;
use super::logic::{self, Cm, StarAct, MAIL_GAP};
use super::store::{self, EngageSettings};
use crate::invoker::Invoker;
use crate::panel::flows::{modal_values, outcome_of};
use crate::{Data, Error, UserError};
use chrono::Utc;
use poise::serenity_prelude::{
    self as serenity, AutoArchiveDuration, ChannelId, CreateActionRow, CreateAllowedMentions, CreateButton, CreateEmbed, CreateInteractionResponse, CreateInteractionResponseFollowup, CreateInteractionResponseMessage,
    CreateMessage, CreateThread, EditMessage, Message, MessageType, Reaction, ReactionType, RoleId, UserId,
};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{Mutex, RwLock};

static CFG: RwLock<Option<(Instant, Arc<EngageSettings>)>> = RwLock::const_new(None);
static MAIL_LOCK: Mutex<()> = Mutex::const_new(());
static MAIL_JOBS: AtomicUsize = AtomicUsize::new(0);

/// The settings, cached for 20 seconds (and dropped when they change).
pub async fn cfg(data: &Data) -> Option<Arc<EngageSettings>> {
    if let Some((t, s)) = CFG.read().await.as_ref() {
        if t.elapsed() < Duration::from_secs(20) {
            return Some(s.clone());
        }
    }
    let s = Arc::new(store::settings(&data.db, data.home_guild.get() as i64).await.ok()?);
    *CFG.write().await = Some((Instant::now(), s.clone()));
    Some(s)
}

pub async fn invalidate() {
    *CFG.write().await = None;
}

// ---- Questions ----

/// Picks and posts one question of `kind` (without moving the schedule). `Ok(false)` when the bank is empty.
pub async fn post_question(ctx: &serenity::Context, data: &Data, s: &EngageSettings, kind: &str) -> Result<bool, Error> {
    let (channel, role, thread) = if kind == "weekly" { (s.qotw_channel, s.qotw_role, s.qotw_thread) } else { (s.qotd_channel, s.qotd_role, s.qotd_thread) };
    let Some(channel) = channel else { return Err(UserError("Pick a channel for this question first.".into()).into()) };
    let Some(q) = store::pick_question(&data.db, s.guild_id, kind).await? else { return Ok(false) };
    let mut m = CreateMessage::new().embed(logic::question_embed(kind, &q.text));
    m = match role {
        Some(r) => m.content(format!("<@&{r}>")).allowed_mentions(CreateAllowedMentions::new().roles([RoleId::new(r as u64)])),
        None => m.allowed_mentions(CreateAllowedMentions::new()),
    };
    let ch = ChannelId::new(channel as u64);
    let sent = ch.send_message(&ctx.http, m).await?;
    if thread {
        let _ = ch.create_thread_from_message(&ctx.http, sent.id, CreateThread::new("Discussion").auto_archive_duration(AutoArchiveDuration::OneDay)).await;
    }
    Ok(true)
}

/// Every 30 seconds: post the daily and weekly question when they are due (each marked before it is sent, so at most once).
pub async fn tick(ctx: &serenity::Context, data: &Data) {
    let gid = data.home_guild.get() as i64;
    let Ok(s) = store::settings(&data.db, gid).await else { return };
    if !s.qotd_enabled && !s.qotw_enabled {
        return;
    }
    let offset = crate::utility::schedule::store::settings(&data.db, gid).await.map(|x| x.utc_offset_mins).unwrap_or(0);
    let Ok((last_d, last_w)) = store::markers(&data.db, gid).await else { return };
    let now = Utc::now();
    for (kind, enabled, key) in [
        ("daily", s.qotd_enabled && s.qotd_channel.is_some(), logic::due_daily(now, offset, s.qotd_hour, &last_d)),
        ("weekly", s.qotw_enabled && s.qotw_channel.is_some(), logic::due_weekly(now, offset, s.qotw_day, s.qotw_hour, &last_w)),
    ] {
        let Some(key) = key.filter(|_| enabled) else { continue };
        // An empty bank doesn't use up the slot: questions added later today still get posted.
        if store::question_counts(&data.db, gid, kind).await.map(|c| c.0).unwrap_or(0) == 0 {
            continue;
        }
        let claimed = if kind == "daily" { store::claim_daily(&data.db, gid, &key).await } else { store::claim_weekly(&data.db, gid, &key).await };
        if !claimed.unwrap_or(false) {
            continue;
        }
        if let Err(e) = post_question(ctx, data, &s, kind).await {
            tracing::warn!("engage: posting the {kind} question failed: {e}");
        }
    }
}

// ---- Messages: mail list and boost thanks ----

fn closed_dms(e: &serenity::Error) -> bool {
    matches!(e, serenity::Error::Http(h) if h.status_code().is_some_and(|s| s.as_u16() == 403))
}

pub async fn on_message(ctx: &serenity::Context, data: &Data, msg: &Message) {
    let Some(guild) = msg.guild_id.filter(|g| *g == data.home_guild) else { return };
    let Some(s) = cfg(data).await else { return };
    if matches!(msg.kind, MessageType::NitroBoost | MessageType::NitroTier1 | MessageType::NitroTier2 | MessageType::NitroTier3) {
        if s.boost_enabled {
            thank_booster(ctx, &s, guild, msg).await;
        }
        return;
    }
    if !msg.author.bot && s.mail_enabled && s.mail_channel == Some(msg.channel_id.get() as i64) {
        send_mail(ctx, data, guild, msg).await;
    }
}

async fn thank_booster(ctx: &serenity::Context, s: &EngageSettings, guild: serenity::GuildId, msg: &Message) {
    let (count, name) = ctx.cache.guild(guild).map_or((0, "this server".to_string()), |g| (g.premium_subscription_count.unwrap_or(0), g.name.clone()));
    let text = logic::fill_boost(&s.boost_text, &format!("<@{}>", msg.author.id), &msg.author.name, count, &name);
    let channel = s.boost_channel.map_or(msg.channel_id, |c| ChannelId::new(c as u64));
    let m = CreateMessage::new().content(text).allowed_mentions(CreateAllowedMentions::new().users([msg.author.id]));
    if let Err(e) = channel.send_message(&ctx.http, m).await {
        tracing::warn!("engage: thanking a booster failed: {e}");
    }
}

/// Mail from someone with Manage Messages goes to every subscriber as a DM, one at a time.
async fn send_mail(ctx: &serenity::Context, data: &Data, guild: serenity::GuildId, msg: &Message) {
    let Ok(member) = guild.member(ctx, msg.author.id).await else { return };
    let can = ctx.cache.guild(guild).is_some_and(|g| g.channels.get(&msg.channel_id).is_some_and(|ch| g.user_permissions_in(ch, &member).manage_messages()));
    if !can {
        return;
    }
    if !logic::mail_has_content(&msg.content, msg.attachments.len()) {
        return;
    }
    // One mail running plus one waiting; a burst of posts beyond that is dropped rather than queued for hours.
    if !logic::mail_admit(MAIL_JOBS.fetch_add(1, Ordering::SeqCst)) {
        MAIL_JOBS.fetch_sub(1, Ordering::SeqCst);
        tracing::warn!("engage: too many mails at once, dropping this one");
        return;
    }
    let subs = store::subscribers(&data.db, guild.get() as i64).await.unwrap_or_default();
    if subs.is_empty() {
        MAIL_JOBS.fetch_sub(1, Ordering::SeqCst);
        return;
    }
    let embed = logic::mail_embed(&msg.author.name, &msg.content, msg.attachments.first().map(|a| a.url.as_str()));
    let link = msg.link();
    let (ctx, data, source) = (ctx.clone(), data.clone(), (msg.channel_id, msg.id));
    tokio::spawn(async move {
        let _turn = MAIL_LOCK.lock().await;
        // A mail deleted while it waited (a typo, a mistake) is not sent.
        if source.0.message(&ctx.http, source.1).await.is_err() {
            MAIL_JOBS.fetch_sub(1, Ordering::SeqCst);
            return;
        }
        for u in subs {
            let m = CreateMessage::new().embed(embed.clone()).components(vec![CreateActionRow::Buttons(vec![CreateButton::new_link(link.clone()).label("Open in server")])]);
            let res = async {
                let dm = UserId::new(u as u64).create_dm_channel(&ctx.http).await?;
                dm.id.send_message(&ctx.http, m).await
            }
            .await;
            if let Err(e) = res {
                if closed_dms(&e) {
                    let _ = store::unsubscribe(&data.db, guild.get() as i64, u).await;
                }
            }
            tokio::time::sleep(MAIL_GAP).await;
        }
        MAIL_JOBS.fetch_sub(1, Ordering::SeqCst);
    });
}

/// Someone who left stops getting mail.
pub async fn on_leave(data: &Data, user: UserId) {
    let _ = store::unsubscribe(&data.db, data.home_guild.get() as i64, user.get() as i64).await;
}

// ---- Starboard ----

pub async fn on_reaction(ctx: &serenity::Context, data: &Data, r: &Reaction) {
    if r.guild_id != Some(data.home_guild) {
        return;
    }
    let Some(s) = cfg(data).await else { return };
    if !s.star_enabled || s.star_channel.is_none() || s.star_channel == Some(r.channel_id.get() as i64) {
        return;
    }
    if !matches!(&r.emoji, ReactionType::Unicode(e) if logic::norm_emoji(e) == logic::norm_emoji(&s.star_emoji)) {
        return;
    }
    if let Err(e) = refresh_star(ctx, data, &s, r).await {
        tracing::warn!("engage: starboard update failed: {e}");
    }
}

async fn refresh_star(ctx: &serenity::Context, data: &Data, s: &EngageSettings, r: &Reaction) -> Result<(), Error> {
    let guild = data.home_guild;
    // Only messages everyone can read, outside NSFW channels, are copied to a public channel. Unknown channels fail closed.
    let public = ctx.cache.guild(guild).is_some_and(|g| {
        let source = g.channels.get(&r.channel_id).or_else(|| g.threads.iter().find(|t| t.id == r.channel_id).and_then(|t| t.parent_id).and_then(|p| g.channels.get(&p)));
        let base = g.roles.get(&serenity::RoleId::new(guild.get())).map_or(serenity::Permissions::empty(), |e| e.permissions);
        source.is_some_and(|c| !c.nsfw && Some(c.id.get() as i64) != s.star_channel && logic::everyone_can_view(base, &c.permission_overwrites, guild.get()))
    });
    if !public {
        return Ok(());
    }
    let msg = r.message(&ctx.http).await?;
    if msg.author.bot {
        return Ok(());
    }
    let users = msg.reaction_users(&ctx.http, r.emoji.clone(), Some(100), None::<UserId>).await?;
    let reactors: Vec<(u64, bool)> = users.iter().map(|u| (u.id.get(), u.bot)).collect();
    let count = logic::star_count(&reactors, msg.author.id.get());
    let source = msg.id.get() as i64;
    let existing = store::get_star(&data.db, source).await?;
    let star_ch = ChannelId::new(s.star_channel.expect("checked") as u64);
    let has_post = existing.as_ref().is_some_and(|p| p.star_message_id.is_some());
    let header = logic::star_header(&s.star_emoji, count, msg.channel_id.get());
    match logic::star_action(count, s.star_threshold, has_post) {
        StarAct::Nothing => {}
        StarAct::Post => {
            if !store::claim_star(&data.db, guild.get() as i64, source, msg.channel_id.get() as i64, msg.author.id.get() as i64).await? {
                return Ok(());
            }
            let image = msg.attachments.iter().find(|a| a.content_type.as_deref().is_some_and(|t| t.starts_with("image/"))).map(|a| a.url.clone()).or_else(|| msg.embeds.iter().find_map(|e| e.image.as_ref().map(|i| i.url.clone())));
            let embed: CreateEmbed = logic::star_embed(&msg.author.name, &msg.author.face(), &msg.content, image.as_deref());
            let m = CreateMessage::new().content(header).embed(embed).components(vec![CreateActionRow::Buttons(vec![CreateButton::new_link(msg.link()).label("Jump to message")])]).allowed_mentions(CreateAllowedMentions::new());
            match star_ch.send_message(&ctx.http, m).await {
                Ok(sent) => store::set_star_message(&data.db, source, Some(sent.id.get() as i64), count).await?,
                Err(e) => {
                    store::delete_star(&data.db, source).await?; // let a later reaction try again
                    return Err(e.into());
                }
            }
        }
        StarAct::Update => {
            let p = existing.expect("has_post");
            if p.stars != count {
                let id = serenity::MessageId::new(p.star_message_id.expect("has_post") as u64);
                let _ = star_ch.edit_message(&ctx.http, id, EditMessage::new().content(header)).await;
                store::set_star_message(&data.db, source, p.star_message_id, count).await?;
            }
        }
        StarAct::Remove => {
            let p = existing.expect("has_post");
            let _ = star_ch.delete_message(&ctx.http, serenity::MessageId::new(p.star_message_id.expect("has_post") as u64)).await;
            store::delete_star(&data.db, source).await?;
        }
    }
    Ok(())
}

// ---- Interactions ----

fn say(res: Result<CreateEmbed, Error>) -> CreateInteractionResponse {
    CreateInteractionResponse::Message(CreateInteractionResponseMessage::new().embed(outcome_of("engage", false, res)).ephemeral(true).allowed_mentions(CreateAllowedMentions::new()))
}

pub async fn handle(ctx: &serenity::Context, data: &Data, interaction: &serenity::Interaction) {
    let res = match interaction {
        serenity::Interaction::Component(ci) if ci.data.custom_id.starts_with("en:cm:") && ci.guild_id == Some(data.home_guild) => on_component(ctx, data, ci).await,
        serenity::Interaction::Modal(mi) if mi.data.custom_id.starts_with("en:cm:") && mi.guild_id == Some(data.home_guild) => on_modal(ctx, data, mi).await,
        _ => return,
    };
    if let Err(e) = res {
        tracing::error!("engage interaction failed: {e:?}");
    }
}

async fn on_component(ctx: &serenity::Context, data: &Data, ci: &serenity::ComponentInteraction) -> Result<(), Error> {
    let Some(c) = logic::parse_cm(&ci.data.custom_id) else { return Ok(()) };
    let inv = Invoker::from_interaction(ctx, data, ci.guild_id.expect("checked in handle"), &ci.user);
    let resp = match c {
        Cm::AnnounceBtn(ch, role) => match cc::require_staff(&inv).await {
            Ok(()) => CreateInteractionResponse::Modal(logic::announce_modal(ch, role)),
            Err(e) => say(Err(e)),
        },
        Cm::IntroBtn => match cc::intro_modal_for(&inv).await {
            Ok(m) => CreateInteractionResponse::Modal(m),
            Err(e) => say(Err(e)),
        },
        Cm::MailSub => say(cc::mail_subscribe_core(&inv).await),
        Cm::MailUnsub => say(cc::mail_unsubscribe_core(&inv).await),
        Cm::AnnounceModal(..) | Cm::IntroModal => return Ok(()),
    };
    ci.create_response(&ctx.http, resp).await?;
    Ok(())
}

async fn on_modal(ctx: &serenity::Context, data: &Data, mi: &serenity::ModalInteraction) -> Result<(), Error> {
    let Some(c) = logic::parse_cm(&mi.data.custom_id) else { return Ok(()) };
    mi.defer_ephemeral(&ctx.http).await?;
    let inv = Invoker::from_interaction(ctx, data, mi.guild_id.expect("checked in handle"), &mi.user);
    let v = modal_values(mi);
    let get = |i: usize| v.get(i).cloned().unwrap_or_default();
    let res = match c {
        Cm::AnnounceModal(ch, role) => cc::announce_core(&inv, ch as i64, role as i64, &get(0), &get(1), &get(2)).await,
        Cm::IntroModal => cc::intro_submit_core(&inv, &v).await,
        _ => return Ok(()),
    };
    mi.create_followup(&ctx.http, CreateInteractionResponseFollowup::new().embed(outcome_of("engage modal", false, res)).ephemeral(true).allowed_mentions(CreateAllowedMentions::new())).await?;
    Ok(())
}
