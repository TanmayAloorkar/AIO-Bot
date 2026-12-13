//! Engagement › Rewards & progression: levels, milestone roles, reputation and points, badges and the member spotlight.

use super::form::{area, channel_select, chosen, field, group, int, num, on, picked, picker, row, select, switch, text, text_channels};
use super::permissions::assignable_roles;
use super::roles::{excerpt, table};
use super::tabbed::{self, Fields, TabbedPage, View};
use crate::engage::rewards::commands as rc;
use crate::engage::rewards::logic::badge_lines;
use crate::engage::rewards::store;
use crate::invoker::Invoker;
use crate::web::auth::Staff;
use crate::web::html::NavItem;
use crate::web::WebState;
use axum::extract::{Query, State};
use axum::response::Response as HttpResponse;
use axum::Form;

pub struct RewardsPage;

fn rm_tick(name: &str) -> String {
    format!(r#"<label class="btn ghost rm"><input type="checkbox" name="{name}" value="1"><span class="off">Remove</span><span class="on">Undo</span></label>"#)
}

impl TabbedPage for RewardsPage {
    const PATH: &'static str = "/rewards";
    const TITLE: &'static str = "Rewards & progression";
    const SUB: &'static str = "Levels, milestone roles, reputation, points, badges and the member spotlight.";
    const NAV: NavItem = NavItem::Rewards;
    const AREA: &'static str = "Rewards";
    const TABS: &'static [(&'static str, &'static str)] = &[("levels", "Levels"), ("milestones", "Milestone roles"), ("rep", "Reputation & points"), ("badges", "Badges"), ("spotlight", "Spotlight")];

    async fn view(staff: &Staff, state: &WebState, tab: &'static str, _q: &Fields) -> Result<View, crate::Error> {
        let gid = staff.bot.data.home_guild.get() as i64;
        let chans = text_channels(staff);
        let s = store::settings(&state.db, gid).await?;
        Ok(match tab {
            "levels" => {
                let body = switch("xe", "XP on", "Members earn XP for chatting.", s.xp_enabled)
                    + &field("xmin", "Lowest XP per message (1 to 100)", &num("xmin", "xmin", s.xp_min.into(), "XP"))
                    + &field("xmax", "Highest XP per message (1 to 100)", &num("xmax", "xmax", s.xp_max.into(), "XP"))
                    + &field("xcd", "Seconds between XP awards for one member", &num("xcd", "xcd", s.xp_cooldown.into(), "s"))
                    + &group("ig", "Channels that give no XP (up to 10)", &picker("ig", &chans, &s.ignored_channels, "#"));
                let up = switch("le", "Announce level-ups", "", s.levelup_enabled)
                    + &field("lc", "Channel (leave unset to answer where they were typing)", &channel_select("lc", "lc", &chans, s.levelup_channel, "#"))
                    + &field("lt", "Message ({user} and {level} are filled in)", &area("lt", "lt", &s.levelup_text, 2));
                View {
                    html: row("XP", "Each message earns XP at most once per wait. Bots, quarantined members and the channels below earn nothing. Level 1 needs 100 XP, each level needs more.", None, &body) + &row("Level-up message", "", None, &up),
                    shown: format!("{}|{}|{}|{}|{:?}|{}|{:?}|{}", s.xp_enabled, s.xp_min, s.xp_max, s.xp_cooldown, s.ignored_channels, s.levelup_enabled, s.levelup_channel, s.levelup_text),
                    editable: true,
                }
            }
            "milestones" => {
                let roles = assignable_roles(staff);
                let map = store::level_roles(&state.db, gid).await?;
                let name = |id: i64| roles.iter().find(|(i, _)| *i == id).map_or("deleted role".to_string(), |(_, n)| format!("@{}", crate::web::html::esc(n)));
                let rows: Vec<Vec<String>> = map.iter().map(|(l, r)| vec![l.to_string(), name(*r), rm_tick(&format!("rml:{l}"))]).collect();
                let list = if rows.is_empty() { r#"<p class="sub">No milestone roles yet.</p>"#.to_string() } else { table(&[("Level", true), ("Role", false), ("Remove", false)], &rows) };
                let add = field("ml", "Level (1 to 500)", &num("ml", "ml", 0, "")) + &field("mr", "Role", &channel_select("mr", "mr", &roles, None, "@"));
                let mode = switch("rr", "Give only the highest role reached", "Otherwise every milestone reached stays.", s.replace_roles);
                View {
                    html: row("Milestone roles", "A member gets the role of a milestone when they reach its level (up to 15 milestones). Roles must have no staff permissions and sit below the bot.", Some(&format!("{} of 15 milestones.", map.len())), &list)
                        + &row("Add a milestone", "Pick a level and a role, then save. Leave the level at 0 to add nothing.", None, &add)
                        + &row("Which roles stay", "", None, &mode),
                    shown: format!("{:?}|{}", map, s.replace_roles),
                    editable: true,
                }
            }
            "rep" => View {
                html: row(
                    "Reputation",
                    "Members thank each other with /rep give, once every wait. A member's reputation is the count they received.",
                    None,
                    &(switch("re", "Reputation on", "", s.rep_enabled) + &field("rh", "Hours between gifts from one member (0 to 168)", &num("rh", "rh", s.rep_cooldown_hours.into(), "h"))),
                ) + &row("Points", "Points are given by staff and event rewards, never by chatting. Staff use /points give, take, set and log, and /eventreward start. Members see theirs with /points balance and the leaderboards.", None, ""),
                shown: format!("{}|{}", s.rep_enabled, s.rep_cooldown_hours),
                editable: true,
            },
            "badges" => {
                let list = store::badges(&state.db, gid).await?;
                let lines = badge_lines(&list);
                let rows: Vec<Vec<String>> = list.iter().zip(lines).map(|(b, l)| vec![excerpt(&l), rm_tick(&format!("rmb:{}", b.id))]).collect();
                let table_html = if rows.is_empty() { r#"<p class="sub">No server badges yet.</p>"#.to_string() } else { table(&[("Badge", false), ("Remove", false)], &rows) };
                let add = field("bn", "Name (up to 24 characters)", &text("bn", "bn", "")) + &field("be", "Emoji", &text("be", "be", ""));
                View {
                    html: row("Server badges", "Staff give them with /badge give. Booster, Veteran, level and top 3 badges are automatic and not listed.", Some(&format!("{} of 20 badges.", list.len())), &table_html) + &row("Add a badge", "Leave the name empty to add nothing.", None, &add),
                    shown: format!("{:?}", list.iter().map(|b| b.id).collect::<Vec<_>>()),
                    editable: true,
                }
            }
            _ => {
                let days = [("7".to_string(), "Every 7 days".to_string()), ("30".to_string(), "Every 30 days".to_string())];
                let metric = [("xp".to_string(), "Most XP earned".to_string()), ("points".to_string(), "Most points earned".to_string())];
                let body = switch("se", "Spotlight on", "", s.spotlight_enabled)
                    + &field("sc", "Channel", &channel_select("sc", "sc", &chans, s.spotlight_channel, "#"))
                    + &field("sd", "How often", &select("sd", "sd", &days, &s.spotlight_days.to_string()))
                    + &field("sm", "Picked by", &select("sm", "sm", &metric, &s.spotlight_metric))
                    + &field("sh", "Hour of the day (0 to 23, server time)", &num("sh", "sh", s.spotlight_hour.into(), "h"));
                View {
                    html: row("Member spotlight", "The member who earned the most in the period gets their profile card posted, never the same member twice in a row. Members who left are skipped. Use /spotlight now to run it early.", None, &body),
                    shown: format!("{}|{:?}|{}|{}|{}", s.spotlight_enabled, s.spotlight_channel, s.spotlight_days, s.spotlight_metric, s.spotlight_hour),
                    editable: true,
                }
            }
        })
    }

    async fn save(staff: &Staff, state: &WebState, inv: &Invoker<'_>, tab: &'static str, _q: &Fields, form: &Fields, done: &mut Vec<String>) -> Result<(), crate::Error> {
        let gid = staff.bot.data.home_guild.get() as i64;
        let chans = text_channels(staff);
        let s = store::settings(&state.db, gid).await?;
        let get = |k: &str| form.get(k).map(|v| v.trim().to_string()).unwrap_or_default();
        let blank = |k: &str| form.get(k).is_some_and(|v| v.is_empty());
        match tab {
            "levels" => {
                if s.levelup_channel.is_some() && blank("lc") {
                    rc::clear_core(inv, "levelup_channel").await?;
                    done.push("Level-up channel cleared".into());
                }
                let ignored = picked(form, "ig", &chans, &s.ignored_channels);
                if ignored != s.ignored_channels {
                    let _ = rc::ignored_set_core(inv, ignored).await?;
                    done.push("Ignored channels saved".into());
                }
                let (en, mn, mx, cd) = (on(form, "xe"), int(form, "xmin").unwrap_or(s.xp_min.into()), int(form, "xmax").unwrap_or(s.xp_max.into()), int(form, "xcd").unwrap_or(s.xp_cooldown.into()));
                let (an, ch, tx) = (on(form, "le"), chosen(form, "lc", &chans, s.levelup_channel), get("lt"));
                let text_changed = !tx.is_empty() && tx != s.levelup_text;
                if en != s.xp_enabled || mn != i64::from(s.xp_min) || mx != i64::from(s.xp_max) || cd != i64::from(s.xp_cooldown) || an != s.levelup_enabled || (ch.is_some() && ch != s.levelup_channel) || text_changed {
                    let _ = rc::levels_setup_core(inv, Some(en), Some(mn), Some(mx), Some(cd), Some(an), ch, text_changed.then_some(tx.as_str()), None).await?;
                    done.push("Level settings saved".into());
                }
            }
            "milestones" => {
                let roles = assignable_roles(staff);
                for (l, _) in store::level_roles(&state.db, gid).await? {
                    if on(form, &format!("rml:{l}")) {
                        let _ = rc::milestone_remove_core(inv, l.into()).await?;
                        done.push(format!("Milestone at level {l} removed"));
                    }
                }
                let rr = on(form, "rr");
                if rr != s.replace_roles {
                    let _ = rc::levels_setup_core(inv, None, None, None, None, None, None, None, Some(rr)).await?;
                    done.push("Role mode saved".into());
                }
                let level = int(form, "ml").unwrap_or(0);
                if level != 0 {
                    let Some(role) = chosen(form, "mr", &roles, None) else { return Err(crate::UserError("Pick a role for the new milestone.".into()).into()) };
                    let _ = rc::milestone_core(inv, level, role).await?;
                    done.push(format!("Milestone added at level {level}"));
                }
            }
            "rep" => {
                let (en, h) = (on(form, "re"), int(form, "rh").unwrap_or(s.rep_cooldown_hours.into()));
                if en != s.rep_enabled || h != i64::from(s.rep_cooldown_hours) {
                    let _ = rc::rep_setup_core(inv, Some(en), Some(h)).await?;
                    done.push("Reputation settings saved".into());
                }
            }
            "badges" => {
                for b in store::badges(&state.db, gid).await? {
                    if on(form, &format!("rmb:{}", b.id)) {
                        let _ = rc::badge_delete_core(inv, &b.name).await?;
                        done.push("Badge removed".into());
                    }
                }
                let name = get("bn");
                if !name.is_empty() {
                    let _ = rc::badge_create_core(inv, &name, &get("be")).await?;
                    done.push("Badge added".into());
                }
            }
            _ => {
                if s.spotlight_channel.is_some() && blank("sc") {
                    rc::clear_core(inv, "spotlight_channel").await?;
                    done.push("Spotlight channel cleared".into());
                }
                let (en, ch, d, m, h) = (on(form, "se"), chosen(form, "sc", &chans, s.spotlight_channel), int(form, "sd").unwrap_or(s.spotlight_days.into()), get("sm"), int(form, "sh").unwrap_or(s.spotlight_hour.into()));
                let m = if m.is_empty() { s.spotlight_metric.clone() } else { m };
                if en != s.spotlight_enabled || (ch.is_some() && ch != s.spotlight_channel) || d != i64::from(s.spotlight_days) || m != s.spotlight_metric || h != i64::from(s.spotlight_hour) {
                    let _ = rc::spotlight_setup_core(inv, Some(en), ch, Some(d), Some(m.as_str()), Some(h)).await?;
                    done.push("Spotlight settings saved".into());
                }
            }
        }
        Ok(())
    }
}

pub async fn get(staff: Staff, State(state): State<WebState>, Query(q): Query<Fields>) -> HttpResponse {
    tabbed::get::<RewardsPage>(&staff, &state, &q).await
}

pub async fn post(staff: Staff, State(state): State<WebState>, Query(q): Query<Fields>, Form(form): Form<Fields>) -> HttpResponse {
    tabbed::post::<RewardsPage>(&staff, &state, &q, &form).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn staged_removal_is_a_labelled_tick() {
        let t = rm_tick("rmb:3");
        assert!(t.contains(r#"name="rmb:3""#) && t.contains(">Remove<") && t.contains(">Undo<"));
    }
}
