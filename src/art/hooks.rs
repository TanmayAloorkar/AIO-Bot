//! Live behaviour: collecting entries, the weekly pick and the showcase post.

use super::{logic, store};
use crate::engage::community::logic::due_weekly;
use crate::{Data, Error, UserError};
use chrono::{Duration as Span, Utc};
use poise::serenity_prelude::{self as serenity, ChannelId, CreateAllowedMentions, CreateMessage, Message, MessageId, ReactionType, UserId};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::RwLock;

static CFG: RwLock<Option<(Instant, Arc<store::ArtSettings>)>> = RwLock::const_new(None);

/// The settings, cached for 20 seconds (and dropped when they change), so chat in other channels costs nothing.
async fn cfg(data: &Data) -> Option<Arc<store::ArtSettings>> {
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

fn image_of(msg: &Message) -> Option<&str> {
    msg.attachments.iter().find(|a| a.content_type.as_deref().is_some_and(|t| t.starts_with("image/"))).map(|a| a.url.as_str())
}

/// A picture in the art channel is an entry; the bot adds the voting reaction.
pub async fn on_message(ctx: &serenity::Context, data: &Data, msg: &Message) {
    if msg.author.bot || msg.guild_id != Some(data.home_guild) || image_of(msg).is_none() {
        return;
    }
    let Some(s) = cfg(data).await else { return };
    if !s.enabled || s.art_channel != Some(msg.channel_id.get() as i64) {
        return;
    }
    if let Err(e) = store::add_entry(&data.db, data.home_guild.get() as i64, msg.channel_id.get() as i64, msg.id.get() as i64, msg.author.id.get() as i64).await {
        return tracing::warn!("art: saving an entry failed: {e}");
    }
    if let Ok(r) = ReactionType::try_from(s.emoji.clone()) {
        let _ = msg.react(&ctx.http, r).await;
    }
}

/// Votes from other members: not the artist's own, not bots'.
async fn votes(ctx: &serenity::Context, msg: &Message, emoji: &ReactionType) -> usize {
    if !msg.reactions.iter().any(|r| &r.reaction_type == emoji) {
        return 0;
    }
    let users = msg.reaction_users(&ctx.http, emoji.clone(), Some(100), None::<UserId>).await.unwrap_or_default();
    users.iter().filter(|u| !u.bot && u.id != msg.author.id).count()
}

struct Entry {
    message: Message,
    image: String,
    votes: usize,
}

/// Reads an entry again: deleted posts, removed pictures and quarantined artists don't count.
async fn load(ctx: &serenity::Context, data: &Data, channel: i64, message: i64, emoji: &ReactionType) -> Option<Entry> {
    let msg = ctx.http.get_message(ChannelId::new(channel as u64), MessageId::new(message as u64)).await.ok()?;
    let image = image_of(&msg)?.to_string();
    let held = crate::safety::store::quarantine_get(&data.db, data.home_guild.get() as i64, msg.author.id.get() as i64).await.map(|q| q.is_some()).unwrap_or(true);
    if msg.author.bot || held {
        return None;
    }
    let votes = votes(ctx, &msg, emoji).await;
    Some(Entry { message: msg, image, votes })
}

/// Picks and posts an Art of the Week. `forced` is a staff choice (channel, message); otherwise the most-voted entry of the last 7 days.
/// `Ok(None)` when there is nothing to pick.
pub async fn pick(ctx: &serenity::Context, data: &Data, s: &store::ArtSettings, forced: Option<(i64, i64)>) -> Result<Option<UserId>, Error> {
    let guild = data.home_guild.get() as i64;
    let Some(showcase) = s.showcase_channel else { return Err(UserError("Pick the showcase channel first.".into()).into()) };
    let emoji = ReactionType::try_from(s.emoji.clone()).map_err(|_| UserError("The voting emoji isn't valid. Set it again.".into()))?;
    let wanted: Vec<(i64, i64)> = match forced {
        Some(f) => vec![f],
        None => store::candidates(&data.db, guild, Utc::now() - Span::days(logic::WINDOW_DAYS)).await?.into_iter().map(|(c, m, _)| (c, m)).collect(),
    };
    let mut entries = vec![];
    for (c, m) in wanted {
        if let Some(e) = load(ctx, data, c, m, &emoji).await {
            entries.push(e);
        }
    }
    let Some(i) = logic::winner(&entries.iter().map(|e| e.votes).collect::<Vec<_>>()) else { return Ok(None) };
    let e = &entries[i];
    let (artist, channel, message) = (e.message.author.id, e.message.channel_id.get() as i64, e.message.id.get() as i64);
    if !store::add_winner(&data.db, guild, artist.get() as i64, channel, message, e.votes as i32).await? {
        return Err(UserError("That post has already been Art of the Week.".into()).into());
    }
    let link = format!("https://discord.com/channels/{guild}/{channel}/{message}");
    let m = CreateMessage::new()
        .content(format!("<@{artist}>"))
        .embed(logic::showcase_embed(artist.get(), &e.message.content, &e.image, &link, e.votes, &s.emoji))
        .allowed_mentions(CreateAllowedMentions::new().users([artist]));
    if let Err(err) = ChannelId::new(showcase as u64).send_message(&ctx.http, m).await {
        store::drop_winner(&data.db, guild, message).await?;
        tracing::warn!("art: posting the showcase failed: {err}");
        return Err(UserError("I couldn't post in the showcase channel. Check my permissions there.".into()).into());
    }
    Ok(Some(artist))
}

/// Every 30 seconds: the weekly pick when its day and hour have come (the week is marked first, so at most once).
pub async fn tick(ctx: &serenity::Context, data: &Data) {
    let guild = data.home_guild.get() as i64;
    let Some(s) = cfg(data).await else { return };
    if !s.enabled || s.showcase_channel.is_none() {
        return;
    }
    let offset = crate::utility::schedule::store::settings(&data.db, guild).await.map(|x| x.utc_offset_mins).unwrap_or(0);
    let Some(key) = due_weekly(Utc::now(), offset, s.day, s.hour, &s.last_week) else { return };
    if !store::claim_week(&data.db, guild, &key).await.unwrap_or(false) {
        return;
    }
    invalidate().await;
    let (ctx, data) = (ctx.clone(), data.clone());
    tokio::spawn(async move {
        if let Err(e) = pick(&ctx, &data, &s, None).await {
            tracing::warn!("art: the weekly pick failed: {e}");
        }
    });
}
