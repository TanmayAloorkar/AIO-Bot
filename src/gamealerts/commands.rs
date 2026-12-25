//! Game alert cores (shared by the slash command and the dashboard).

use super::store::{self, GameAlertSettings};
use super::{hooks, logic};
use crate::invoker::Invoker;
use crate::moderation::perms::require_manage_server;
use crate::reply::{self, Tone};
use crate::{Context, Error, UserError};
use poise::serenity_prelude::{self as serenity, CreateEmbed};

fn gid(inv: &Invoker<'_>) -> i64 {
    inv.guild_id.get() as i64
}

pub fn view(s: &GameAlertSettings) -> CreateEmbed {
    reply::done(
        Tone::Panel,
        "🎁 Game alerts",
        &[
            ("State", if s.enabled { "On".into() } else { "Off".into() }),
            ("Channel", s.channel.map_or("Not set".into(), |c| format!("<#{c}>"))),
            ("Ping", s.ping_role.map_or("Nobody".into(), |r| format!("<@&{r}>"))),
            ("Platforms", if s.platforms.is_empty() { "All".into() } else { s.platforms.clone() }),
            ("Kinds", s.kinds.clone()),
            ("Last problem", s.last_error.clone().unwrap_or_else(|| "None".into())),
        ],
        Some("Checked every 30 minutes. The first check only remembers what is already free."),
    )
}

pub struct SetupArgs {
    pub enabled: Option<bool>,
    pub channel: Option<i64>,
    pub ping_role: Option<i64>,
    pub clear_ping: bool,
    pub platforms: Option<String>,
    pub kinds: Option<String>,
}

pub async fn setup_core(inv: &Invoker<'_>, a: SetupArgs) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let mut s = store::settings(&inv.data.db, gid(inv)).await?;
    s.enabled = a.enabled.unwrap_or(s.enabled);
    s.channel = a.channel.or(s.channel);
    if a.clear_ping {
        s.ping_role = None;
    } else if a.ping_role.is_some() {
        s.ping_role = a.ping_role;
    }
    if let Some(p) = a.platforms {
        s.platforms = logic::validate_platforms(&p)?;
    }
    if let Some(k) = a.kinds {
        s.kinds = logic::validate_kinds(&k)?;
    }
    if s.enabled && s.channel.is_none() {
        return Err(UserError("Pick the channel first.".into()).into());
    }
    store::save_settings(&inv.data.db, &s, &inv.by()).await?;
    Ok(view(&store::settings(&inv.data.db, gid(inv)).await?))
}

pub async fn check_core(inv: &Invoker<'_>) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let s = store::settings(&inv.data.db, gid(inv)).await?;
    if s.channel.is_none() {
        return Err(UserError("Pick the channel first.".into()).into());
    }
    let n = hooks::check(inv.ctx, inv.data, &s).await.map_err(UserError)?;
    let note = if s.primed { format!("{n} new deal{} posted.", if n == 1 { "" } else { "s" }) } else { "First check: I remembered what is already free. New deals will be posted from now on.".to_string() };
    Ok(reply::done(Tone::Panel, "Checked", &[], Some(&note)))
}

/// Staff: free-game alerts.
#[poise::command(slash_command, guild_only, default_member_permissions = "MANAGE_GUILD", subcommands("g_view", "g_setup", "g_check"))]
pub async fn gamealerts(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Show the game alert settings.
#[poise::command(slash_command, guild_only, rename = "view")]
async fn g_view(ctx: Context<'_>) -> Result<(), Error> {
    let inv = Invoker::from_poise(ctx)?;
    require_manage_server(&inv).await?;
    reply::send(ctx, view(&store::settings(&inv.data.db, gid(&inv)).await?)).await
}

/// Set up the alerts.
#[poise::command(slash_command, guild_only, rename = "setup")]
async fn g_setup(
    ctx: Context<'_>,
    #[description = "Turn alerts on or off"] enabled: Option<bool>,
    #[description = "Where to post"]
    #[channel_types("Text", "News")]
    channel: Option<serenity::GuildChannel>,
    #[description = "A role to ping"] ping: Option<serenity::Role>,
    #[description = "Stop pinging a role"] no_ping: Option<bool>,
    #[description = "Only these platforms, like steam, epic games (empty means all)"] platforms: Option<String>,
    #[description = "What to watch: game, loot and beta, comma between"] kinds: Option<String>,
) -> Result<(), Error> {
    let a = SetupArgs { enabled, channel: channel.map(|c| c.id.get() as i64), ping_role: ping.map(|r| r.id.get() as i64), clear_ping: no_ping.unwrap_or(false), platforms, kinds };
    reply::send(ctx, setup_core(&Invoker::from_poise(ctx)?, a).await?).await
}

/// Check for new deals now.
#[poise::command(slash_command, guild_only, rename = "check")]
async fn g_check(ctx: Context<'_>) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, check_core(&Invoker::from_poise(ctx)?).await?).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_shape() {
        assert!(gamealerts().parameters.is_empty());
        assert_eq!(gamealerts().subcommands.len(), 3);
    }
}
