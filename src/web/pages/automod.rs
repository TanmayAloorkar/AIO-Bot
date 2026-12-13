//! AutoMod: the 13 rules, banned words and allowed sites.

use super::form::{area, field, group, int, on, picked, picker, row, select, switch, text, text_channels};
use super::permissions::pickable_roles;
use super::tabbed::{self, Fields, TabbedPage, View};
use super::Names;
use crate::automod::commands::{self as core, Targets};
use crate::automod::rules::{RuleAction, RuleConfig, RuleKind, WordEntry, WordKind};
use crate::automod::store;
use crate::duration::{format_duration, parse_duration};
use crate::invoker::Invoker;
use crate::web::auth::Staff;
use crate::web::html::{esc, NavItem};
use crate::web::WebState;
use crate::UserError;
use axum::extract::{Query, State};
use axum::response::Response;
use axum::Form;
use std::str::FromStr;

pub struct AutoMod;

const GROUPS: [&str; 4] = ["Words", "Spam", "Message shape", "Links"];
const ACTIONS: [RuleAction; 5] = [RuleAction::Delete, RuleAction::DeleteWarn, RuleAction::Timeout, RuleAction::Kick, RuleAction::Ban];

/// `new` when it differs from `cur`.
pub fn changed(cur: i32, new: Option<i64>) -> Option<i32> {
    new.map(|n| n as i32).filter(|n| *n != cur)
}

fn number_label(k: RuleKind, f: &str) -> (&'static str, &'static str) {
    match (k, f) {
        (RuleKind::FastMessages, "threshold") => ("Messages", "messages"),
        (RuleKind::RepeatedMessages, "threshold") => ("Repeats", "messages"),
        (RuleKind::FileSpam, "threshold") => ("Files", "files"),
        (RuleKind::MassMentions, "threshold") => ("Mentions in one message", "mentions"),
        (RuleKind::EmojiSpam, "threshold") => ("Emoji in one message", "emoji"),
        (RuleKind::SpoilerSpam, "threshold") => ("Spoilers in one message", "spoilers"),
        (RuleKind::Zalgo, "threshold") => ("Marks on one letter", "marks"),
        (RuleKind::AllCaps | RuleKind::WallsOfText, "threshold") => ("Only messages longer than", "characters"),
        (_, "window") => ("Within", "seconds"),
        (_, "percent") => ("Share of the message", "%"),
        (_, "extra") => ("Or more than", "characters"),
        _ => ("Threshold", ""),
    }
}

/// The number fields this rule uses (none for word and link rules).
pub fn numbers_html(c: &RuleConfig, disabled: bool) -> String {
    let d = if disabled { " disabled" } else { "" };
    core::settings_used(c.kind)
        .iter()
        .map(|f| {
            let v = match *f {
                "threshold" => c.threshold,
                "window" => c.window_secs,
                "percent" => c.percent,
                _ => c.extra,
            };
            let (label, unit) = number_label(c.kind, f);
            field(&format!("n-{f}"), label, &format!(r#"<span class="numf"><input class="in" type="number" id="n-{f}" name="{f}" value="{v}"{d}> <span class="sub">{unit}</span></span>"#))
        })
        .collect()
}

fn kind_of(q: &Fields) -> RuleKind {
    q.get("rule").and_then(|r| RuleKind::from_str(r).ok()).unwrap_or(RuleKind::BannedWords)
}

async fn rule(state: &WebState, gid: i64, k: RuleKind) -> Result<RuleConfig, crate::Error> {
    Ok(store::get_rules(&state.db, gid).await?.into_iter().find(|c| c.kind == k).unwrap_or_else(|| k.defaults()))
}

/// Lines the banned-word core would skip (bad regex), so the page can refuse instead of saving nothing.
pub fn bad_words(lines: &[&str]) -> Vec<String> {
    lines
        .iter()
        .filter(|l| match crate::automod::rules::parse_word_line(l) {
            Some(w) => w.kind == WordKind::Regex && crate::automod::matchers::compile_regex(&w.pattern).is_err(),
            None => true,
        })
        .map(|l| l.to_string())
        .collect()
}

/// The line the word cores parse back to this entry.
fn word_line(w: &WordEntry) -> String {
    if w.kind == WordKind::Regex { format!("/{}/", w.pattern) } else { w.pattern.clone() }
}

fn word_kind_label(k: WordKind) -> &'static str {
    match k {
        WordKind::Whole => "Whole word",
        WordKind::Wildcard => "Wildcard",
        WordKind::Regex => "Regex",
    }
}

fn rm(name: &str) -> String {
    format!(r#"<label class="btn ghost rm"><input type="checkbox" name="{name}" value="1"><span class="off">Remove</span><span class="on">Undo</span></label>"#)
}

impl TabbedPage for AutoMod {
    const PATH: &'static str = "/automod";
    const TITLE: &'static str = "AutoMod";
    const SUB: &'static str = "Rules that act on messages by themselves.";
    const NAV: NavItem = NavItem::AutoMod;
    const AREA: &'static str = "AutoMod";
    const TABS: &'static [(&'static str, &'static str)] = &[("rules", "Rules"), ("words", "Banned words"), ("sites", "Allowed sites")];

    async fn view(staff: &Staff, state: &WebState, tab: &'static str, q: &Fields) -> Result<View, crate::Error> {
        let gid = staff.bot.data.home_guild.get() as i64;
        Ok(match tab {
            "rules" => {
                let all = store::get_rules(&state.db, gid).await?;
                let k = kind_of(q);
                let c = all.iter().find(|c| c.kind == k).cloned().unwrap_or_else(|| k.defaults());
                let enabled_of = |k: RuleKind| all.iter().find(|c| c.kind == k).map_or(k.defaults().enabled, |c| c.enabled);
                let list: String = GROUPS
                    .iter()
                    .map(|g| {
                        let items: String = RuleKind::ALL
                            .iter()
                            .filter(|r| r.group() == *g)
                            .map(|r| {
                                let (cls, cur) = if *r == k { ("nav on", r#" aria-current="page""#) } else { ("nav", "") };
                                format!(r#"<a class="{cls}" href="/automod?tab=rules&amp;rule={}"{cur}><span>{}</span><span class="n">{}</span></a>"#, r.as_str(), r.label(), if enabled_of(*r) { "on" } else { "off" })
                            })
                            .collect();
                        format!(r#"<div class="cap">{g}</div>{items}"#)
                    })
                    .collect();
                let acts: Vec<(String, String)> = ACTIONS.iter().map(|a| (a.as_str().to_string(), a.label().to_string())).collect();
                let timeout = format_duration(chrono::Duration::seconds(c.timeout_secs)).replace(' ', "");
                let editor = switch("enabled", k.label(), "", c.enabled)
                    + &field("act", "Action", &select("act", "action", &acts, c.action.as_str()))
                    + &field("tmo", "Timeout length (for the Timeout action)", &text("tmo", "timeout", &timeout))
                    + &numbers_html(&c, false)
                    + &group("ign-r", "Ignore roles", &picker("ir", &pickable_roles(staff), &c.ignored_roles, "@"))
                    + &group("ign-c", "Ignore channels", &picker("ic", &text_channels(staff), &c.ignored_channels, "#"));
                let html = format!(r#"<div class="row"><div><h3>Rules</h3><p>13 rules. Pick one to edit it.</p><div class="rules">{list}</div></div><div>{editor}</div></div>"#);
                View { html, shown: format!("{c:?}"), editable: true }
            }
            "words" => {
                let words = store::list_words(&state.db, gid).await?;
                let rows: String = words.iter().enumerate().map(|(i, w)| format!("<tr><td>{}</td><td>{}</td><td>{}</td></tr>", esc(&w.pattern), word_kind_label(w.kind), rm(&format!("rm:{i}")))).collect();
                let table = if words.is_empty() { r#"<p class="empty">No banned words yet.</p>"#.to_string() } else { format!(r#"<table class="log"><thead><tr><th>Pattern</th><th>Match</th><th><span class="hidden">Remove</span></th></tr></thead><tbody>{rows}</tbody></table>"#) };
                let html = row("Banned words", "Used by the Banned words rule. A plain word matches whole words; a word with * is a wildcard; /pattern/ is a regex.", None, &(table + &field("add", "Add words, one per line", &area("add", "add", "", 3))));
                View { html, shown: format!("{words:?}"), editable: true }
            }
            _ => {
                let sites = store::list_sites(&state.db, gid).await?;
                let rows: String = sites.iter().enumerate().map(|(i, s)| format!("<tr><td>{}</td><td>{}</td></tr>", esc(s), rm(&format!("rm:{i}")))).collect();
                let table = if sites.is_empty() { r#"<p class="empty">No sites allowed yet: the Links rule removes every link.</p>"#.to_string() } else { format!(r#"<table class="log"><thead><tr><th>Site</th><th><span class="hidden">Remove</span></th></tr></thead><tbody>{rows}</tbody></table>"#) };
                let html = row("Allowed sites", "The Links rule lets these through.", None, &(table + &field("site", "Add a site", &text("site", "site", ""))));
                View { html, shown: format!("{sites:?}"), editable: true }
            }
        })
    }

    async fn save(staff: &Staff, state: &WebState, inv: &Invoker<'_>, tab: &'static str, q: &Fields, form: &Fields, done: &mut Vec<String>) -> Result<(), crate::Error> {
        let gid = staff.bot.data.home_guild.get() as i64;
        let n = Names::of(staff);
        match tab {
            "rules" => {
                let k = kind_of(q);
                let c = rule(state, gid, k).await?;
                let action = form.get("action").and_then(|a| RuleAction::from_str(a).ok()).unwrap_or(c.action);
                let tmo = form.get("timeout").map_or("", |t| t.trim());
                let tmo_secs = if tmo.is_empty() { None } else { Some(parse_duration(tmo)?) };
                if action != c.action || (action == RuleAction::Timeout && tmo_secs.is_some_and(|d| d.num_seconds() != c.timeout_secs)) {
                    let _ = core::set_action_core(inv, k, action, tmo_secs).await?;
                    done.push(format!("{}: action {}", k.label(), action.label()));
                }
                let used = core::settings_used(k);
                let get = |f: &str| if used.contains(&f) { int(form, f) } else { None };
                let (t, w, p, e) = (changed(c.threshold, get("threshold")), changed(c.window_secs, get("window")), changed(c.percent, get("percent")), changed(c.extra, get("extra")));
                if t.is_some() || w.is_some() || p.is_some() || e.is_some() {
                    let _ = core::set_settings_core(inv, k, t, w, p, e).await?;
                    done.push(format!("{}: numbers changed", k.label()));
                }
                let sorted = |v: &[i64]| {
                    let mut v = v.to_vec();
                    v.sort_unstable();
                    v
                };
                let ir = picked(form, "ir", &pickable_roles(staff), &c.ignored_roles);
                if ir != sorted(&c.ignored_roles) {
                    let _ = core::ignore_set_core(inv, k, Targets::Roles(ir.clone())).await?;
                    done.push(format!("{}: ignored roles {}", k.label(), if ir.is_empty() { "none".into() } else { ir.iter().map(|r| n.role(*r)).collect::<Vec<_>>().join(", ") }));
                }
                let ic = picked(form, "ic", &text_channels(staff), &c.ignored_channels);
                if ic != sorted(&c.ignored_channels) {
                    let _ = core::ignore_set_core(inv, k, Targets::Channels(ic.clone())).await?;
                    done.push(format!("{}: ignored channels changed", k.label()));
                }
                let enabled = on(form, "enabled");
                if enabled != c.enabled {
                    let _ = core::set_enabled_core(inv, k, enabled).await?;
                    done.push(format!("{} turned {}", k.label(), if enabled { "on" } else { "off" }));
                }
            }
            "words" => {
                let words = store::list_words(&state.db, gid).await?;
                let gone: Vec<String> = words.iter().enumerate().filter(|(i, _)| on(form, &format!("rm:{i}"))).map(|(_, w)| word_line(w)).collect();
                if !gone.is_empty() {
                    let _ = core::words_remove_core(inv, &gone.join(";")).await?;
                    done.push(format!("Banned words removed: {}", gone.len()));
                }
                let add: Vec<&str> = form.get("add").map_or("", String::as_str).lines().map(str::trim).filter(|l| !l.is_empty()).collect();
                if add.iter().any(|l| l.contains(';')) {
                    return Err(UserError("Words can't contain ; (put one word per line).".into()).into());
                }
                let bad = bad_words(&add);
                if !bad.is_empty() {
                    return Err(UserError(format!("These aren't valid patterns, so nothing was added: {}. Fix or remove them and save again.", bad.join(", "))).into());
                }
                if !add.is_empty() {
                    let _ = core::words_add_core(inv, &add.join(";")).await?;
                    done.push(format!("Banned words added: {}", add.len()));
                }
            }
            _ => {
                let sites = store::list_sites(&state.db, gid).await?;
                for (i, s) in sites.iter().enumerate() {
                    if on(form, &format!("rm:{i}")) {
                        let _ = core::sites_core(inv, s, false).await?;
                        done.push(format!("Allowed site removed: {s}"));
                    }
                }
                let add = form.get("site").map_or("", |s| s.trim());
                if !add.is_empty() {
                    let _ = core::sites_core(inv, add, true).await?;
                    done.push(format!("Allowed site added: {add}"));
                }
            }
        }
        Ok(())
    }
}

pub async fn get(staff: Staff, State(state): State<WebState>, Query(q): Query<Fields>) -> Response {
    tabbed::get::<AutoMod>(&staff, &state, &q).await
}

pub async fn post(staff: Staff, State(state): State<WebState>, Query(q): Query<Fields>, Form(form): Form<Fields>) -> Response {
    tabbed::post::<AutoMod>(&staff, &state, &q, &form).await
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::automod::rules::RuleKind;

    #[test]
    fn rule_numbers_only_used_fields() {
        let h = numbers_html(&RuleKind::FastMessages.defaults(), false);
        assert!(h.contains(r#"name="threshold""#) && h.contains(r#"name="window""#));
        assert!(!h.contains(r#"name="percent""#) && !h.contains(r#"name="extra""#));
        assert_eq!(numbers_html(&RuleKind::Links.defaults(), false), "");
    }

    #[test]
    fn bad_word_lines_are_named() {
        assert_eq!(bad_words(&["ok", "/[unclosed/", "*fine*"]), vec!["/[unclosed/".to_string()]);
    }

    #[test]
    fn changed_numbers_only() {
        assert_eq!(changed(5, Some(5)), None);
        assert_eq!(changed(5, Some(6)), Some(6));
        assert_eq!(changed(5, None), None);
    }
}
