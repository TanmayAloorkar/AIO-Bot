//! The shared GET/POST flow of a tabbed settings page: gate, CSRF, conflict check, save, log, redirect.

use super::form::{active_tab, fingerprint, Tabs};
use super::{can_config, form_meta, guild_name, log_dashboard_change, notice, refusal, savebar, shell, Conflict, Names, HIDDEN};
use crate::invoker::Invoker;
use crate::web::auth::{server_error, Staff};
use crate::web::html::{esc, page, url_enc, NavItem};
use crate::web::WebState;
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Redirect, Response};
use std::collections::HashMap;
use std::future::Future;

pub type Fields = HashMap<String, String>;

/// One tab as rendered: its markup, a plain dump of the values it shows (fingerprinted for the conflict check),
/// and whether this member may save it.
pub struct View {
    pub html: String,
    pub shown: String,
    pub editable: bool,
}

pub trait TabbedPage {
    const PATH: &'static str;
    const TITLE: &'static str;
    const SUB: &'static str;
    const NAV: NavItem;
    /// Area name for the mod-actions log line.
    const AREA: &'static str;
    const TABS: &'static [(&'static str, &'static str)];

    /// Renders `tab`; `q` carries extra query keys a tab uses (the AutoMod rule, the DM kind).
    fn view(staff: &Staff, state: &WebState, tab: &'static str, q: &Fields) -> impl Future<Output = Result<View, crate::Error>> + Send;

    /// Applies the form through the bot's cores, pushing one line per change to `done` as it lands,
    /// so changes made before a refusal are still logged.
    fn save(staff: &Staff, state: &WebState, inv: &Invoker<'_>, tab: &'static str, q: &Fields, form: &Fields, done: &mut Vec<String>) -> impl Future<Output = Result<(), crate::Error>> + Send;
}

/// The page's own URL for `tab`, keeping the tab's extra query keys (not `saved`).
fn url<P: TabbedPage>(tab: &str, q: &Fields) -> String {
    let mut extra: Vec<_> = q.iter().filter(|(k, _)| !matches!(k.as_str(), "tab" | "saved")).collect();
    extra.sort();
    let extra: String = extra.iter().map(|(k, v)| format!("&{}={}", url_enc(k), url_enc(v))).collect();
    format!("{}?tab={tab}{extra}", P::PATH)
}

async fn render<P: TabbedPage>(staff: &Staff, state: &WebState, tab: &'static str, q: &Fields, saved: Option<&str>, err: Option<&str>) -> Result<String, crate::Error> {
    let head = format!(r#"<div class="title"><div><h1>{}</h1><p class="sub">{}</p></div></div>"#, esc(P::TITLE), P::SUB);
    if !can_config(staff) {
        return Ok(format!(r#"{head}<div class="card">{HIDDEN}</div>"#));
    }
    let v = P::view(staff, state, tab, q).await?;
    let tabs = Tabs { path: P::PATH, tabs: P::TABS, active: tab }.html();
    let bar = if v.editable { savebar(P::TITLE) } else { String::new() };
    Ok(format!(
        r#"{head}{tabs}{}<form method="post" action="{}" data-savebar>{}<input type="hidden" name="fp" value="{}"><div class="card">{}</div>{bar}</form>"#,
        notice(saved, err),
        esc(&url::<P>(tab, q)),
        form_meta(&staff.session.csrf, &[]),
        fingerprint(&v.shown),
        v.html
    ))
}

async fn respond<P: TabbedPage>(staff: &Staff, state: &WebState, tab: &'static str, q: &Fields, status: StatusCode, saved: Option<&str>, err: Option<&str>) -> Response {
    match render::<P>(staff, state, tab, q, saved, err).await {
        Ok(body) => {
            let guild = guild_name(staff);
            (status, Html(page(&shell(staff, P::TITLE, P::NAV, &guild), &body))).into_response()
        }
        Err(e) => server_error(e),
    }
}

pub async fn get<P: TabbedPage>(staff: &Staff, state: &WebState, q: &Fields) -> Response {
    let tab = active_tab(P::TABS, q.get("tab").map(String::as_str));
    let saved = q.contains_key("saved").then_some("Saved. Changes apply in Discord right away and are in the change log.");
    respond::<P>(staff, state, tab, q, StatusCode::OK, saved, None).await
}

pub async fn post<P: TabbedPage>(staff: &Staff, state: &WebState, q: &Fields, form: &Fields) -> Response {
    if let Err(r) = staff.csrf(form) {
        return r;
    }
    let tab = active_tab(P::TABS, q.get("tab").map(String::as_str));
    if !can_config(staff) {
        return respond::<P>(staff, state, tab, q, StatusCode::FORBIDDEN, None, Some("You need Manage Server to change these settings.")).await;
    }
    let current = match P::view(staff, state, tab, q).await {
        Ok(v) => v,
        Err(e) => return server_error(e),
    };
    if !current.editable {
        return respond::<P>(staff, state, tab, q, StatusCode::FORBIDDEN, None, Some("Only the server owner can change this section.")).await;
    }
    if form.get("fp").map(String::as_str) != Some(fingerprint(&current.shown).as_str()) {
        let msg = Conflict { user: None, at: None }.message(&Names::default());
        return respond::<P>(staff, state, tab, q, StatusCode::CONFLICT, None, Some(&msg)).await;
    }
    let inv = Invoker::from_dashboard(&staff.bot.ctx, &staff.bot.data, staff.bot.data.home_guild, &staff.member.user);
    let mut done = vec![];
    let res = P::save(staff, state, &inv, tab, q, form, &mut done).await;
    log_dashboard_change(staff, &format!("{} // {}", P::AREA, P::TABS.iter().find(|t| t.0 == tab).map_or(tab, |t| t.1)), &done).await;
    match res {
        Ok(()) => Redirect::to(&format!("{}&saved=1", url::<P>(tab, q))).into_response(),
        Err(e) => {
            let mut msg = refusal(&e);
            if !done.is_empty() {
                msg.push_str(&format!(" These changes were saved before that: {}.", done.join("; ")));
            }
            respond::<P>(staff, state, tab, q, StatusCode::BAD_REQUEST, None, Some(&msg)).await
        }
    }
}
