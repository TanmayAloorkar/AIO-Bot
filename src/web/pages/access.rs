//! Dashboard access (spec §6.2): dashboard roles, recent sign-ins, sign out everyone.
use super::permissions::{pickable_roles, role_picker};
use super::{can_config, check_versions, form_meta, guild_name, ids_with_prefix, log_dashboard_change, notice, shell, version, when, Names};
use crate::changes::SettingsTable;
use crate::web::auth::{server_error, Staff};
use crate::web::html::{esc, page, NavItem};
use crate::web::{store, WebState};
use axum::extract::{Query, State};
use axum::http::{header, StatusCode};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::Form;
use std::collections::HashMap;

async fn body(staff: &Staff, state: &WebState, saved: Option<&str>, err: Option<&str>) -> Result<String, sqlx::Error> {
    let gid = staff.bot.data.home_guild.get() as i64;
    let config = can_config(staff);
    let (roles, at) = store::get_roles(&state.db, gid).await?;
    let names = Names::of(staff);
    let roles_html = if config {
        format!(
            r#"<form method="post" action="/access" data-savebar>{}<span class="f">Roles</span>{}{}</form>"#,
            form_meta(&staff.session.csrf, &[("v_roles", at.timestamp_micros())]),
            role_picker("dr:", &pickable_roles(staff), &roles, true),
            super::savebar("dashboard access")
        )
    } else {
        let list = if roles.is_empty() { "none".to_string() } else { roles.iter().map(|r| esc(&names.role(*r))).collect::<Vec<_>>().join(", ") };
        format!(r#"<p>{list}</p><p class="empty">Only the owner and members with Manage Server can change this.</p>"#)
    };
    let now = chrono::Utc::now();
    let seen = store::recent_sign_ins(&state.db, gid, 25).await?;
    let rows: String = seen.iter().map(|(u, t)| format!("<tr><td>{}</td><td>{}</td></tr>", esc(&names.user(*u)), when(*t, now))).collect();
    let table = if rows.is_empty() { r#"<p class="empty">Nobody is signed in.</p>"#.to_string() } else { format!(r#"<table class="log num"><thead><tr><th>Who</th><th>Last seen (UTC)</th></tr></thead><tbody>{rows}</tbody></table>"#) };
    let csrf = esc(&staff.session.csrf);
    let everyone = if config {
        format!(r#"<form class="inline" method="post" action="/access/signout-all"><input type="hidden" name="csrf" value="{csrf}"><button class="btn" type="submit">Sign out everyone</button></form>"#)
    } else {
        String::new()
    };
    Ok(format!(
        r#"<div class="title"><div><h1>Dashboard access</h1><p class="sub">Who can open this dashboard. The owner and Administrators always can, so nobody locks the server out.</p></div></div>{}<div class="grid"><div class="card"><div class="row"><div><h3>Dashboard roles</h3><p>Members with any of these roles can sign in. They still see each page only as far as their Discord permissions allow.</p></div><div>{roles_html}</div></div></div><div class="card"><h2>Signed in recently</h2>{table}<div style="display:flex;gap:8px;margin-top:14px">{everyone}<form class="inline" method="post" action="/logout/everywhere"><input type="hidden" name="csrf" value="{csrf}"><button class="btn ghost" type="submit">Sign out all my devices</button></form></div></div></div>"#,
        notice(saved, err)
    ))
}

async fn respond(staff: &Staff, state: &WebState, status: StatusCode, saved: Option<&str>, err: Option<&str>) -> Response {
    match body(staff, state, saved, err).await {
        Ok(b) => {
            let guild = guild_name(staff);
            (status, Html(page(&shell(staff, "Dashboard access", NavItem::Access, &guild), &b))).into_response()
        }
        Err(e) => server_error(e),
    }
}

pub async fn get(staff: Staff, State(state): State<WebState>, Query(q): Query<HashMap<String, String>>) -> Response {
    respond(&staff, &state, StatusCode::OK, q.contains_key("saved").then_some("Saved."), None).await
}

pub async fn post(staff: Staff, State(state): State<WebState>, Form(form): Form<HashMap<String, String>>) -> Response {
    if let Err(r) = staff.csrf(&form) {
        return r;
    }
    if !can_config(&staff) {
        return respond(&staff, &state, StatusCode::FORBIDDEN, None, Some("You need Manage Server to use /config.")).await;
    }
    let gid = staff.bot.data.home_guild.get() as i64;
    match check_versions(&state.db, gid, &[(SettingsTable::DashboardRoles, version(&form, "v_roles"))], &["Dashboard access"]).await {
        Ok(None) => {}
        Ok(Some(c)) => return respond(&staff, &state, StatusCode::CONFLICT, None, Some(&c.message(&Names::of(&staff)))).await,
        Err(e) => return server_error(e),
    }
    let roles = ids_with_prefix(&form, "dr:");
    let by = crate::changes::ChangeBy { user: staff.member.user.id.get() as i64, source: crate::changes::Source::Dashboard };
    let (old, _) = match store::get_roles(&state.db, gid).await {
        Ok(r) => r,
        Err(e) => return server_error(e),
    };
    if let Err(e) = store::set_roles(&state.db, gid, &roles, &by).await {
        return server_error(e);
    }
    if old != roles {
        let names = Names::of(&staff);
        let list = if roles.is_empty() { "none".into() } else { roles.iter().map(|r| names.role(*r)).collect::<Vec<_>>().join(", ") };
        log_dashboard_change(&staff, "Dashboard access", &[format!("Dashboard roles: {list}")]).await;
    }
    Redirect::to("/access?saved=1").into_response()
}

pub async fn sign_out_everyone(staff: Staff, State(state): State<WebState>, Form(form): Form<HashMap<String, String>>) -> Response {
    if let Err(r) = staff.csrf(&form) {
        return r;
    }
    if !can_config(&staff) {
        return respond(&staff, &state, StatusCode::FORBIDDEN, None, Some("You need Manage Server to use /config.")).await;
    }
    if let Err(e) = store::end_everyone(&state.db, staff.bot.data.home_guild.get() as i64).await {
        return server_error(e);
    }
    log_dashboard_change(&staff, "Dashboard access", &["Signed everyone out".to_string()]).await;
    let clear = format!("{}=; HttpOnly; SameSite=Lax; Path=/; Max-Age=0{}", crate::web::auth::COOKIE, if state.cfg.secure_cookie { "; Secure" } else { "" });
    ([(header::SET_COOKIE, clear)], Redirect::to("/login")).into_response()
}
