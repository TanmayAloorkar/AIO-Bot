//! Engagement › Giveaways: running and scheduled giveaways, history with rerolls, and settings.

use super::form::{channel_select, chosen, field, int, num, on, row, switch, text, text_channels};
use super::permissions::pickable_roles;
use super::roles::{excerpt, table};
use super::tabbed::{self, Fields, TabbedPage, View};
use crate::engage::giveaways::commands as gc;
use crate::engage::giveaways::store;
use crate::invoker::Invoker;
use crate::web::auth::Staff;
use crate::web::html::NavItem;
use crate::web::WebState;
use axum::extract::{Query, State};
use axum::response::Response as HttpResponse;
use axum::Form;

pub struct GiveawaysPage;

/// A staged action: ticked here, applied on Save.
fn tick(name: &str, label: &str) -> String {
    format!(r#"<label class="btn ghost rm"><input type="checkbox" name="{name}" value="1"><span class="off">{label}</span><span class="on">Undo</span></label>"#)
}

impl TabbedPage for GiveawaysPage {
    const PATH: &'static str = "/giveaways";
    const TITLE: &'static str = "Giveaways";
    const SUB: &'static str = "Start, end, reroll and manage giveaways.";
    const NAV: NavItem = NavItem::Giveaways;
    const AREA: &'static str = "Giveaways";
    const TABS: &'static [(&'static str, &'static str)] = &[("running", "Running & scheduled"), ("history", "History"), ("settings", "Settings")];

    async fn view(staff: &Staff, state: &WebState, tab: &'static str, _q: &Fields) -> Result<View, crate::Error> {
        let gid = staff.bot.data.home_guild.get() as i64;
        let chans = text_channels(staff);
        let roles = pickable_roles(staff);
        Ok(match tab {
            "running" => {
                let list = store::active(&state.db, gid).await?;
                let mut rows = vec![];
                for g in &list {
                    let n = store::entry_count(&state.db, g.id).await?;
                    let when = if g.status == "scheduled" { format!("starts {}", g.start_at.format("%d %b %H:%M UTC")) } else { format!("ends {}", g.ends_at.format("%d %b %H:%M UTC")) };
                    let end = if g.status == "running" { tick(&format!("end:{}", g.id), "End now") } else { String::new() };
                    rows.push(vec![g.id.to_string(), excerpt(&g.prize), when, n.to_string(), end, tick(&format!("cx:{}", g.id), "Cancel")]);
                }
                let current = if rows.is_empty() { r#"<p class="sub">No giveaways running or scheduled.</p>"#.to_string() } else { table(&[("No.", true), ("Prize", false), ("When", false), ("Entries", true), ("End", false), ("Cancel", false)], &rows) };
                let start = field("gp", "Prize (up to 100 characters)", &text("gp", "gp", ""))
                    + &field("gd", "How long, like 2h, 1d or 1w", &text("gd", "gd", "1d"))
                    + &field("gw", "Winners (1 to 20)", &num("gw", "gw", 1, ""))
                    + &field("gc", "Channel (leave unset for the default)", &channel_select("gc", "gc", &chans, None, "#"))
                    + &field("gr", "Members need this role (optional)", &channel_select("gr", "gr", &roles, None, "@"))
                    + &field("gl", "Minimum level (0 for none)", &num("gl", "gl", 0, ""))
                    + &field("gm", "Minimum points (0 for none)", &num("gm", "gm", 0, ""))
                    + &field("gy", "Minimum days in the server (0 for none)", &num("gy", "gy", 0, "days"))
                    + &field("gs", "Start later, like 3h (leave empty to start now)", &text("gs", "gs", ""));
                View {
                    html: row("Running and scheduled", "End one now to pick its winners, or cancel it to pick nobody. Both happen when you save.", Some(&format!("{} of 25.", list.len())), &current)
                        + &row("Start a giveaway", "Leave the prize empty to start nothing. Members enter with a button; requirements are checked when they press it and again at the draw.", None, &start),
                    shown: format!("{:?}", list.iter().map(|g| (g.id, g.status.clone())).collect::<Vec<_>>()),
                    editable: true,
                }
            }
            "history" => {
                let list = store::recent(&state.db, gid, 10).await?;
                let mut rows = vec![];
                for g in &list {
                    let w = store::winners(&state.db, g.id).await?.len();
                    rows.push(vec![g.id.to_string(), excerpt(&g.prize), crate::web::html::esc(&g.status), w.to_string(), if g.status == "ended" { tick(&format!("rr:{}", g.id), "Reroll one") } else { String::new() }]);
                }
                let body = if rows.is_empty() { r#"<p class="sub">No finished giveaways yet.</p>"#.to_string() } else { table(&[("No.", true), ("Prize", false), ("Status", false), ("Winners", true), ("Reroll", false)], &rows) };
                View { html: row("History", "The last ten giveaways. A reroll picks one new winner from the entrants who still qualify and haven't won this giveaway.", None, &body), shown: format!("{:?}", list.iter().map(|g| (g.id, g.status.clone())).collect::<Vec<_>>()), editable: true }
            }
            _ => {
                let s = store::settings(&state.db, gid).await?;
                let body = field("sm", "Giveaway manager role (optional)", &channel_select("sm", "sm", &roles, s.manager_role, "@"))
                    + &field("sc", "Default channel", &channel_select("sc", "sc", &chans, s.default_channel, "#"))
                    + &switch("sd", "Tell winners by direct message", "", s.dm_winners);
                View { html: row("Settings", "Members with the manager role can run giveaway commands and nothing else.", None, &body) + &row("How entries work", "Entries are button presses. Requirements are checked on entry and again at the draw, so a member who left or lost a role can't win.", None, ""), shown: format!("{:?}|{:?}|{}", s.manager_role, s.default_channel, s.dm_winners), editable: true }
            }
        })
    }

    async fn save(staff: &Staff, state: &WebState, inv: &Invoker<'_>, tab: &'static str, _q: &Fields, form: &Fields, done: &mut Vec<String>) -> Result<(), crate::Error> {
        let gid = staff.bot.data.home_guild.get() as i64;
        let chans = text_channels(staff);
        let roles = pickable_roles(staff);
        let get = |k: &str| form.get(k).map(|v| v.trim().to_string()).unwrap_or_default();
        match tab {
            "running" => {
                // One action failing (say, it ended a moment ago) is reported and doesn't stop the rest.
                for g in store::active(&state.db, gid).await? {
                    let (res, ok) = if on(form, &format!("cx:{}", g.id)) {
                        (gc::cancel_core(inv, g.id).await, "cancelled")
                    } else if on(form, &format!("end:{}", g.id)) {
                        (gc::end_core(inv, g.id).await, "ended")
                    } else {
                        continue;
                    };
                    done.push(match res {
                        Ok(_) => format!("Giveaway {} {ok}", g.id),
                        Err(e) => format!("Giveaway {}: {}", g.id, e.downcast_ref::<crate::UserError>().map_or("something went wrong".to_string(), |u| u.0.clone())),
                    });
                }
                let prize = get("gp");
                if !prize.is_empty() {
                    let (ch, role) = (chosen(form, "gc", &chans, None), chosen(form, "gr", &roles, None));
                    let reqs = (role, int(form, "gl").unwrap_or(0), int(form, "gm").unwrap_or(0), int(form, "gy").unwrap_or(0));
                    let _ = gc::start_core(inv, ch, &prize, &get("gd"), int(form, "gw").unwrap_or(1), reqs, Some(&get("gs"))).await?;
                    done.push("Giveaway started".into());
                }
            }
            "history" => {
                for g in store::recent(&state.db, gid, 10).await? {
                    if on(form, &format!("rr:{}", g.id)) {
                        done.push(match gc::reroll_core(inv, g.id, Some(1)).await {
                            Ok(_) => format!("Giveaway {} rerolled", g.id),
                            Err(e) => format!("Giveaway {}: {}", g.id, e.downcast_ref::<crate::UserError>().map_or("something went wrong".to_string(), |u| u.0.clone())),
                        });
                    }
                }
            }
            _ => {
                let s = store::settings(&state.db, gid).await?;
                for (field, cur, which) in [("sm", s.manager_role, "manager_role"), ("sc", s.default_channel, "default_channel")] {
                    if cur.is_some() && form.get(field).is_some_and(|v| v.is_empty()) {
                        gc::clear_core(inv, which).await?;
                        done.push("Setting cleared".into());
                    }
                }
                let (role, ch, dm) = (chosen(form, "sm", &roles, s.manager_role), chosen(form, "sc", &chans, s.default_channel), on(form, "sd"));
                if (role.is_some() && role != s.manager_role) || (ch.is_some() && ch != s.default_channel) || dm != s.dm_winners {
                    let _ = gc::settings_core(inv, role, ch, Some(dm)).await?;
                    done.push("Giveaway settings saved".into());
                }
            }
        }
        Ok(())
    }
}

pub async fn get(staff: Staff, State(state): State<WebState>, Query(q): Query<Fields>) -> HttpResponse {
    tabbed::get::<GiveawaysPage>(&staff, &state, &q).await
}

pub async fn post(staff: Staff, State(state): State<WebState>, Query(q): Query<Fields>, Form(form): Form<Fields>) -> HttpResponse {
    tabbed::post::<GiveawaysPage>(&staff, &state, &q, &form).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn staged_actions_are_labelled_ticks() {
        let t = tick("end:3", "End now");
        assert!(t.contains(r#"name="end:3""#) && t.contains(">End now<") && t.contains(">Undo<"));
    }
}
