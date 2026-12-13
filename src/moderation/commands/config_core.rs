//! Config operations shared by `/config …` and the Config panel. Each setter authorises first.
use crate::duration::format_duration;
use crate::invoker::Invoker;
use crate::logging::{self, LogCategory};
use crate::moderation::cases::CaseKind;
use crate::moderation::access::{self, CommandKey};
use crate::moderation::ladder::{self, LadderRule};
use crate::moderation::nickname::validate_filter_config;
use crate::moderation::perms::require_manage_server;
use crate::moderation::templates;
use crate::reply::{done, Tone};
use crate::settings::{self, GuildSettings};
use crate::{Error, UserError};
use poise::serenity_prelude::{ChannelId, CreateEmbed, CreateMessage, RoleId};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoleList {
    Mod,
    Protected,
}

fn gid(inv: &Invoker<'_>) -> i64 {
    inv.guild_id.get() as i64
}

async fn load(inv: &Invoker<'_>) -> Result<GuildSettings, Error> {
    Ok(settings::get_or_create(&inv.data.db, gid(inv)).await?)
}

pub fn role_mentions(ids: &[i64]) -> String {
    if ids.is_empty() { "none".into() } else { ids.iter().map(|r| format!("<@&{r}>")).collect::<Vec<_>>().join(" ") }
}

pub fn describe_rule(r: &LadderRule) -> String {
    match r.duration_secs {
        Some(s) => format!("{} for {}", r.action.as_str(), format_duration(chrono::Duration::seconds(s))),
        None => r.action.as_str().to_string(),
    }
}

pub fn on_off(b: bool) -> &'static str {
    if b { "on" } else { "off" }
}

/// Replaces the whole list.
pub async fn set_role_list(inv: &Invoker<'_>, which: RoleList, roles: Vec<RoleId>) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let mut s = load(inv).await?;
    let mut ids: Vec<i64> = vec![];
    for r in roles {
        let id = r.get() as i64;
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    let title = match which {
        RoleList::Mod => {
            s.mod_roles = ids.clone();
            "🛡️ Moderator roles saved"
        }
        RoleList::Protected => {
            s.protected_roles = ids.clone();
            "🔒 Protected roles saved"
        }
    };
    settings::save(&inv.data.db, &s, &inv.by()).await?;
    Ok(done(Tone::Config, title, &[("Roles", role_mentions(&ids))], None))
}

/// `cat: None` means every category. `channel: None` disables.
pub async fn set_log_channel(inv: &Invoker<'_>, cat: Option<LogCategory>, channel: Option<ChannelId>) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let db = &inv.data.db;
    let cats: Vec<LogCategory> = cat.map_or(LogCategory::ALL.to_vec(), |c| vec![c]);
    let name = cat.map_or("all", |c| c.as_str());
    match channel {
        Some(ch) => {
            let hello = CreateMessage::new().content(format!("Logging {name} here."));
            if ch.send_message(inv.ctx, hello).await.is_err() {
                return Err(UserError("I can't post in that channel — check my permissions there.".into()).into());
            }
            for c in cats {
                logging::set_channel(db, gid(inv), c, ch.get() as i64, &inv.by()).await?;
            }
            Ok(done(Tone::Config, "📋 Log channel saved", &[("Category", name.into()), ("Channel", format!("<#{ch}>"))], None))
        }
        None => {
            let mut was = false;
            for c in cats {
                was |= logging::clear(db, gid(inv), c, &inv.by()).await?;
            }
            let state = if was { "disabled" } else { "was not enabled" };
            Ok(done(Tone::Config, "📋 Log channel", &[("Category", name.into()), ("Status", state.into())], None))
        }
    }
}

/// `None` restores the default template.
pub async fn set_dm_template(inv: &Invoker<'_>, kind: CaseKind, text: Option<String>) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    if !templates::dm_kinds().contains(&kind) {
        return Err(UserError("That action has no DM message.".into()).into());
    }
    let db = &inv.data.db;
    let state = match text {
        Some(t) => {
            if t.chars().count() > 1500 {
                return Err(UserError("Template must be 1500 characters or fewer.".into()).into());
            }
            templates::set(db, gid(inv), kind, &t, &inv.by()).await?;
            "saved"
        }
        None => {
            templates::reset(db, gid(inv), kind, &inv.by()).await?;
            "reset to default"
        }
    };
    Ok(done(Tone::Config, "✉️ DM message", &[("Kind", kind.label().into()), ("Status", state.into())], None))
}

pub async fn set_dm_showmod(inv: &Invoker<'_>, show: bool) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let mut s = load(inv).await?;
    s.dm_show_moderator = show;
    settings::save(&inv.data.db, &s, &inv.by()).await?;
    Ok(done(Tone::Config, "✉️ Moderator name in DMs", &[("Now", on_off(show).into())], None))
}

pub async fn ladder_add(inv: &Invoker<'_>, rule: LadderRule) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    ladder::validate_rule(&rule)?;
    ladder::set_rule(&inv.data.db, gid(inv), &rule, &inv.by()).await?;
    Ok(done(Tone::Config, "📈 Ladder rule saved", &[("At", format!("{} warnings", rule.warn_count)), ("Action", describe_rule(&rule))], None))
}

pub async fn ladder_remove(inv: &Invoker<'_>, warns: i32) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let state = if ladder::remove_rule(&inv.data.db, gid(inv), warns, &inv.by()).await? { "removed" } else { "no rule there" };
    Ok(done(Tone::Config, "📈 Ladder rule", &[("At", format!("{warns} warnings")), ("Status", state.into())], None))
}

/// `Some(days)` turns decay on with that many days; `None` turns it off.
pub async fn set_decay(inv: &Invoker<'_>, days: Option<i32>) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    if days.is_some_and(|d| !(1..=365).contains(&d)) {
        return Err(UserError("Days must be between 1 and 365.".into()).into());
    }
    let mut s = load(inv).await?;
    s.warn_decay_enabled = days.is_some();
    if let Some(d) = days {
        s.warn_decay_days = d;
    }
    settings::save(&inv.data.db, &s, &inv.by()).await?;
    let now = if s.warn_decay_enabled { format!("warnings expire after {} days", s.warn_decay_days) } else { "off".into() };
    Ok(done(Tone::Config, "⏱️ Warn decay", &[("Now", now)], None))
}

pub async fn set_nick_filter(inv: &Invoker<'_>, on: bool) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let mut s = load(inv).await?;
    s.nick_filter_enabled = on;
    settings::save(&inv.data.db, &s, &inv.by()).await?;
    Ok(done(Tone::Config, "🚫 Name filter", &[("Now", on_off(on).into())], None))
}

/// Replaces the whole list. Words must already be trimmed and lowercased.
pub async fn set_nick_words(inv: &Invoker<'_>, words: Vec<String>) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let mut s = load(inv).await?;
    validate_filter_config(&s.nick_fallback, &words, &s.hoist_chars)?;
    s.filtered_words = words;
    settings::save(&inv.data.db, &s, &inv.by()).await?;
    let now = if s.filtered_words.is_empty() { "none".into() } else { s.filtered_words.join(", ") };
    Ok(done(Tone::Config, "🚫 Filtered words saved", &[("Words", now)], None))
}

pub async fn set_hoist(inv: &Invoker<'_>, chars: String) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let mut s = load(inv).await?;
    validate_filter_config(&s.nick_fallback, &s.filtered_words, &chars)?;
    s.hoist_chars = chars;
    settings::save(&inv.data.db, &s, &inv.by()).await?;
    Ok(done(Tone::Config, "🚫 Hoisting characters saved", &[("Characters", s.hoist_chars)], None))
}

pub async fn set_fallback(inv: &Invoker<'_>, name: String) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    if name.chars().count() > 32 {
        return Err(UserError("Nicknames can be at most 32 characters.".into()).into());
    }
    let mut s = load(inv).await?;
    validate_filter_config(&name, &s.filtered_words, &s.hoist_chars)?;
    s.nick_fallback = name;
    settings::save(&inv.data.db, &s, &inv.by()).await?;
    Ok(done(Tone::Config, "🚫 Fallback nickname saved", &[("Name", s.nick_fallback)], None))
}

/// Current values, one line each, for the Config category reply.
pub async fn settings_summary(inv: &Invoker<'_>) -> Result<Vec<String>, Error> {
    require_manage_server(inv).await?;
    let s = load(inv).await?;
    let logs = logging::list(&inv.data.db, gid(inv)).await?.len();
    let rules = ladder::list_rules(&inv.data.db, gid(inv)).await?.len();
    let decay = if s.warn_decay_enabled { format!("{} days", s.warn_decay_days) } else { "off".into() };
    Ok(vec![
        format!("**Mod roles** {}", role_mentions(&s.mod_roles)),
        format!("**Protected** {}", role_mentions(&s.protected_roles)),
        format!("**Log channels** {logs} of {} set", LogCategory::ALL.len()),
        format!("**Moderator name in DMs** {}", on_off(s.dm_show_moderator)),
        format!("**Ladder** {rules} rules"),
        format!("**Warn decay** {decay}"),
        format!("**Name filter** {} · {} words", on_off(s.nick_filter_enabled), s.filtered_words.len()),
    ])
}

/// Per-command access: one line per command, its roles after any override.
pub async fn permissions_view(inv: &Invoker<'_>) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let s = load(inv).await?;
    let o = access::load(&inv.data.db, gid(inv)).await?;
    Ok(crate::reply::list(Tone::Config, "🎚️ Command access", Some(&permissions_lines(&o, &s.mod_roles)), &[]))
}

pub fn permissions_lines(o: &access::Overrides, mod_roles: &[i64]) -> String {
    CommandKey::ALL
        .iter()
        .map(|k| {
            let who = if o.0.contains_key(k) { role_mentions(&access::roles_for(o, *k, mod_roles)) } else { "all mod roles".into() };
            format!("**{}** {who}", k.label())
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Sets which mod roles may run `cmd`. Every role must be a mod role; all of them means no override.
pub async fn permissions_set(inv: &Invoker<'_>, cmd: CommandKey, roles: Vec<RoleId>) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let s = load(inv).await?;
    let mut ids: Vec<i64> = vec![];
    for r in roles {
        let id = r.get() as i64;
        if !s.mod_roles.contains(&id) {
            return Err(UserError(format!("<@&{id}> isn't a moderator role. Add it with /config modroles add first.")).into());
        }
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    let all = s.mod_roles.iter().all(|r| ids.contains(r));
    access::set(&inv.data.db, gid(inv), cmd, (!all).then(|| ids.clone()), &inv.by()).await?;
    let who = if all { "all mod roles".to_string() } else if ids.is_empty() { "none (Discord permission only)".into() } else { role_mentions(&ids) };
    Ok(done(Tone::Config, &format!("🎚️ {} access saved", cmd.label()), &[("Mod roles", who)], None))
}

/// Adds or removes one mod role from `cmd`'s list.
pub async fn permissions_toggle(inv: &Invoker<'_>, cmd: CommandKey, role: RoleId, allow: bool) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    let s = load(inv).await?;
    let o = access::load(&inv.data.db, gid(inv)).await?;
    let mut now: Vec<RoleId> = access::roles_for(&o, cmd, &s.mod_roles).into_iter().map(|r| RoleId::new(r as u64)).collect();
    now.retain(|r| *r != role);
    if allow {
        now.push(role);
    }
    permissions_set(inv, cmd, now).await
}

pub async fn permissions_reset(inv: &Invoker<'_>, cmd: CommandKey) -> Result<CreateEmbed, Error> {
    require_manage_server(inv).await?;
    access::set(&inv.data.db, gid(inv), cmd, None, &inv.by()).await?;
    Ok(done(Tone::Config, &format!("🎚️ {} access reset", cmd.label()), &[("Mod roles", "all mod roles".into())], None))
}
