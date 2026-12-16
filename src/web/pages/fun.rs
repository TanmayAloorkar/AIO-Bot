//! Fun: counting and trivia settings and their leaderboards.

use super::form::{channel_select, chosen, field, int, num, on, row, switch, text_channels};
use super::roles::table;
use super::tabbed::{self, Fields, TabbedPage, View};
use super::Names;
use crate::fun::commands as fc;
use crate::fun::store;
use crate::invoker::Invoker;
use crate::web::auth::Staff;
use crate::web::html::{esc, NavItem};
use crate::web::WebState;
use axum::extract::{Query, State};
use axum::response::Response as HttpResponse;
use axum::Form;

pub struct FunPage;

impl TabbedPage for FunPage {
    const PATH: &'static str = "/fun";
    const TITLE: &'static str = "Games";
    const SUB: &'static str = "Counting, trivia and the small games.";
    const NAV: NavItem = NavItem::Fun;
    const AREA: &'static str = "Fun";
    const TABS: &'static [(&'static str, &'static str)] = &[("counting", "Counting"), ("trivia", "Trivia")];

    async fn view(staff: &Staff, state: &WebState, tab: &'static str, _q: &Fields) -> Result<View, crate::Error> {
        let gid = staff.bot.data.home_guild.get() as i64;
        let chans = text_channels(staff);
        let names = Names::of(staff);
        let s = store::settings(&state.db, gid).await?;
        Ok(match tab {
            "counting" => {
                let c = store::counting(&state.db, gid).await?;
                let top = store::counting_top(&state.db, gid, 10).await?;
                let rows: Vec<Vec<String>> = top.iter().map(|(u, ok, bad)| vec![esc(&names.user(*u)), ok.to_string(), bad.to_string()]).collect();
                let board = if rows.is_empty() { r#"<p class="sub">Nobody has counted yet.</p>"#.to_string() } else { table(&[("Member", false), ("Counted", true), ("Ruined", true)], &rows) };
                let body = switch("ce", "Counting on", "", s.counting_enabled)
                    + &field("cc", "Counting channel", &channel_select("cc", "cc", &chans, s.counting_channel, "#"))
                    + &field("cn", "Announce a milestone every (10 to 100,000)", &num("cn", "cn", s.counting_every.into(), "numbers"))
                    + &switch("cd", "Let one member post two numbers in a row", "", s.counting_double)
                    + r#"<label class="btn ghost rm"><input type="checkbox" name="crs" value="1"><span class="off">Start the count over</span><span class="on">Undo</span></label>"#;
                View {
                    html: row("Counting", "Members post the next whole number in the channel. A wrong number starts the count over.", Some(&format!("Now at {}, best run {}.", c.current, c.best)), &body) + &row("Leaderboard", "Most numbers counted.", None, &board),
                    shown: format!("{}|{:?}|{}|{}|{}|{}", s.counting_enabled, s.counting_channel, s.counting_every, s.counting_double, c.current, c.best),
                    editable: true,
                }
            }
            _ => {
                let top = store::trivia_top(&state.db, gid, 10).await?;
                let rows: Vec<Vec<String>> = top.iter().map(|(u, p, c, played)| vec![esc(&names.user(*u)), p.to_string(), format!("{c} of {played}")]).collect();
                let board = if rows.is_empty() { r#"<p class="sub">No trivia has been played yet.</p>"#.to_string() } else { table(&[("Member", false), ("Points", true), ("Right", false)], &rows) };
                let body = field("ts", "Seconds to answer (10 to 60)", &num("ts", "ts", s.trivia_secs.into(), "seconds")) + &field("tc", "Only run trivia in this channel (leave unset for any channel)", &channel_select("tc", "tc", &chans, s.trivia_channel, "#"));
                View {
                    html: row("Trivia", "Members start a question with /trivia start. Everyone answers with buttons; right answers score 1, 2 or 3 points by difficulty. Questions come from the Open Trivia Database.", None, &body) + &row("Leaderboard", "Most points.", None, &board),
                    shown: format!("{}|{:?}", s.trivia_secs, s.trivia_channel),
                    editable: true,
                }
            }
        })
    }

    async fn save(staff: &Staff, state: &WebState, inv: &Invoker<'_>, tab: &'static str, _q: &Fields, form: &Fields, done: &mut Vec<String>) -> Result<(), crate::Error> {
        let gid = staff.bot.data.home_guild.get() as i64;
        let chans = text_channels(staff);
        let s = store::settings(&state.db, gid).await?;
        match tab {
            "counting" => {
                let (en, twice) = (on(form, "ce"), on(form, "cd"));
                let ch = chosen(form, "cc", &chans, s.counting_channel);
                let every = int(form, "cn").unwrap_or(s.counting_every.into());
                if en != s.counting_enabled || twice != s.counting_double || (ch.is_some() && ch != s.counting_channel) || every != i64::from(s.counting_every) {
                    let _ = fc::counting_setup_core(inv, Some(en), ch, Some(every), Some(twice)).await?;
                    done.push("Counting settings saved".into());
                }
                if on(form, "crs") {
                    let _ = fc::counting_reset_core(inv).await?;
                    done.push("Counting started over from 1".into());
                }
            }
            _ => {
                let ch = chosen(form, "tc", &chans, s.trivia_channel);
                let secs = int(form, "ts").unwrap_or(s.trivia_secs.into());
                let anywhere = ch.is_none() && s.trivia_channel.is_some();
                if secs != i64::from(s.trivia_secs) || anywhere || (ch.is_some() && ch != s.trivia_channel) {
                    let _ = fc::trivia_setup_core(inv, Some(secs), ch, anywhere).await?;
                    done.push("Trivia settings saved".into());
                }
            }
        }
        Ok(())
    }
}

pub async fn get(staff: Staff, State(state): State<WebState>, Query(q): Query<Fields>) -> HttpResponse {
    tabbed::get::<FunPage>(&staff, &state, &q).await
}

pub async fn post(staff: Staff, State(state): State<WebState>, Query(q): Query<Fields>, Form(form): Form<Fields>) -> HttpResponse {
    tabbed::post::<FunPage>(&staff, &state, &q, &form).await
}
