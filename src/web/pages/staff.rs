//! Staff & modmail: modmail and appeals, the staff channel and Standby for helpers (Asteria ✶, trial staff).

use super::form::{categories, channel_select, checked, checks, chosen, field, group, int, on, picked, picker, row, switch, text_channels};
use super::permissions::{assignable_roles, pickable_roles};
use super::tabbed::{self, Fields, TabbedPage, View};
use super::Names;
use crate::invoker::Invoker;
use crate::staff::config::{self as core, RoleChange};
use crate::staff::ids::{SettingKey, ToggleKey};
use crate::staff::logic::StandbyCmd;
use crate::staff::store;
use crate::web::auth::Staff;
use crate::web::html::NavItem;
use crate::web::WebState;
use axum::extract::{Query, State};
use axum::response::Response;
use axum::Form;

pub struct StaffPage;


fn cmds() -> Vec<(&'static str, &'static str)> {
    StandbyCmd::ALL.iter().map(|c| (c.token(), c.token())).collect()
}

/// Same commands, whatever the order (the form lists them in a fixed order, the store in the order given).
pub fn same_set(a: &[String], b: &[String]) -> bool {
    let (mut a, mut b) = (a.to_vec(), b.to_vec());
    a.sort();
    b.sort();
    a == b
}

fn sorted(v: &[i64]) -> Vec<i64> {
    let mut v = v.to_vec();
    v.sort_unstable();
    v
}

fn roles_text(ids: &[i64], n: &Names) -> String {
    if ids.is_empty() { "none".into() } else { ids.iter().map(|r| n.role(*r)).collect::<Vec<_>>().join(", ") }
}

impl TabbedPage for StaffPage {
    const PATH: &'static str = "/staff";
    const TITLE: &'static str = "Staff & modmail";
    const SUB: &'static str = "Tickets, appeals, the staff board and Standby for helpers.";
    const NAV: NavItem = NavItem::Staff;
    const AREA: &'static str = "Staff";
    const TABS: &'static [(&'static str, &'static str)] = &[("mail", "Modmail & appeals"), ("standby", "Helpers & Standby")];

    async fn view(staff: &Staff, state: &WebState, tab: &'static str, _q: &Fields) -> Result<View, crate::Error> {
        let s = store::get_settings(&state.db, staff.bot.data.home_guild.get() as i64).await?;
        let roles = pickable_roles(staff);
        let chans = text_channels(staff);
        Ok(match tab {
            "mail" => View {
                html: row(
                    "Modmail",
                    "Members DM the bot; each conversation becomes a ticket.",
                    None,
                    &(switch("mm", "Modmail", "", s.modmail_enabled)
                        + &field("mc", "Inbox channel", &channel_select("mc", "mc", &chans, s.modmail_channel, "#"))
                        + &field("tc", "Ticket category", &channel_select("tc", "tc", &categories(staff), s.ticket_category, ""))
                        + &group("mr", "Roles that answer", &picker("mr", &roles, &s.modmail_roles, "@"))),
                ) + &row("Appeals", "Banned members can appeal from the DM.", None, &(switch("ap", "Appeals", "", s.appeals_enabled) + &field("cd", "Wait between appeals", &super::form::num("cd", "cd", s.appeal_cooldown_days.into(), "days")))),
                shown: format!("{}|{:?}|{:?}|{:?}|{}|{}", s.modmail_enabled, s.modmail_channel, s.ticket_category, s.modmail_roles, s.appeals_enabled, s.appeal_cooldown_days),
                editable: true,
            },
            _ => View {
                html: row("Staff channel", "Status board and staff alerts.", None, &field("sc", "Channel", &channel_select("sc", "sc", &chans, s.staff_channel, "#")))
                    + &row(
                        "Standby",
                        "Helpers (Asteria ✶, trial staff) get a few moderator commands for a while when the mods are away. Event Manager, Event Helper and The Bald Secretary are sub-staff with their own permissions and don't use Standby.",
                        None,
                        &(group("sub", "Helper roles (who may go on Standby)", &picker("sub", &roles, &s.substaff_roles, "@"))
                            + &field("sr", "Standby role (given while on Standby)", &channel_select("sr", "sr", &assignable_roles(staff), s.standby_role, "@"))
                            + &group("cmd", &format!("Commands while on Standby ({})", s.standby_role.map_or("no Standby role set".to_string(), |r| Names::of(staff).role(r))), &checks("cmd", &cmds(), &s.standby_commands))
                            + &field("max", "Longest session", &super::form::num("max", "max", s.standby_max_mins.into(), "minutes"))),
                    ),
                shown: format!("{:?}|{:?}|{:?}|{:?}|{}", s.staff_channel, s.substaff_roles, s.standby_role, s.standby_commands, s.standby_max_mins),
                editable: true,
            },
        })
    }

    async fn save(staff: &Staff, state: &WebState, inv: &Invoker<'_>, tab: &'static str, _q: &Fields, form: &Fields, done: &mut Vec<String>) -> Result<(), crate::Error> {
        let s = store::get_settings(&state.db, staff.bot.data.home_guild.get() as i64).await?;
        let n = Names::of(staff);
        let (chans, cats, roles, low) = (text_channels(staff), categories(staff), pickable_roles(staff), assignable_roles(staff));
        let chan = |id: Option<i64>| id.map_or("not set".into(), |c| n.channels.get(&c).map_or_else(|| "#deleted".into(), |x| format!("#{x}")));
        match tab {
            "mail" => {
                for (key, name, cur, what, list) in [(SettingKey::ModmailChannel, "mc", s.modmail_channel, "Modmail inbox", &chans), (SettingKey::TicketCategory, "tc", s.ticket_category, "Ticket category", &cats)] {
                    let new = chosen(form, name, list, cur);
                    if new != cur {
                        let _ = core::set_channel(inv, key, new).await?;
                        done.push(format!("{what}: {}", chan(new)));
                    }
                }
                let mr = picked(form, "mr", &roles, &s.modmail_roles);
                if mr != sorted(&s.modmail_roles) {
                    let _ = core::set_roles(inv, SettingKey::ModmailRoles, if mr.is_empty() { RoleChange::Clear } else { RoleChange::Set(mr.clone()) }).await?;
                    done.push(format!("Modmail roles: {}", roles_text(&mr, &n)));
                }
                if let Some(d) = int(form, "cd").filter(|d| *d != i64::from(s.appeal_cooldown_days)) {
                    let _ = core::set_appeal_cooldown(inv, d).await?;
                    done.push(format!("Appeal cooldown: {d} days"));
                }
                for (key, name, cur, what) in [(ToggleKey::Modmail, "mm", s.modmail_enabled, "Modmail"), (ToggleKey::Appeals, "ap", s.appeals_enabled, "Appeals")] {
                    if on(form, name) != cur {
                        let _ = core::toggle(inv, key, !cur).await?;
                        done.push(format!("{what} turned {}", if cur { "off" } else { "on" }));
                    }
                }
            }
            _ => {
                let sc = chosen(form, "sc", &chans, s.staff_channel);
                if sc != s.staff_channel {
                    let _ = core::set_channel(inv, SettingKey::StaffChannel, sc).await?;
                    done.push(format!("Staff channel: {}", chan(sc)));
                }
                let sub = picked(form, "sub", &roles, &s.substaff_roles);
                if sub != sorted(&s.substaff_roles) {
                    let _ = core::set_roles(inv, SettingKey::SubstaffRoles, if sub.is_empty() { RoleChange::Clear } else { RoleChange::Set(sub.clone()) }).await?;
                    done.push(format!("Helper roles: {}", roles_text(&sub, &n)));
                }
                let sr = chosen(form, "sr", &low, s.standby_role);
                if sr != s.standby_role {
                    let _ = core::set_standby_role(inv, sr).await?;
                    done.push(format!("Standby role: {}", sr.map_or("not set".into(), |r| n.role(r))));
                }
                let c = checked(form, "cmd", &cmds());
                if !same_set(&c, &s.standby_commands) {
                    let _ = core::set_standby_commands(inv, c.clone()).await?;
                    done.push(format!("Standby commands: {}", if c.is_empty() { "none".into() } else { c.join(", ") }));
                }
                if let Some(m) = int(form, "max").filter(|m| *m != i64::from(s.standby_max_mins)) {
                    let _ = core::set_standby_max(inv, m).await?;
                    done.push(format!("Longest Standby: {m} minutes"));
                }
            }
        }
        Ok(())
    }
}

pub async fn get(staff: Staff, State(state): State<WebState>, Query(q): Query<Fields>) -> Response {
    tabbed::get::<StaffPage>(&staff, &state, &q).await
}

pub async fn post(staff: Staff, State(state): State<WebState>, Query(q): Query<Fields>, Form(form): Form<Fields>) -> Response {
    tabbed::post::<StaffPage>(&staff, &state, &q, &form).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standby_commands_compared_as_a_set() {
        assert!(same_set(&["kick".to_string(), "warn".to_string()], &["warn".to_string(), "kick".to_string()]));
        assert!(!same_set(&["kick".to_string()], &["warn".to_string()]));
    }
}
