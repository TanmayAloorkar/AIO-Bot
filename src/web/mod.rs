//! The staff web dashboard (spec 2026-12-11): an axum server inside the bot process.
// Handlers return a ready Response as their error (axum's rejection style); boxing it buys nothing.
#![allow(clippy::result_large_err)]
pub mod assets;
pub mod auth;
pub mod store;
pub mod html;
pub mod pages;

use crate::Data;
use axum::extract::Request;
use axum::http::{header, HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use poise::serenity_prelude as serenity;
use std::sync::Arc;

/// Dashboard settings from `.env`. No client secret or id: no dashboard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebConfig {
    /// Public base URL, no trailing slash.
    pub url: String,
    pub port: u16,
    pub client_id: String,
    pub client_secret: String,
    pub secure_cookie: bool,
}

impl WebConfig {
    pub fn from_env() -> Option<Self> {
        Self::from_vars(|k| std::env::var(k).ok())
    }

    pub fn from_vars(get: impl Fn(&str) -> Option<String>) -> Option<Self> {
        let set = |k: &str| get(k).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
        let client_id = set("DISCORD_CLIENT_ID")?;
        let client_secret = set("DISCORD_CLIENT_SECRET")?;
        let url = set("DASHBOARD_URL").unwrap_or_else(|| "http://localhost:8080".into()).trim_end_matches('/').to_string();
        let port = set("DASHBOARD_PORT").and_then(|p| p.parse().ok()).unwrap_or(8080);
        Some(Self { secure_cookie: url.starts_with("https://"), url, port, client_id, client_secret })
    }
}

/// The running bot, for pages that read Discord or act through the bot's cores.
#[derive(Clone)]
pub struct Bot {
    pub ctx: serenity::Context,
    pub data: Data,
    pub started: std::time::Instant,
    /// For gateway latency.
    pub shards: Option<Arc<serenity::ShardManager>>,
}

#[derive(Clone)]
pub struct WebState {
    pub cfg: Arc<WebConfig>,
    pub db: sqlx::PgPool,
    /// `None` only in tests that exercise routes needing no Discord.
    pub bot: Option<Bot>,
}

pub fn router(state: WebState) -> Router {
    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/login", get(auth::login))
        .route("/auth/start", get(auth::start))
        .route("/auth/callback", get(auth::callback))
        .route("/logout", post(auth::logout))
        .route("/logout/everywhere", post(auth::logout_everywhere))
        .route("/", get(pages::overview::get))
        .route("/changes", get(pages::changes::get))
        .route("/permissions", get(pages::permissions::get).post(pages::permissions::post))
        .route("/cases", get(pages::cases::get).post(pages::cases::post))
        .route("/safety", get(pages::safety::get).post(pages::safety::post))
        .route("/automod", get(pages::automod::get).post(pages::automod::post))
        .route("/protection", get(pages::protection::get).post(pages::protection::post))
        .route("/staff", get(pages::staff::get).post(pages::staff::post))
        .route("/members", get(pages::members::get).post(pages::members::post))
        .route("/roles", get(pages::roles::get).post(pages::roles::post))
        .route("/schedule", get(pages::schedule::get).post(pages::schedule::post))
        .route("/community", get(pages::community::get).post(pages::community::post))
        .route("/voice", get(pages::voice::get).post(pages::voice::post))
        .route("/engage", get(pages::engage::get).post(pages::engage::post))
        .route("/rewards", get(pages::rewards::get).post(pages::rewards::post))
        .route("/giveaways", get(pages::giveaways::get).post(pages::giveaways::post))
        .route("/alerts", get(pages::alerts::get).post(pages::alerts::post))
        .route("/fun", get(pages::fun::get).post(pages::fun::post))
        .route("/art", get(pages::art::get).post(pages::art::post))
        .route("/economy", get(pages::economy::get).post(pages::economy::post))
        .route("/access", get(pages::access::get).post(pages::access::post))
        .route("/access/signout-all", post(pages::access::sign_out_everyone))
        .route("/assets/app.css", get(|| async { ([(header::CONTENT_TYPE, "text/css; charset=utf-8"), (header::CACHE_CONTROL, "public, max-age=3600")], assets::CSS) }))
        .route("/assets/app.js", get(|| async { ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8"), (header::CACHE_CONTROL, "public, max-age=3600")], assets::JS) }))
        .fallback(not_found)
        .layer(middleware::from_fn(security_headers))
        .with_state(state)
}

async fn not_found() -> Response {
    (StatusCode::NOT_FOUND, Html(html::bare("Not found", "Page not found", r#"<p class="sub">There's nothing here. <a class="lav" href="/">Back to the overview</a>.</p>"#))).into_response()
}

async fn security_headers(req: Request, next: Next) -> Response {
    let mut r = next.run(req).await;
    let h = r.headers_mut();
    h.insert("x-frame-options", HeaderValue::from_static("DENY"));
    h.insert("x-content-type-options", HeaderValue::from_static("nosniff"));
    h.insert("referrer-policy", HeaderValue::from_static("same-origin"));
    h.insert(
        "content-security-policy",
        HeaderValue::from_static("default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline' https://fonts.googleapis.com; font-src https://fonts.gstatic.com; img-src 'self' https://cdn.discordapp.com data:; form-action 'self' https://discord.com; frame-ancestors 'none'"),
    );
    r
}

/// Binds the port and serves until the process ends. Errors are logged; the bot keeps running.
pub async fn serve(state: WebState) {
    let port = state.cfg.port;
    let url = state.cfg.url.clone();
    let listener = match tokio::net::TcpListener::bind(("0.0.0.0", port)).await {
        Ok(l) => l,
        Err(e) => return tracing::error!("dashboard: binding port {port} failed: {e}"),
    };
    tracing::info!("dashboard listening on {url}");
    if let Err(e) = axum::serve(listener, router(state)).await {
        tracing::error!("dashboard stopped: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |k| pairs.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string())
    }

    #[test]
    fn config_off_without_secret() {
        assert!(WebConfig::from_vars(vars(&[("DISCORD_CLIENT_ID", "1")])).is_none());
        assert!(WebConfig::from_vars(vars(&[("DISCORD_CLIENT_ID", "1"), ("DISCORD_CLIENT_SECRET", "")])).is_none());
        let c = WebConfig::from_vars(vars(&[("DISCORD_CLIENT_ID", "1"), ("DISCORD_CLIENT_SECRET", "s")])).unwrap();
        assert_eq!((c.url.as_str(), c.port, c.secure_cookie), ("http://localhost:8080", 8080, false));
    }

    #[test]
    fn secure_cookie_from_https_url() {
        let c = WebConfig::from_vars(vars(&[("DISCORD_CLIENT_ID", "1"), ("DISCORD_CLIENT_SECRET", "s"), ("DASHBOARD_URL", "https://dash.example/"), ("DASHBOARD_PORT", "9000")])).unwrap();
        assert_eq!((c.url.as_str(), c.port, c.secure_cookie), ("https://dash.example", 9000, true));
    }
}
