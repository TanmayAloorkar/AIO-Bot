//! Utility › Scheduling: server time and quiet hours, auto messages, birthdays and polls.

use super::form::{area, channel_select, chosen, field, int, num, on, row, select, switch, text, text_channels};
use super::permissions::assignable_roles;
use super::roles::{hidden, opts, table};
use super::tabbed::{self, Fields, TabbedPage, View};
use super::Names;
use crate::invoker::Invoker;
use crate::utility::schedule::commands as sc;
use crate::utility::schedule::logic;
use crate::utility::schedule::store::{self, ScheduleSettings};
use crate::web::auth::Staff;
use crate::web::html::{esc, NavItem};
use crate::web::WebState;
use crate::UserError;
use axum::extract::{Query, State};
use axum::response::Response as HttpResponse;
use axum::Form;
use chrono::Utc;

pub struct SchedulePage;

fn fail<T>(m: &str) -> Result<T, crate::Error> {
    Err(UserError(m.into()).into())
}

/// A staged action: a tick shown as a button, applied when the page is saved.
fn tick(name: &str, label: &str, undo: &str) -> String {
    format!(r#"<label class="btn ghost rm"><input type="checkbox" name="{name}" value="1"><span class="off">{label}</span><span class="on">{undo}</span></label>"#)
}

fn edit_link(id: i64) -> String {
    format!(r#"<a class="btn ghost" href="/schedule?tab=autos&amp;edit={id}">Edit</a>"#)
}

/// The settings sentence under "Server time".
pub fn time_summary(s: &ScheduleSettings, now: chrono::DateTime<Utc>) -> String {
    let t = logic::server_time(now, s.utc_offset_mins);
    format!("Server time now: {}.", t.format("%H:%M"))
}

impl TabbedPage for SchedulePage {
    const PATH: &'static str = "/schedule";
    const TITLE: &'static str = "Scheduling";
    const SUB: &'static str = "Server time, quiet hours, auto messages, birthdays and polls.";
    const NAV: NavItem = NavItem::Schedule;
    const AREA: &'static str = "Scheduling";
    const TABS: &'static [(&'static str, &'static str)] = &[("time", "Time & quiet hours"), ("autos", "Auto messages"), ("birthdays", "Birthdays"), ("polls", "Polls")];

    async fn view(staff: &Staff, state: &WebState, tab: &'static str, q: &Fields) -> Result<View, crate::Error> {
        let gid = staff.bot.data.home_guild.get() as i64;
        let names = Names::of(staff);
        let chans = text_channels(staff);
        let s = store::settings(&state.db, gid).await?;
        Ok(match tab {
            "time" => View {
                html: row(
                    "Server time",
                    "Clock times on this page and in the commands use this. There is no daylight saving: change it when the clocks change.",
                    Some(&time_summary(&s, Utc::now())),
                    &field("of", "UTC offset (minutes, -720 to 840)", &num("of", "of", s.utc_offset_mins.into(), "minutes")),
                ) + &row(
                    "Quiet hours",
                    "Holds auto messages that respect it, and birthday posts, until the window ends. Reminders, polls and moderation are never held.",
                    None,
                    &(switch("qe", "Hold posts during quiet hours", "", s.quiet_enabled)
                        + &field("qs", "From (HH:MM)", &text("qs", "qs", &logic::fmt_hhmm(s.quiet_start)))
                        + &field("qt", "Until (HH:MM)", &text("qt", "qt", &logic::fmt_hhmm(s.quiet_end)))),
                ),
                shown: format!("{s:?}"),
                editable: true,
            },
            "autos" => {
                let all = store::auto_messages(&state.db, gid).await?;
                let edit: Option<i64> = q.get("edit").and_then(|v| v.parse().ok());
                let cur = edit.and_then(|id| all.iter().find(|a| a.id == id));
                let rows: Vec<Vec<String>> = all
                    .iter()
                    .map(|a| {
                        vec![
                            format!("<code>{}</code>", esc(&a.name)),
                            esc(&names.channels.get(&a.channel_id).map_or("deleted".to_string(), |c| format!("#{c}"))),
                            esc(&logic::describe_schedule(a)),
                            esc(&logic::server_time(a.next_run, s.utc_offset_mins).format("%d %b %H:%M").to_string()),
                            if a.enabled { "On".into() } else { "Off".into() },
                            edit_link(a.id),
                            tick(&format!("rmv:{}", a.id), "Remove", "Undo"),
                        ]
                    })
                    .collect();
                let list = if rows.is_empty() { r#"<p class="sub">No auto messages yet.</p>"#.to_string() } else { table(&[("Name", false), ("Channel", false), ("Runs", false), ("Next", false), ("State", false), ("", false), ("Remove", false)], &rows) };
                let (kind, value) = match cur {
                    Some(a) if a.daily_at.is_some() => ("daily", logic::fmt_hhmm(a.daily_at.unwrap_or(0))),
                    Some(a) => ("every", a.every_mins.unwrap_or(60).to_string()),
                    None => ("every", "360".into()),
                };
                let form = hidden(cur.map_or(0, |a| a.id))
                    + &field("an", "Name (lowercase letters, digits, - and _)", &text("an", "an", cur.map_or("", |a| a.name.as_str())))
                    + &field("ac", "Channel", &channel_select("ac", "ac", &chans, cur.map(|a| a.channel_id), "#"))
                    + &field("ak", "Schedule", &select("ak", "ak", &opts(&[("every", "Every N minutes"), ("daily", "Daily at a time")]), kind))
                    + &field("av", "Minutes (5 to 10080) or time (HH:MM)", &text("av", "av", &value))
                    + &field("at", "Message (never pings anyone)", &area("at", "at", cur.map_or("", |a| a.text.as_str()), 4))
                    + &switch("ae", "Send as an embed", "", cur.is_some_and(|a| a.embed))
                    + &field("ai", "Embed title", &text("ai", "ai", cur.map_or("", |a| a.title.as_str())))
                    + &switch("ad", "Delete the previous post first", "", cur.is_some_and(|a| a.delete_previous))
                    + &switch("aq", "Hold during quiet hours", "", cur.is_none_or(|a| a.quiet))
                    + &switch("an_on", "Turned on", "", cur.is_none_or(|a| a.enabled));
                View {
                    html: row("Auto messages", "Posted on a schedule. A restart posts a missed run once, then follows the schedule.", Some(&format!("{} of 20 messages. Times are server time.", all.len())), &list)
                        + &row(if cur.is_some() { "Edit auto message" } else { "Add or replace" }, "Leave the name empty to change nothing here. A name that exists is replaced.", None, &form),
                    // Only what staff can edit: the planned run and last message id change on their own as messages post.
                    shown: format!("{:?}|{}", all.iter().map(|a| (a.id, &a.name, a.channel_id, &a.text, a.embed, &a.title, a.every_mins, a.daily_at, a.delete_previous, a.quiet, a.enabled)).collect::<Vec<_>>(), s.utc_offset_mins),
                    editable: true,
                }
            }
            "birthdays" => {
                let count = store::birthdays(&state.db, gid).await?.len();
                let roles = assignable_roles(staff);
                let role_opts: Vec<(String, String)> = std::iter::once((String::new(), "— none —".to_string())).chain(roles.iter().map(|(i, n)| (i.to_string(), format!("@{n}")))).collect();
                let cur_role = s.birthday_role.map_or(String::new(), |r| r.to_string());
                let role_opts = if s.birthday_role.is_some_and(|r| !roles.iter().any(|(i, _)| *i == r)) { [role_opts, vec![(cur_role.clone(), "@deleted".into())]].concat() } else { role_opts };
                View {
                    html: row(
                        "Birthdays",
                        "Members add theirs with /birthday set; only the day and month are kept. Posts wait for quiet hours to end.",
                        Some(&format!("{count} birthday{} saved.", if count == 1 { "" } else { "s" })),
                        &(switch("be", "Announce birthdays", "", s.birthday_enabled)
                            + &field("bc", "Channel", &channel_select("bc", "bc", &chans, s.birthday_channel, "#"))
                            + &field("br", "Birthday role for the day (optional)", &select("br", "br", &role_opts, &cur_role))
                            + &field("bh", "Announce at (hour, 0 to 23, server time)", &num("bh", "bh", s.birthday_hour.into(), "o'clock"))
                            + &field("bm", "Message ({mention} {user} {server})", &text("bm", "bm", &s.birthday_text))),
                    ),
                    shown: format!("{s:?}|{count}"),
                    editable: true,
                }
            }
            _ => {
                let open = store::open_polls(&state.db, gid).await?;
                let rows: Vec<Vec<String>> = open
                    .iter()
                    .map(|p| {
                        vec![
                            esc(&p.question),
                            esc(&names.channels.get(&p.channel_id).map_or("deleted".to_string(), |c| format!("#{c}"))),
                            esc(&p.kind),
                            esc(&p.ends_at.map_or("when ended".to_string(), |e| logic::server_time(e, s.utc_offset_mins).format("%d %b %H:%M").to_string())),
                            tick(&format!("end:{}", p.id), "End now", "Undo"),
                        ]
                    })
                    .collect();
                let list = if rows.is_empty() { r#"<p class="sub">No open polls.</p>"#.to_string() } else { table(&[("Question", false), ("Channel", false), ("Kind", false), ("Ends", false), ("End now", false)], &rows) };
                let form = field("pq", "Question", &text("pq", "pq", ""))
                    + &field("po", "Options, one per line (2 to 10)", &area("po", "po", "", 4))
                    + &field("pk", "Kind", &select("pk", "pk", &opts(&[("single", "Single choice"), ("multiple", "Multiple choice"), ("ranked", "Ranked choice")]), "single"))
                    + &field("pd", "Ends after (minutes, empty = never)", &text("pd", "pd", ""))
                    + &field("pc", "Channel", &channel_select("pc", "pc", &chans, None, "#"))
                    + &switch("pa", "Anonymous", "Never shows who voted.", false);
                View {
                    html: row("Polls", "Ending a poll posts the result on its message. Votes are counted live.", Some(&format!("{} of 10 polls open.", open.len())), &list)
                        + &row("Start a poll", "Leave the question empty to change nothing here.", None, &form),
                    shown: format!("{open:?}"),
                    editable: true,
                }
            }
        })
    }

    async fn save(staff: &Staff, state: &WebState, inv: &Invoker<'_>, tab: &'static str, _q: &Fields, form: &Fields, done: &mut Vec<String>) -> Result<(), crate::Error> {
        let gid = staff.bot.data.home_guild.get() as i64;
        let chans = text_channels(staff);
        let get = |k: &str| form.get(k).map(|v| v.trim().to_string()).unwrap_or_default();
        match tab {
            "time" => {
                let s = store::settings(&state.db, gid).await?;
                if let Some(o) = int(form, "of").filter(|o| *o != i64::from(s.utc_offset_mins)) {
                    let o = i32::try_from(o).unwrap_or(i32::MAX);
                    let _ = sc::timezone_core(inv, o).await?;
                    done.push(format!("UTC offset: {o} minutes"));
                }
                let (qs, qt) = (get("qs"), get("qt"));
                let enabled = on(form, "qe");
                if enabled != s.quiet_enabled || qs != logic::fmt_hhmm(s.quiet_start) || qt != logic::fmt_hhmm(s.quiet_end) {
                    sc::quiet_save_core(inv, enabled, &qs, &qt).await?;
                    done.push(if enabled { format!("Quiet hours: {qs} to {qt}") } else { "Quiet hours off".into() });
                }
            }
            "autos" => {
                let all = store::auto_messages(&state.db, gid).await?;
                let target = int(form, "id").unwrap_or(0);
                let mut removed_target = false;
                for a in &all {
                    if on(form, &format!("rmv:{}", a.id)) {
                        let _ = sc::auto_delete_core(inv, &a.name).await?;
                        removed_target |= a.id == target;
                        done.push(format!("Auto message removed: {}", a.name));
                    }
                }
                let name = get("an");
                if name.is_empty() || removed_target {
                    return Ok(());
                }
                let Some(ch) = chosen(form, "ac", &chans, all.iter().find(|a| a.id == target).map(|a| a.channel_id)) else { return fail("Pick a channel for the auto message.") };
                let text = form.get("at").map(|t| t.replace("\r\n", "\n")).unwrap_or_default();
                let _ = sc::auto_save_core(inv, target, &name, ch, &get("ak"), &get("av"), &text, on(form, "ae"), &get("ai"), on(form, "ad"), on(form, "aq")).await?;
                sc::auto_enable_core(inv, &name, on(form, "an_on")).await?;
                done.push(format!("Auto message saved: {}", name.to_lowercase()));
            }
            "birthdays" => {
                let s = store::settings(&state.db, gid).await?;
                let roles = assignable_roles(staff);
                let role = match form.get("br").map(String::as_str) {
                    None => s.birthday_role,
                    Some("") => None,
                    Some(v) => v.parse::<i64>().ok().filter(|r| Some(*r) == s.birthday_role || roles.iter().any(|(i, _)| i == r)).or(s.birthday_role),
                };
                let channel = chosen(form, "bc", &chans, s.birthday_channel);
                let hour = int(form, "bh").map(|h| i32::try_from(h).unwrap_or(-1));
                let message = get("bm");
                let enabled = on(form, "be");
                if enabled != s.birthday_enabled || channel != s.birthday_channel || role != s.birthday_role || hour.is_some_and(|h| h != s.birthday_hour) || message != s.birthday_text {
                    // An unchanged role is not passed: a role deleted since would otherwise make the whole tab unsavable.
                    let role_arg = if role == s.birthday_role { None } else { Some(role) };
                    let _ = sc::birthday_settings_core(inv, Some(enabled), channel, role_arg, hour, Some(&message)).await?;
                    done.push("Birthday settings saved".into());
                }
            }
            _ => {
                for p in store::open_polls(&state.db, gid).await? {
                    if on(form, &format!("end:{}", p.id)) {
                        let _ = sc::poll_end_core(inv, p.id).await?;
                        done.push(format!("Poll ended: {}", p.question));
                    }
                }
                let question = get("pq");
                if question.is_empty() {
                    return Ok(());
                }
                let Some(ch) = chosen(form, "pc", &chans, None) else { return fail("Pick a channel for the poll.") };
                let minutes = match get("pd").as_str() {
                    "" => None,
                    m => Some(m.parse::<i64>().map_err(|_| UserError("Minutes must be a number.".into()))?),
                };
                let options = form.get("po").map(|t| t.replace("\r\n", "\n")).unwrap_or_default();
                let _ = sc::poll_create_core(inv, ch, &question, &options, &get("pk"), on(form, "pa"), minutes).await?;
                done.push(format!("Poll started: {question}"));
            }
        }
        Ok(())
    }
}

pub async fn get(staff: Staff, State(state): State<WebState>, Query(q): Query<Fields>) -> HttpResponse {
    tabbed::get::<SchedulePage>(&staff, &state, &q).await
}

pub async fn post(staff: Staff, State(state): State<WebState>, Query(q): Query<Fields>, Form(form): Form<Fields>) -> HttpResponse {
    tabbed::post::<SchedulePage>(&staff, &state, &q, &form).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn time_summary_uses_the_offset() {
        let s = ScheduleSettings {
            guild_id: 1, utc_offset_mins: 90, quiet_enabled: false, quiet_start: 0, quiet_end: 0, birthday_enabled: false, birthday_channel: None, birthday_role: None, birthday_hour: 9, birthday_text: String::new(),
        };
        let now = Utc.with_ymd_and_hms(2026, 12, 13, 22, 45, 0).unwrap();
        assert_eq!(time_summary(&s, now), "Server time now: 00:15.");
    }

    #[test]
    fn staged_ticks_are_labelled_checkboxes() {
        let t = tick("end:3", "End now", "Undo");
        assert!(t.contains(r#"name="end:3""#) && t.contains(">End now<") && t.contains(">Undo<"), "{t}");
        assert!(edit_link(5).contains("edit=5"));
    }
}
