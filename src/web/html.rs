//! Page markup: escaping and the shared shell (sidebar, top bar).

/// Escapes text for HTML content and quoted attributes. Everything from Discord or the database goes through it.
pub fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// Percent-encodes everything except unreserved characters (query values, redirect URIs).
pub fn url_enc(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavItem {
    Overview,
    ChangeLog,
    Permissions,
    Cases,
    Safety,
    AutoMod,
    Protection,
    Staff,
    Members,
    Roles,
    Schedule,
    Community,
    Voice,
    Engage,
    Rewards,
    Giveaways,
    Alerts,
    Fun,
    Economy,
    Art,
    Access,
}

impl NavItem {
    /// Every page, in sidebar order (the phone menu lists them all).
    const ALL: [NavItem; 21] = [
        NavItem::Overview, NavItem::ChangeLog, NavItem::Permissions, NavItem::Cases, NavItem::Safety, NavItem::AutoMod, NavItem::Protection,
        NavItem::Staff, NavItem::Members, NavItem::Roles, NavItem::Schedule, NavItem::Community, NavItem::Voice, NavItem::Engage,
        NavItem::Rewards, NavItem::Giveaways, NavItem::Alerts, NavItem::Fun, NavItem::Economy, NavItem::Art, NavItem::Access,
    ];

    fn href(self) -> &'static str {
        match self {
            NavItem::Overview => "/",
            NavItem::ChangeLog => "/changes",
            NavItem::Permissions => "/permissions",
            NavItem::Cases => "/cases",
            NavItem::Safety => "/safety",
            NavItem::AutoMod => "/automod",
            NavItem::Protection => "/protection",
            NavItem::Staff => "/staff",
            NavItem::Members => "/members",
            NavItem::Roles => "/roles",
            NavItem::Schedule => "/schedule",
            NavItem::Community => "/community",
            NavItem::Voice => "/voice",
            NavItem::Engage => "/engage",
            NavItem::Rewards => "/rewards",
            NavItem::Giveaways => "/giveaways",
            NavItem::Alerts => "/alerts",
            NavItem::Fun => "/fun",
            NavItem::Economy => "/economy",
            NavItem::Art => "/art",
            NavItem::Access => "/access",
        }
    }

    fn label(self) -> &'static str {
        match self {
            NavItem::Overview => "Overview",
            NavItem::ChangeLog => "Change log",
            NavItem::Permissions => "Commands &amp; permissions",
            NavItem::Cases => "Cases &amp; logs",
            NavItem::Safety => "Safety",
            NavItem::AutoMod => "AutoMod",
            NavItem::Protection => "Protection",
            NavItem::Staff => "Staff &amp; modmail",
            NavItem::Members => "Members",
            NavItem::Roles => "Roles &amp; responses",
            NavItem::Schedule => "Scheduling",
            NavItem::Community => "Community",
            NavItem::Voice => "Voice &amp; backups",
            NavItem::Engage => "Community interaction",
            NavItem::Rewards => "Rewards &amp; progression",
            NavItem::Giveaways => "Giveaways",
            NavItem::Alerts => "Social alerts",
            NavItem::Fun => "Games",
            NavItem::Economy => "Economy",
            NavItem::Art => "Art of the Week",
            NavItem::Access => "Dashboard access",
        }
    }
}

/// What the shell shows around a page. All text is plain (escaped here).
pub struct Shell<'a> {
    pub title: &'a str,
    pub active: NavItem,
    pub user_name: &'a str,
    pub role_label: &'a str,
    pub guild_name: &'a str,
    /// The session's CSRF token, for the sign-out form.
    pub csrf: &'a str,
}

fn head(title: &str) -> String {
    format!(
        r#"<!DOCTYPE html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>{} // Ellyith</title><link rel="preconnect" href="https://fonts.googleapis.com"><link rel="preconnect" href="https://fonts.gstatic.com" crossorigin><link href="https://fonts.googleapis.com/css2?family=Atkinson+Hyperlegible+Mono:wght@400;500;700&amp;display=swap" rel="stylesheet"><link rel="stylesheet" href="/assets/app.css"></head><body><canvas id="stars" aria-hidden="true"></canvas>"#,
        esc(title)
    )
}

const FOOT: &str = r#"<script src="/assets/app.js"></script></body></html>"#;

fn initial(name: &str) -> String {
    esc(&name.chars().next().map_or("?".into(), |c| c.to_uppercase().to_string()))
}

fn nav(n: NavItem, active: NavItem) -> String {
    let on = if n == active { "nav on" } else { "nav" };
    let cur = if n == active { r#" aria-current="page""# } else { "" };
    format!(r#"<a class="{on}" href="{}"{cur}>{}</a>"#, n.href(), n.label())
}

/// A full page inside the signed-in shell. `body` is trusted markup built by the page.
pub fn page(shell: &Shell, body: &str) -> String {
    let a = shell.active;
    format!(
        r#"{head}<a class="skip" href='#main'>Skip to content</a><div class="shell"><aside class="side" aria-label="Dashboard"><div class="brand"><div class="mark">E</div><div><div>Ellyith</div><div class="v">v.{ver} // staff console</div></div></div>{ov}{log}<div class="group cap">Moderation</div>{perms}{modn}<div class="group cap">Utility</div>{util}<div class="group cap">Engagement</div>{engage}{rewards}{giveaways}<div class="group cap">Social</div>{alerts}<div class="group cap">Fun</div>{fun}{economy}<div class="group cap">Art</div>{art}<div class="group cap">Bot</div>{access}<div class="me"><div class="av" style="background:rgba(255,194,226,.15);color:var(--pink)">{ini}</div><div><div style="font-size:13px">{user}</div><div class="cap" style="font-size:10px">{role}</div></div><form class="inline" method="post" action="/logout" style="margin-left:auto"><input type="hidden" name="csrf" value="{csrf}"><button class="btn ghost" type="submit">Sign out</button></form></div></aside><main class="main" id="main"><details class="mnav"><summary>Menu</summary><nav aria-label="Pages">{menu}</nav></details><div class="top"><div class="crumb">Ellyith // <b>{title}</b></div><div class="switcher"><div class="av" style="background:var(--lav-soft);color:var(--lav)">{gini}</div><span style="font-size:13px">{guild}</span><span class="dot" title="Bot online"></span></div></div>{body}</main></div>{FOOT}"#,
        head = head(shell.title),
        ver = env!("CARGO_PKG_VERSION"),
        menu = NavItem::ALL.into_iter().map(|n| nav(n, a)).collect::<String>(),
        ov = nav(NavItem::Overview, a),
        log = nav(NavItem::ChangeLog, a),
        perms = nav(NavItem::Permissions, a),
        modn = [NavItem::Cases, NavItem::Safety, NavItem::AutoMod, NavItem::Protection, NavItem::Staff].into_iter().map(|n| nav(n, a)).collect::<String>(),
        util = [NavItem::Members, NavItem::Roles, NavItem::Schedule, NavItem::Community, NavItem::Voice].into_iter().map(|n| nav(n, a)).collect::<String>(),
        engage = nav(NavItem::Engage, a),
        rewards = nav(NavItem::Rewards, a),
        giveaways = nav(NavItem::Giveaways, a),
        alerts = nav(NavItem::Alerts, a),
        fun = nav(NavItem::Fun, a),
        economy = nav(NavItem::Economy, a),
        art = nav(NavItem::Art, a),
        access = nav(NavItem::Access, a),
        ini = initial(shell.user_name),
        user = esc(shell.user_name),
        role = esc(shell.role_label),
        csrf = esc(shell.csrf),
        title = esc(shell.title),
        gini = initial(shell.guild_name),
        guild = esc(shell.guild_name),
    )
}

/// A page outside the shell (sign-in, refusals, not found): one centred card.
pub fn bare(title: &str, heading: &str, body: &str) -> String {
    format!(
        r#"{head}<div class="login"><div class="lbox"><div class="cap">v.{ver} // Ellyith dashboard</div><div class="card"><div style="display:flex;align-items:center;gap:12px"><div class="mark">E</div><div><div style="font-weight:500">Ellyith</div><div class="cap" style="font-size:10px">staff console</div></div></div><h1>{h}</h1>{body}</div></div></div>{FOOT}"#,
        head = head(title),
        ver = env!("CARGO_PKG_VERSION"),
        h = esc(heading),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn esc_escapes_all_five() {
        assert_eq!(esc(r#"<a href="x">'&'"#), "&lt;a href=&quot;x&quot;&gt;&#39;&amp;&#39;");
    }

    #[test]
    fn page_escapes_names() {
        let shell = Shell { title: "Overview", active: NavItem::Overview, user_name: "<script>", role_label: "owner", guild_name: "A&B", csrf: "t" };
        let out = page(&shell, "<p>body</p>");
        assert!(out.contains("&lt;script&gt;"));
        assert!(!out.contains("<script>alert"));
        assert!(out.contains("A&amp;B"));
        assert!(out.contains("<p>body</p>"));
        assert!(out.contains(r#"class="nav on" href="/""#));
    }

    #[test]
    fn phone_menu_links_every_page() {
        let shell = Shell { title: "Giveaways", active: NavItem::Giveaways, user_name: "u", role_label: "owner", guild_name: "g", csrf: "t" };
        let out = page(&shell, "");
        let menu = out.split(r#"<details class="mnav">"#).nth(1).and_then(|s| s.split("</details>").next()).expect("phone menu");
        for n in NavItem::ALL {
            assert!(menu.contains(&format!(r#"href="{}""#, n.href())), "menu misses {}", n.href());
        }
        assert!(menu.contains(r##"class="nav on" href="/giveaways" aria-current="page""##));
    }
}
