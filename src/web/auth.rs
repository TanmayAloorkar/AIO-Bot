//! Sign-in with Discord, the session cookie, the per-request access check and CSRF.
use super::html::{bare, esc, url_enc};
use super::store::{self, Session};
use super::{Bot, WebState};
use crate::moderation::perms::{is_absent, member_facts, MemberFacts};
use axum::extract::{FromRequestParts, Query, State};
use axum::http::request::Parts;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::Form;
use poise::serenity_prelude::{self as serenity, Permissions, UserId};
use std::collections::HashMap;

pub const COOKIE: &str = "ellyith_session";
/// Holds the OAuth `state` this browser started with, so a callback link from someone else is refused.
const STATE_COOKIE: &str = "ellyith_oauth";

fn state_cookie(value: &str, max_age: u32, secure: bool) -> String {
    format!("{STATE_COOKIE}={value}; HttpOnly; SameSite=Lax; Path=/auth; Max-Age={max_age}{}", if secure { "; Secure" } else { "" })
}

/// Owner, Administrator, or one of the dashboard roles (spec §6.1). Mod roles alone are not enough.
pub fn may_enter(f: &MemberFacts, dashboard_roles: &[i64]) -> bool {
    f.is_owner || f.permissions.contains(Permissions::ADMINISTRATOR) || f.role_ids.iter().any(|r| dashboard_roles.contains(&(*r as i64)))
}

/// Every POST carries the session's token. Compared in constant time.
pub fn check_csrf(s: &Session, token: &str) -> Result<(), StatusCode> {
    let (a, b) = (s.csrf.as_bytes(), token.as_bytes());
    let same = a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0;
    if same { Ok(()) } else { Err(StatusCode::FORBIDDEN) }
}

pub fn cookie_value<'a>(header: &'a str, name: &str) -> Option<&'a str> {
    header.split(';').map(str::trim).find_map(|kv| kv.strip_prefix(name)?.strip_prefix('='))
}

/// The browser keeps the cookie 30 days; the server's 7-day renewing expiry is the real limit.
pub fn session_cookie(id: &str, secure: bool) -> String {
    format!("{COOKIE}={id}; HttpOnly; SameSite=Lax; Path=/; Max-Age=2592000{}", if secure { "; Secure" } else { "" })
}

fn clear_cookie(secure: bool) -> String {
    format!("{COOKIE}=; HttpOnly; SameSite=Lax; Path=/; Max-Age=0{}", if secure { "; Secure" } else { "" })
}

fn session_id(headers: &HeaderMap) -> Option<String> {
    headers.get_all(header::COOKIE).iter().filter_map(|v| v.to_str().ok()).find_map(|h| cookie_value(h, COOKIE).map(str::to_string))
}

pub fn page_response(status: StatusCode, heading: &str, text: &str, extra: &str) -> Response {
    let body = format!(r#"<p class="sub">{}</p>{extra}"#, esc(text));
    (status, Html(bare(heading, heading, &body))).into_response()
}

fn sign_out_form(csrf: &str) -> String {
    format!(r#"<form method="post" action="/logout"><input type="hidden" name="csrf" value="{}"><button class="discord" type="submit">Sign out</button></form>"#, esc(csrf))
}

fn unavailable() -> Response {
    page_response(StatusCode::SERVICE_UNAVAILABLE, "Bot is starting", "The bot isn't connected to Discord yet. Try again in a minute.", "")
}

pub fn server_error(e: impl std::fmt::Display) -> Response {
    tracing::error!("dashboard: {e}");
    page_response(StatusCode::INTERNAL_SERVER_ERROR, "Something went wrong", "That didn't work. Try again; if it keeps failing, check the bot's logs.", "")
}

/// Whether `user` may enter now, re-read from Discord: `None` when they are not in the server.
async fn access(bot: &Bot, db: &sqlx::PgPool, user: UserId) -> Result<Option<(serenity::Member, MemberFacts, bool)>, Response> {
    let g = bot.data.home_guild;
    let member = match g.member(&bot.ctx, user).await {
        Ok(m) => m,
        Err(e) if is_absent(&e) => return Ok(None),
        Err(e) => return Err(server_error(e)),
    };
    let facts = member_facts(&bot.ctx, g, &member).await.map_err(server_error)?;
    let (roles, _) = store::get_roles(db, g.get() as i64).await.map_err(server_error)?;
    let ok = may_enter(&facts, &roles);
    Ok(Some((member, facts, ok)))
}

/// A signed-in member who may use the dashboard, checked again on every request (Review Focus 1).
pub struct Staff {
    pub session: Session,
    pub member: serenity::Member,
    pub facts: MemberFacts,
    pub bot: Bot,
}

impl Staff {
    pub fn role_label(&self) -> &'static str {
        if self.facts.is_owner {
            "owner"
        } else if self.facts.permissions.contains(Permissions::ADMINISTRATOR) {
            "administrator"
        } else {
            "staff"
        }
    }

    pub fn csrf(&self, form: &HashMap<String, String>) -> Result<(), Response> {
        check_csrf(&self.session, form.get("csrf").map_or("", String::as_str))
            .map_err(|s| page_response(s, "Request refused", "That form was out of date. Go back, reload the page and try again.", ""))
    }
}

impl FromRequestParts<WebState> for Staff {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, state: &WebState) -> Result<Self, Response> {
        let to_login = || Redirect::to("/login").into_response();
        let Some(id) = session_id(&parts.headers) else { return Err(to_login()) };
        let Some(session) = store::session(&state.db, &id).await.map_err(server_error)? else { return Err(to_login()) };
        let Some(bot) = state.bot.clone() else { return Err(unavailable()) };
        if session.guild_id != bot.data.home_guild.get() as i64 {
            store::end_session(&state.db, &session.id).await.map_err(server_error)?;
            return Err(to_login());
        }
        match access(&bot, &state.db, UserId::new(session.user_id as u64)).await? {
            Some((member, facts, true)) => Ok(Staff { session, member, facts, bot }),
            Some((_, _, false)) => Err(page_response(
                StatusCode::FORBIDDEN,
                "No dashboard access",
                "Your roles don't include dashboard access any more. Ask an administrator if you think that's wrong.",
                &sign_out_form(&session.csrf),
            )),
            None => {
                store::end_session(&state.db, &session.id).await.map_err(server_error)?;
                Err(page_response(StatusCode::FORBIDDEN, "Not in the server", "You're no longer a member of the server, so you've been signed out.", ""))
            }
        }
    }
}

pub async fn login(State(state): State<WebState>, headers: HeaderMap) -> Response {
    if let Some(id) = session_id(&headers) {
        if matches!(store::session(&state.db, &id).await, Ok(Some(_))) {
            return Redirect::to("/").into_response();
        }
    }
    let body = r#"<p class="sub">Only staff with a dashboard role can get in. You'll see only what your roles allow.</p><a class="discord" href="/auth/start" style="display:grid;place-items:center;text-decoration:none">Continue with Discord</a><ul><li><span class="lav">//</span> Asks Discord for your name only</li><li><span class="lav">//</span> Never sees your password</li><li><span class="lav">//</span> Every change you make is logged with your name</li></ul>"#;
    Html(bare("Sign in", "Sign in with Discord", body)).into_response()
}


fn redirect_uri(state: &WebState) -> String {
    format!("{}/auth/callback", state.cfg.url)
}

pub async fn start(State(state): State<WebState>) -> Response {
    let s = match store::new_state(&state.db).await {
        Ok(s) => s,
        Err(e) => return server_error(e),
    };
    let url = format!(
        "https://discord.com/oauth2/authorize?response_type=code&client_id={}&scope=identify&state={}&redirect_uri={}&prompt=none",
        url_enc(&state.cfg.client_id),
        url_enc(&s),
        url_enc(&redirect_uri(&state))
    );
    ([(header::SET_COOKIE, state_cookie(&s, 600, state.cfg.secure_cookie))], Redirect::to(&url)).into_response()
}

fn refused_sign_in() -> Response {
    page_response(StatusCode::FORBIDDEN, "Sign-in didn't work", "That sign-in link expired or was already used.", r#"<p><a class="lav" href="/login">Try again</a></p>"#)
}

/// Exchanges the code for a token (never stored or logged) and returns the Discord user id.
async fn discord_user(state: &WebState, code: &str) -> Result<u64, String> {
    let http = reqwest::Client::new();
    let tok = http
        .post("https://discord.com/api/v10/oauth2/token")
        .basic_auth(&state.cfg.client_id, Some(&state.cfg.client_secret))
        .form(&[("grant_type", "authorization_code"), ("code", code), ("redirect_uri", &redirect_uri(state))])
        .send()
        .await
        .map_err(|e| format!("token request failed: {e}"))?;
    if !tok.status().is_success() {
        return Err(format!("token request refused: {}", tok.status()));
    }
    let tok: serde_json::Value = serde_json::from_str(&tok.text().await.map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let access = tok["access_token"].as_str().ok_or("no access_token in Discord's reply")?;
    let me = http.get("https://discord.com/api/v10/users/@me").bearer_auth(access).send().await.map_err(|e| format!("users/@me failed: {e}"))?;
    if !me.status().is_success() {
        return Err(format!("users/@me refused: {}", me.status()));
    }
    let me: serde_json::Value = serde_json::from_str(&me.text().await.map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    me["id"].as_str().and_then(|i| i.parse().ok()).ok_or_else(|| "no user id in Discord's reply".into())
}

pub async fn callback(State(state): State<WebState>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Response {
    let mut r = callback_inner(&state, &headers, &q).await;
    if let Ok(v) = state_cookie("", 0, state.cfg.secure_cookie).parse() {
        r.headers_mut().append(header::SET_COOKIE, v);
    }
    r
}

async fn callback_inner(state: &WebState, headers: &HeaderMap, q: &HashMap<String, String>) -> Response {
    let state = state.clone();
    // The state must be the one this browser started with, and is used up before anything else,
    // so a forged or forwarded callback does nothing.
    let Some(s) = q.get("state") else { return refused_sign_in() };
    let mine = headers.get_all(header::COOKIE).iter().filter_map(|v| v.to_str().ok()).find_map(|h| cookie_value(h, STATE_COOKIE));
    if mine != Some(s.as_str()) {
        return refused_sign_in();
    }
    match store::take_state(&state.db, s).await {
        Ok(true) => {}
        Ok(false) => return refused_sign_in(),
        Err(e) => return server_error(e),
    }
    let Some(code) = q.get("code") else {
        return page_response(StatusCode::FORBIDDEN, "Sign-in cancelled", "Discord didn't sign you in.", r#"<p><a class="lav" href="/login">Try again</a></p>"#);
    };
    let Some(bot) = state.bot.clone() else { return unavailable() };
    let user = match discord_user(&state, code).await {
        Ok(u) => u,
        Err(e) => {
            tracing::warn!("dashboard sign-in: {e}");
            return page_response(StatusCode::BAD_GATEWAY, "Sign-in didn't work", "Discord didn't confirm who you are. Try again.", r#"<p><a class="lav" href="/login">Try again</a></p>"#);
        }
    };
    match access(&bot, &state.db, UserId::new(user)).await {
        Err(r) => r,
        Ok(None) => page_response(StatusCode::FORBIDDEN, "Not in the server", "You need to be a member of the server to use its dashboard.", ""),
        Ok(Some((_, _, false))) => page_response(StatusCode::FORBIDDEN, "No dashboard access", "Your roles don't include dashboard access. Ask an administrator to add one of your roles.", ""),
        Ok(Some((_, _, true))) => match store::create_session(&state.db, bot.data.home_guild.get() as i64, user as i64).await {
            Ok(sess) => ([(header::SET_COOKIE, session_cookie(&sess.id, state.cfg.secure_cookie))], Redirect::to("/")).into_response(),
            Err(e) => server_error(e),
        },
    }
}

/// Sign-out needs only a session (not access), so someone who lost access can still sign out.
async fn sign_out(state: &WebState, headers: &HeaderMap, form: &HashMap<String, String>, everywhere: bool) -> Response {
    let clear = [(header::SET_COOKIE, clear_cookie(state.cfg.secure_cookie))];
    let Some(id) = session_id(headers) else { return (clear, Redirect::to("/login")).into_response() };
    let sess = match store::session(&state.db, &id).await {
        Ok(Some(s)) => s,
        Ok(None) => return (clear, Redirect::to("/login")).into_response(),
        Err(e) => return server_error(e),
    };
    if check_csrf(&sess, form.get("csrf").map_or("", String::as_str)).is_err() {
        return page_response(StatusCode::FORBIDDEN, "Request refused", "That form was out of date. Reload the page and try again.", "");
    }
    let done = if everywhere { store::end_all(&state.db, sess.guild_id, sess.user_id).await } else { store::end_session(&state.db, &sess.id).await };
    match done {
        Ok(()) => (clear, Redirect::to("/login")).into_response(),
        Err(e) => server_error(e),
    }
}

pub async fn logout(State(state): State<WebState>, headers: HeaderMap, Form(form): Form<HashMap<String, String>>) -> Response {
    sign_out(&state, &headers, &form, false).await
}

pub async fn logout_everywhere(State(state): State<WebState>, headers: HeaderMap, Form(form): Form<HashMap<String, String>>) -> Response {
    sign_out(&state, &headers, &form, true).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use poise::serenity_prelude::Permissions;

    fn f(owner: bool, perms: Permissions, roles: Vec<u64>) -> MemberFacts {
        MemberFacts { user_id: 1, is_owner: owner, permissions: perms, role_ids: roles, top_role_position: 1 }
    }

    #[test]
    fn may_enter_rules() {
        assert!(may_enter(&f(true, Permissions::empty(), vec![]), &[]));
        assert!(may_enter(&f(false, Permissions::ADMINISTRATOR, vec![]), &[]));
        assert!(may_enter(&f(false, Permissions::empty(), vec![7]), &[7]));
        assert!(!may_enter(&f(false, Permissions::MANAGE_GUILD, vec![3]), &[7]), "a mod role or Manage Server alone is not enough");
    }

    #[test]
    fn csrf_mismatch_is_403() {
        let s = Session { id: "a".into(), guild_id: 1, user_id: 2, csrf: "good".into(), expires_at: chrono::Utc::now() };
        assert_eq!(check_csrf(&s, "good"), Ok(()));
        assert_eq!(check_csrf(&s, "bad"), Err(StatusCode::FORBIDDEN));
        assert_eq!(check_csrf(&s, ""), Err(StatusCode::FORBIDDEN));
    }

    #[test]
    fn cookie_value_found_among_others() {
        assert_eq!(cookie_value("a=1; ellyith_session=abc; b=2", COOKIE), Some("abc"));
        assert_eq!(cookie_value("ellyith_sessionx=abc", COOKIE), None);
    }

    #[test]
    fn set_cookie_flags() {
        let c = session_cookie("id1", true);
        assert!(c.starts_with("ellyith_session=id1; "));
        for flag in ["HttpOnly", "SameSite=Lax", "Path=/", "Secure"] {
            assert!(c.contains(flag), "{flag} in {c}");
        }
        assert!(!session_cookie("id1", false).contains("Secure"));
    }
}
