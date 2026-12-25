//! Fun cores (shared by the slash commands and the dashboard) and the games' slash commands.

use super::logic::{self, Category, Cute, Difficulty};
use super::store::{self, FunSettings};
use super::hooks;
use crate::invoker::Invoker;
use crate::moderation::perms::require_manage_server;
use crate::reply::{self, Tone};
use crate::{Context, Error, UserError};
use poise::serenity_prelude::{self as serenity, CreateEmbed};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const TRIVIA_WAIT: Duration = Duration::from_secs(30);
const TOP: i64 = 10;

static TRIVIA_LAST: Mutex<Option<HashMap<u64, Instant>>> = Mutex::new(None);

fn gid(inv: &Invoker<'_>) -> i64 {
    inv.guild_id.get() as i64
}

fn on_off(b: bool) -> String {
    if b { "On".into() } else { "Off".into() }
}

fn ch(c: Option<i64>, none: &str) -> String {
    c.map_or(none.into(), |c| format!("<#{c}>"))
}

/// Loads the settings, applies `f`, saves (logged) and drops the cache.
async fn change(inv: &Invoker<'_>, f: impl FnOnce(&mut FunSettings) -> Result<(), UserError>) -> Result<FunSettings, Error> {
    require_manage_server(inv).await?;
    let mut s = store::settings(&inv.data.db, gid(inv)).await?;
    f(&mut s)?;
    store::save_settings(&inv.data.db, &s, &inv.by()).await?;
    hooks::invalidate().await;
    Ok(s)
}

// ---- Counting ----

pub async fn counting_status_core(inv: &Invoker<'_>) -> Result<CreateEmbed, Error> {
    let s = store::settings(&inv.data.db, gid(inv)).await?;
    let c = store::counting(&inv.data.db, gid(inv)).await?;
    Ok(reply::done(
        Tone::Panel,
        "🔢 Counting",
        &[("State", on_off(s.counting_enabled)), ("Channel", ch(s.counting_channel, "Not set")), ("Current number", c.current.to_string()), ("Best run", c.best.to_string()), ("Milestone", format!("every {}", s.counting_every)), ("Same member twice", if s.counting_double { "Allowed".into() } else { "Not allowed".into() })],
        Some("Post the next whole number in the channel. A wrong number starts the count over."),
    ))
}

pub async fn counting_setup_core(inv: &Invoker<'_>, enabled: Option<bool>, channel: Option<i64>, every: Option<i64>, twice: Option<bool>) -> Result<CreateEmbed, Error> {
    let every = every.map(logic::validate_every).transpose()?;
    change(inv, |s| {
        s.counting_enabled = enabled.unwrap_or(s.counting_enabled);
        s.counting_channel = channel.or(s.counting_channel);
        s.counting_every = every.unwrap_or(s.counting_every);
        s.counting_double = twice.unwrap_or(s.counting_double);
        if s.counting_enabled && s.counting_channel.is_none() {
            return Err(UserError("Pick the counting channel first.".into()));
        }
        Ok(())
    })
    .await?;
    counting_status_core(inv).await
}

pub async fn counting_reset_core(inv: &Invoker<'_>) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    store::reset_counting(&inv.data.db, gid(inv)).await?;
    Ok(reply::done(Tone::Panel, "Counting reset", &[("Next number", "1".into())], Some("The best run is kept.")))
}

pub async fn counting_top_core(inv: &Invoker<'_>) -> Result<CreateEmbed, Error> {
    let top = store::counting_top(&inv.data.db, gid(inv), TOP).await?;
    let lines: Vec<String> = top.iter().enumerate().map(|(i, (u, c, r))| format!("`{}.` <@{u}> · {c} counted · {r} ruined", i + 1)).collect();
    let intro = lines.is_empty().then_some("Nobody has counted yet.");
    Ok(reply::list(Tone::Panel, "🔢 Counting leaderboard", intro, &[("Top counters", lines)]))
}

// ---- Trivia ----

pub async fn trivia_setup_core(inv: &Invoker<'_>, secs: Option<i64>, channel: Option<i64>, anywhere: bool) -> Result<CreateEmbed, Error> {
    let secs = secs.map(logic::validate_secs).transpose()?;
    let s = change(inv, |s| {
        s.trivia_secs = secs.unwrap_or(s.trivia_secs);
        if anywhere {
            s.trivia_channel = None;
        } else {
            s.trivia_channel = channel.or(s.trivia_channel);
        }
        Ok(())
    })
    .await?;
    Ok(reply::done(Tone::Panel, "🧠 Trivia", &[("Answer time", format!("{} seconds", s.trivia_secs)), ("Runs in", ch(s.trivia_channel, "Any channel"))], None))
}

/// Posts a question; each member waits a little between starts (slash and panel share the wait).
pub async fn trivia_start_core(inv: &Invoker<'_>, channel: serenity::ChannelId, cat: Category, diff: Difficulty) -> Result<CreateEmbed, Error> {
    let me = inv.user.id.get();
    let wait = {
        let mut m = TRIVIA_LAST.lock().unwrap_or_else(|e| e.into_inner());
        let map = m.get_or_insert_with(HashMap::new);
        if map.len() > 500 {
            map.retain(|_, t| t.elapsed() < TRIVIA_WAIT);
        }
        let left = map.get(&me).filter(|t| t.elapsed() < TRIVIA_WAIT).map(|t| (TRIVIA_WAIT - t.elapsed()).as_secs() + 1);
        if left.is_none() {
            map.insert(me, Instant::now());
        }
        left
    };
    if let Some(secs) = wait {
        return Err(UserError(format!("Wait {secs} more seconds before starting another question.")).into());
    }
    let out = hooks::start_trivia(inv.ctx, inv.data, inv.guild_id, channel, cat, diff).await;
    if out.is_err() {
        // A question that never started doesn't use up the member's wait.
        TRIVIA_LAST.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).remove(&me);
    }
    out
}

pub async fn trivia_top_core(inv: &Invoker<'_>) -> Result<CreateEmbed, Error> {
    let top = store::trivia_top(&inv.data.db, gid(inv), TOP).await?;
    let lines: Vec<String> = top.iter().enumerate().map(|(i, (u, p, c, played))| format!("`{}.` <@{u}> · {p} points · {c} of {played} right", i + 1)).collect();
    let intro = lines.is_empty().then_some("No trivia has been played yet.");
    Ok(reply::list(Tone::Panel, "🧠 Trivia leaderboard", intro, &[("Top players", lines)]))
}

// ---- Slash commands ----

/// The counting game.
#[poise::command(slash_command, guild_only, subcommands("c_status", "c_top", "c_setup", "c_reset"))]
pub async fn counting(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Where the count is.
#[poise::command(slash_command, guild_only, rename = "status")]
async fn c_status(ctx: Context<'_>) -> Result<(), Error> {
    reply::send(ctx, counting_status_core(&Invoker::from_poise(ctx)?).await?).await
}

/// The top counters.
#[poise::command(slash_command, guild_only, rename = "leaderboard")]
async fn c_top(ctx: Context<'_>) -> Result<(), Error> {
    reply::send(ctx, counting_top_core(&Invoker::from_poise(ctx)?).await?).await
}

/// Staff: set up the counting channel.
#[poise::command(slash_command, guild_only, rename = "setup", default_member_permissions = "MANAGE_GUILD")]
async fn c_setup(
    ctx: Context<'_>,
    #[description = "Turn counting on or off"] enabled: Option<bool>,
    #[description = "The counting channel"]
    #[channel_types("Text")]
    channel: Option<serenity::GuildChannel>,
    #[description = "Announce a milestone every this many numbers (10 to 100,000)"] milestone: Option<i64>,
    #[description = "Let one member post two numbers in a row"] allow_twice: Option<bool>,
) -> Result<(), Error> {
    reply::send(ctx, counting_setup_core(&Invoker::from_poise(ctx)?, enabled, channel.map(|c| c.id.get() as i64), milestone, allow_twice).await?).await
}

/// Staff: start the count over from 1.
#[poise::command(slash_command, guild_only, rename = "reset", default_member_permissions = "MANAGE_GUILD")]
async fn c_reset(ctx: Context<'_>) -> Result<(), Error> {
    reply::send(ctx, counting_reset_core(&Invoker::from_poise(ctx)?).await?).await
}

/// Trivia questions.
#[poise::command(slash_command, guild_only, subcommands("t_start", "t_top", "t_setup"))]
pub async fn trivia(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Ask a trivia question in this channel.
#[poise::command(slash_command, guild_only, rename = "start")]
async fn t_start(ctx: Context<'_>, #[description = "Topic"] category: Option<Category>, #[description = "How hard"] difficulty: Option<Difficulty>) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    let e = trivia_start_core(&Invoker::from_poise(ctx)?, ctx.channel_id(), category.unwrap_or(Category::Any), difficulty.unwrap_or(Difficulty::Any)).await?;
    reply::send(ctx, e).await
}

/// The top trivia players.
#[poise::command(slash_command, guild_only, rename = "leaderboard")]
async fn t_top(ctx: Context<'_>) -> Result<(), Error> {
    reply::send(ctx, trivia_top_core(&Invoker::from_poise(ctx)?).await?).await
}

/// Staff: answer time and where trivia may run.
#[poise::command(slash_command, guild_only, rename = "setup", default_member_permissions = "MANAGE_GUILD")]
async fn t_setup(
    ctx: Context<'_>,
    #[description = "Seconds to answer (10 to 60)"] seconds: Option<i64>,
    #[description = "Only run trivia in this channel"]
    #[channel_types("Text")]
    channel: Option<serenity::GuildChannel>,
    #[description = "Let trivia run in any channel"] anywhere: Option<bool>,
) -> Result<(), Error> {
    reply::send(ctx, trivia_setup_core(&Invoker::from_poise(ctx)?, seconds, channel.map(|c| c.id.get() as i64), anywhere.unwrap_or(false)).await?).await
}

/// Ask the magic 8 ball.
#[poise::command(slash_command, guild_only, rename = "8ball")]
pub async fn eight_ball(ctx: Context<'_>, #[description = "Your question"] question: String) -> Result<(), Error> {
    let e = logic::eight_ball(&question)?;
    ctx.send(poise::CreateReply::default().embed(e)).await?;
    Ok(())
}

/// Flip a coin.
#[poise::command(slash_command, guild_only)]
pub async fn coinflip(ctx: Context<'_>) -> Result<(), Error> {
    let e = CreateEmbed::new().colour(crate::reply::BAR).title(format!("🪙 {}", logic::coinflip()));
    ctx.send(poise::CreateReply::default().embed(e)).await?;
    Ok(())
}

/// Roll dice, like d20, 2d6 or 3d8+2.
#[poise::command(slash_command, guild_only)]
pub async fn dice(ctx: Context<'_>, #[description = "What to roll (default d6)"] roll: Option<String>) -> Result<(), Error> {
    let d = logic::parse_dice(roll.as_deref().unwrap_or(""))?;
    let (rolls, total) = logic::roll(&d);
    ctx.send(poise::CreateReply::default().embed(logic::dice_embed(&d, &rolls, total))).await?;
    Ok(())
}

/// Be sweet to someone.
#[poise::command(slash_command, guild_only)]
pub async fn cute(ctx: Context<'_>, #[description = "What to do"] action: Cute, #[description = "Who to do it to"] member: serenity::User) -> Result<(), Error> {
    let me = ctx.author();
    let name = |u: &serenity::User| u.global_name.clone().unwrap_or_else(|| u.name.clone());
    ctx.send(poise::CreateReply::default().embed(logic::cute_embed(action, &name(me), &name(&member))).allowed_mentions(serenity::CreateAllowedMentions::new())).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_command_has_both_options_and_subcommands() {
        for c in [counting(), trivia()] {
            assert!(c.parameters.is_empty(), "/{}", c.name);
        }
        for c in [eight_ball(), coinflip(), dice(), cute()] {
            assert!(c.subcommands.is_empty(), "/{}", c.name);
        }
        assert_eq!(eight_ball().name, "8ball");
    }
}
