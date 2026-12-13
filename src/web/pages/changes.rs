//! Change log (spec §6.4): 50 rows a page, newest first, with filters.
use super::{can_config, guild_name, resolve, shell, when, Names, HIDDEN};
use crate::changes::{list, Change, ChangeFilter};
use crate::web::auth::{server_error, Staff};
use crate::web::html::{esc, page, url_enc, NavItem};
use crate::web::WebState;
use axum::extract::{Query, State};
use axum::response::{Html, IntoResponse, Response};
use chrono::{DateTime, Utc};
use std::collections::HashMap;

const PAGE: usize = 50;

/// One page, newest first, and the id to continue from when there is more.
pub async fn page_data(db: &sqlx::PgPool, guild: i64, f: &ChangeFilter, before: Option<i64>) -> sqlx::Result<(Vec<Change>, Option<i64>)> {
    let mut rows = list(db, guild, f, before, PAGE as i64 + 1).await?;
    let more = rows.len() > PAGE;
    rows.truncate(PAGE);
    let next = if more { rows.last().map(|r| r.id) } else { None };
    Ok((rows, next))
}

fn select(name: &str, label: &str, current: Option<&str>, options: &[(String, String)]) -> String {
    let opts: String = options
        .iter()
        .map(|(v, l)| format!(r#"<option value="{}"{}>{}</option>"#, esc(v), if current == Some(v.as_str()) { " selected" } else { "" }, esc(l)))
        .collect();
    format!(r#"<div><label class="f" for="f-{name}">{label}</label><select class="in" id="f-{name}" name="{name}"><option value="">Everyone / everything</option>{opts}</select></div>"#)
}

fn query(f: &ChangeFilter) -> String {
    let mut q = vec![];
    if let Some(u) = f.user {
        q.push(format!("user={u}"));
    }
    if let Some(a) = &f.area {
        q.push(format!("area={}", url_enc(a)));
    }
    if let Some(s) = &f.source {
        q.push(format!("source={}", url_enc(s)));
    }
    q.join("&")
}

pub fn render(rows: &[Change], next: Option<i64>, f: &ChangeFilter, areas: &[String], people: &[(i64, String)], n: &Names, now: DateTime<Utc>) -> String {
    let user_opts: Vec<(String, String)> = people.iter().map(|(id, name)| (id.to_string(), name.clone())).collect();
    let area_opts: Vec<(String, String)> = areas.iter().map(|a| (a.clone(), a.clone())).collect();
    let source_opts: Vec<(String, String)> = ["dashboard", "panel", "/config"].iter().map(|s| (s.to_string(), s.to_string())).collect();
    let uid = f.user.map(|u| u.to_string());
    let filters = format!(
        r#"<form class="filters" method="get" action="/changes">{}{}{}<button class="btn" type="submit">Filter</button><a class="btn ghost" href="/changes" style="display:inline-grid;place-items:center;text-decoration:none">Clear</a></form>"#,
        select("user", "Who", uid.as_deref(), &user_opts),
        select("area", "Area", f.area.as_deref(), &area_opts),
        select("source", "From", f.source.as_deref(), &source_opts)
    );
    let body = if rows.is_empty() {
        r#"<p class="empty">No changes yet.</p>"#.to_string()
    } else {
        let trs: String = rows
            .iter()
            .map(|c| {
                let src = if c.source == "dashboard" { "src web" } else { "src" };
                format!(
                    r#"<tr><td>{}</td><td>{}</td><td>{} // {}</td><td><span class="was">{}</span> <span class="now">{}</span></td><td><span class="{src}">{}</span></td></tr>"#,
                    when(c.at, now),
                    esc(&n.user(c.user_id)),
                    esc(&c.area),
                    esc(&c.key),
                    resolve(&c.old, n),
                    resolve(&c.new, n),
                    esc(&c.source)
                )
            })
            .collect();
        format!(r#"<table class="log num"><thead><tr><th>When (UTC)</th><th>Who</th><th>Setting</th><th>Change</th><th>From</th></tr></thead><tbody>{trs}</tbody></table>"#)
    };
    let more = match next {
        Some(id) => {
            let q = query(f);
            let sep = if q.is_empty() { "" } else { "&" };
            format!(r#"<div style="margin-top:14px;font-size:12px"><a class="lav" href="/changes?{q}{sep}before={id}">Load more</a></div>"#)
        }
        None => String::new(),
    };
    format!(r#"<div class="title"><div><h1>Change log</h1><p class="sub">Every settings change, from the dashboard, the panel or /config. Kept 180 days.</p></div></div>{filters}<div class="card">{body}{more}</div>"#)
}

pub async fn get(staff: Staff, State(state): State<WebState>, Query(q): Query<HashMap<String, String>>) -> Response {
    let guild = guild_name(&staff);
    let sh = shell(&staff, "Change log", NavItem::ChangeLog, &guild);
    if !can_config(&staff) {
        return Html(page(&sh, &format!(r#"<div class="title"><div><h1>Change log</h1></div></div><div class="card">{HIDDEN}</div>"#))).into_response();
    }
    let gid = staff.bot.data.home_guild.get() as i64;
    let val = |k: &str| q.get(k).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    let f = ChangeFilter { user: val("user").and_then(|u| u.parse().ok()), area: val("area"), source: val("source") };
    let before = val("before").and_then(|b| b.parse().ok());
    let data = async {
        let (rows, next) = page_data(&state.db, gid, &f, before).await?;
        let areas = crate::changes::distinct_areas(&state.db, gid).await?;
        let users = crate::changes::distinct_users(&state.db, gid).await?;
        Ok::<_, sqlx::Error>((rows, next, areas, users))
    };
    match data.await {
        Ok((rows, next, areas, users)) => {
            let names = Names::of(&staff);
            let mut people: Vec<(i64, String)> = users.into_iter().map(|u| (u, names.user(u))).collect();
            people.sort_by_key(|p| p.1.to_lowercase());
            Html(page(&sh, &render(&rows, next, &f, &areas, &people, &names, chrono::Utc::now()))).into_response()
        }
        Err(e) => server_error(e),
    }
}
