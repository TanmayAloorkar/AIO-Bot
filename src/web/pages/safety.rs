//! Safety: verification (with the quiz), quarantine and protected roles, lockdown.

use super::form::{area, channel_select, chosen, field, group, on, picked, picker, row, select, text, text_channels};
use super::permissions::{assignable_roles, pickable_roles};
use super::tabbed::{self, Fields, TabbedPage, View};
use super::Names;
use crate::invoker::Invoker;
use crate::moderation::commands::config_core::{self as cfg, RoleList};
use crate::safety::{commands as quar, lockdown, store, verify};
use crate::web::auth::Staff;
use crate::web::html::NavItem;
use crate::web::WebState;
use axum::extract::{Query, State};
use axum::response::Response;
use axum::Form;
use poise::serenity_prelude::{ChannelId, RoleId};

pub struct Safety;

const MAX_QUESTIONS: usize = 5;

/// A switch, not a button: Enter in a text field submits with the first submit button, which must not repost.
pub fn repost_control() -> String {
    super::form::switch("repost", "Repost the verify message when I save", "Deletes the old message and posts it again with these settings.", false)
}

/// Filled question/answer pairs as the cores' `question | answer` lines.
pub fn quiz_lines(form: &Fields) -> Vec<String> {
    (0..MAX_QUESTIONS)
        .filter_map(|i| {
            let q = form.get(&format!("q{i}")).map_or("", |q| q.trim());
            let a = form.get(&format!("a{i}")).map_or("", |a| a.trim());
            (!q.is_empty() || !a.is_empty()).then(|| format!("{q} | {a}"))
        })
        .collect()
}

fn opts(v: &[(&str, &str)]) -> Vec<(String, String)> {
    v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
}

fn names_of(ids: &[i64], n: &Names, role: bool) -> String {
    if ids.is_empty() {
        return "none".into();
    }
    ids.iter().map(|i| if role { n.role(*i) } else { n.channels.get(i).map_or_else(|| "#deleted".into(), |c| format!("#{c}")) }).collect::<Vec<_>>().join(", ")
}

fn sorted(v: &[i64]) -> Vec<i64> {
    let mut v = v.to_vec();
    v.sort_unstable();
    v
}

impl TabbedPage for Safety {
    const PATH: &'static str = "/safety";
    const TITLE: &'static str = "Safety";
    const SUB: &'static str = "Verification, quarantine and lockdown.";
    const NAV: NavItem = NavItem::Safety;
    const AREA: &'static str = "Safety";
    const TABS: &'static [(&'static str, &'static str)] = &[("verify", "Verification"), ("quar", "Quarantine"), ("lock", "Lockdown")];

    async fn view(staff: &Staff, state: &WebState, tab: &'static str, _q: &Fields) -> Result<View, crate::Error> {
        let gid = staff.bot.data.home_guild.get() as i64;
        let s = store::get_settings(&state.db, gid).await?;
        let chans = text_channels(staff);
        let roles = pickable_roles(staff);
        Ok(match tab {
            "verify" => {
                let qs: String = (0..MAX_QUESTIONS)
                    .map(|i| {
                        let q = s.quiz_questions.get(i).map_or("", String::as_str);
                        let a = s.quiz_answers.get(i).map_or("", String::as_str);
                        field(&format!("q{i}"), &format!("Question {}", i + 1), &text(&format!("q{i}"), &format!("q{i}"), q)) + &field(&format!("a{i}"), "Answer", &text(&format!("a{i}"), &format!("a{i}"), a))
                    })
                    .collect();
                let html = row(
                    "Verification",
                    "New members prove they are human before they can talk. A mode other than Off needs a channel and the quarantine role.",
                    None,
                    &(field("vm", "Mode", &select("vm", "mode", &opts(&[("off", "Off"), ("button", "Button"), ("quiz", "Quiz")]), &s.verify_mode))
                        + &field("vr", "Quiz answers", &select("vr", "review", &opts(&[("staff", "Staff approve each member"), ("auto", "Pass automatically")]), &s.verify_review))
                        + &field("vc", "Channel", &channel_select("vc", "channel", &chans, s.verify_channel_id, "#"))
                        + &group("vroles", "Roles given on pass", &picker("vroles", &assignable_roles(staff), &s.verify_roles, "@"))
                        + &field("vd", "Message text", &area("vd", "desc", &s.verify_description, 3))
                        + &repost_control()),
                ) + &row("Quiz", "Up to 5 questions. Answers are matched loosely. Leave a pair empty to drop it.", None, &qs);
                View {
                    html,
                    shown: format!("{}|{}|{:?}|{:?}|{}|{:?}|{:?}", s.verify_mode, s.verify_review, s.verify_channel_id, s.verify_roles, s.verify_description, s.quiz_questions, s.quiz_answers),
                    editable: true,
                }
            }
            "quar" => {
                let g = crate::settings::get_or_create(&state.db, gid).await?;
                let html = row(
                    "Quarantine",
                    "Holds suspicious members in one channel until staff decide.",
                    None,
                    &(field("qr", "Quarantine role", &channel_select("qr", "role", &assignable_roles(staff), s.quarantine_role_id, "@"))
                        + &field("qc", "Review channel", &channel_select("qc", "review", &chans, s.review_channel_id, "#"))
                        + &field("qd", "Deny does", &select("qd", "deny", &opts(&[("kick", "Kick"), ("ban", "Ban")]), &s.deny_action))),
                ) + &row("Protected roles", "Members with these roles can never be punished by the bot or by mods.", None, &group("prot", "Roles", &picker("prot", &roles, &g.protected_roles, "@")));
                View { html, shown: format!("{:?}|{:?}|{}|{:?}", s.quarantine_role_id, s.review_channel_id, s.deny_action, g.protected_roles), editable: true }
            }
            _ => {
                let html = row(
                    "Lockdown",
                    "Channels locked by /lockdown, and the message posted in them.",
                    None,
                    &(group("lch", "Channels", &picker("lch", &chans, &s.lockdown_channels, "#")) + &field("lm", "Message", &area("lm", "message", &s.lockdown_message, 3))),
                );
                View { html, shown: format!("{:?}|{}", s.lockdown_channels, s.lockdown_message), editable: true }
            }
        })
    }

    async fn save(staff: &Staff, state: &WebState, inv: &Invoker<'_>, tab: &'static str, _q: &Fields, form: &Fields, done: &mut Vec<String>) -> Result<(), crate::Error> {
        let gid = staff.bot.data.home_guild.get() as i64;
        let s = store::get_settings(&state.db, gid).await?;
        let n = Names::of(staff);
        let (chans, roles, low) = (text_channels(staff), pickable_roles(staff), assignable_roles(staff));
        let txt = |k: &str| form.get(k).map_or("", |v| v.trim()).replace("\r\n", "\n");
        match tab {
            "verify" => {
                if let Some(c) = chosen(form, "channel", &chans, s.verify_channel_id).filter(|c| Some(*c) != s.verify_channel_id) {
                    let _ = verify::set_channel_core(inv, ChannelId::new(c as u64)).await?;
                    done.push(format!("Verify channel: {}", names_of(&[c], &n, false)));
                }
                let roles = picked(form, "vroles", &low, &s.verify_roles);
                if roles != sorted(&s.verify_roles) {
                    let op = if roles.is_empty() { verify::RoleOp::Clear } else { verify::RoleOp::Set(roles.iter().map(|r| RoleId::new(*r as u64)).collect()) };
                    let _ = verify::set_roles_core(inv, op).await?;
                    done.push(format!("Roles given on pass: {}", names_of(&roles, &n, true)));
                }
                let desc = txt("desc");
                if desc != s.verify_description {
                    let _ = verify::set_description_core(inv, desc).await?;
                    done.push("Verify message text changed".into());
                }
                let lines = quiz_lines(form);
                let now: Vec<String> = s.quiz_questions.iter().zip(&s.quiz_answers).map(|(q, a)| format!("{q} | {a}")).collect();
                if lines != now {
                    let _ = verify::set_question_lines_core(inv, &lines).await?;
                    done.push(format!("Quiz: {} questions", lines.len()));
                }
                let review = txt("review");
                if !review.is_empty() && review != s.verify_review && ["staff", "auto"].contains(&review.as_str()) {
                    let _ = verify::set_review_core(inv, &review).await?;
                    done.push(format!("Quiz answers: {}", if review == "staff" { "staff approve" } else { "pass automatically" }));
                }
                // Mode last: it checks the channel, role and questions saved above.
                let mode = txt("mode");
                if !mode.is_empty() && mode != s.verify_mode && ["off", "button", "quiz"].contains(&mode.as_str()) {
                    let _ = verify::set_method_core(inv, &mode).await?;
                    done.push(format!("Verification mode: {mode}"));
                }
                if on(form, "repost") {
                    let _ = verify::post_core(inv).await?;
                    done.push("Verify message reposted".into());
                }
            }
            "quar" => {
                if let Some(r) = chosen(form, "role", &low, s.quarantine_role_id).filter(|r| Some(*r) != s.quarantine_role_id) {
                    let _ = quar::set_role_core(inv, RoleId::new(r as u64)).await?;
                    done.push(format!("Quarantine role: {}", n.role(r)));
                }
                if let Some(c) = chosen(form, "review", &chans, s.review_channel_id).filter(|c| Some(*c) != s.review_channel_id) {
                    let _ = quar::set_review_channel_core(inv, ChannelId::new(c as u64)).await?;
                    done.push(format!("Review channel: {}", names_of(&[c], &n, false)));
                }
                let deny = txt("deny");
                if (deny == "ban" || deny == "kick") && deny != s.deny_action {
                    let _ = quar::set_deny_core(inv, deny == "ban").await?;
                    done.push(format!("Deny does: {deny}"));
                }
                let g = crate::settings::get_or_create(&state.db, gid).await?;
                let prot = picked(form, "prot", &roles, &g.protected_roles);
                if prot != sorted(&g.protected_roles) {
                    let _ = cfg::set_role_list(inv, RoleList::Protected, prot.iter().map(|r| RoleId::new(*r as u64)).collect()).await?;
                    done.push(format!("Protected roles: {}", names_of(&prot, &n, true)));
                }
            }
            _ => {
                let chans = picked(form, "lch", &chans, &s.lockdown_channels);
                if chans != sorted(&s.lockdown_channels) {
                    let _ = lockdown::set_channels_core(inv, &chans.iter().map(|c| ChannelId::new(*c as u64)).collect::<Vec<_>>()).await?;
                    done.push(format!("Lockdown channels: {}", names_of(&chans, &n, false)));
                }
                let msg = txt("message");
                if msg != s.lockdown_message {
                    let _ = lockdown::set_message_core(inv, msg).await?;
                    done.push("Lockdown message changed".into());
                }
            }
        }
        Ok(())
    }
}

pub async fn get(staff: Staff, State(state): State<WebState>, Query(q): Query<Fields>) -> Response {
    tabbed::get::<Safety>(&staff, &state, &q).await
}

pub async fn post(staff: Staff, State(state): State<WebState>, Query(q): Query<Fields>, Form(form): Form<Fields>) -> Response {
    tabbed::post::<Safety>(&staff, &state, &q, &form).await
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repost_is_not_a_submit_button() {
        // Enter in a text field submits with the form's first submit button; repost must not be it.
        assert!(!repost_control().contains("type=\"submit\"") && repost_control().contains("name=\"repost\""));
    }

    #[test]
    fn quiz_lines_from_form() {
        let f: Fields = [("q0", "What is rule 1?"), ("a0", "be kind"), ("q1", " "), ("a1", ""), ("q2", "Where?"), ("a2", "#support")].iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        assert_eq!(quiz_lines(&f), vec!["What is rule 1? | be kind".to_string(), "Where? | #support".to_string()]);
    }
}
