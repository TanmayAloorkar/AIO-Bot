//! Pure logic for game alerts: parsing the list, filters and the embed.

use crate::reply::BAR;
use crate::utility::roles::logic::cut;
use crate::UserError;
use chrono::NaiveDateTime;
use poise::serenity_prelude::{CreateActionRow, CreateButton, CreateEmbed, CreateEmbedFooter};

pub const KINDS: [&str; 3] = ["game", "loot", "beta"];
pub const MAX_POSTS: usize = 3;
pub const EVERY_MINS: i64 = 30;
const HOST: &str = "https://www.gamerpower.com/";

pub fn list_url(kind: &str) -> String {
    format!("{HOST}api/giveaways?type={kind}&sort-by=date")
}

#[derive(Clone, Debug, PartialEq)]
pub struct Deal {
    pub id: i64,
    pub title: String,
    pub worth: Option<String>,
    pub kind: String,
    pub platforms: String,
    pub image: Option<String>,
    pub description: String,
    pub url: Option<String>,
    pub ends: Option<i64>,
}

/// Only links and pictures from GamerPower itself are shown, whatever the list says.
fn own(url: Option<&str>) -> Option<String> {
    url.filter(|u| u.starts_with(HOST) && u.len() < 500 && !u.contains(char::is_whitespace)).map(str::to_string)
}

fn end_unix(s: &str) -> Option<i64> {
    NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").ok().map(|d| d.and_utc().timestamp())
}

/// The list's answer: an array of deals, or (when there are none) a small object.
pub fn parse_deals(body: &[u8]) -> Result<Vec<Deal>, UserError> {
    let v: serde_json::Value = serde_json::from_slice(body).map_err(|_| UserError("The deal list wasn't readable.".into()))?;
    let Some(items) = v.as_array() else { return Ok(vec![]) };
    let s = |i: &serde_json::Value, k: &str| i.get(k).and_then(|x| x.as_str()).map(str::trim).filter(|x| !x.is_empty() && *x != "N/A").map(str::to_string);
    Ok(items
        .iter()
        .filter(|i| s(i, "status").is_none_or(|st| st == "Active"))
        .filter_map(|i| {
            Some(Deal {
                id: i.get("id")?.as_i64()?,
                title: s(i, "title")?,
                worth: s(i, "worth"),
                kind: s(i, "type").unwrap_or_else(|| "Game".into()),
                platforms: s(i, "platforms").unwrap_or_default(),
                image: own(s(i, "image").as_deref()).or_else(|| own(s(i, "thumbnail").as_deref())),
                description: s(i, "description").unwrap_or_default(),
                url: own(s(i, "open_giveaway_url").as_deref()),
                ends: s(i, "end_date").and_then(|d| end_unix(&d)),
            })
        })
        .collect())
}

/// Lowercase, comma separated, letters, digits, spaces and dashes only.
pub fn validate_platforms(s: &str) -> Result<String, UserError> {
    let parts: Vec<String> = s.split(',').map(|p| p.trim().to_lowercase()).filter(|p| !p.is_empty()).collect();
    if parts.len() > 10 || parts.iter().any(|p| p.chars().count() > 30 || !p.chars().all(|c| c.is_alphanumeric() || c == ' ' || c == '-' || c == '.')) {
        return Err(UserError("Platforms are up to 10 names with a comma between, like steam, epic games, gog.".into()));
    }
    Ok(parts.join(", "))
}

/// The kinds to watch, in a fixed order; at least one.
pub fn validate_kinds(s: &str) -> Result<String, UserError> {
    let want: Vec<String> = s.split(',').map(|p| p.trim().to_lowercase()).filter(|p| !p.is_empty()).collect();
    if let Some(bad) = want.iter().find(|k| !KINDS.contains(&k.as_str())) {
        return Err(UserError(format!("`{bad}` isn't a kind. Use game, loot or beta.")));
    }
    let kept: Vec<&str> = KINDS.iter().copied().filter(|k| want.iter().any(|w| w == k)).collect();
    if kept.is_empty() {
        return Err(UserError("Pick at least one kind: game, loot or beta.".into()));
    }
    Ok(kept.join(", "))
}

pub fn kinds_of(s: &str) -> Vec<&'static str> {
    KINDS.iter().copied().filter(|k| s.split(',').any(|w| w.trim() == *k)).collect()
}

/// True when the filter is empty or any of its names appears in the deal's platforms.
pub fn platform_ok(filter: &str, platforms: &str) -> bool {
    let p = platforms.to_lowercase();
    let names: Vec<&str> = filter.split(',').map(str::trim).filter(|n| !n.is_empty()).collect();
    names.is_empty() || names.iter().any(|n| p.contains(n))
}

pub fn deal_embed(d: &Deal) -> CreateEmbed {
    let worth = d.worth.as_ref().map_or("Free".to_string(), |w| format!("~~{w}~~ **Free**"));
    let mut e = CreateEmbed::new().colour(BAR).title(format!("🎁 {}", cut(d.title.clone(), 200))).description(cut(d.description.clone(), 300)).footer(CreateEmbedFooter::new("via GamerPower"));
    e = e.field("Price", worth, true).field("Type", cut(d.kind.clone(), 40), true);
    if !d.platforms.is_empty() {
        e = e.field("Platforms", cut(d.platforms.clone(), 200), false);
    }
    if let Some(t) = d.ends {
        e = e.field("Ends", format!("<t:{t}:R>"), true);
    }
    if let Some(u) = &d.url {
        e = e.url(u);
    }
    if let Some(i) = &d.image {
        e = e.image(i);
    }
    e
}

pub fn deal_buttons(d: &Deal) -> Vec<CreateActionRow> {
    d.url.as_ref().map(|u| vec![CreateActionRow::Buttons(vec![CreateButton::new_link(u).label("Get it")])]).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"[
      {"id":1,"title":"Cool Game","worth":"$29.99","image":"https://www.gamerpower.com/offers/1b/1.jpg","description":"Grab it.","type":"Game","platforms":"PC, Steam","end_date":"2030-01-02 03:04:05","status":"Active","open_giveaway_url":"https://www.gamerpower.com/open/cool"},
      {"id":2,"title":"Odd","worth":"N/A","image":"http://evil.example/x.png","type":"DLC","platforms":"PC","end_date":"N/A","status":"Active","open_giveaway_url":"https://evil.example/go"},
      {"id":3,"title":"Over","status":"Expired"},
      {"title":"No id"}
    ]"#;

    #[test]
    fn deals_are_read_and_unsafe_links_dropped() {
        let d = parse_deals(SAMPLE.as_bytes()).unwrap();
        assert_eq!(d.len(), 2, "expired and id-less ones are skipped");
        assert_eq!((d[0].id, d[0].worth.as_deref(), d[0].ends), (1, Some("$29.99"), Some(1_893_553_445)));
        assert!(d[0].url.is_some() && d[0].image.is_some());
        assert_eq!((d[1].worth.clone(), d[1].url.clone(), d[1].image.clone(), d[1].ends), (None, None, None, None), "other hosts and N/A are dropped");
        assert!(parse_deals(br#"{"status":0,"status_message":"No active giveaways found"}"#).unwrap().is_empty());
        assert!(parse_deals(b"not json").is_err());
    }

    #[test]
    fn filters() {
        assert_eq!(validate_platforms(" Steam , Epic Games ,").unwrap(), "steam, epic games");
        assert!(validate_platforms("a<b").is_err() && validate_platforms(&"x,".repeat(11)).is_err());
        assert_eq!(validate_platforms("").unwrap(), "");
        assert_eq!(validate_kinds("Beta, game").unwrap(), "game, beta");
        assert!(validate_kinds("games").is_err() && validate_kinds("").is_err());
        assert_eq!(kinds_of("game, loot"), vec!["game", "loot"]);
        assert!(platform_ok("", "PC") && platform_ok("steam", "PC, Steam") && !platform_ok("gog", "PC, Steam") && platform_ok("gog, steam", "PC, Steam"));
        assert_eq!(list_url("loot"), "https://www.gamerpower.com/api/giveaways?type=loot&sort-by=date");
    }

    #[test]
    fn embed_and_button() {
        let d = &parse_deals(SAMPLE.as_bytes()).unwrap()[0];
        let e = serde_json::to_value(deal_embed(d)).unwrap();
        assert_eq!(e["title"], "🎁 Cool Game");
        assert_eq!(e["url"], "https://www.gamerpower.com/open/cool");
        assert!(e["fields"][0]["value"].as_str().unwrap().contains("~~$29.99~~"), "{e}");
        assert!(e["fields"].as_array().unwrap().iter().any(|f| f["value"] == "<t:1893553445:R>"));
        assert_eq!(deal_buttons(d).len(), 1);
        assert!(deal_buttons(&parse_deals(SAMPLE.as_bytes()).unwrap()[1]).is_empty());
    }
}
