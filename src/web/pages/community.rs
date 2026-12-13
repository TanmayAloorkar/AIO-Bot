//! Utility › Community: suggestions, forms, tickets, lists and AFK.

use super::form::{area, categories, channel_select, chosen, field, group, int, num, on, picked, picker, row, switch, text, text_channels};
use super::permissions::pickable_roles;
use super::roles::{excerpt, hidden, table};
use super::tabbed::{self, Fields, TabbedPage, View};
use super::Names;
use crate::invoker::Invoker;
use crate::utility::community::commands as cc;
use crate::utility::community::store;
use crate::web::auth::Staff;
use crate::web::html::{esc, NavItem};
use crate::web::WebState;
use crate::UserError;
use axum::extract::{Query, State};
use axum::response::Response as HttpResponse;
use axum::Form;

pub struct CommunityPage;

fn fail<T>(m: &str) -> Result<T, crate::Error> {
    Err(UserError(m.into()).into())
}

fn rm_tick(name: &str) -> String {
    format!(r#"<label class="btn ghost rm"><input type="checkbox" name="{name}" value="1"><span class="off">Remove</span><span class="on">Undo</span></label>"#)
}

fn edit_link(id: i64) -> String {
    format!(r#"<a class="btn ghost" href="/community?tab=forms&amp;edit={id}">Edit</a>"#)
}

/// The questions as the form field shows them: one per line, `?` in front of long answers.
pub fn questions_text(questions: &[String], long: &[bool]) -> String {
    questions.iter().enumerate().map(|(i, q)| if long.get(i).copied().unwrap_or(false) { format!("?{q}") } else { q.clone() }).collect::<Vec<_>>().join("\n")
}

impl TabbedPage for CommunityPage {
    const PATH: &'static str = "/community";
    const TITLE: &'static str = "Community";
    const SUB: &'static str = "Suggestions, forms, tickets, lists and AFK.";
    const NAV: NavItem = NavItem::Community;
    const AREA: &'static str = "Community";
    const TABS: &'static [(&'static str, &'static str)] = &[("suggestions", "Suggestions"), ("forms", "Forms"), ("tickets", "Tickets"), ("lists", "Lists"), ("afk", "AFK")];

    async fn view(staff: &Staff, state: &WebState, tab: &'static str, q: &Fields) -> Result<View, crate::Error> {
        let gid = staff.bot.data.home_guild.get() as i64;
        let names = Names::of(staff);
        let chans = text_channels(staff);
        let s = store::settings(&state.db, gid).await?;
        Ok(match tab {
            "suggestions" => {
                let recent = store::recent_suggestions(&state.db, gid, 15).await?;
                let rows: Vec<Vec<String>> = recent.iter().map(|r| vec![format!("#{}", r.id), excerpt(&r.text), esc(&r.status), r.user_id.to_string()]).collect();
                let list = if rows.is_empty() { r#"<p class="sub">No suggestions yet.</p>"#.to_string() } else { table(&[("No.", true), ("Suggestion", false), ("Status", false), ("User id", false)], &rows) };
                View {
                    html: row(
                        "Suggestions",
                        "Members post with /suggest; staff decide with /suggestion approve, deny or consider.",
                        None,
                        &(switch("se", "Suggestions on", "", s.suggestions_enabled) + &field("sc", "Channel", &channel_select("sc", "sc", &chans, s.suggestions_channel, "#"))),
                    ) + &row("Latest", "The newest 15. Decisions are made with the commands.", None, &list),
                    shown: format!("{}|{:?}", s.suggestions_enabled, s.suggestions_channel),
                    editable: true,
                }
            }
            "forms" => {
                let all = store::forms(&state.db, gid).await?;
                let edit: Option<i64> = q.get("edit").and_then(|v| v.parse().ok());
                let cur = edit.and_then(|id| all.iter().find(|f| f.id == id));
                let mut rows = vec![];
                for f in &all {
                    rows.push(vec![
                        format!("<code>{}</code>", esc(&f.name)),
                        f.questions.len().to_string(),
                        store::response_count(&state.db, f.id).await?.to_string(),
                        esc(&names.channels.get(&f.channel_id).map_or("deleted".to_string(), |c| format!("#{c}"))),
                        if f.enabled { "On".into() } else { "Off".into() },
                        edit_link(f.id),
                        rm_tick(&format!("rmv:{}", f.id)),
                    ]);
                }
                let list = if rows.is_empty() { r#"<p class="sub">No forms yet.</p>"#.to_string() } else { table(&[("Name", false), ("Questions", true), ("Answers", true), ("Sent to", false), ("State", false), ("", false), ("Remove", false)], &rows) };
                let form = hidden(cur.map_or(0, |f| f.id))
                    + &field("fn", "Name (lowercase letters, digits, - and _)", &text("fn", "fn", cur.map_or("", |f| f.name.as_str())))
                    + &field("ft", "Title (up to 45 characters)", &text("ft", "ft", cur.map_or("", |f| f.title.as_str())))
                    + &field("fq", "Questions: one per line, up to 5. Start a line with ? for a long answer.", &area("fq", "fq", &cur.map_or(String::new(), |f| questions_text(&f.questions, &f.long_answer)), 5))
                    + &field("fc", "Send answers to", &channel_select("fc", "fc", &chans, cur.map(|f| f.channel_id), "#"))
                    + &switch("fo", "One answer per member", "", cur.is_some_and(|f| f.once))
                    + &switch("fe", "Turned on", "", cur.is_none_or(|f| f.enabled));
                View {
                    html: row("Forms", "Members fill them in with /form fill or the button on a posted form (/form post).", Some(&format!("{} of 10 forms. Each keeps its newest 500 answers.", all.len())), &list)
                        + &row(if cur.is_some() { "Edit form" } else { "Add or replace" }, "Leave the name empty to change nothing here. Staff read answers in the answers channel or with /form responses.", None, &form),
                    shown: format!("{all:?}"),
                    editable: true,
                }
            }
            "tickets" => {
                let open = store::open_tickets(&state.db, gid).await?;
                let roles = pickable_roles(staff);
                let rows: Vec<Vec<String>> = open
                    .iter()
                    .map(|t| vec![format!("#{}", t.id), esc(&t.channel_id.and_then(|c| names.channels.get(&c)).map_or("—".to_string(), |c| format!("#{c}"))), esc(&crate::utility::roles::logic::cut(t.subject.clone(), 60))])
                    .collect();
                let list = if rows.is_empty() { r#"<p class="sub">No open tickets.</p>"#.to_string() } else { table(&[("No.", true), ("Channel", false), ("Subject", false)], &rows) };
                View {
                    html: row(
                        "Tickets",
                        "Members press a button on the ticket panel (/ticket panel) and the bot opens a private channel for them and the staff roles. Closing saves a transcript to the log channel.",
                        Some(&format!("{} open.", open.len())),
                        &(switch("te", "Tickets on", "", s.tickets_enabled)
                            + &field("tc", "Category for ticket channels", &channel_select("tc", "tc", &categories(staff), s.tickets_category, ""))
                            + &field("tl", "Log channel (transcripts)", &channel_select("tl", "tl", &chans, s.tickets_log_channel, "#"))
                            + &group("tr", "Staff roles that see tickets", &picker("tr", &roles, &s.tickets_staff_roles, "@"))
                            + &field("tm", "Open tickets per member (1 to 5)", &num("tm", "tm", s.tickets_max_open.into(), "tickets"))),
                    ) + &row("Open tickets", "Staff close them inside the channel.", None, &list),
                    shown: format!("{}|{:?}|{:?}|{:?}|{}", s.tickets_enabled, s.tickets_category, s.tickets_log_channel, s.tickets_staff_roles, s.tickets_max_open),
                    editable: true,
                }
            }
            "lists" => {
                let all = store::lists(&state.db, gid).await?;
                let mut rows = vec![];
                for l in &all {
                    let it = store::items(&state.db, l.id).await?;
                    rows.push(vec![format!("<code>{}</code>", esc(&l.name)), it.len().to_string(), it.iter().filter(|i| i.done).count().to_string(), if l.open { "Anyone".into() } else { "Staff".into() }, rm_tick(&format!("rmv:{}", l.id))]);
                }
                let list = if rows.is_empty() { r#"<p class="sub">No lists yet.</p>"#.to_string() } else { table(&[("List", false), ("Items", true), ("Done", true), ("Who edits", false), ("Remove", false)], &rows) };
                let form = field("ln", "Name (lowercase letters, digits, - and _)", &text("ln", "ln", "")) + &switch("lo", "Anyone can edit", "Staff only when off.", true);
                View {
                    html: row("Lists", "Shared lists. Everyone can read; members add and tick items with /list when the list is open.", Some(&format!("{} of 20 lists.", all.len())), &list) + &row("Add or change a list", "Leave the name empty to change nothing here. An existing name only changes who may edit it.", None, &form),
                    shown: format!("{all:?}"),
                    editable: true,
                }
            }
            _ => View {
                html: row("AFK", "Members set it with /afk. It clears when they next post; mentions of an AFK member get an away reply that never pings.", None, &switch("ae", "AFK on", "", s.afk_enabled)),
                shown: format!("{}", s.afk_enabled),
                editable: true,
            },
        })
    }

    async fn save(staff: &Staff, state: &WebState, inv: &Invoker<'_>, tab: &'static str, _q: &Fields, form: &Fields, done: &mut Vec<String>) -> Result<(), crate::Error> {
        let gid = staff.bot.data.home_guild.get() as i64;
        let chans = text_channels(staff);
        let get = |k: &str| form.get(k).map(|v| v.trim().to_string()).unwrap_or_default();
        let s = store::settings(&state.db, gid).await?;
        match tab {
            "suggestions" => {
                let enabled = on(form, "se");
                let channel = chosen(form, "sc", &chans, s.suggestions_channel);
                if enabled != s.suggestions_enabled || channel != s.suggestions_channel {
                    let _ = cc::suggestions_set_core(inv, Some(enabled), channel).await?;
                    done.push("Suggestion settings saved".into());
                }
            }
            "forms" => {
                let all = store::forms(&state.db, gid).await?;
                let target = int(form, "id").unwrap_or(0);
                let mut removed_target = false;
                for f in &all {
                    if on(form, &format!("rmv:{}", f.id)) {
                        let _ = cc::form_delete_core(inv, &f.name).await?;
                        removed_target |= f.id == target;
                        done.push(format!("Form removed: {}", f.name));
                    }
                }
                let name = get("fn");
                if name.is_empty() || removed_target {
                    return Ok(());
                }
                let Some(ch) = chosen(form, "fc", &chans, all.iter().find(|f| f.id == target).map(|f| f.channel_id)) else { return fail("Pick a channel for the answers.") };
                let questions = form.get("fq").map(|t| t.replace("\r\n", "\n")).unwrap_or_default();
                let _ = cc::form_save_core(inv, target, &name, &get("ft"), &questions, ch, on(form, "fo"), on(form, "fe")).await?;
                done.push(format!("Form saved: {}", name.to_lowercase()));
            }
            "tickets" => {
                let roles = pickable_roles(staff);
                let enabled = on(form, "te");
                let category = chosen(form, "tc", &categories(staff), s.tickets_category);
                let log = chosen(form, "tl", &chans, s.tickets_log_channel);
                let staff_roles = picked(form, "tr", &roles, &s.tickets_staff_roles);
                let max = int(form, "tm").map(|m| i32::try_from(m).unwrap_or(0)).unwrap_or(s.tickets_max_open);
                if enabled != s.tickets_enabled || category != s.tickets_category || log != s.tickets_log_channel || staff_roles != s.tickets_staff_roles || max != s.tickets_max_open {
                    let _ = cc::tickets_set_core(inv, Some(enabled), category, log, Some(staff_roles), Some(max)).await?;
                    done.push("Ticket settings saved".into());
                }
            }
            "lists" => {
                for l in store::lists(&state.db, gid).await? {
                    if on(form, &format!("rmv:{}", l.id)) {
                        let _ = cc::list_delete_core(inv, &l.name).await?;
                        done.push(format!("List deleted: {}", l.name));
                    }
                }
                let name = get("ln");
                if !name.is_empty() {
                    let _ = cc::list_create_core(inv, &name, on(form, "lo")).await?;
                    done.push(format!("List saved: {}", name.to_lowercase()));
                }
            }
            _ => {
                let enabled = on(form, "ae");
                if enabled != s.afk_enabled {
                    let _ = cc::afk_enabled_core(inv, enabled).await?;
                    done.push(format!("AFK {}", if enabled { "on" } else { "off" }));
                }
            }
        }
        Ok(())
    }
}

pub async fn get(staff: Staff, State(state): State<WebState>, Query(q): Query<Fields>) -> HttpResponse {
    tabbed::get::<CommunityPage>(&staff, &state, &q).await
}

pub async fn post(staff: Staff, State(state): State<WebState>, Query(q): Query<Fields>, Form(form): Form<Fields>) -> HttpResponse {
    tabbed::post::<CommunityPage>(&staff, &state, &q, &form).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn questions_roundtrip_through_the_field() {
        let t = questions_text(&["Went well?".to_string(), "Change?".to_string()], &[false, true]);
        assert_eq!(t, "Went well?\n?Change?");
        assert_eq!(crate::utility::community::logic::parse_questions(&t).unwrap(), (vec!["Went well?".to_string(), "Change?".to_string()], vec![false, true]));
    }

    #[test]
    fn staged_removal_is_a_labelled_tick() {
        let t = rm_tick("rmv:3");
        assert!(t.contains(r#"name="rmv:3""#) && t.contains(">Remove<") && t.contains(">Undo<"));
        assert!(edit_link(4).contains("edit=4"));
    }
}
