pub mod changes;
pub mod overview;
pub mod web;
pub mod duration;
pub mod text;
pub mod engage;
pub mod utility;
pub mod events;
pub mod settings;
pub mod moderation;
pub mod logging;
pub mod scheduler;
pub mod invoker;
pub mod reply;
pub mod panel;
pub mod safety;
pub mod automod;
pub mod protection;
pub mod staff;
pub mod social;
pub mod art;
pub mod economy;
pub mod fun;
pub mod gamealerts;

#[derive(Clone)]
pub struct Data {
    pub db: sqlx::PgPool,
    pub home_guild: poise::serenity_prelude::GuildId,
    pub msg_cache: std::sync::Arc<logging::cache::MessageCache>,
    pub automod: std::sync::Arc<automod::engine::AutoMod>,
    pub protection: std::sync::Arc<protection::Runtime>,
    pub staff: std::sync::Arc<staff::Runtime>,
}
pub type Error = Box<dyn std::error::Error + Send + Sync>;
pub type Context<'a> = poise::Context<'a, Data, Error>;

/// An error whose message is safe and meant to be shown to the command user.
#[derive(Debug)]
pub struct UserError(pub String);

impl std::fmt::Display for UserError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for UserError {}

pub fn all_commands() -> Vec<poise::Command<Data, Error>> {
    {
        use moderation::commands::{cases, punish::*};
        vec![ping(), moderation::commands::config::config(), warn(), timeout(), untimeout(), kick(), ban(), tempban(), unban(), cases::case(), cases::history(), cases::note(), cases::mywarnings(), moderation::commands::nick::nick(), moderation::commands::voice::voice(), moderation::commands::purge::purge(), safety::commands::quarantine(), safety::lockdown::lockdown(), automod::commands::automod(), protection::commands::raid(), protection::commands::alts(), protection::commands::newaccounts(), protection::commands::antinuke(), staff::commands::reply_cmd(), staff::commands::anon_reply(), staff::commands::modmail(), staff::commands::snippet(), staff::commands::standby(), staff::commands::status(), staff::commands::handoff(), utility::members::commands::userinfo(), utility::members::commands::serverinfo(), utility::members::commands::invites(), utility::members::commands::welcome(), utility::members::commands::goodbye(), utility::members::commands::autoroles(), utility::members::commands::membercount(), utility::panel::utility(), utility::roles::commands::rolemenu(), utility::roles::commands::command_root(), utility::roles::commands::autorespond(), utility::roles::commands::tag(), utility::roles::commands::tags(), utility::roles::commands::sticky(), utility::roles::commands::embed(), utility::schedule::commands::automessage(), utility::schedule::commands::remindme(), utility::schedule::commands::reminders(), utility::schedule::commands::birthday(), utility::schedule::commands::quiethours(), utility::schedule::commands::timezone(), utility::schedule::commands::poll(), utility::community::commands::suggest(), utility::community::commands::suggestion(), utility::community::commands::form(), utility::community::commands::ticket(), utility::community::commands::list_root(), utility::community::commands::afk_root(), utility::voice::commands::tempvoice(), utility::voice::commands::room(), utility::voice::commands::voicelink(), utility::voice::commands::backup(), engage::community::commands::announce(), engage::community::commands::question(), engage::community::commands::introduce(), engage::community::commands::intro(), engage::community::commands::starboard(), engage::community::commands::mail(), engage::community::commands::boostmessage(), engage::panel::engage(), engage::rewards::commands::rank(), engage::rewards::commands::leaderboard(), engage::rewards::commands::profile(), engage::rewards::commands::levels(), engage::rewards::commands::points(), engage::rewards::commands::rep(), engage::rewards::commands::badge(), engage::rewards::commands::eventreward(), engage::rewards::commands::spotlight(), engage::giveaways::commands::giveaway(), social::commands::alerts(), social::commands::clip(), fun::commands::counting(), fun::commands::trivia(), fun::commands::cute(), economy::commands::coins(), economy::commands::shop(), economy::commands::economy(), economy::commands::activitycheck(), gamealerts::commands::gamealerts(), art::commands::artweek(), fun::panel::fun(), healthcheck()]
    }
}

/// Check how well the server is set up for safety.
#[poise::command(slash_command, guild_only, default_member_permissions = "MANAGE_GUILD")]
async fn healthcheck(ctx: Context<'_>) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    reply::send(ctx, safety::health::health_core(&invoker::Invoker::from_poise(ctx)?).await?).await
}

/// Check that the bot is alive.
#[poise::command(slash_command)]
async fn ping(ctx: Context<'_>) -> Result<(), Error> {
    ctx.say("Pong").await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn registers_quarantine() {
        assert!(super::all_commands().iter().any(|c| c.name == "quarantine"));
    }

    #[test]
    fn registers_automod() {
        assert!(super::all_commands().iter().any(|c| c.name == "automod"));
    }

    #[test]
    fn registers_protection() {
        for n in ["raid", "alts", "newaccounts", "antinuke"] {
            assert!(super::all_commands().iter().any(|c| c.name == n), "{n}");
        }
    }

    #[test]
    fn registers_staff() {
        let all = super::all_commands();
        for n in ["reply", "anon-reply", "snippet", "standby"] {
            assert!(all.iter().any(|c| c.name == n), "{n}");
        }
        let snippet = all.iter().find(|c| c.name == "snippet").unwrap();
        let subs: Vec<&str> = snippet.subcommands.iter().map(|c| &*c.name).collect();
        assert_eq!(subs, ["add", "remove", "list"]);
        let standby = all.iter().find(|c| c.name == "standby").unwrap();
        let subs: Vec<&str> = standby.subcommands.iter().map(|c| &*c.name).collect();
        assert_eq!(subs, ["on", "off", "unblock"]);
        for (n, want) in [("status", ["available", "busy", "unavailable"]), ("handoff", ["add", "resolve", "list"])] {
            let c = all.iter().find(|c| c.name == n).unwrap_or_else(|| panic!("{n}"));
            let subs: Vec<&str> = c.subcommands.iter().map(|c| &*c.name).collect();
            assert_eq!(subs, want, "{n}");
        }
    }

    #[test]
    fn registers_lockdown() {
        assert!(super::all_commands().iter().any(|c| c.name == "lockdown"));
    }

    #[test]
    fn config_staff_registered_and_nested_ok() {
        let cmds = super::all_commands();
        let config = cmds.iter().find(|c| c.name == "config").expect("config");
        let staff = config.subcommands.iter().find(|g| g.name == "staff").expect("config staff");
        let names: Vec<&str> = staff.subcommands.iter().map(|s| &*s.name).collect();
        for want in ["modmail-channel", "ticket-category", "staff-channel", "modmail-roles-add", "modmail-roles-remove", "modmail-roles-clear", "helper-roles-add", "helper-roles-remove", "helper-roles-clear", "standby-role", "standby-commands", "standby-max", "appeal-cooldown", "modmail-on", "modmail-off", "appeals-on", "appeals-off", "view"] {
            assert!(names.contains(&want), "{want} missing from {names:?}");
        }
        assert!(staff.subcommands.len() <= 25);
        assert!(staff.subcommands.iter().all(|s| s.subcommands.is_empty()));
    }

    /// One command over a Discord limit and none of them register, so check what would be sent.
    #[test]
    fn registration_fits_discord_limits() {
        let sent = serde_json::to_value(poise::builtins::create_application_commands(&super::all_commands())).unwrap();
        let sent = sent.as_array().unwrap();
        let mut bad = vec![];
        if sent.len() > 100 {
            bad.push(format!("{} top-level commands (most: 100)", sent.len()));
        }
        for c in sent {
            let size = check(c, &format!("/{}", c["name"].as_str().unwrap()), &mut bad);
            if size > 8000 {
                bad.push(format!("/{}: {size} characters (most: 8000)", c["name"]));
            }
        }
        assert!(bad.is_empty(), "{bad:#?}");
    }

    /// Checks one command or option and everything under it; returns the characters Discord counts.
    fn check(v: &serde_json::Value, path: &str, bad: &mut Vec<String>) -> usize {
        let len = |k: &str| v[k].as_str().map_or(0, |t| t.chars().count());
        if !(1..=32).contains(&len("name")) || !(1..=100).contains(&len("description")) {
            bad.push(format!("{path}: name {} or description {} characters", len("name"), len("description")));
        }
        let mut size = len("name") + len("description");
        let choices = v["choices"].as_array().map(Vec::as_slice).unwrap_or_default();
        if choices.len() > 25 {
            bad.push(format!("{path}: {} choices (most: 25)", choices.len()));
        }
        size += choices.iter().map(|c| c["name"].as_str().map_or(0, str::len) + c["value"].as_str().map_or(0, str::len)).sum::<usize>();
        let options = v["options"].as_array().map(Vec::as_slice).unwrap_or_default();
        if options.len() > 25 {
            bad.push(format!("{path}: {} options (most: 25)", options.len()));
        }
        for o in options {
            size += check(o, &format!("{path} {}", o["name"].as_str().unwrap_or_default()), bad);
        }
        size
    }

    /// Discord allows command > group > subcommand only; deeper nesting fails registration at startup.
    #[test]
    fn nesting_fits_discord() {
        for c in super::all_commands() {
            for g in &c.subcommands {
                for s in &g.subcommands {
                    assert!(s.subcommands.is_empty(), "/{} {} {} nests too deep", c.name, g.name, s.name);
                }
            }
        }
    }
}
