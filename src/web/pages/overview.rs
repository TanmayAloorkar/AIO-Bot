//! Overview (spec §6.3): health first, then the figures, the chart and the right rail.
use super::{age, can_config, guild_name, resolve, shell, when, Names, HIDDEN};
use crate::changes::Change;
use crate::invoker::Invoker;
use crate::moderation::perms::gate_view;
use crate::overview::OverviewData;
use crate::safety::logic::{FixPage, Health, HealthLine};
use crate::web::auth::Staff;
use crate::web::html::{esc, page, NavItem};
use crate::web::WebState;
use axum::extract::State;
use axum::response::{Html, IntoResponse, Response};
use chrono::{DateTime, Utc};
use poise::serenity_prelude::Permissions;
use std::str::FromStr;

pub struct BotStatus {
    pub latency_ms: Option<u128>,
    pub uptime: std::time::Duration,
    pub raid: bool,
}

/// `None` sections are ones the member can't see (spec §10.9).
pub struct OverviewView<'a> {
    pub health: Option<Vec<HealthLine>>,
    pub figures: Option<&'a OverviewData>,
    pub status: BotStatus,
    pub recent: Option<Vec<Change>>,
    pub names: &'a Names,
    pub now: DateTime<Utc>,
}

fn fix(p: Option<FixPage>) -> String {
    let use_cmd = |c: &str| format!(r#"<span class="fix">Use {c}</span>"#);
    match p {
        Some(FixPage::Permissions) => r#"<a class="fix" href="/permissions">Fix</a>"#.into(),
        Some(FixPage::DiscordPortal) => r#"<a class="fix" href="https://discord.com/developers/applications" target="_blank" rel="noopener noreferrer">How</a>"#.into(),
        Some(FixPage::Logs) => use_cmd("/config logs"),
        Some(FixPage::Safety) => use_cmd("/config quarantine"),
        Some(FixPage::Staff) => use_cmd("/config staff"),
        Some(FixPage::AutoMod) => use_cmd("/automod"),
        Some(FixPage::Protection) => use_cmd("/protection"),
        None => String::new(),
    }
}

fn health_card(lines: &Option<Vec<HealthLine>>, now: DateTime<Utc>) -> String {
    let body = match lines {
        None => HIDDEN.to_string(),
        Some(l) if l.is_empty() => r#"<p class="empty">No problems found.</p>"#.into(),
        Some(l) => {
            let items: String = l
                .iter()
                .map(|(h, what, why, target)| {
                    let sev = if *h == Health::Bad { "bad" } else { "warn" };
                    format!(r#"<li><i class="sev {sev}" aria-label="{sev}"></i><div><div class="what">{}</div><div class="why">{}</div></div>{}</li>"#, esc(what), esc(why), fix(*target))
                })
                .collect();
            format!("<ul>{items}</ul>")
        }
    };
    format!(r#"<div class="card health"><h2>Health check <span>Checked {} UTC</span></h2>{body}</div>"#, now.format("%H:%M"))
}

fn rule_label(kind: &str) -> String {
    crate::automod::rules::RuleKind::from_str(kind).map_or_else(|_| kind.to_string(), |k| k.label().to_lowercase())
}

fn kpis(f: &OverviewData, now: DateTime<Utc>) -> String {
    let oldest = f.oldest_ticket.map_or_else(|| "none waiting".to_string(), |t| format!("oldest {}", age(now - t)));
    let hits: i64 = f.automod_7d.iter().map(|(_, n)| n).sum();
    let split = f.automod_7d.iter().take(2).map(|(k, n)| format!("{n} {}", esc(&rule_label(k)))).collect::<Vec<_>>().join(" · ");
    format!(
        r#"<div class="card"><div class="kpis num"><div class="kpi"><div class="cap">Open tickets</div><div class="v">{}</div><div class="c">{oldest}</div></div><div class="kpi"><div class="cap">Cases, 7 days</div><div class="v">{}</div><div class="c">{} the week before</div></div><div class="kpi"><div class="cap">AutoMod hits, 7 days</div><div class="v">{hits}</div><div class="c">{}</div></div><div class="kpi"><div class="cap">Staff available</div><div class="v">{} <span style="font-size:14px;color:var(--faint)">/ {}</span></div><div class="c">{} on Standby</div></div></div></div>"#,
        f.open_tickets,
        f.cases_7d,
        f.cases_prev_7d,
        if split.is_empty() { "none".into() } else { split },
        f.staff_available,
        f.staff_total,
        f.on_standby
    )
}

fn chart(f: &OverviewData) -> String {
    let max = f.cases_per_day.iter().map(|(_, n)| *n).max().unwrap_or(0).max(1);
    let last = f.cases_per_day.len().saturating_sub(1);
    let bars: String = f
        .cases_per_day
        .iter()
        .enumerate()
        .map(|(i, (d, n))| {
            let cls = if i == last { r#" class="today""# } else { "" };
            format!(r#"<i{cls} style="height:{}%" title="{}: {n}"></i>"#, n * 100 / max, d.format("%b %-d"))
        })
        .collect();
    let label = |i: usize| f.cases_per_day.get(i).map_or(String::new(), |(d, _)| d.format("%b %-d").to_string());
    format!(
        r#"<div class="card"><h2>Cases per day <span>Last 14 days · today highlighted</span></h2><div class="bars" role="img" aria-label="Cases per day, last 14 days">{bars}</div><div class="axis num"><span>{}</span><span>{}</span><span>{}</span><span>Today</span></div></div>"#,
        label(0),
        label(4),
        label(9)
    )
}

fn uptime(d: std::time::Duration) -> String {
    age(chrono::Duration::seconds(d.as_secs() as i64))
}

fn status_card(s: &BotStatus) -> String {
    format!(
        r#"<div class="card"><h2>Bot status</h2><div class="bstat num"><div class="inset"><span class="cap">Gateway</span><span class="lav">{}</span></div><div class="inset"><span class="cap">Uptime</span><span>{}</span></div><div class="inset"><span class="cap">Version</span><span>{}</span></div><div class="inset"><span class="cap">Raid mode</span><span>{}</span></div></div></div>"#,
        s.latency_ms.map_or("—".into(), |l| format!("{l} ms")),
        uptime(s.uptime),
        env!("CARGO_PKG_VERSION"),
        if s.raid { "on" } else { "off" }
    )
}

fn recent_card(recent: &Option<Vec<Change>>, n: &Names, now: DateTime<Utc>) -> String {
    let body = match recent {
        None => HIDDEN.to_string(),
        Some(r) if r.is_empty() => r#"<p class="empty">No changes yet.</p>"#.into(),
        Some(r) => {
            let items: String = r
                .iter()
                .map(|c| {
                    let who = n.user(c.user_id);
                    let ini = esc(&who.chars().next().map_or("?".into(), |ch| ch.to_uppercase().to_string()));
                    format!(
                        r#"<li><div class="av" style="background:var(--lav-soft);color:var(--lav)">{ini}</div><div>{} changed <b>{} // {}</b> to {}<div class="t">{} · {}</div></div></li>"#,
                        esc(&who),
                        esc(&c.area),
                        esc(&c.key),
                        resolve(&c.new, n),
                        when(c.at, now),
                        esc(&c.source)
                    )
                })
                .collect();
            format!("<ul>{items}</ul>")
        }
    };
    format!(r#"<div class="card feed"><h2>Recent changes <a class="fix" href="/changes">View all</a></h2>{body}</div>"#)
}

pub fn render(v: &OverviewView) -> String {
    let problems = v.health.as_ref().map(|h| h.len());
    let lead = match problems {
        Some(0) => "No setup problems found.".to_string(),
        Some(1) => "1 setup problem needs a fix.".to_string(),
        Some(n) => format!("{n} setup problems need a fix."),
        None => String::new(),
    };
    let mut health = v.health.clone();
    if let Some(h) = &mut health {
        h.sort_by_key(|l| l.0 != Health::Bad);
    }
    let figures = v.figures.map_or_else(|| format!(r#"<div class="card">{HIDDEN}</div>"#), |f| kpis(f, v.now));
    let chart = v.figures.map_or_else(String::new, chart);
    format!(
        r#"<div class="title"><div><h1>Overview</h1><p class="sub">{} Bot online for {}.</p></div><a class="btn" href="/" style="display:inline-grid;place-items:center;text-decoration:none">Run health check</a></div><div class="grid ov"><div class="grid">{}{figures}{chart}</div><div class="grid" style="align-content:start">{}{}</div></div>"#,
        esc(&lead),
        uptime(v.status.uptime),
        health_card(&health, v.now),
        status_card(&v.status),
        recent_card(&v.recent, v.names, v.now)
    )
}

pub async fn get(staff: Staff, State(state): State<WebState>) -> Response {
    let bot = &staff.bot;
    let gid = bot.data.home_guild.get() as i64;
    let now = Utc::now();
    let config = can_config(&staff);
    let inv = Invoker::from_dashboard(&bot.ctx, &bot.data, bot.data.home_guild, &staff.member.user);
    let health = if config {
        match crate::safety::health::collect(&inv).await {
            Ok((mut p, s)) => {
                p.extend(s.into_iter().filter(|l| l.0 != Health::Ok));
                Some(p)
            }
            Err(e) => {
                tracing::warn!("dashboard health check failed: {e}");
                Some(vec![])
            }
        }
    } else {
        None
    };
    let staff_view = async {
        let gs = crate::settings::get_or_create(&state.db, gid).await?;
        let ss = crate::staff::store::get_settings(&state.db, gid).await?;
        Ok::<bool, sqlx::Error>(gate_view(&staff.facts, &gs, &ss, Permissions::MODERATE_MEMBERS).is_ok())
    };
    let figures = match staff_view.await {
        Ok(true) => crate::overview::overview_data(&state.db, gid, now).await.map(Some),
        Ok(false) => Ok(None),
        Err(e) => Err(e),
    };
    let recent = if config { crate::changes::list(&state.db, gid, &Default::default(), None, 4).await.map(Some) } else { Ok(None) };
    let raid: Result<bool, _> = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM protection_raids WHERE guild_id = $1 AND ended_at IS NULL)").bind(gid).fetch_one(&state.db).await;
    let (figures, recent, raid) = match (figures, recent, raid) {
        (Ok(f), Ok(r), Ok(x)) => (f, r, x),
        (Err(e), _, _) | (_, Err(e), _) | (_, _, Err(e)) => return crate::web::auth::server_error(e),
    };
    let latency_ms = match &bot.shards {
        Some(m) => m.runners.lock().await.values().find_map(|r| r.latency).map(|d| d.as_millis()),
        None => None,
    };
    let names = Names::of(&staff);
    let view = OverviewView { health, figures: figures.as_ref(), status: BotStatus { latency_ms, uptime: bot.started.elapsed(), raid }, recent, names: &names, now };
    let guild = guild_name(&staff);
    Html(page(&shell(&staff, "Overview", NavItem::Overview, &guild), &render(&view))).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::safety::logic::{FixPage, Health};

    #[test]
    fn overview_renders_health_first() {
        let names = Names::default();
        let figures = crate::overview::OverviewData {
            open_tickets: 3,
            oldest_ticket: None,
            cases_7d: 14,
            cases_prev_7d: 9,
            automod_7d: vec![("fast".into(), 41), ("links".into(), 21)],
            staff_available: 2,
            staff_total: 7,
            on_standby: 1,
            cases_per_day: (0..14).map(|i| (chrono::NaiveDate::from_ymd_opt(2026, 12, 1).unwrap() + chrono::Duration::days(i), i)).collect(),
        };
        let v = OverviewView {
            health: Some(vec![
                (Health::Warn, "Mod roles".into(), "None set.".into(), Some(FixPage::Permissions)),
                (Health::Bad, "<b>x</b> has Administrator".into(), "Check it.".into(), None),
            ]),
            figures: Some(&figures),
            status: BotStatus { latency_ms: Some(88), uptime: std::time::Duration::from_secs(90_000), raid: false },
            recent: None,
            names: &names,
            now: chrono::Utc::now(),
        };
        let html = render(&v);
        let health = html.find("Health check").unwrap();
        assert!(health < html.find("Open tickets").unwrap());
        assert!(html.find("has Administrator").unwrap() < html.find("Mod roles").unwrap(), "worst first");
        assert!(html.contains(r#"href="/permissions""#));
        assert!(html.contains("&lt;b&gt;x&lt;/b&gt;"));
        assert!(html.contains("62"), "hits summed");
        assert!(html.contains("You can't see this section"), "recent changes hidden");
        assert_eq!(html.matches("<i class=\"today\"").count(), 1);
    }
}
