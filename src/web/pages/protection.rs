//! Protection: raids, alt accounts, the new-account gate and anti-nuke (owner only).

use super::form::{checked, checks, field, group, int, on, picked, picker, row, select, switch};
use super::permissions::pickable_roles;
use super::tabbed::{self, Fields, TabbedPage, View};
use super::Names;
use crate::invoker::Invoker;
use crate::protection::commands::{self as core, NukeLimits, Points};
use crate::protection::store::{self, ProtectionSettings, TrustKind};
use crate::web::auth::Staff;
use crate::web::html::NavItem;
use crate::web::WebState;
use axum::extract::{Query, State};
use axum::response::Response;
use axum::Form;

pub struct Protection;

const RESPONSES: [(&str, &str); 5] = [("alert", "Alert staff"), ("quarantine", "Quarantine joiners"), ("lockdown", "Auto lockdown"), ("kick", "Kick joiners"), ("ban", "Ban joiners")];
const FILTERS: [(&str, &str); 2] = [("age", "New accounts only"), ("avatar", "Default avatar only")];
const ACTIONS: [(&str, &str); 4] = [("flag", "Flag to staff"), ("quarantine", "Quarantine"), ("kick", "Kick"), ("ban", "Ban")];

fn opts(v: &[(&str, &str)]) -> Vec<(String, String)> {
    v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
}

fn n(id: &str, name: &str, v: i32, unit: &str) -> String {
    super::form::num(id, name, v.into(), unit)
}

fn ch(cur: i32, form: &Fields, name: &str) -> Option<i32> {
    int(form, name).map(|v| v as i32).filter(|v| *v != cur)
}

/// Alt points that changed; `None` for the rest.
pub fn points_from(form: &Fields, s: &ProtectionSettings) -> Points {
    Points { age: ch(s.alt_pts_age, form, "p-age"), avatar: ch(s.alt_pts_avatar, form, "p-avatar"), name: ch(s.alt_pts_name, form, "p-name"), invite: ch(s.alt_pts_invite, form, "p-invite") }
}

const LIMITS: [(&str, &str); 6] = [("bans", "Bans"), ("kicks", "Kicks"), ("chan", "Channels deleted"), ("role", "Roles deleted"), ("hooks", "Webhooks created"), ("perms", "Dangerous permission grants")];

fn limit_of(s: &ProtectionSettings, k: &str) -> i32 {
    match k {
        "bans" => s.nuke_bans,
        "kicks" => s.nuke_kicks,
        "chan" => s.nuke_chan_del,
        "role" => s.nuke_role_del,
        "hooks" => s.nuke_webhooks,
        _ => s.nuke_perms,
    }
}

/// The anti-nuke tab; read-only (a disabled fieldset) unless `owner`.
pub fn nuke_html(s: &ProtectionSettings, users: &[(i64, String)], roles: &[(i64, String)], trusted: &[(TrustKind, i64)], owner: bool) -> String {
    let rows: String = LIMITS.iter().map(|(k, l)| format!("<tr><td>{l}</td><td>{}</td></tr>", n(&format!("l-{k}"), &format!("l-{k}"), limit_of(s, k), ""))).collect();
    let tu: Vec<i64> = trusted.iter().filter(|(k, _)| *k == TrustKind::User).map(|(_, i)| *i).collect();
    let tr: Vec<i64> = trusted.iter().filter(|(k, _)| *k == TrustKind::Role).map(|(_, i)| *i).collect();
    let body = row(
        "Anti-nuke",
        "Strips a staff member who does too much damage too fast.",
        Some(&format!("Example: {} bans inside {} seconds removes that member's roles and alerts the owner.", s.nuke_bans, s.nuke_window_secs)),
        &(switch("nuke", "Anti-nuke", "", s.nuke_enabled) + &field("l-window", "Within", &n("l-window", "l-window", s.nuke_window_secs, "seconds")) + &format!(r#"<table class="log"><thead><tr><th>Action</th><th>Limit</th></tr></thead><tbody>{rows}</tbody></table>"#)),
    ) + &row("Trusted", "Never counted by anti-nuke.", None, &(group("tu", "Users", &picker("tu", users, &tu, "@")) + &group("tr", "Roles", &picker("tr", roles, &tr, "@"))));
    if owner {
        body
    } else {
        format!(r#"<div class="notice">Only the server owner can change anti-nuke and the trusted list.</div><fieldset disabled style="border:0;padding:0;margin:0">{body}</fieldset>"#)
    }
}

fn sorted_ids(t: &[(TrustKind, i64)], k: TrustKind) -> Vec<i64> {
    let mut v: Vec<i64> = t.iter().filter(|(x, _)| *x == k).map(|(_, i)| *i).collect();
    v.sort_unstable();
    v
}

impl TabbedPage for Protection {
    const PATH: &'static str = "/protection";
    const TITLE: &'static str = "Protection";
    const SUB: &'static str = "Raids, alt accounts, new accounts and staff going rogue.";
    const NAV: NavItem = NavItem::Protection;
    const AREA: &'static str = "Protection";
    const TABS: &'static [(&'static str, &'static str)] = &[("raid", "Raids"), ("alts", "Alts"), ("gate", "Age gate"), ("nuke", "Anti-nuke")];

    async fn view(staff: &Staff, state: &WebState, tab: &'static str, _q: &Fields) -> Result<View, crate::Error> {
        let gid = staff.bot.data.home_guild.get() as i64;
        let s = store::get_settings(&state.db, gid).await?;
        Ok(match tab {
            "raid" => View {
                html: row(
                    "Raid detection",
                    "Many joins in a short time counts as a raid.",
                    None,
                    &(switch("on", "Detect raids", "", s.raid_enabled)
                        + &field("joins", "Trigger", &(n("joins", "joins", s.raid_joins, "joins in") + &n("secs", "secs", s.raid_secs, "seconds")))
                        + &group("resp", "Responses", &checks("resp", &RESPONSES, &s.raid_responses))
                        + &group("filt", "Only count joiners that match", &checks("filt", &FILTERS, &s.raid_filter))
                        + &field("fdays", "A new account is younger than", &n("fdays", "fdays", s.raid_filter_days, "days"))
                        + &field("end", "Raid ends after quiet for", &n("end", "end", s.raid_end_mins, "minutes"))),
                ),
                shown: format!("{}|{}|{}|{:?}|{:?}|{}|{}", s.raid_enabled, s.raid_joins, s.raid_secs, s.raid_responses, s.raid_filter, s.raid_filter_days, s.raid_end_mins),
                editable: true,
            },
            "alts" => {
                let pts = [("p-age", "New account", s.alt_pts_age), ("p-avatar", "Default avatar", s.alt_pts_avatar), ("p-name", "Suspicious name", s.alt_pts_name), ("p-invite", "Invite used by a flagged member", s.alt_pts_invite)];
                let rows: String = pts.iter().map(|(k, l, v)| format!("<tr><td>{l}</td><td>{}</td></tr>", n(k, k, *v, "points"))).collect();
                View {
                    html: row(
                        "Alt detection",
                        "Scores each joiner; a high score is flagged.",
                        Some(&format!("A brand-new account with a default avatar scores {}{}.", s.alt_pts_age + s.alt_pts_avatar, if s.alt_pts_age + s.alt_pts_avatar >= s.alt_threshold { ": acted on" } else { ": let in" })),
                        &(switch("on", "Detect alts", "", s.alt_enabled)
                            + &field("days", "New account means younger than", &n("days", "days", s.alt_days, "days"))
                            + &format!(r#"<table class="log"><thead><tr><th>Sign</th><th>Points</th></tr></thead><tbody>{rows}</tbody></table><div style="height:16px"></div>"#)
                            + &field("thr", "Act when the score reaches", &n("thr", "thr", s.alt_threshold, "points"))
                            + &field("aresp", "Response", &select("aresp", "aresp", &opts(&ACTIONS[..2]), &s.alt_response))),
                    ),
                    shown: format!("{}|{}|{}|{}|{}|{}|{}|{}", s.alt_enabled, s.alt_days, s.alt_pts_age, s.alt_pts_avatar, s.alt_pts_name, s.alt_pts_invite, s.alt_threshold, s.alt_response),
                    editable: true,
                }
            }
            "gate" => View {
                html: row(
                    "Account-age gate",
                    "Accounts younger than this are stopped at the door.",
                    None,
                    &(switch("on", "Gate new accounts", "", s.gate_enabled) + &field("gdays", "Minimum age", &n("gdays", "gdays", s.gate_days, "days")) + &field("gact", "Action", &select("gact", "gact", &opts(&ACTIONS), &s.gate_action))),
                ),
                shown: format!("{}|{}|{}", s.gate_enabled, s.gate_days, s.gate_action),
                editable: true,
            },
            _ => {
                let trusted = store::trusted(&state.db, gid).await?;
                let names = Names::of(staff);
                let mut users: Vec<(i64, String)> = names.users.into_iter().collect();
                users.sort_by_key(|u| u.1.to_lowercase());
                let owner = staff.facts.is_owner;
                View {
                    html: nuke_html(&s, &users, &pickable_roles(staff), &trusted, owner),
                    shown: format!("{}|{}|{}|{}|{}|{}|{}|{}|{trusted:?}", s.nuke_enabled, s.nuke_window_secs, s.nuke_bans, s.nuke_kicks, s.nuke_chan_del, s.nuke_role_del, s.nuke_webhooks, s.nuke_perms),
                    editable: owner,
                }
            }
        })
    }

    async fn save(staff: &Staff, state: &WebState, inv: &Invoker<'_>, tab: &'static str, _q: &Fields, form: &Fields, done: &mut Vec<String>) -> Result<(), crate::Error> {
        let gid = staff.bot.data.home_guild.get() as i64;
        let s = store::get_settings(&state.db, gid).await?;
        let flag = |cur: bool| Some(on(form, "on")).filter(|v| *v != cur);
        match tab {
            "raid" => {
                let (en, j, sec, fd, end) = (flag(s.raid_enabled), ch(s.raid_joins, form, "joins"), ch(s.raid_secs, form, "secs"), ch(s.raid_filter_days, form, "fdays"), ch(s.raid_end_mins, form, "end"));
                if en.is_some() || j.is_some() || sec.is_some() || fd.is_some() || end.is_some() {
                    let _ = core::raid_settings_core(inv, en, j, sec, fd, end).await?;
                    done.push("Raid detection settings changed".into());
                }
                let resp = checked(form, "resp", &RESPONSES);
                for (v, l) in RESPONSES {
                    let (was, now) = (s.raid_responses.iter().any(|r| r == v), resp.iter().any(|r| r == v));
                    if was != now {
                        let _ = core::raid_responses_core(inv, v, now).await?;
                        done.push(format!("Raid response {} {l}", if now { "added:" } else { "removed:" }));
                    }
                }
                let filt = checked(form, "filt", &FILTERS);
                for (v, l) in FILTERS {
                    let (was, now) = (s.raid_filter.iter().any(|r| r == v), filt.iter().any(|r| r == v));
                    if was != now {
                        let _ = core::raid_filter_core(inv, v, now).await?;
                        done.push(format!("Raid filter {} {l}", if now { "added:" } else { "removed:" }));
                    }
                }
            }
            "alts" => {
                let (en, d, t) = (flag(s.alt_enabled), ch(s.alt_days, form, "days"), ch(s.alt_threshold, form, "thr"));
                if en.is_some() || d.is_some() || t.is_some() {
                    let _ = core::alts_settings_core(inv, en, d, t).await?;
                    done.push("Alt detection settings changed".into());
                }
                let p = points_from(form, &s);
                if p.age.is_some() || p.avatar.is_some() || p.name.is_some() || p.invite.is_some() {
                    let _ = core::alts_points_core(inv, p).await?;
                    done.push("Alt points changed".into());
                }
                if let Some(r) = form.get("aresp").filter(|r| **r != s.alt_response) {
                    let _ = core::alts_response_core(inv, r).await?;
                    done.push(format!("Alt response: {r}"));
                }
            }
            "gate" => {
                let (d, a) = (ch(s.gate_days, form, "gdays"), form.get("gact").filter(|a| **a != s.gate_action));
                if d.is_some() || a.is_some() {
                    let _ = core::gate_settings_core(inv, d, a.map(String::as_str)).await?;
                    done.push("Age gate settings changed".into());
                }
                if let Some(v) = flag(s.gate_enabled) {
                    let _ = core::gate_enabled_core(inv, v).await?;
                    done.push(format!("Age gate turned {}", if v { "on" } else { "off" }));
                }
            }
            _ => {
                let lim = |k: &str| ch(limit_of(&s, k), form, &format!("l-{k}"));
                let l = NukeLimits { window: ch(s.nuke_window_secs, form, "l-window"), bans: lim("bans"), kicks: lim("kicks"), channel_deletes: lim("chan"), role_deletes: lim("role"), webhooks: lim("hooks"), perms: lim("perms") };
                if [l.window, l.bans, l.kicks, l.channel_deletes, l.role_deletes, l.webhooks, l.perms].iter().any(Option::is_some) {
                    let _ = core::nuke_limits_core(inv, l).await?;
                    done.push("Anti-nuke limits changed".into());
                }
                if let Some(v) = Some(on(form, "nuke")).filter(|v| *v != s.nuke_enabled) {
                    let _ = core::nuke_enabled_core(inv, v).await?;
                    done.push(format!("Anti-nuke turned {}", if v { "on" } else { "off" }));
                }
                let trusted = store::trusted(&state.db, gid).await?;
                let names = Names::of(staff);
                let users: Vec<(i64, String)> = names.users.iter().map(|(i, n)| (*i, n.clone())).collect();
                let roles = pickable_roles(staff);
                for (kind, key) in [(TrustKind::User, "tu"), (TrustKind::Role, "tr")] {
                    let (old, new) = (sorted_ids(&trusted, kind), picked(form, key, if kind == TrustKind::Role { &roles } else { &users }, &sorted_ids(&trusted, kind)));
                    for id in new.iter().filter(|i| !old.contains(i)).map(|i| (*i, true)).chain(old.iter().filter(|i| !new.contains(i)).map(|i| (*i, false))) {
                        let _ = core::trust_core(inv, kind, id.0, id.1).await?;
                        let who = if kind == TrustKind::Role { names.role(id.0) } else { format!("@{}", names.user(id.0)) };
                        done.push(format!("Trusted {} {who}", if id.1 { "added:" } else { "removed:" }));
                    }
                }
            }
        }
        Ok(())
    }
}

pub async fn get(staff: Staff, State(state): State<WebState>, Query(q): Query<Fields>) -> Response {
    tabbed::get::<Protection>(&staff, &state, &q).await
}

pub async fn post(staff: Staff, State(state): State<WebState>, Query(q): Query<Fields>, Form(form): Form<Fields>) -> Response {
    tabbed::post::<Protection>(&staff, &state, &q, &form).await
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::protection::store::ProtectionSettings;

    fn f(pairs: &[(&str, &str)]) -> Fields {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn settings() -> ProtectionSettings {
        ProtectionSettings {
            guild_id: 1, raid_enabled: true, raid_joins: 10, raid_secs: 30, raid_responses: vec!["alert".into()], raid_filter: vec![], raid_filter_days: 7, raid_end_mins: 10,
            alt_enabled: true, alt_days: 14, alt_pts_age: 40, alt_pts_avatar: 20, alt_pts_name: 20, alt_pts_invite: 30, alt_threshold: 60, alt_response: "flag".into(),
            gate_enabled: false, gate_days: 7, gate_action: "quarantine".into(),
            nuke_enabled: true, nuke_window_secs: 60, nuke_bans: 3, nuke_kicks: 5, nuke_chan_del: 2, nuke_role_del: 2, nuke_webhooks: 3, nuke_perms: 2,
        }
    }

    #[test]
    fn only_changed_points() {
        let s = settings();
        let p = points_from(&f(&[("p-age", &s.alt_pts_age.to_string()), ("p-avatar", "33")]), &s);
        assert_eq!((p.age, p.avatar, p.name, p.invite), (None, Some(33), None, None));
    }

    #[test]
    fn nuke_view_read_only_for_non_owner() {
        let s = settings();
        let h = nuke_html(&s, &[], &[], &[], false);
        assert!(h.contains("<fieldset disabled") && h.contains("Only the server owner"), "{h}");
        assert!(!nuke_html(&s, &[], &[], &[], true).contains("<fieldset disabled"));
    }
}
