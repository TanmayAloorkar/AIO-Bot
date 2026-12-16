//! Social alerts: the feeds being followed, per-platform templates, and settings.

use super::form::{area, channel_select, chosen, field, on, row, select, switch, text, text_channels};
use super::permissions::pickable_roles;
use super::roles::{excerpt, hidden, table};
use super::tabbed::{self, Fields, TabbedPage, View};
use crate::invoker::Invoker;
use crate::social::commands as sc;
use crate::social::logic::Platform;
use crate::social::{fetch, store};
use crate::web::auth::Staff;
use crate::web::html::{esc, NavItem};
use crate::web::WebState;
use crate::UserError;
use axum::extract::{Query, State};
use axum::response::Response as HttpResponse;
use axum::Form;

pub struct AlertsPage;

fn rm_toggle(name: &str) -> String {
    format!(r#"<label class="btn ghost rm"><input type="checkbox" name="{name}" value="1"><span class="off">Remove</span><span class="on">Undo</span></label>"#)
}

fn status(f: &store::Feed) -> &'static str {
    if !f.enabled {
        "Paused"
    } else if f.fails > 0 {
        "Problem"
    } else if f.live_since.is_some() {
        "Live"
    } else if !f.primed {
        "Starting"
    } else {
        "OK"
    }
}

fn fail<T>(m: &str) -> Result<T, crate::Error> {
    Err(UserError(m.into()).into())
}

impl TabbedPage for AlertsPage {
    const PATH: &'static str = "/alerts";
    const TITLE: &'static str = "Social alerts";
    const SUB: &'static str = "Announce new posts, videos, streams and page changes from other places.";
    const NAV: NavItem = NavItem::Alerts;
    const AREA: &'static str = "Social alerts";
    const TABS: &'static [(&'static str, &'static str)] = &[("feeds", "Feeds"), ("templates", "Templates"), ("settings", "Settings")];

    async fn view(staff: &Staff, state: &WebState, tab: &'static str, q: &Fields) -> Result<View, crate::Error> {
        let gid = staff.bot.data.home_guild.get() as i64;
        let chans = text_channels(staff);
        let roles = pickable_roles(staff);
        Ok(match tab {
            "feeds" => {
                let feeds = store::feeds(&state.db, gid).await?;
                let edit: Option<i64> = q.get("edit").and_then(|v| v.parse().ok());
                let cur = edit.and_then(|id| feeds.iter().find(|f| f.id == id));
                let names = super::Names::of(staff);
                let rows: Vec<Vec<String>> = feeds
                    .iter()
                    .map(|f| {
                        let p = Platform::parse(&f.platform).map_or_else(|| f.platform.clone(), |p| p.label().to_string());
                        let why = if f.fails > 0 { format!("{}<br><span class=\"sub\">{}</span>", status(f), esc(&f.last_error)) } else { status(f).to_string() };
                        vec![f.id.to_string(), esc(&p), excerpt(&f.account), esc(&names.channels.get(&f.channel_id).map_or("deleted".to_string(), |c| format!("#{c}"))), why, format!(r#"<a class="btn ghost" href="/alerts?tab=feeds&amp;edit={}">Edit</a>"#, f.id), rm_toggle(&format!("rmv:{}", f.id))]
                    })
                    .collect();
                let list = if rows.is_empty() { r#"<p class="sub">No feeds yet.</p>"#.to_string() } else { table(&[("No.", true), ("Platform", false), ("Account", false), ("Channel", false), ("State", false), ("", false), ("Remove", false)], &rows) };
                let all: Vec<(String, String)> = Platform::ALL.iter().map(|p| (p.key().to_string(), p.label().to_string())).collect();
                let identity = match cur {
                    Some(f) => format!(r#"<p class="sub">Editing #{} on {}: {}</p>"#, f.id, esc(&f.platform), esc(&f.account)),
                    None => field("fp", "Platform", &select("fp", "fp", &all, "youtube")) + &field("fa", "Account: a name, handle or link (links for RSS, websites and X, TikTok, Instagram, Patreon and Ko-fi bridges)", &text("fa", "fa", "")),
                };
                let g = |f: fn(&store::Feed) -> &str| cur.map_or("", f).to_string();
                let form = hidden(cur.map_or(0, |f| f.id))
                    + &identity
                    + &field("fc", "Channel to announce in", &channel_select("fc", "fc", &chans, cur.map(|f| f.channel_id), "#"))
                    + &field("fr", "Role to ping (optional)", &channel_select("fr", "fr", &roles, cur.and_then(|f| f.role_id), "@"))
                    + &field("fl", "Name to show (optional)", &text("fl", "fl", &g(|f| &f.label)))
                    + &field("fk", "Only these kinds (empty means all): video, short, live, update or post", &text("fk", "fk", &g(|f| &f.kinds)))
                    + &field("fi", "Only posts with one of these words (optional, comma between)", &text("fi", "fi", &g(|f| &f.include_words)))
                    + &field("fx", "Skip posts with any of these words (optional)", &text("fx", "fx", &g(|f| &f.exclude_words)))
                    + &field("ft", "Template for this feed (optional; {title} {link} {author} {platform} {summary})", &area("ft", "ft", &g(|f| &f.template), 3))
                    + &if cur.is_some() { switch("fe", "Following", "Turn off to pause it.", cur.is_some_and(|f| f.enabled)) } else { String::new() };
                View {
                    html: row("Feeds", "Each feed is one account or page. Its first check records what is already there; after that, new things are announced. Websites compare the page's visible text, so pages that show a clock or ads will announce on every check.", Some(&format!("{} of {} feeds.", feeds.len(), store::MAX_FEEDS)), &list)
                        + &row(if cur.is_some() { "Edit feed" } else { "Add a feed" }, "Leave the account empty to add nothing. Twitch also needs its keys set on the bot.", None, &form),
                    shown: format!("{:?}", feeds.iter().map(|f| (f.id, &f.channel_id, f.role_id, &f.kinds, &f.include_words, &f.exclude_words, &f.template, &f.label, f.enabled, f.fails, f.live_since.is_some(), f.primed)).collect::<Vec<_>>()),
                    editable: true,
                }
            }
            "templates" => {
                let t = store::templates(&state.db, gid).await?;
                let body: String = Platform::ALL
                    .iter()
                    .map(|p| {
                        let cur = t.iter().find(|(k, _)| k == p.key()).map_or("", |(_, v)| v.as_str());
                        field(&format!("tp-{}", p.key()), p.label(), &area(&format!("tp-{}", p.key()), &format!("tp:{}", p.key()), cur, 2))
                    })
                    .collect();
                View {
                    html: row("Templates", "The text under each alert's title, per platform. {title} {link} {author} {platform} {summary} are filled in. Empty means the post's own summary. A feed's own template wins.", None, &body),
                    shown: format!("{t:?}"),
                    editable: true,
                }
            }
            _ => {
                let s = store::settings(&state.db, gid).await?;
                let keys = if fetch::twitch_ready() { "Twitch keys found." } else { "Twitch keys not set: Twitch feeds and clip details need TWITCH_CLIENT_ID and TWITCH_CLIENT_SECRET in the bot's environment." };
                let body = switch("sb", "Bundle the same post", "One message with \"also on\" when several platforms publish it within a day.", s.bundle)
                    + &switch("sr", "Stream recaps", "Announce when a Twitch stream ends, with its length and last category.", s.recaps)
                    + &switch("sc", "Clip submissions", "Members send Twitch clips with /clip.", s.clips_enabled)
                    + &field("cc", "Clips channel", &channel_select("cc", "cc", &chans, s.clips_channel, "#"));
                View { html: row("Settings", keys, None, &body), shown: format!("{}|{}|{}|{:?}", s.bundle, s.recaps, s.clips_enabled, s.clips_channel), editable: true }
            }
        })
    }

    async fn save(staff: &Staff, state: &WebState, inv: &Invoker<'_>, tab: &'static str, _q: &Fields, form: &Fields, done: &mut Vec<String>) -> Result<(), crate::Error> {
        let gid = staff.bot.data.home_guild.get() as i64;
        let chans = text_channels(staff);
        let roles = pickable_roles(staff);
        let get = |k: &str| form.get(k).map(|v| v.trim().to_string()).unwrap_or_default();
        match tab {
            "feeds" => {
                let feeds = store::feeds(&state.db, gid).await?;
                let target: i64 = get("id").parse().unwrap_or(0);
                let mut removed_target = false;
                for f in &feeds {
                    if on(form, &format!("rmv:{}", f.id)) {
                        let _ = sc::remove_core(inv, f.id).await?;
                        removed_target |= f.id == target;
                        done.push(format!("Feed #{} removed", f.id));
                    }
                }
                if removed_target {
                    return Ok(());
                }
                if target != 0 {
                    let Some(cur) = feeds.iter().find(|f| f.id == target) else { return fail("That feed no longer exists.") };
                    let role = chosen(form, "fr", &roles, cur.role_id);
                    let a = sc::EditArgs {
                        channel: chosen(form, "fc", &chans, Some(cur.channel_id)),
                        role,
                        clear_role: role.is_none() && cur.role_id.is_some(),
                        label: Some(get("fl")),
                        kinds: Some(get("fk")),
                        include: Some(get("fi")),
                        exclude: Some(get("fx")),
                        template: Some(form.get("ft").map(|t| t.replace("\r\n", "\n")).unwrap_or_default()),
                        enabled: Some(on(form, "fe")),
                    };
                    let _ = sc::edit_core(inv, target, a).await?;
                    done.push(format!("Feed #{target} saved"));
                    return Ok(());
                }
                let account = get("fa");
                if account.is_empty() {
                    return Ok(());
                }
                let Some(platform) = Platform::parse(&get("fp")) else { return fail("Pick a platform.") };
                let Some(channel) = chosen(form, "fc", &chans, None) else { return fail("Pick a channel to announce in.") };
                let _ = sc::add_core(inv, platform, &account, channel, chosen(form, "fr", &roles, None), Some(&get("fl"))).await?;
                done.push(format!("Feed added: {} {account}", platform.label()));
            }
            "templates" => {
                let now = store::templates(&state.db, gid).await?;
                for p in Platform::ALL {
                    let new = form.get(&format!("tp:{}", p.key())).map(|t| t.replace("\r\n", "\n").trim().to_string()).unwrap_or_default();
                    let old = now.iter().find(|(k, _)| k == p.key()).map_or("", |(_, v)| v.as_str());
                    if new != old {
                        let _ = sc::template_core(inv, p, &new).await?;
                        done.push(format!("{} template {}", p.label(), if new.is_empty() { "reset" } else { "changed" }));
                    }
                }
            }
            _ => {
                let s = store::settings(&state.db, gid).await?;
                let (b, r, c) = (on(form, "sb"), on(form, "sr"), on(form, "sc"));
                let ch = chosen(form, "cc", &chans, s.clips_channel);
                if b != s.bundle || r != s.recaps || c != s.clips_enabled || (ch.is_some() && ch != s.clips_channel) {
                    let _ = sc::setup_core(inv, Some(b), Some(r), Some(c), ch).await?;
                    done.push("Social alert settings saved".into());
                }
            }
        }
        Ok(())
    }
}

pub async fn get(staff: Staff, State(state): State<WebState>, Query(q): Query<Fields>) -> HttpResponse {
    tabbed::get::<AlertsPage>(&staff, &state, &q).await
}

pub async fn post(staff: Staff, State(state): State<WebState>, Query(q): Query<Fields>, Form(form): Form<Fields>) -> HttpResponse {
    tabbed::post::<AlertsPage>(&staff, &state, &q, &form).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removal_is_a_labelled_tick() {
        let t = rm_toggle("rmv:4");
        assert!(t.contains(r#"name="rmv:4""#) && t.contains(">Remove<") && t.contains(">Undo<"));
    }
}
