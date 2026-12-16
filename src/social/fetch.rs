//! Getting things from the web: guarded page fetches, feed parsing and the Twitch API.
//!
//! Staff type the feed links, so every fetch refuses private addresses, pins the checked address for the request,
//! follows redirects by hand (each one checked again), and caps time and size.

use super::logic::{self, Item, Platform};
use regex::Regex;
use serde::Deserialize;
use std::net::SocketAddr;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(10);
const MAX_BYTES: usize = 2 * 1024 * 1024;
const MAX_REDIRECTS: usize = 3;
const AGENT: &str = "EllyithBot/0.1 (social alerts)";

/// A page or feed body, with the guards above.
pub async fn get(url: &str) -> Result<Vec<u8>, String> {
    let mut url = logic::safe_url(url).map_err(|e| e.0)?;
    for _ in 0..=MAX_REDIRECTS {
        let host = url.host_str().ok_or("That link has no host.")?.to_string();
        let port = url.port_or_known_default().unwrap_or(443);
        let mut builder = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).timeout(TIMEOUT).user_agent(AGENT);
        if url.domain().is_some() {
            let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), port)).await.map_err(|_| "I couldn't find that website.".to_string())?.collect();
            if addrs.is_empty() || addrs.iter().any(|a| logic::private(a.ip())) {
                return Err("That link points at a private or local address.".into());
            }
            builder = builder.resolve(&host, addrs[0]);
        }
        let client = builder.build().map_err(|_| "I couldn't start the request.".to_string())?;
        let mut resp = client.get(url.clone()).send().await.map_err(|e| if e.is_timeout() { "The site took too long to answer.".to_string() } else { "I couldn't reach the site.".to_string() })?;
        if resp.status().is_redirection() {
            let next = resp.headers().get(reqwest::header::LOCATION).and_then(|v| v.to_str().ok()).ok_or("The site redirected me nowhere.")?;
            url = logic::safe_url(url.join(next).map_err(|_| "The site sent a bad redirect.")?.as_str()).map_err(|e| e.0)?;
            continue;
        }
        if !resp.status().is_success() {
            return Err(format!("The site answered HTTP {}.", resp.status().as_u16()));
        }
        let mut body: Vec<u8> = vec![];
        while let Some(chunk) = resp.chunk().await.map_err(|_| "The download broke off.".to_string())? {
            body.extend_from_slice(&chunk);
            if body.len() > MAX_BYTES {
                return Err("The page is too big (over 2 MB).".into());
            }
        }
        return Ok(body);
    }
    Err("Too many redirects.".into())
}

// ---- Feeds ----

/// The latest items of an RSS, Atom or JSON feed, newest first as the feed lists them.
pub fn parse_feed(bytes: &[u8], platform: Platform) -> Result<Vec<Item>, String> {
    let feed = feed_rs::parser::parse(bytes).map_err(|_| "That isn't a feed I can read.".to_string())?;
    let feed_author = feed.title.as_ref().map(|t| t.content.clone()).unwrap_or_default();
    Ok(feed
        .entries
        .into_iter()
        .take(25)
        .map(|e| {
            let link = e.links.first().map(|l| l.href.clone()).unwrap_or_default();
            let summary = e.summary.as_ref().map(|t| t.content.clone()).or_else(|| e.content.as_ref().and_then(|c| c.body.clone())).map(|s| logic::plain(&s)).unwrap_or_default();
            let image = e.media.iter().flat_map(|m| m.thumbnails.iter()).map(|t| t.image.uri.clone()).next();
            let kind = match platform {
                Platform::YouTube if link.contains("/shorts/") => "short",
                Platform::YouTube => "video",
                _ => "post",
            };
            Item {
                key: if e.id.is_empty() { link.clone() } else { e.id.clone() },
                title: e.title.map(|t| logic::plain(&t.content)).filter(|t| !t.is_empty()).unwrap_or_else(|| if summary.is_empty() { "New post".into() } else { summary.chars().take(100).collect() }),
                link,
                summary,
                author: e.authors.first().map(|a| a.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| feed_author.clone()),
                image,
                kind: kind.into(),
            }
        })
        .filter(|i| !i.key.is_empty())
        .collect())
}

/// A website's current state: a hash of its visible text and its title.
pub fn page_state(bytes: &[u8]) -> (String, String) {
    let (text, title) = logic::page_text(&String::from_utf8_lossy(bytes));
    (logic::hash(&text), title)
}

static YT_CHANNEL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?:"externalId":"|channel_id=|"channelId":")(UC[0-9A-Za-z_-]{22})"#).expect("valid regex"));

/// A YouTube @handle's channel ID, read from its page.
pub async fn resolve_youtube(handle: &str) -> Result<String, String> {
    let body = get(&format!("https://www.youtube.com/@{handle}")).await.map_err(|_| "I couldn't find that YouTube channel. Paste its channel link or ID (starting with UC) instead.".to_string())?;
    let html = String::from_utf8_lossy(&body);
    YT_CHANNEL.captures(&html).map(|c| c[1].to_string()).ok_or_else(|| "I couldn't read that channel's ID. Paste its channel link or ID (starting with UC) instead.".to_string())
}

// ---- Twitch ----

#[derive(Deserialize)]
struct Token {
    access_token: String,
    expires_in: u64,
}

static TOKEN: tokio::sync::Mutex<Option<(String, Instant)>> = tokio::sync::Mutex::const_new(None);

fn keys() -> Option<(String, String)> {
    let get = |k: &str| std::env::var(k).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    Some((get("TWITCH_CLIENT_ID")?, get("TWITCH_CLIENT_SECRET")?))
}

pub fn twitch_ready() -> bool {
    keys().is_some()
}

pub const TWITCH_MISSING: &str = "Twitch isn't set up: the bot owner needs to add TWITCH_CLIENT_ID and TWITCH_CLIENT_SECRET to the bot's environment.";

fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder().timeout(TIMEOUT).user_agent(AGENT).build().map_err(|_| "I couldn't start the request.".to_string())
}

/// An app token, kept until a minute before it expires.
async fn token() -> Result<(String, String), String> {
    let (id, secret) = keys().ok_or(TWITCH_MISSING)?;
    let mut t = TOKEN.lock().await;
    if let Some((tok, until)) = t.as_ref() {
        if Instant::now() < *until {
            return Ok((id, tok.clone()));
        }
    }
    let r = client()?.post("https://id.twitch.tv/oauth2/token").form(&[("client_id", id.as_str()), ("client_secret", secret.as_str()), ("grant_type", "client_credentials")]).send().await.map_err(|_| "I couldn't reach Twitch.".to_string())?;
    if !r.status().is_success() {
        return Err("Twitch refused the bot's keys. Check TWITCH_CLIENT_ID and TWITCH_CLIENT_SECRET.".into());
    }
    let tok: Token = serde_json::from_slice(&r.bytes().await.map_err(|_| "Twitch sent something I couldn't read.".to_string())?).map_err(|_| "Twitch sent something I couldn't read.".to_string())?;
    *t = Some((tok.access_token.clone(), Instant::now() + Duration::from_secs(tok.expires_in.saturating_sub(60))));
    Ok((id, tok.access_token))
}

async fn helix<T: for<'de> Deserialize<'de>>(path: &str, query: &[(&str, &str)]) -> Result<Vec<T>, String> {
    #[derive(Deserialize)]
    struct Page<T> {
        data: Vec<T>,
    }
    let (id, tok) = token().await?;
    let r = client()?.get(format!("https://api.twitch.tv/helix/{path}")).query(query).header("Client-Id", id).bearer_auth(tok).send().await.map_err(|_| "I couldn't reach Twitch.".to_string())?;
    if r.status().as_u16() == 401 {
        *TOKEN.lock().await = None;
        return Err("Twitch refused the request; trying again next time.".into());
    }
    if !r.status().is_success() {
        return Err(format!("Twitch answered HTTP {}.", r.status().as_u16()));
    }
    let unread = || "Twitch sent something I couldn't read.".to_string();
    Ok(serde_json::from_slice::<Page<T>>(&r.bytes().await.map_err(|_| unread())?).map_err(|_| unread())?.data)
}

#[derive(Deserialize, Clone)]
pub struct Stream {
    pub user_login: String,
    pub user_name: String,
    pub title: String,
    pub game_name: String,
    pub viewer_count: i64,
    pub started_at: chrono::DateTime<chrono::Utc>,
    pub thumbnail_url: String,
}

/// Who among `logins` is live now.
pub async fn twitch_streams(logins: &[String]) -> Result<Vec<Stream>, String> {
    let mut out = vec![];
    for chunk in logins.chunks(100) {
        let q: Vec<(&str, &str)> = chunk.iter().map(|l| ("user_login", l.as_str())).collect();
        out.extend(helix::<Stream>("streams", &q).await?);
    }
    Ok(out)
}

#[derive(Deserialize)]
struct User {
    login: String,
    display_name: String,
}

/// A channel's login and display name, or `None` when there is no such channel.
pub async fn twitch_user(login: &str) -> Result<Option<(String, String)>, String> {
    Ok(helix::<User>("users", &[("login", login)]).await?.into_iter().next().map(|u| (u.login, u.display_name)))
}

#[derive(Deserialize)]
pub struct Clip {
    pub url: String,
    pub title: String,
    pub broadcaster_name: String,
    pub creator_name: String,
    pub thumbnail_url: String,
    pub duration: f64,
}

pub async fn twitch_clip(slug: &str) -> Result<Option<Clip>, String> {
    Ok(helix::<Clip>("clips", &[("id", slug)]).await?.into_iter().next())
}
