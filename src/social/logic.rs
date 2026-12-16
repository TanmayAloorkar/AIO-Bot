//! Pure logic for social alerts: platforms, feed addresses, link safety, filters, templates and the embeds.

use crate::reply::BAR;
use crate::utility::roles::logic::cut;
use crate::UserError;
use poise::serenity_prelude::{CreateEmbed, CreateEmbedAuthor, CreateEmbedFooter};
use regex::Regex;
use std::net::IpAddr;
use std::sync::LazyLock;

pub const MAX_WORDS: usize = 20;
pub const MAX_TEMPLATE: usize = 1000;
/// Newest items posted per check; older unseen ones are recorded without posting so a long outage can't flood a channel.
pub const MAX_POSTS_PER_CHECK: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq, poise::ChoiceParameter)]
pub enum Platform {
    #[name = "RSS feed"]
    Rss,
    #[name = "Website updates"]
    Website,
    #[name = "YouTube"]
    YouTube,
    #[name = "Twitch"]
    Twitch,
    #[name = "Bluesky"]
    Bluesky,
    #[name = "Mastodon"]
    Mastodon,
    #[name = "X (Twitter), through an RSS bridge link"]
    X,
    #[name = "TikTok, through an RSS bridge link"]
    TikTok,
    #[name = "Instagram, through an RSS bridge link"]
    Instagram,
    #[name = "Patreon, through an RSS link"]
    Patreon,
    #[name = "Ko-fi, through an RSS bridge link"]
    Kofi,
}

impl Platform {
    pub const ALL: [Platform; 11] = [Platform::Rss, Platform::Website, Platform::YouTube, Platform::Twitch, Platform::Bluesky, Platform::Mastodon, Platform::X, Platform::TikTok, Platform::Instagram, Platform::Patreon, Platform::Kofi];

    pub fn key(self) -> &'static str {
        match self {
            Platform::Rss => "rss",
            Platform::Website => "site",
            Platform::YouTube => "youtube",
            Platform::Twitch => "twitch",
            Platform::Bluesky => "bluesky",
            Platform::Mastodon => "mastodon",
            Platform::X => "x",
            Platform::TikTok => "tiktok",
            Platform::Instagram => "instagram",
            Platform::Patreon => "patreon",
            Platform::Kofi => "kofi",
        }
    }

    pub fn parse(s: &str) -> Option<Platform> {
        Platform::ALL.into_iter().find(|p| p.key() == s)
    }

    /// The short name shown in embeds.
    pub fn label(self) -> &'static str {
        match self {
            Platform::Rss => "RSS",
            Platform::Website => "Website",
            Platform::YouTube => "YouTube",
            Platform::Twitch => "Twitch",
            Platform::Bluesky => "Bluesky",
            Platform::Mastodon => "Mastodon",
            Platform::X => "X",
            Platform::TikTok => "TikTok",
            Platform::Instagram => "Instagram",
            Platform::Patreon => "Patreon",
            Platform::Kofi => "Ko-fi",
        }
    }

    pub fn colour(self) -> u32 {
        match self {
            Platform::YouTube => 0xff0033,
            Platform::Twitch => 0x9146ff,
            Platform::Bluesky => 0x1185fe,
            Platform::Mastodon => 0x6364ff,
            Platform::TikTok => 0xfe2c55,
            Platform::Instagram => 0xe1306c,
            Platform::Patreon => 0xff424d,
            Platform::Kofi => 0x29abe0,
            Platform::Rss | Platform::Website | Platform::X => BAR,
        }
    }

    /// The content kinds a filter can pick for this platform.
    pub fn kinds(self) -> &'static [&'static str] {
        match self {
            Platform::YouTube => &["video", "short"],
            Platform::Twitch => &["live"],
            Platform::Website => &["update"],
            _ => &["post"],
        }
    }

    /// Where the account is a pasted link rather than a name.
    pub fn takes_link(self) -> bool {
        matches!(self, Platform::Rss | Platform::Website | Platform::X | Platform::TikTok | Platform::Instagram | Platform::Patreon | Platform::Kofi)
    }
}

/// One new thing from a feed.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Item {
    /// Stable id used to tell whether it was posted before.
    pub key: String,
    pub title: String,
    pub link: String,
    pub summary: String,
    pub author: String,
    pub image: Option<String>,
    pub kind: String,
}

// ---- Addresses ----

/// Where an account points: a ready feed address, or a YouTube handle that still needs looking up.
#[derive(Debug, PartialEq)]
pub enum Target {
    Ready { account: String, url: String },
    YoutubeHandle(String),
}

static YT_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"UC[0-9A-Za-z_-]{22}").expect("valid regex"));
static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9._-]{1,100}$").expect("valid regex"));
static LOGIN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_]{3,25}$").expect("valid regex"));
static HOST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9.-]{1,200}$").expect("valid regex"));

fn bad<T>(m: &str) -> Result<T, UserError> {
    Err(UserError(m.into()))
}

pub fn parse_target(p: Platform, input: &str) -> Result<Target, UserError> {
    let t = input.trim();
    if t.is_empty() {
        return bad("Give the account, name or link to follow.");
    }
    match p {
        _ if p.takes_link() => {
            let u = safe_url(t)?;
            Ok(Target::Ready { account: cut(u.to_string(), 300), url: u.to_string() })
        }
        Platform::YouTube => {
            if let Some(m) = YT_ID.find(t) {
                let id = m.as_str();
                return Ok(Target::Ready { account: id.to_string(), url: format!("https://www.youtube.com/feeds/videos.xml?channel_id={id}") });
            }
            let handle = t.rsplit('/').next().unwrap_or(t).trim_start_matches('@');
            if NAME.is_match(handle) { Ok(Target::YoutubeHandle(handle.to_string())) } else { bad("Give a YouTube channel link, a channel ID starting with UC, or an @handle.") }
        }
        Platform::Bluesky => {
            let h = t.trim_start_matches('@').trim_start_matches("https://bsky.app/profile/").trim_end_matches('/').to_lowercase();
            if HOST.is_match(&h) && h.contains('.') { Ok(Target::Ready { url: format!("https://bsky.app/profile/{h}/rss"), account: h }) } else { bad("Give a Bluesky handle like name.bsky.social.") }
        }
        Platform::Mastodon => {
            // @user@instance.tld, or a profile link like https://instance.tld/@user.
            let (user, host) = if let Some(rest) = t.strip_prefix("https://") {
                let mut it = rest.trim_end_matches('/').splitn(2, '/');
                let host = it.next().unwrap_or("");
                (it.next().unwrap_or("").trim_start_matches('@').to_string(), host.to_string())
            } else {
                let mut it = t.trim_start_matches('@').splitn(2, '@');
                (it.next().unwrap_or("").to_string(), it.next().unwrap_or("").to_string())
            };
            if NAME.is_match(&user) && HOST.is_match(&host) && host.contains('.') {
                let host = host.to_lowercase();
                safe_url(&format!("https://{host}/"))?;
                Ok(Target::Ready { account: format!("@{user}@{host}"), url: format!("https://{host}/@{user}.rss") })
            } else {
                bad("Give a Mastodon account like @name@mastodon.social.")
            }
        }
        _ => {
            let l = t.trim_end_matches('/').rsplit('/').next().unwrap_or(t).trim_start_matches('@').to_lowercase();
            if LOGIN.is_match(&l) { Ok(Target::Ready { account: l.clone(), url: l }) } else { bad("Give a Twitch channel name or link.") }
        }
    }
}

/// A web link the bot may fetch: http or https on the normal ports, not a private or local address.
/// (The address a name resolves to is checked again when fetching.)
pub fn safe_url(s: &str) -> Result<reqwest::Url, UserError> {
    let u = reqwest::Url::parse(s.trim()).map_err(|_| UserError("That isn't a valid web link.".into()))?;
    if !matches!(u.scheme(), "http" | "https") || !u.username().is_empty() || u.password().is_some() {
        return bad("Links must start with https:// or http:// and carry no password.");
    }
    if u.port().is_some_and(|p| p != 80 && p != 443) {
        return bad("Only the normal web ports are allowed.");
    }
    let host = u.host_str().unwrap_or("").to_lowercase();
    let local = host.is_empty() || host == "localhost" || host.ends_with(".localhost") || host.ends_with(".local") || host.ends_with(".internal") || !host.contains('.') && host.parse::<IpAddr>().is_err() && !host.starts_with('[');
    if local || host.trim_matches(|c| c == '[' || c == ']').parse::<IpAddr>().is_ok_and(private) {
        return bad("That link points at a private or local address.");
    }
    Ok(u)
}

/// Loopback, private, link-local, unique-local, unspecified, multicast and carrier-grade NAT addresses.
pub fn private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => {
            let o = a.octets();
            a.is_loopback() || a.is_private() || a.is_link_local() || a.is_unspecified() || a.is_multicast() || a.is_broadcast() || (o[0] == 100 && (64..128).contains(&o[1])) || o[0] == 0
        }
        IpAddr::V6(a) => {
            if let Some(v4) = a.to_ipv4_mapped() {
                return private(IpAddr::V4(v4));
            }
            let s = a.segments();
            a.is_loopback() || a.is_unspecified() || a.is_multicast() || (s[0] & 0xfe00) == 0xfc00 || (s[0] & 0xffc0) == 0xfe80
        }
    }
}

// ---- Filters ----

/// Kinds typed as a comma list, checked against what the platform has. Empty means everything.
pub fn validate_kinds(p: Platform, input: &str) -> Result<String, UserError> {
    let mut out: Vec<String> = vec![];
    for k in input.split(',').map(|k| k.trim().to_lowercase()).filter(|k| !k.is_empty()) {
        if !p.kinds().contains(&k.as_str()) {
            return bad(&format!("{} has these kinds: {}.", p.label(), p.kinds().join(", ")));
        }
        if !out.contains(&k) {
            out.push(k);
        }
    }
    Ok(out.join(","))
}

/// A word list typed as commas or new lines, lowercase, no repeats.
pub fn validate_words(input: &str) -> Result<String, UserError> {
    let mut out: Vec<String> = vec![];
    for w in input.split([',', '\n']).map(|w| w.trim().to_lowercase()).filter(|w| !w.is_empty()) {
        if w.chars().count() > 40 {
            return bad("Each filter word can be at most 40 characters.");
        }
        if !out.contains(&w) {
            out.push(w);
        }
    }
    if out.len() > MAX_WORDS {
        return bad(&format!("At most {MAX_WORDS} filter words."));
    }
    Ok(out.join(","))
}

pub fn validate_template(t: &str) -> Result<String, UserError> {
    let t = t.trim();
    if t.chars().count() > MAX_TEMPLATE {
        return bad(&format!("A template can be at most {MAX_TEMPLATE} characters."));
    }
    Ok(t.to_string())
}

/// Whether the item passes the feed's filters: its kind, any wanted words, no unwanted words.
pub fn passes(kinds: &str, include: &str, exclude: &str, item: &Item) -> bool {
    if !kinds.is_empty() && !kinds.split(',').any(|k| k == item.kind) {
        return false;
    }
    let text = format!("{} {}", item.title, item.summary).to_lowercase();
    let has = |list: &str| list.split(',').filter(|w| !w.is_empty()).any(|w| text.contains(w));
    (include.is_empty() || has(include)) && !has(exclude)
}

// ---- Text ----

static TAGS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]*>").expect("valid regex"));
static SPACE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").expect("valid regex"));
static SCRIPT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<script.*?</script>").expect("valid regex"));
static STYLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<style.*?</style>").expect("valid regex"));
static TITLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<title[^>]*>(.*?)</title>").expect("valid regex"));

/// Visible text of an HTML snippet: tags dropped, common entities decoded, spaces collapsed.
pub fn plain(html: &str) -> String {
    let t = TAGS.replace_all(html, " ");
    let t = t.replace("&nbsp;", " ").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&");
    SPACE.replace_all(&t, " ").trim().to_string()
}

/// The visible text and title of a whole page.
pub fn page_text(html: &str) -> (String, String) {
    let title = TITLE.captures(html).map_or(String::new(), |c| plain(&c[1]));
    let body = STYLE.replace_all(&SCRIPT.replace_all(html, " "), " ").to_string();
    (plain(&body), title)
}

/// FNV-1a 64 as hex, to tell whether a page changed.
pub fn hash(text: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// Same content on several platforms shares a key: the title when it is long enough to be telling, else the link.
pub fn bundle_key(item: &Item) -> String {
    let t: String = item.title.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect();
    if t.chars().count() >= 12 { format!("t:{t}") } else { format!("l:{}", item.link.trim_end_matches('/').to_lowercase()) }
}

/// "2h 14m", "45m", "30s".
pub fn span(secs: i64) -> String {
    let (h, m) = (secs / 3600, secs % 3600 / 60);
    match (h, m) {
        (0, 0) => format!("{}s", secs.max(0)),
        (0, m) => format!("{m}m"),
        (h, m) => format!("{h}h {m}m"),
    }
}

/// `{title} {link} {author} {platform} {summary}`; member-controlled text goes in last so it can't inject placeholders.
pub fn fill(template: &str, item: &Item, platform: Platform, name: &str) -> String {
    cut(
        template
            .replace("{platform}", platform.label())
            .replace("{author}", name)
            .replace("{link}", &item.link)
            .replace("{summary}", &item.summary)
            .replace("{title}", &item.title),
        4000,
    )
}

// ---- Embeds ----

/// The embed for a new item. `template` replaces the description when it is not empty.
pub fn item_embed(p: Platform, name: &str, item: &Item, template: &str) -> CreateEmbed {
    let desc = if template.trim().is_empty() { cut(item.summary.clone(), 350) } else { fill(template, item, p, name) };
    let shown_name = if name.is_empty() { item.author.as_str() } else { name };
    let mut e = CreateEmbed::new().colour(p.colour()).title(cut(item.title.clone(), 256)).footer(CreateEmbedFooter::new(p.label()));
    if !item.link.is_empty() {
        e = e.url(&item.link);
    }
    if !desc.is_empty() {
        e = e.description(desc);
    }
    if !shown_name.is_empty() {
        e = e.author(CreateEmbedAuthor::new(cut(shown_name.to_string(), 256)));
    }
    if let Some(i) = &item.image {
        e = e.image(i);
    }
    e
}

/// Twitch gives thumbnail links with `{width}x{height}` to fill in.
pub fn twitch_thumb(url: &str) -> String {
    url.replace("{width}", "440").replace("{height}", "248")
}

pub fn live_embed(name: &str, login: &str, title: &str, game: &str, viewers: i64, thumb: &str) -> CreateEmbed {
    let mut e = CreateEmbed::new().colour(Platform::Twitch.colour()).title(cut(format!("🔴 {name} is live"), 256)).url(format!("https://twitch.tv/{login}")).footer(CreateEmbedFooter::new("Twitch"));
    let mut d = cut(title.to_string(), 300);
    if !game.is_empty() {
        d.push_str(&format!("\n**Playing** {game}"));
    }
    if viewers > 0 {
        d.push_str(&format!("\n**Watching** {viewers}"));
    }
    if !d.is_empty() {
        e = e.description(d);
    }
    if !thumb.is_empty() {
        e = e.image(twitch_thumb(thumb));
    }
    e
}

pub fn recap_embed(name: &str, login: &str, title: &str, game: &str, secs: i64) -> CreateEmbed {
    let mut d = format!("**Length** {}", span(secs));
    if !game.is_empty() {
        d.push_str(&format!("\n**Last category** {game}"));
    }
    if !title.is_empty() {
        d.push_str(&format!("\n**Title** {}", cut(title.to_string(), 200)));
    }
    CreateEmbed::new().colour(Platform::Twitch.colour()).title(cut(format!("{name}'s stream has ended"), 256)).url(format!("https://twitch.tv/{login}")).description(d).footer(CreateEmbedFooter::new("Twitch // stream recap"))
}

/// Footer for a message that several platforms published: "YouTube, also on Bluesky, X".
pub fn bundled_footer(platforms: &str) -> String {
    let mut it = platforms.split(", ");
    let first = it.next().unwrap_or("");
    let rest: Vec<&str> = it.collect();
    if rest.is_empty() { first.to_string() } else { format!("{first}, also on {}", rest.join(", ")) }
}

/// A Twitch clip's slug from a clip link, or `None` when it isn't one.
pub fn clip_slug(link: &str) -> Option<String> {
    let u = reqwest::Url::parse(link.trim()).ok()?;
    if u.scheme() != "https" {
        return None;
    }
    let host = u.host_str()?.to_lowercase();
    let parts: Vec<&str> = u.path_segments()?.filter(|s| !s.is_empty()).collect();
    let slug = match (host.as_str(), parts.as_slice()) {
        ("clips.twitch.tv", [slug]) => *slug,
        ("www.twitch.tv" | "twitch.tv" | "m.twitch.tv", [_, "clip", slug]) => *slug,
        _ => return None,
    };
    (slug.len() <= 100 && slug.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')).then(|| slug.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(title: &str, summary: &str, kind: &str) -> Item {
        Item { key: "k".into(), title: title.into(), summary: summary.into(), kind: kind.into(), link: "https://x.test/a".into(), ..Default::default() }
    }

    #[test]
    fn targets_by_platform() {
        let Target::Ready { url, account } = parse_target(Platform::YouTube, "https://www.youtube.com/channel/UCabcdefghijklmnopqrstuv").unwrap() else { panic!() };
        assert_eq!((account.as_str(), url.as_str()), ("UCabcdefghijklmnopqrstuv", "https://www.youtube.com/feeds/videos.xml?channel_id=UCabcdefghijklmnopqrstuv"));
        assert_eq!(parse_target(Platform::YouTube, "@Scarlms").unwrap(), Target::YoutubeHandle("Scarlms".into()));
        assert!(parse_target(Platform::YouTube, "not a handle!").is_err());
        let Target::Ready { url, .. } = parse_target(Platform::Bluesky, "@Name.bsky.social").unwrap() else { panic!() };
        assert_eq!(url, "https://bsky.app/profile/name.bsky.social/rss");
        assert!(parse_target(Platform::Bluesky, "nodot").is_err());
        let Target::Ready { url, account } = parse_target(Platform::Mastodon, "@kai@Mastodon.Social").unwrap() else { panic!() };
        assert_eq!((url.as_str(), account.as_str()), ("https://mastodon.social/@kai.rss", "@kai@mastodon.social"));
        let Target::Ready { url, .. } = parse_target(Platform::Mastodon, "https://mastodon.social/@kai").unwrap() else { panic!() };
        assert_eq!(url, "https://mastodon.social/@kai.rss");
        let Target::Ready { url, .. } = parse_target(Platform::Twitch, "https://twitch.tv/Scarlms/").unwrap() else { panic!() };
        assert_eq!(url, "scarlms");
        assert!(parse_target(Platform::Twitch, "a b").is_err());
        assert!(parse_target(Platform::Rss, "https://blog.test/feed.xml").is_ok());
        assert!(parse_target(Platform::TikTok, "scarlms").is_err(), "bridge platforms need a link");
        assert!(parse_target(Platform::Rss, "  ").is_err());
    }

    #[test]
    fn links_to_private_places_are_refused() {
        for bad in ["http://localhost/x", "http://127.0.0.1/x", "http://10.0.0.5/x", "http://192.168.1.1/", "http://169.254.169.254/latest", "http://[::1]/", "http://[fe80::1]/", "http://[::ffff:127.0.0.1]/", "http://intranet/x", "http://router.local/", "ftp://x.test/", "https://user:pw@x.test/", "https://x.test:8080/", "http://100.64.0.1/", "http://0.0.0.0/"] {
            assert!(safe_url(bad).is_err(), "{bad}");
        }
        for ok in ["https://blog.test/feed", "http://x.test/a?b=1", "https://x.test:443/"] {
            assert!(safe_url(ok).is_ok(), "{ok}");
        }
    }

    #[test]
    fn filters() {
        let i = item("New video: speedrun", "A fast run", "video");
        assert!(passes("", "", "", &i));
        assert!(passes("video,short", "", "", &i) && !passes("short", "", "", &i));
        assert!(passes("", "speedrun", "", &i) && !passes("", "cooking", "", &i));
        assert!(!passes("", "", "fast", &i), "unwanted word blocks it");
        assert_eq!(validate_kinds(Platform::YouTube, "Video, short,video").unwrap(), "video,short");
        assert!(validate_kinds(Platform::YouTube, "live").is_err());
        assert_eq!(validate_words("Speedrun, speedrun\nGame").unwrap(), "speedrun,game");
        assert!(validate_words(&"x".repeat(41)).is_err());
        assert!(validate_words(&(0..21).map(|i| format!("w{i}")).collect::<Vec<_>>().join(",")).is_err());
    }

    #[test]
    fn text_helpers() {
        assert_eq!(plain("<p>Hi &amp; <b>bye</b></p>\n  ok"), "Hi & bye ok");
        let (t, title) = page_text("<html><head><title>Home &amp; away</title><style>a{}</style></head><body><script>var x=1;</script><p>Hello</p></body></html>");
        assert_eq!((t.contains("Hello"), t.contains("var x"), t.contains("a{}"), title.as_str()), (true, false, false, "Home & away"));
        assert_eq!(hash("a"), hash("a"));
        assert_ne!(hash("a"), hash("b"));
        assert_eq!((span(5), span(300), span(8040), span(3600)), ("5s".into(), "5m".into(), "2h 14m".into(), "1h 0m".into()));
        assert_eq!(bundled_footer("YouTube"), "YouTube");
        assert_eq!(bundled_footer("YouTube, Bluesky, X"), "YouTube, also on Bluesky, X");
    }

    #[test]
    fn same_content_bundles_across_platforms() {
        let a = item("New video: Speedrun any%!", "", "video");
        let b = item("new video  speedrun ANY", "", "post");
        assert_eq!(bundle_key(&a), bundle_key(&b));
        let short = Item { title: "Hi".into(), link: "https://x.test/a/".into(), ..Default::default() };
        assert_eq!(bundle_key(&short), "l:https://x.test/a");
    }

    #[test]
    fn embeds_and_templates() {
        let i = Item { title: "T {link}".into(), link: "https://x.test/a".into(), summary: "S".into(), author: "Auth".into(), image: Some("https://x.test/i.png".into()), ..Default::default() };
        let v = serde_json::to_value(item_embed(Platform::YouTube, "", &i, "")).unwrap();
        assert!(v["title"] == "T {link}" && v["url"] == "https://x.test/a" && v["description"] == "S" && v["author"]["name"] == "Auth" && v["footer"]["text"] == "YouTube" && v["color"] == 0xff0033, "{v}");
        let v = serde_json::to_value(item_embed(Platform::Bluesky, "Kai", &i, "{author} on {platform}: {title}")).unwrap();
        assert_eq!(v["description"], "Kai on Bluesky: T {link}", "member text is not re-expanded");
        assert_eq!(v["author"]["name"], "Kai");
        assert!(validate_template(&"x".repeat(1001)).is_err());
        let l = serde_json::to_value(live_embed("Kai", "kai", "Title", "Chess", 12, "https://t.test/{width}x{height}.jpg")).unwrap();
        assert!(l["image"]["url"] == "https://t.test/440x248.jpg" && l["url"] == "https://twitch.tv/kai" && l["description"].as_str().unwrap().contains("Chess"), "{l}");
        let r = serde_json::to_value(recap_embed("Kai", "kai", "Title", "Chess", 8040)).unwrap();
        assert!(r["description"].as_str().unwrap().contains("2h 14m") && r["footer"]["text"].as_str().unwrap().contains("recap"), "{r}");
    }

    #[test]
    fn clip_links() {
        assert_eq!(clip_slug("https://clips.twitch.tv/FunnyClip-abc_123").as_deref(), Some("FunnyClip-abc_123"));
        assert_eq!(clip_slug("https://www.twitch.tv/kai/clip/FunnyClip-abc").as_deref(), Some("FunnyClip-abc"));
        for no in ["http://clips.twitch.tv/x", "https://evil.test/kai/clip/x", "https://twitch.tv/kai", "https://clips.twitch.tv/", "nonsense", "https://clips.twitch.tv/a/b"] {
            assert!(clip_slug(no).is_none(), "{no}");
        }
    }

    #[test]
    fn platforms_roundtrip() {
        for p in Platform::ALL {
            assert_eq!(Platform::parse(p.key()), Some(p));
            assert!(!p.kinds().is_empty());
        }
        assert_eq!(Platform::parse("nope"), None);
    }
}
