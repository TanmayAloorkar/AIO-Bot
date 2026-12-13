//! Cases & logs: log channels, punishment DMs, the warning ladder, warning decay and the nickname filter.

use super::form::{area, channel_select, chosen, field, int, num, on, row, switch, text, text_channels};
use super::tabbed::{self, Fields, TabbedPage, View};
use super::Names;
use crate::duration::{format_duration, parse_duration};
use crate::invoker::Invoker;
use crate::logging::{self, LogCategory};
use crate::moderation::cases::CaseKind;
use crate::moderation::commands::config_core as core;
use crate::moderation::ladder::{self, LadderAction, LadderRule};
use crate::moderation::templates::{self, TemplateVars};
use crate::web::auth::Staff;
use crate::web::html::{esc, NavItem};
use crate::web::WebState;
use crate::UserError;
use axum::extract::{Query, State};
use axum::response::Response;
use axum::Form;
use poise::serenity_prelude::ChannelId;

pub struct Cases;

fn cat_label(c: LogCategory) -> &'static str {
    match c {
        LogCategory::ModActions => "Mod actions",
        LogCategory::Messages => "Messages",
        LogCategory::JoinsLeaves => "Joins & leaves",
        LogCategory::MemberUpdates => "Member updates",
        LogCategory::Channels => "Channels",
        LogCategory::Roles => "Roles",
        LogCategory::Voice => "Voice",
        LogCategory::ExternalMod => "External mod actions",
    }
}

/// "3 of 8 logged" and, when some are off, which ones.
pub fn log_summary(set: &[(LogCategory, i64)]) -> String {
    let missing: Vec<String> = LogCategory::ALL.iter().filter(|c| !set.iter().any(|(s, _)| s == *c)).map(|c| cat_label(*c).to_lowercase()).collect();
    let mut s = format!("{} of {} logged", LogCategory::ALL.len() - missing.len(), LogCategory::ALL.len());
    if !missing.is_empty() {
        s.push_str(&format!("<br>Not logged: {}", esc(&missing.join(", "))));
    }
    s
}

const ACTIONS: [(&str, &str); 4] = [("timeout", "Timeout"), ("kick", "Kick"), ("tempban", "Tempban"), ("ban", "Ban")];

/// The ladder rows the form keeps (`w<i>`, `a<i>`, `d<i>`; `rm:<i>` drops a row; a row with no count is the empty add row).
pub fn ladder_from_form(form: &Fields) -> Result<Vec<LadderRule>, UserError> {
    let mut rows: Vec<LadderRule> = vec![];
    for i in 0..50 {
        let Some(w) = form.get(&format!("w{i}")) else { continue };
        if w.trim().is_empty() || form.contains_key(&format!("rm:{i}")) {
            continue;
        }
        let warn_count: i32 = w.trim().parse().map_err(|_| UserError(format!("\"{w}\" is not a number of warnings.")))?;
        let action = form.get(&format!("a{i}")).and_then(|a| LadderAction::parse(a)).ok_or_else(|| UserError("Pick an action for each step.".into()))?;
        let d = form.get(&format!("d{i}")).map_or("", |d| d.trim());
        let duration_secs = if d.is_empty() { None } else { Some(parse_duration(d)?.num_seconds()) };
        let r = LadderRule { warn_count, action, duration_secs };
        ladder::validate_rule(&r)?;
        if rows.iter().any(|x| x.warn_count == warn_count) {
            return Err(UserError(format!("Two steps use {warn_count} warnings. Each count can have one step.")));
        }
        rows.push(r);
    }
    rows.sort_by_key(|r| r.warn_count);
    Ok(rows)
}

/// What saving the DM box does: `None` nothing, `Some(None)` back to the default, `Some(Some(t))` new text.
/// An emptied box means "use the default", never an empty DM.
pub fn dm_change(text: &str, custom: Option<&str>, default: &str) -> Option<Option<String>> {
    let text = text.trim();
    if text.is_empty() {
        return custom.map(|_| None);
    }
    (text != custom.unwrap_or(default)).then(|| Some(text.to_string()))
}

/// The DM as a member would read it, with sample values, escaped.
pub fn preview(template: &str) -> String {
    let v = TemplateVars { action: "warn", reason: "spamming in #general", duration: Some("1h"), server: "Scarlms", case_number: 128, moderator: None };
    esc(&templates::render(template, &v))
}

fn kind_of(q: &Fields) -> CaseKind {
    let k = q.get("kind").map_or("", String::as_str);
    templates::dm_kinds().iter().copied().find(|c| c.as_str() == k).unwrap_or(templates::dm_kinds()[0])
}

fn chan_name(n: &Names, id: Option<i64>) -> String {
    id.map_or("off".into(), |c| n.channels.get(&c).map_or_else(|| "#deleted".into(), |x| format!("#{x}")))
}

fn dur_text(secs: Option<i64>) -> String {
    secs.map_or(String::new(), |s| format_duration(chrono::Duration::seconds(s)).replace(' ', ""))
}

impl TabbedPage for Cases {
    const PATH: &'static str = "/cases";
    const TITLE: &'static str = "Cases & logs";
    const SUB: &'static str = "Log channels, the messages members get, and what happens as warnings pile up.";
    const NAV: NavItem = NavItem::Cases;
    const AREA: &'static str = "Cases & logs";
    const TABS: &'static [(&'static str, &'static str)] = &[("logs", "Log channels"), ("dm", "DM messages"), ("ladder", "Ladder"), ("warns", "Warnings"), ("nick", "Nicknames")];

    async fn view(staff: &Staff, state: &WebState, tab: &'static str, q: &Fields) -> Result<View, crate::Error> {
        let gid = staff.bot.data.home_guild.get() as i64;
        let db = &state.db;
        Ok(match tab {
            "logs" => {
                let set = logging::list(db, gid).await?;
                let chans = text_channels(staff);
                let cur = |c: LogCategory| set.iter().find(|(s, _)| *s == c).map(|(_, id)| *id);
                let fields: String = LogCategory::ALL.iter().map(|c| field(&format!("lc-{}", c.as_str()), cat_label(*c), &channel_select(&format!("lc-{}", c.as_str()), c.as_str(), &chans, cur(*c), "#"))).collect();
                let html = row("Log channels", "Where each kind of event is posted. Leave one unset to stop logging it.", Some(&log_summary(&set)), &format!(r#"<div class="fgrid">{fields}</div>"#));
                View { html, shown: format!("{set:?}"), editable: true }
            }
            "dm" => {
                let kind = kind_of(q);
                let custom = templates::get(db, gid, kind).await?;
                let text_now = custom.clone().unwrap_or_else(|| templates::default_template(kind).to_string());
                let show_mod = crate::settings::get_or_create(db, gid).await?.dm_show_moderator;
                let kinds: String = templates::dm_kinds()
                    .iter()
                    .map(|k| {
                        let cur = if *k == kind { r#" aria-current="page" class="chip on""# } else { r#" class="chip""# };
                        format!(r#"<a href="/cases?tab=dm&amp;kind={}"{cur}>{}</a>"#, k.as_str(), k.label())
                    })
                    .collect();
                let reset = if custom.is_some() { r#"<button class="btn ghost" type="submit" name="reset" value="1">Reset to default</button>"# } else { r#"<span class="sub">Using the default text.</span>"# };
                let html = row("Message", "Sent to the member when they are punished. Variables: {server} {reason} {case} {duration} {moderator}.", None, &format!(r#"<nav class="chips" aria-label="Punishment">{kinds}</nav><div style="height:12px"></div>{}<div>{reset}</div>"#, field("dm-text", &format!("{} message", kind.label()), &area("dm-text", "text", &text_now, 5))))
                    + &row("Preview", "With sample values. Saved text shows here after Save.", None, &format!(r#"<div class="inset preview">{}</div>"#, preview(&text_now)))
                    + &row("Moderator's name", r#"Set on <a href="/permissions">Commands &amp; permissions</a>."#, None, &format!(r#"<p>{}</p>"#, if show_mod { "Shown in DMs." } else { "Hidden: DMs say \"a moderator\"." }));
                View { html, shown: format!("{}|{custom:?}", kind.as_str()), editable: true }
            }
            "ladder" => {
                let rules = ladder::list_rules(db, gid).await?;
                let opts: Vec<(String, String)> = ACTIONS.iter().map(|(v, l)| (v.to_string(), l.to_string())).collect();
                let line = |i: usize, r: Option<&LadderRule>| {
                    let w = r.map_or(String::new(), |r| r.warn_count.to_string());
                    let a = r.map_or("timeout", |r| r.action.as_str());
                    let rm = if r.is_some() { format!(r#"<label class="btn ghost rm"><input type="checkbox" name="rm:{i}" value="1"><span class="off">Remove</span><span class="on">Undo</span></label>"#) } else { r#"<span class="sub">new step</span>"#.into() };
                    format!(
                        r#"<tr><td><input class="in" type="number" name="w{i}" value="{w}" aria-label="Warnings" min="1"></td><td>{}</td><td><input class="in" type="text" name="d{i}" value="{}" aria-label="For how long" placeholder="—"></td><td>{rm}</td></tr>"#,
                        super::form::select(&format!("a{i}"), &format!("a{i}"), &opts, a),
                        esc(&dur_text(r.and_then(|r| r.duration_secs)))
                    )
                };
                let mut body: String = rules.iter().enumerate().map(|(i, r)| line(i, Some(r))).collect();
                body.push_str(&line(rules.len(), None));
                let html = row(
                    "Punishment ladder",
                    "What happens automatically when a member reaches a number of warnings. Timeout and tempban need a length like 1h or 1d; kick and ban take none. Fill the last row to add a step.",
                    None,
                    &format!(r#"<table class="log"><thead><tr><th>Warnings</th><th>Action</th><th>For</th><th><span class="hidden">Remove</span></th></tr></thead><tbody>{body}</tbody></table>"#),
                );
                View { html, shown: format!("{rules:?}"), editable: true }
            }
            "warns" => {
                let s = crate::settings::get_or_create(db, gid).await?;
                let html = row("Warning decay", "Old warnings stop counting toward the ladder. They stay in the case history.", None, &(switch("decay", "Warnings expire", "", s.warn_decay_enabled) + &field("decay-days", "Expire after", &num("decay-days", "days", s.warn_decay_days.into(), "days"))));
                View { html, shown: format!("{}|{}", s.warn_decay_enabled, s.warn_decay_days), editable: true }
            }
            _ => {
                let s = crate::settings::get_or_create(db, gid).await?;
                let html = row(
                    "Nickname filter",
                    "Renames members whose nickname breaks the rules. Checks on join and on every nickname change.",
                    None,
                    &(switch("filter", "Filter nicknames", "", s.nick_filter_enabled)
                        + &field("words", "Blocked words (comma or new line between)", &area("words", "words", &s.filtered_words.join(", "), 3))
                        + &field("hoist", "Hoisting characters", &text("hoist", "hoist", &s.hoist_chars))
                        + &field("fallback", "Rename to", &text("fallback", "fallback", &s.nick_fallback))),
                );
                View { html, shown: format!("{}|{:?}|{}|{}", s.nick_filter_enabled, s.filtered_words, s.hoist_chars, s.nick_fallback), editable: true }
            }
        })
    }

    async fn save(staff: &Staff, state: &WebState, inv: &Invoker<'_>, tab: &'static str, q: &Fields, form: &Fields, done: &mut Vec<String>) -> Result<(), crate::Error> {
        let gid = staff.bot.data.home_guild.get() as i64;
        let db = &state.db;
        let names = Names::of(staff);
        match tab {
            "logs" => {
                let set = logging::list(db, gid).await?;
                let chans = text_channels(staff);
                for c in LogCategory::ALL {
                    let cur = set.iter().find(|(s, _)| *s == c).map(|(_, id)| *id);
                    let new = chosen(form, c.as_str(), &chans, cur);
                    if new != cur {
                        let _ = core::set_log_channel(inv, Some(c), new.map(|x| ChannelId::new(x as u64))).await?;
                        done.push(format!("{} log: {}", cat_label(c), chan_name(&names, new)));
                    }
                }
            }
            "dm" => {
                let kind = kind_of(q);
                let custom = templates::get(db, gid, kind).await?;
                if on(form, "reset") {
                    if custom.is_some() {
                        let _ = core::set_dm_template(inv, kind, None).await?;
                        done.push(format!("{} DM: reset to default", kind.label()));
                    }
                } else {
                    let text = form.get("text").map_or(String::new(), |t| t.replace("\r\n", "\n"));
                    match dm_change(&text, custom.as_deref(), templates::default_template(kind)) {
                        None => {}
                        Some(None) => {
                            let _ = core::set_dm_template(inv, kind, None).await?;
                            done.push(format!("{} DM: reset to default", kind.label()));
                        }
                        Some(t) => {
                            let _ = core::set_dm_template(inv, kind, t).await?;
                            done.push(format!("{} DM text changed", kind.label()));
                        }
                    }
                }
            }
            "ladder" => {
                let new = ladder_from_form(form)?;
                let old = ladder::list_rules(db, gid).await?;
                for r in old.iter().filter(|r| !new.contains(r)) {
                    let _ = core::ladder_remove(inv, r.warn_count).await?;
                    if !new.iter().any(|n| n.warn_count == r.warn_count) {
                        done.push(format!("Ladder: removed the step at {} warnings", r.warn_count));
                    }
                }
                for r in new.iter().filter(|r| !old.contains(r)) {
                    let _ = core::ladder_add(inv, r.clone()).await?;
                    done.push(format!("Ladder: {}", core::describe_rule(r)));
                }
            }
            "warns" => {
                let s = crate::settings::get_or_create(db, gid).await?;
                let enabled = on(form, "decay");
                let days = int(form, "days").map(|d| d as i32).unwrap_or(s.warn_decay_days);
                if enabled != s.warn_decay_enabled || (enabled && days != s.warn_decay_days) {
                    let _ = core::set_decay(inv, enabled.then_some(days)).await?;
                    done.push(if enabled { format!("Warnings expire after {days} days") } else { "Warnings never expire".into() });
                }
            }
            _ => {
                let s = crate::settings::get_or_create(db, gid).await?;
                let filter = on(form, "filter");
                let words: Vec<String> = form.get("words").map_or("", String::as_str).split([',', '\n']).map(|w| w.trim().to_lowercase()).filter(|w| !w.is_empty()).collect();
                let hoist = form.get("hoist").cloned().unwrap_or_default();
                let fallback = form.get("fallback").map_or("", |f| f.trim()).to_string();
                if words != s.filtered_words {
                    let _ = core::set_nick_words(inv, words).await?;
                    done.push("Nickname blocked words changed".into());
                }
                if hoist != s.hoist_chars {
                    let _ = core::set_hoist(inv, hoist.clone()).await?;
                    done.push(format!("Hoisting characters: {hoist}"));
                }
                if fallback != s.nick_fallback {
                    let _ = core::set_fallback(inv, fallback.clone()).await?;
                    done.push(format!("Nickname fallback: {fallback}"));
                }
                if filter != s.nick_filter_enabled {
                    let _ = core::set_nick_filter(inv, filter).await?;
                    done.push(format!("Nickname filter {}", if filter { "on" } else { "off" }));
                }
            }
        }
        Ok(())
    }
}

pub async fn get(staff: Staff, State(state): State<WebState>, Query(q): Query<Fields>) -> Response {
    tabbed::get::<Cases>(&staff, &state, &q).await
}

pub async fn post(staff: Staff, State(state): State<WebState>, Query(q): Query<Fields>, Form(form): Form<Fields>) -> Response {
    tabbed::post::<Cases>(&staff, &state, &q, &form).await
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::logging::LogCategory;
    use crate::moderation::ladder::LadderAction;

    fn f(pairs: &[(&str, &str)]) -> Fields {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn log_summary_counts() {
        let s = log_summary(&[(LogCategory::ModActions, 1), (LogCategory::Messages, 2), (LogCategory::Voice, 3)]);
        assert!(s.starts_with("3 of 8 logged"), "{s}");
        assert!(s.contains("member updates") && !s.contains(": mod actions") && !s.contains(", mod actions,"), "{s}");
    }

    #[test]
    fn ladder_rows_from_form() {
        let rows = ladder_from_form(&f(&[("w0", "3"), ("a0", "timeout"), ("d0", "1h"), ("w1", "5"), ("a1", "kick"), ("d1", ""), ("rm:1", "1"), ("w2", ""), ("a2", "ban"), ("d2", "")])).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].warn_count, rows[0].action, rows[0].duration_secs), (3, LadderAction::Timeout, Some(3600)));
        let e = ladder_from_form(&f(&[("w0", "4"), ("a0", "tempban"), ("d0", "")])).unwrap_err();
        assert_eq!(e.0, "Tempban needs a duration.");
        let e = ladder_from_form(&f(&[("w0", "4"), ("a0", "kick"), ("w1", "4"), ("a1", "ban")])).unwrap_err();
        assert!(e.0.contains("4 warnings"), "{}", e.0);
    }

    #[test]
    fn dm_preview_escapes() {
        assert_eq!(dm_change("  ", Some("custom"), "d"), Some(None), "empty text resets");
        assert_eq!(dm_change("", None, "d"), None, "empty with default: nothing to do");
        assert_eq!(dm_change("same", Some("same"), "d"), None);
        assert_eq!(dm_change("new", None, "d"), Some(Some("new".into())));
        assert_eq!(dm_change("d", None, "d"), None, "typing the default changes nothing");
    }

    #[test]
    fn dm_preview_escapes_too() {
        let p = preview("Hi <script>x</script> in {server}, case {case}");
        assert!(p.contains("&lt;script&gt;") && p.contains("Scarlms") && p.contains("128"), "{p}");
    }
}
