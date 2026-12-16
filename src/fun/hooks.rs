//! Live behaviour: the counting channel, trivia questions and their answer buttons.

use super::logic::{self, Category, Difficulty};
use super::store::{self, FunSettings, Step};
use crate::reply::{self, Tone};
use crate::social::fetch;
use crate::{Data, Error, UserError};
use chrono::{Duration as Span, Utc};
use poise::serenity_prelude::{
    self as serenity, ChannelId, CreateAllowedMentions, CreateEmbed, CreateInteractionResponse, CreateInteractionResponseMessage, CreateMessage, EditMessage, GuildId, Message, MessageId, ReactionType,
};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::RwLock;

static CFG: RwLock<Option<(Instant, Arc<FunSettings>)>> = RwLock::const_new(None);

/// The settings, cached for 20 seconds (and dropped when they change), so chat in other channels costs nothing.
pub async fn cfg(data: &Data) -> Option<Arc<FunSettings>> {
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

// ---- Counting ----

async fn react(ctx: &serenity::Context, msg: &Message, emoji: &str) {
    let _ = msg.react(&ctx.http, ReactionType::Unicode(emoji.into())).await;
}

pub async fn on_message(ctx: &serenity::Context, data: &Data, msg: &Message) {
    if msg.author.bot || msg.guild_id != Some(data.home_guild) {
        return;
    }
    let Some(s) = cfg(data).await else { return };
    if !s.counting_enabled || s.counting_channel != Some(msg.channel_id.get() as i64) {
        return;
    }
    let Some(n) = logic::parse_count(&msg.content) else { return };
    let guild = data.home_guild.get() as i64;
    let step = match store::count_step(&data.db, guild, n, msg.author.id.get() as i64, s.counting_double).await {
        Ok(step) => step,
        Err(e) => return tracing::warn!("fun: counting failed: {e}"),
    };
    let say = |text: String| CreateMessage::new().content(text).allowed_mentions(CreateAllowedMentions::new());
    match step {
        Step::Counted { n, record } => {
            react(ctx, msg, if record { "🏆" } else { "✅" }).await;
            if logic::is_milestone(n, s.counting_every) {
                let e = CreateEmbed::new().colour(crate::reply::BAR).title(format!("🎉 {n}!")).description(format!("The server reached **{n}**. Keep going.")).footer(serenity::CreateEmbedFooter::new("Counting"));
                let _ = msg.channel_id.send_message(&ctx.http, CreateMessage::new().embed(e).allowed_mentions(CreateAllowedMentions::new())).await;
            }
        }
        Step::Twice => {
            react(ctx, msg, "⛔").await;
            let _ = msg.channel_id.send_message(&ctx.http, say(format!("<@{}>, someone else has to count next.", msg.author.id))).await;
        }
        Step::Ruined { expected, run } => {
            react(ctx, msg, "❌").await;
            let text = if run == 0 { format!("The next number is **1**, <@{}>.", msg.author.id) } else { format!("💥 <@{}> ruined it at **{run}**. The next number was **{expected}**. Start again from **1**.", msg.author.id) };
            let _ = msg.channel_id.send_message(&ctx.http, say(text)).await;
        }
    }
}

// ---- Trivia ----

/// Posts a question in `channel` and schedules its answer. Errors are shown to the member who asked.
pub async fn start_trivia(ctx: &serenity::Context, data: &Data, guild: GuildId, channel: ChannelId, cat: Category, diff: Difficulty) -> Result<CreateEmbed, Error> {
    let s = store::settings(&data.db, guild.get() as i64).await?;
    if let Some(c) = s.trivia_channel.filter(|c| *c != channel.get() as i64) {
        return Err(UserError(format!("Trivia runs in <#{c}>.")).into());
    }
    let body = fetch::get(&logic::trivia_url(cat, diff)).await.map_err(|_| UserError("I couldn't reach the trivia service. Try again in a moment.".into()))?;
    let q = logic::parse_question(&body)?;
    let ends = Utc::now() + Span::seconds(i64::from(s.trivia_secs));
    let new = store::NewGame { guild_id: guild.get() as i64, channel_id: channel.get() as i64, category: &q.category, difficulty: &q.difficulty, question: &q.question, options: &q.options, correct_idx: q.correct_idx as i32, ends_at: ends };
    let Some(id) = store::start_game(&data.db, &new).await? else { return Err(UserError("A question is already running in this channel.".into()).into()) };
    let m = CreateMessage::new().embed(logic::question_embed(&q, ends.timestamp())).components(logic::answer_buttons(id, &q.options, false)).allowed_mentions(CreateAllowedMentions::new());
    match channel.send_message(&ctx.http, m).await {
        Ok(sent) => store::set_game_message(&data.db, id, sent.id.get() as i64).await?,
        Err(_) => {
            store::drop_game(&data.db, id).await?;
            return Err(UserError("I couldn't post in this channel. Check my permissions here.".into()).into());
        }
    }
    let (ctx, data, wait) = (ctx.clone(), data.clone(), Duration::from_secs(s.trivia_secs as u64 + 1));
    tokio::spawn(async move {
        tokio::time::sleep(wait).await;
        resolve(&ctx, &data, id).await;
    });
    Ok(reply::done(Tone::Panel, "Question posted", &[("Answer time", format!("{} seconds", s.trivia_secs))], None))
}

/// Closes a question: shows the answer, and scores everyone who answered.
pub async fn resolve(ctx: &serenity::Context, data: &Data, id: i64) {
    match store::claim_resolve(&data.db, id).await {
        Ok(true) => {}
        Ok(false) => return,
        Err(e) => return tracing::warn!("fun: closing trivia {id} failed: {e}"),
    }
    let Ok(Some(g)) = store::game(&data.db, id).await else { return };
    let given = store::answers(&data.db, id).await.unwrap_or_default();
    let mut counts = vec![0i64; g.options.len()];
    let pts = logic::points(&g.difficulty);
    let per_point = crate::economy::store::settings(&data.db, g.guild_id).await.map_or(0, |s| i64::from(s.trivia_per_point));
    let mut winners = vec![];
    for (user, choice) in &given {
        let right = *choice == g.correct_idx;
        if let Some(c) = counts.get_mut(*choice as usize) {
            *c += 1;
        }
        if right {
            winners.push(*user);
        }
        if let Err(e) = store::score(&data.db, g.guild_id, *user, right, pts).await {
            tracing::warn!("fun: scoring trivia {id} failed: {e}");
        }
        if right && per_point > 0 {
            let _ = crate::economy::store::grant(&data.db, g.guild_id, *user, pts * per_point).await;
        }
    }
    let Some(m) = g.message_id else { return };
    let e = logic::reveal_embed(&g.question, &g.options, g.correct_idx as usize, &counts, &winners, pts);
    let edit = EditMessage::new().embed(e).components(logic::answer_buttons(id, &g.options, true)).allowed_mentions(CreateAllowedMentions::new());
    let _ = ChannelId::new(g.channel_id as u64).edit_message(&ctx.http, MessageId::new(m as u64), edit).await;
}

/// Questions left open by a restart are closed on the next tick.
pub async fn tick(ctx: &serenity::Context, data: &Data) {
    for g in store::due_games(&data.db, Utc::now()).await.unwrap_or_default() {
        resolve(ctx, data, g.id).await;
    }
}

pub async fn handle(ctx: &serenity::Context, data: &Data, interaction: &serenity::Interaction) {
    let serenity::Interaction::Component(ci) = interaction else { return };
    if !ci.data.custom_id.starts_with("fn:tv:") || ci.guild_id != Some(data.home_guild) {
        return;
    }
    let Some((game, idx)) = logic::parse_tv(&ci.data.custom_id) else { return };
    let text = match store::answer(&data.db, game, ci.user.id.get() as i64, idx as i32).await {
        Ok(true) => format!("Locked in **{}**. The answer shows when time is up.", ["A", "B", "C", "D", "E"][idx]),
        Ok(false) => "You already answered, or time is up.".to_string(),
        Err(e) => {
            tracing::warn!("fun: saving a trivia answer failed: {e}");
            "Something went wrong. Try again.".to_string()
        }
    };
    let r = CreateInteractionResponse::Message(CreateInteractionResponseMessage::new().content(text).ephemeral(true));
    if let Err(e) = ci.create_response(&ctx.http, r).await {
        tracing::warn!("fun: answering a trivia button failed: {e}");
    }
}
