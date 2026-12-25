//! The signed-in pages and what they share.
pub mod access;
pub mod alerts;
pub mod art;
pub mod economy;
pub mod automod;
pub mod cases;
pub mod form;
pub mod changes;
pub mod overview;
pub mod permissions;
pub mod protection;
pub mod safety;
pub mod members;
pub mod community;
pub mod engage;
pub mod fun;
pub mod giveaways;
pub mod rewards;
pub mod roles;
pub mod voice;
pub mod schedule;
pub mod staff;
pub mod tabbed;

use super::auth::Staff;
use super::html::{esc, NavItem, Shell};
use crate::changes::{updated_at, SettingsTable};
use chrono::{DateTime, Utc};
use poise::serenity_prelude::{self as serenity, Permissions};
use std::collections::HashMap;
use std::sync::LazyLock;

/// Display names from the cache, so pages show names, not ids. Missing ids show as deleted.
#[derive(Debug, Clone, Default)]
pub struct Names {
    pub users: HashMap<i64, String>,
    pub roles: HashMap<i64, String>,
    pub channels: HashMap<i64, String>,
}

impl Names {
    /// Every role, channel and cached member of the bot's server.
    pub fn of(staff: &Staff) -> Names {
        let mut n = Names::default();
        if let Some(g) = staff.bot.ctx.cache.guild(staff.bot.data.home_guild) {
            n.roles = g.roles.values().map(|r| (r.id.get() as i64, r.name.to_string())).collect();
            n.channels = g.channels.values().map(|c| (c.id.get() as i64, c.name.to_string())).collect();
            n.users = g.members.values().map(|m| (m.user.id.get() as i64, m.display_name().to_string())).collect();
        }
        n
    }

    pub fn user(&self, id: i64) -> String {
        self.users.get(&id).cloned().unwrap_or_else(|| format!("user {id}"))
    }

    pub fn role(&self, id: i64) -> String {
        self.roles.get(&id).map_or_else(|| "@deleted-role".into(), |r| format!("@{r}"))
    }
}

static MENTION: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"<(@&|@|#)(\d+)>").expect("valid regex"));

/// Escapes `text`, writing role, channel and user mentions as their names.
pub fn resolve(text: &str, n: &Names) -> String {
    let mut out = String::new();
    let mut last = 0;
    for m in MENTION.captures_iter(text) {
        let all = m.get(0).expect("whole match");
        out.push_str(&esc(&text[last..all.start()]));
        let id: i64 = m[2].parse().unwrap_or_default();
        let name = match &m[1] {
            "@&" => n.role(id),
            "#" => n.channels.get(&id).map_or_else(|| "#deleted-channel".into(), |c| format!("#{c}")),
            _ => format!("@{}", n.user(id)),
        };
        out.push_str(&esc(&name));
        last = all.end();
    }
    out.push_str(&esc(&text[last..]));
    out
}

/// "Today 20:52", "Yesterday 23:05", "Dec 9 14:18" (UTC).
pub fn when(at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let (d, today) = (at.date_naive(), now.date_naive());
    let day = if d == today {
        "Today".to_string()
    } else if Some(d) == today.pred_opt() {
        "Yesterday".to_string()
    } else {
        at.format("%b %-d").to_string()
    };
    format!("{day} {}", at.format("%H:%M"))
}

/// "2 h 10 m", "3 d 4 h", "5 m".
pub fn age(d: chrono::Duration) -> String {
    let m = d.num_minutes().max(0);
    match m {
        0..60 => format!("{m} m"),
        60..1440 => format!("{} h {} m", m / 60, m % 60),
        _ => format!("{} d {} h", m / 1440, m % 1440 / 60),
    }
}

/// Owner, Administrator or Manage Server: what `/config` needs.
pub fn can_config(staff: &Staff) -> bool {
    staff.facts.is_owner || staff.facts.permissions.contains(Permissions::MANAGE_GUILD) || staff.facts.permissions.contains(Permissions::ADMINISTRATOR)
}

pub const HIDDEN: &str = r#"<p class="empty">You can't see this section. It needs the same access as the matching command in Discord.</p>"#;

pub fn shell<'a>(staff: &'a Staff, title: &'a str, active: NavItem, guild: &'a str) -> Shell<'a> {
    Shell { title, active, user_name: staff.member.display_name(), role_label: staff.role_label(), guild_name: guild, csrf: &staff.session.csrf }
}

pub fn guild_name(staff: &Staff) -> String {
    staff.bot.ctx.cache.guild(staff.bot.data.home_guild).map_or_else(String::new, |g| g.name.to_string())
}

/// A notice above the page: saved, or the bot's refusal.
pub fn notice(ok: Option<&str>, err: Option<&str>) -> String {
    match (ok, err) {
        (_, Some(e)) => format!(r#"<div class="notice err" role="alert">{}</div>"#, esc(e)),
        (Some(o), None) => format!(r#"<div class="notice ok" role="status">{}</div>"#, esc(o)),
        _ => String::new(),
    }
}

/// Who changed a page since it was loaded (spec §6.6).
#[derive(Debug, Clone, PartialEq)]
pub struct Conflict {
    pub user: Option<i64>,
    pub at: Option<DateTime<Utc>>,
}

impl Conflict {
    pub fn message(&self, n: &Names) -> String {
        match (self.user, self.at) {
            (Some(u), Some(at)) => format!("{} changed this page at {} UTC. Reload to see their changes; nothing was saved.", n.user(u), at.format("%H:%M")),
            _ => "Someone changed this page since you opened it. Reload to see their changes; nothing was saved.".into(),
        }
    }
}

/// `None` when every table is still at the version the page loaded (`timestamp_micros`).
pub async fn check_versions(db: &sqlx::PgPool, guild: i64, loaded: &[(SettingsTable, i64)], areas: &[&str]) -> sqlx::Result<Option<Conflict>> {
    let mut since: Option<DateTime<Utc>> = None;
    for (t, v) in loaded {
        let now = updated_at(db, *t, guild).await?;
        if now.timestamp_micros() != *v {
            let then = DateTime::from_timestamp_micros(*v).unwrap_or(DateTime::UNIX_EPOCH);
            since = Some(since.map_or(then, |s| s.min(then)));
        }
    }
    let Some(since) = since else { return Ok(None) };
    let last: Option<(i64, DateTime<Utc>)> = sqlx::query_as("SELECT user_id, at FROM settings_changes WHERE guild_id = $1 AND area = ANY($2) AND at > $3 ORDER BY id DESC LIMIT 1")
        .bind(guild)
        .bind(areas.iter().map(|a| a.to_string()).collect::<Vec<_>>())
        .bind(since)
        .fetch_optional(db)
        .await?;
    Ok(Some(Conflict { user: last.map(|l| l.0), at: last.map(|l| l.1) }))
}

/// The hidden fields a form carries: its CSRF token and the versions it loaded.
pub fn form_meta(csrf: &str, versions: &[(&str, i64)]) -> String {
    let mut s = format!(r#"<input type="hidden" name="csrf" value="{}">"#, esc(csrf));
    for (k, v) in versions {
        s.push_str(&format!(r#"<input type="hidden" name="{k}" value="{v}">"#));
    }
    s
}

/// The save bar: hidden until the first change (assets JS shows it).
pub fn savebar(what: &str) -> String {
    format!(r#"<div class="savebar hidden" role="region" aria-label="Unsaved changes"><span><span class="pink">●</span> Unsaved changes to {}</span><span style="display:flex;gap:8px"><button class="btn ghost" type="button" data-discard>Discard</button><button class="btn pri" type="submit">Save changes</button></span></div>"#, esc(what))
}

/// A refusal from a bot core: its own wording when it is a `UserError`, a generic line otherwise (logged).
pub fn refusal(e: &crate::Error) -> String {
    match e.downcast_ref::<crate::UserError>() {
        Some(u) => u.0.clone(),
        None => {
            tracing::error!("dashboard save failed: {e}");
            "That didn't save. Try again; if it keeps failing, check the bot's logs.".into()
        }
    }
}

/// Posts "changed on dashboard by @user" to the mod-actions log (spec §6.4).
pub async fn log_dashboard_change(staff: &Staff, area: &str, lines: &[String]) {
    if lines.is_empty() {
        return;
    }
    let body: String = lines.iter().map(|l| format!("• {l}")).collect::<Vec<_>>().join("\n");
    let embed = serenity::CreateEmbed::new()
        .colour(crate::reply::Tone::Config.colour())
        .title(format!("🖥️ {area} changed on dashboard"))
        .description(format!("By <@{}>\n{}", staff.member.user.id, body.chars().take(3800).collect::<String>()));
    crate::logging::send_log(&staff.bot.ctx.http, &staff.bot.data.db, staff.bot.data.home_guild, crate::logging::LogCategory::ModActions, embed).await;
}

/// Ids of the form keys `prefix<id>`.
pub fn ids_with_prefix(form: &HashMap<String, String>, prefix: &str) -> Vec<i64> {
    let mut v: Vec<i64> = form.keys().filter_map(|k| k.strip_prefix(prefix)?.parse().ok()).collect();
    v.sort_unstable();
    v
}

pub fn version(form: &HashMap<String, String>, key: &str) -> i64 {
    form.get(key).and_then(|v| v.parse().ok()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_escapes_and_names_mentions() {
        let mut n = Names::default();
        n.roles.insert(7, "Mods & <Co>".into());
        n.channels.insert(3, "logs".into());
        assert_eq!(resolve("<@&7>, <#3> & <@&8> <i>", &n), "@Mods &amp; &lt;Co&gt;, #logs &amp; @deleted-role &lt;i&gt;");
    }
}
