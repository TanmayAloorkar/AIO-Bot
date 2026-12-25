//! Art of the Week cores (shared by the slash command and the dashboard).

use super::store::{self, ArtSettings};
use super::{hooks, logic};
use crate::engage::community::logic::DAYS;
use crate::invoker::Invoker;
use crate::moderation::perms::require_manage_server;
use crate::reply::{self, Tone};
use crate::utility::roles::logic::parse_message_link;
use crate::{Context, Error, UserError};
use poise::serenity_prelude::{self as serenity, CreateEmbed};

fn gid(inv: &Invoker<'_>) -> i64 {
    inv.guild_id.get() as i64
}

pub async fn view_core(inv: &Invoker<'_>) -> Result<CreateEmbed, Error> {
    let s = store::settings(&inv.data.db, gid(inv)).await?;
    let past = store::winners(&inv.data.db, gid(inv), 5).await?;
    let lines: Vec<String> = past.iter().map(|(u, c, m, v)| format!("<@{u}> · [post](https://discord.com/channels/{}/{c}/{m}) · {v} {}", inv.guild_id, s.emoji)).collect();
    let ch = |c: Option<i64>| c.map_or("not set".to_string(), |c| format!("<#{c}>"));
    let state = format!(
        "{} · entries from {}, posted in {} every {} at {}:00. Members vote with {}.",
        if s.enabled { "On" } else { "Off" },
        ch(s.art_channel),
        ch(s.showcase_channel),
        DAYS[s.day.clamp(0, 6) as usize],
        s.hour,
        s.emoji
    );
    Ok(reply::list(Tone::Panel, "🎨 Art of the Week", Some(&state), &[("Past winners", lines)]))
}

#[derive(Default)]
pub struct SetupArgs {
    pub enabled: Option<bool>,
    pub art_channel: Option<i64>,
    pub showcase_channel: Option<i64>,
    pub day: Option<i64>,
    pub hour: Option<i64>,
    pub emoji: Option<String>,
}

pub async fn setup_core(inv: &Invoker<'_>, a: SetupArgs) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let mut s: ArtSettings = store::settings(&inv.data.db, gid(inv)).await?;
    s.enabled = a.enabled.unwrap_or(s.enabled);
    s.art_channel = a.art_channel.or(s.art_channel);
    s.showcase_channel = a.showcase_channel.or(s.showcase_channel);
    if let Some(d) = a.day {
        s.day = logic::validate_day(d)?;
    }
    if let Some(h) = a.hour {
        s.hour = logic::validate_hour(h)?;
    }
    if let Some(e) = a.emoji {
        s.emoji = logic::validate_emoji(&e)?;
    }
    if s.enabled && (s.art_channel.is_none() || s.showcase_channel.is_none()) {
        return Err(UserError("Pick the art channel and the showcase channel first.".into()).into());
    }
    store::save_settings(&inv.data.db, &s, &inv.by()).await?;
    hooks::invalidate().await;
    view_core(inv).await
}

/// Posts an Art of the Week now: the given post (from the art channel), or the current leader.
pub async fn pick_core(inv: &Invoker<'_>, link: Option<&str>) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let s = store::settings(&inv.data.db, gid(inv)).await?;
    let forced = match link.map(str::trim).filter(|l| !l.is_empty()) {
        Some(l) => {
            let Some((g, c, m)) = parse_message_link(l) else { return Err(UserError("That isn't a message link.".into()).into()) };
            // Only the art channel: a link to a private channel must not be copied into the showcase.
            if g != inv.guild_id.get() || s.art_channel != Some(c as i64) {
                return Err(UserError("Pick a post from the art channel.".into()).into());
            }
            Some((c as i64, m as i64))
        }
        None => None,
    };
    let Some(artist) = hooks::pick(inv.ctx, inv.data, &s, forced).await? else { return Err(UserError("There is no picture to pick from the last 7 days.".into()).into()) };
    Ok(reply::done(Tone::Panel, "Art of the Week posted", &[("Artist", format!("<@{artist}>"))], None))
}

/// Art of the Week.
#[poise::command(slash_command, guild_only, subcommands("a_view", "a_setup", "a_pick"))]
pub async fn artweek(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// How it works, and past winners.
#[poise::command(slash_command, guild_only, rename = "view")]
async fn a_view(ctx: Context<'_>) -> Result<(), Error> {
    reply::send(ctx, view_core(&Invoker::from_poise(ctx)?).await?).await
}

/// Staff: set up Art of the Week.
#[poise::command(slash_command, guild_only, rename = "setup", default_member_permissions = "MANAGE_GUILD")]
async fn a_setup(
    ctx: Context<'_>,
    #[description = "Turn it on or off"] enabled: Option<bool>,
    #[description = "Where members post art"]
    #[channel_types("Text")]
    art_channel: Option<serenity::GuildChannel>,
    #[description = "Where the winner is shown"]
    #[channel_types("Text", "News")]
    showcase: Option<serenity::GuildChannel>,
    #[description = "Day, 0 = Monday to 6 = Sunday"] day: Option<i64>,
    #[description = "Hour, 0 to 23 (server timezone)"] hour: Option<i64>,
    #[description = "Voting emoji"] emoji: Option<String>,
) -> Result<(), Error> {
    let id = |c: Option<serenity::GuildChannel>| c.map(|c| c.id.get() as i64);
    let a = SetupArgs { enabled, art_channel: id(art_channel), showcase_channel: id(showcase), day, hour, emoji };
    reply::send(ctx, setup_core(&Invoker::from_poise(ctx)?, a).await?).await
}

/// Staff: post an Art of the Week now.
#[poise::command(slash_command, guild_only, rename = "pick", default_member_permissions = "MANAGE_GUILD")]
async fn a_pick(ctx: Context<'_>, #[description = "Link to a post in the art channel (empty: the current leader)"] message: Option<String>) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, pick_core(&Invoker::from_poise(ctx)?, message.as_deref()).await?).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_shape() {
        assert!(artweek().parameters.is_empty());
        assert_eq!(artweek().subcommands.len(), 3);
    }
}
