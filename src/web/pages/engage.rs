//! Engagement › Community interaction: announcements, questions, introductions, starboard, mail list and boost messages.

use super::form::{area, channel_select, chosen, field, group, int, num, on, picked, picker, row, select, switch, text, text_channels};
use super::permissions::pickable_roles;
use super::roles::{excerpt, table};
use super::tabbed::{self, Fields, TabbedPage, View};
use crate::engage::community::commands as cc;
use crate::engage::community::logic::{DAYS, MAX_MAIL_ROLES};
use crate::engage::community::store;
use crate::invoker::Invoker;
use crate::web::auth::Staff;
use crate::web::html::{esc, NavItem};
use crate::web::WebState;
use axum::extract::{Query, State};
use axum::response::Response as HttpResponse;
use axum::Form;

pub struct EngagePage;

fn rm_tick(name: &str) -> String {
    format!(r#"<label class="btn ghost rm"><input type="checkbox" name="{name}" value="1"><span class="off">Remove</span><span class="on">Undo</span></label>"#)
}

fn role_select(id: &str, roles: &[(i64, String)], cur: Option<i64>) -> String {
    channel_select(id, id, roles, cur, "@")
}

impl TabbedPage for EngagePage {
    const PATH: &'static str = "/engage";
    const TITLE: &'static str = "Community interaction";
    const SUB: &'static str = "Announcements, questions, introductions, starboard, mail list and boost messages.";
    const NAV: NavItem = NavItem::Engage;
    const AREA: &'static str = "Engagement";
    const TABS: &'static [(&'static str, &'static str)] = &[("announce", "Announcements"), ("questions", "Questions"), ("intros", "Introductions"), ("star", "Starboard"), ("mail", "Mail list"), ("boost", "Boost messages")];

    async fn view(staff: &Staff, state: &WebState, tab: &'static str, _q: &Fields) -> Result<View, crate::Error> {
        let gid = staff.bot.data.home_guild.get() as i64;
        let chans = text_channels(staff);
        let roles = pickable_roles(staff);
        let s = store::settings(&state.db, gid).await?;
        Ok(match tab {
            "announce" => View {
                html: row("Announcement channels", "Staff post with /announce, only into these channels (up to 5). An announcement pings at most one chosen role, never @everyone.", None, &crate::web::pages::form::group("ac", "Designated channels", &picker("ac", &chans, &s.announce_channels, "#"))),
                shown: format!("{:?}", s.announce_channels),
                editable: true,
            },
            "questions" => {
                let all_d = store::questions(&state.db, gid, "daily").await?;
                let all_w = store::questions(&state.db, gid, "weekly").await?;
                let (last_d, _) = store::markers(&state.db, gid).await?;
                let offset = crate::utility::schedule::store::settings(&state.db, gid).await.map(|x| x.utc_offset_mins).unwrap_or(0);
                let next = if s.qotd_enabled { format!("The next daily question is due {} UTC.", chrono::DateTime::<chrono::Utc>::from_timestamp(crate::engage::community::logic::next_daily(chrono::Utc::now(), offset, s.qotd_hour, &last_d), 0).map_or(String::new(), |t| t.format("%d %b %H:%M").to_string())) } else { "Daily question is off.".to_string() };
                let days: Vec<(String, String)> = DAYS.iter().enumerate().map(|(i, d)| (i.to_string(), d.to_string())).collect();
                let daily = switch("qd", "Post a daily question", "", s.qotd_enabled)
                    + &field("qdc", "Channel", &channel_select("qdc", "qdc", &chans, s.qotd_channel, "#"))
                    + &field("qdh", "Hour of the day (0 to 23, server time)", &num("qdh", "qdh", s.qotd_hour.into(), "h"))
                    + &field("qdr", "Role to ping (optional)", &role_select("qdr", &roles, s.qotd_role))
                    + &switch("qdt", "Open a discussion thread", "", s.qotd_thread);
                let weekly = switch("qw", "Post a weekly question", "", s.qotw_enabled)
                    + &field("qwc", "Channel", &channel_select("qwc", "qwc", &chans, s.qotw_channel, "#"))
                    + &field("qwd", "Day", &select("qwd", "qwd", &days, &s.qotw_day.to_string()))
                    + &field("qwh", "Hour of the day (0 to 23, server time)", &num("qwh", "qwh", s.qotw_hour.into(), "h"))
                    + &field("qwr", "Role to ping (optional)", &role_select("qwr", &roles, s.qotw_role))
                    + &switch("qwt", "Open a discussion thread", "", s.qotw_thread);
                let rows: Vec<Vec<String>> = all_d
                    .iter()
                    .chain(all_w.iter())
                    .map(|q| vec![excerpt(&q.text), esc(&q.kind), if q.used { "Yes".into() } else { "No".into() }, rm_tick(&format!("rmq:{}", q.id))])
                    .collect();
                let bank = if rows.is_empty() { r#"<p class="sub">No questions yet.</p>"#.to_string() } else { table(&[("Question", false), ("Kind", false), ("Used this round", false), ("Remove", false)], &rows) };
                let add = field("qk", "Kind", &select("qk", "qk", &[("daily".into(), "Daily".into()), ("weekly".into(), "Weekly".into())], "daily")) + &field("qa", "Questions (one per line, up to 300 characters each)", &area("qa", "qa", "", 4));
                View {
                    html: row("Daily question", "One question a day, picked at random without repeats until the bank is used up.", Some(&next), &daily)
                        + &row("Question of the week", "Posted from the chosen weekday and hour (late in the same week if the bot was down).", None, &weekly)
                        + &row("Question bank", "Used marks questions already asked this round; the round restarts when all are used.", Some(&format!("{} daily, {} weekly (up to 200 each).", all_d.len(), all_w.len())), &bank)
                        + &row("Add questions", "Leave empty to add nothing.", None, &add),
                    shown: format!("{}|{:?}|{:?}|{:?}|{:?}|{}|{}|{:?}|{:?}|{}|{}|{}", s.qotd_enabled, s.qotd_channel, s.qotd_role, s.qotw_enabled, s.qotw_channel, s.qotd_hour, s.qotw_hour, s.qotw_role, s.qotw_day, s.qotd_thread, s.qotw_thread, all_d.len() + all_w.len()),
                    editable: true,
                }
            }
            "intros" => View {
                html: row(
                    "Introductions",
                    "Members press a button (or use /introduce) and answer the prompts; the answers become one post in the channel, edited in place if they introduce again.",
                    None,
                    &(switch("ie", "Introductions on", "", s.intro_enabled)
                        + &field("ic", "Channel", &channel_select("ic", "ic", &chans, s.intro_channel, "#"))
                        + &field("ir", "Role given on the first introduction (optional)", &role_select("ir", &roles, s.intro_role))
                        + &field("ip", "Prompts: one per line, up to 5. Start a line with ? for a long answer.", &area("ip", "ip", &s.intro_prompts, 5))),
                ),
                shown: format!("{}|{:?}|{:?}|{}", s.intro_enabled, s.intro_channel, s.intro_role, s.intro_prompts),
                editable: true,
            },
            "star" => View {
                html: row(
                    "Starboard",
                    "A message that gets enough reactions from other people is copied to the starboard channel. Reactions from its author, bots, and in NSFW or the starboard channel don't count.",
                    None,
                    &(switch("se", "Starboard on", "", s.star_enabled)
                        + &field("sc", "Channel", &channel_select("sc", "sc", &chans, s.star_channel, "#"))
                        + &field("sn", "Reactions needed (1 to 25)", &num("sn", "sn", s.star_threshold.into(), "reactions"))
                        + &field("sx", "Emoji", &text("sx", "sx", &s.star_emoji))),
                ),
                shown: format!("{}|{:?}|{}|{}", s.star_enabled, s.star_channel, s.star_threshold, s.star_emoji),
                editable: true,
            },
            "mail" => View {
                html: row(
                    "Mail list",
                    "Mail stays in the mail channel and nobody is sent a direct message. When staff with Manage Messages post there, the bot pings these roles under the post. Meant for supporters, such as Twitch subscribers, Boosters and Ko-fi supporters.",
                    Some(&format!("{} of {MAX_MAIL_ROLES} ping roles.", s.mail_roles.len())),
                    &(switch("me", "Mail list on", "", s.mail_enabled) + &field("mc", "Mail channel", &channel_select("mc", "mc", &chans, s.mail_channel, "#")) + &group("mr", "Roles to ping", &picker("mr", &roles, &s.mail_roles, "@"))),
                ),
                shown: format!("{}|{:?}|{:?}", s.mail_enabled, s.mail_channel, s.mail_roles),
                editable: true,
            },
            _ => View {
                html: row(
                    "Boost messages",
                    "When someone boosts the server the bot thanks them. {user}, {name}, {count} and {server} are filled in.",
                    None,
                    &(switch("be", "Boost messages on", "", s.boost_enabled) + &field("bc", "Channel (leave unset to thank where the boost happened)", &channel_select("bc", "bc", &chans, s.boost_channel, "#")) + &field("bt", "Text", &area("bt", "bt", &s.boost_text, 3))),
                ),
                shown: format!("{}|{:?}|{}", s.boost_enabled, s.boost_channel, s.boost_text),
                editable: true,
            },
        })
    }

    async fn save(staff: &Staff, state: &WebState, inv: &Invoker<'_>, tab: &'static str, _q: &Fields, form: &Fields, done: &mut Vec<String>) -> Result<(), crate::Error> {
        let gid = staff.bot.data.home_guild.get() as i64;
        let chans = text_channels(staff);
        let roles = pickable_roles(staff);
        let s = store::settings(&state.db, gid).await?;
        let get = |k: &str| form.get(k).map(|v| v.trim().to_string()).unwrap_or_default();
        // A select left on "not set" empties an optional setting that had a value.
        let blank = |k: &str| form.get(k).is_some_and(|v| v.is_empty());
        for (field, cur, which) in [("qdr", s.qotd_role, "qotd_role"), ("qwr", s.qotw_role, "qotw_role"), ("ir", s.intro_role, "intro_role"), ("bc", s.boost_channel, "boost_channel")] {
            if cur.is_some() && blank(field) {
                cc::clear_core(inv, which).await?;
                done.push("Setting cleared".into());
            }
        }
        match tab {
            "announce" => {
                let list = picked(form, "ac", &chans, &s.announce_channels);
                if list != s.announce_channels {
                    let _ = cc::announce_channels_core(inv, list).await?;
                    done.push("Announcement channels saved".into());
                }
            }
            "questions" => {
                for (kind, en, ch, hour, role, thread, day) in [("daily", "qd", "qdc", "qdh", "qdr", "qdt", None), ("weekly", "qw", "qwc", "qwh", "qwr", "qwt", Some("qwd"))] {
                    let (cur_en, cur_ch, cur_h, cur_r, cur_t, cur_d) = if kind == "daily" { (s.qotd_enabled, s.qotd_channel, s.qotd_hour, s.qotd_role, s.qotd_thread, 0) } else { (s.qotw_enabled, s.qotw_channel, s.qotw_hour, s.qotw_role, s.qotw_thread, s.qotw_day) };
                    let new_ch = chosen(form, ch, &chans, cur_ch);
                    let new_r = chosen(form, role, &roles, cur_r);
                    let new_h = int(form, hour).unwrap_or(cur_h.into());
                    let new_d = day.and_then(|d| int(form, d)).unwrap_or(cur_d.into());
                    let (e, t) = (on(form, en), on(form, thread));
                    if e != cur_en || new_ch != cur_ch || new_r != cur_r || t != cur_t || new_h != i64::from(cur_h) || new_d != i64::from(cur_d) {
                        // An unset channel or role in the form clears it only by being left as it was: the cores keep the old value for None.
                        let _ = cc::question_setup_core(inv, kind, Some(e), new_ch, Some(new_h), day.map(|_| new_d), new_r, Some(t)).await?;
                        done.push(format!("{} question settings saved", if kind == "daily" { "Daily" } else { "Weekly" }));
                    }
                }
                for q in store::questions(&state.db, gid, "daily").await?.into_iter().chain(store::questions(&state.db, gid, "weekly").await?) {
                    if on(form, &format!("rmq:{}", q.id)) {
                        let _ = cc::question_remove_core(inv, q.id).await?;
                        done.push("Question removed".into());
                    }
                }
                let kind = if get("qk") == "weekly" { "weekly" } else { "daily" };
                let lines: Vec<&str> = form.get("qa").map(String::as_str).unwrap_or("").lines().map(str::trim).filter(|l| !l.is_empty()).collect();
                // Check every line before adding any, so a bad one doesn't leave half of them added.
                for line in &lines {
                    crate::engage::community::logic::validate_question(line)?;
                }
                for line in lines {
                    let _ = cc::question_add_core(inv, kind, line).await?;
                    done.push("Question added".into());
                }
            }
            "intros" => {
                let (en, ch, ro, pr) = (on(form, "ie"), chosen(form, "ic", &chans, s.intro_channel), chosen(form, "ir", &roles, s.intro_role), form.get("ip").map(|p| p.replace("\r\n", "\n").replace('\n', "|")).unwrap_or_default());
                let prompts_changed = pr.replace('|', "\n").trim() != s.intro_prompts.trim();
                if en != s.intro_enabled || ch != s.intro_channel || ro != s.intro_role || prompts_changed {
                    let _ = cc::intro_setup_core(inv, Some(en), ch, prompts_changed.then_some(pr.as_str()), ro).await?;
                    done.push("Introduction settings saved".into());
                }
            }
            "star" => {
                let (en, ch, n, em) = (on(form, "se"), chosen(form, "sc", &chans, s.star_channel), int(form, "sn").unwrap_or(s.star_threshold.into()), get("sx"));
                if en != s.star_enabled || ch != s.star_channel || n != i64::from(s.star_threshold) || (!em.is_empty() && em != s.star_emoji) {
                    let _ = cc::starboard_setup_core(inv, Some(en), ch, Some(n), (!em.is_empty()).then_some(em.as_str())).await?;
                    done.push("Starboard settings saved".into());
                }
            }
            "mail" => {
                let (en, ch) = (on(form, "me"), chosen(form, "mc", &chans, s.mail_channel));
                let mr = picked(form, "mr", &roles, &s.mail_roles);
                let mut old = s.mail_roles.clone();
                old.sort_unstable();
                if en != s.mail_enabled || ch != s.mail_channel || mr != old {
                    let _ = cc::mail_setup_core(inv, Some(en), ch, None, None).await?;
                    if mr != old {
                        let _ = cc::mail_roles_core(inv, mr).await?;
                    }
                    done.push("Mail list settings saved".into());
                }
            }
            _ => {
                let (en, ch, t) = (on(form, "be"), chosen(form, "bc", &chans, s.boost_channel), get("bt"));
                if en != s.boost_enabled || ch != s.boost_channel || (!t.is_empty() && t != s.boost_text) {
                    let _ = cc::boost_setup_core(inv, Some(en), ch, (!t.is_empty()).then_some(t.as_str())).await?;
                    done.push("Boost message settings saved".into());
                }
            }
        }
        Ok(())
    }
}

pub async fn get(staff: Staff, State(state): State<WebState>, Query(q): Query<Fields>) -> HttpResponse {
    tabbed::get::<EngagePage>(&staff, &state, &q).await
}

pub async fn post(staff: Staff, State(state): State<WebState>, Query(q): Query<Fields>, Form(form): Form<Fields>) -> HttpResponse {
    tabbed::post::<EngagePage>(&staff, &state, &q, &form).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn staged_removal_is_a_labelled_tick() {
        let t = rm_tick("rmq:3");
        assert!(t.contains(r#"name="rmq:3""#) && t.contains(">Remove<") && t.contains(">Undo<"));
    }
}
