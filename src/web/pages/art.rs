//! Art of the Week: settings, a manual pick and past winners.

use super::form::{channel_select, chosen, field, int, num, on, row, select, switch, text, text_channels};
use super::roles::table;
use super::tabbed::{self, Fields, TabbedPage, View};
use super::Names;
use crate::art::{commands as ac, store};
use crate::engage::community::logic::DAYS;
use crate::invoker::Invoker;
use crate::web::auth::Staff;
use crate::web::html::{esc, NavItem};
use crate::web::WebState;
use axum::extract::{Query, State};
use axum::response::Response as HttpResponse;
use axum::Form;

pub struct ArtPage;

impl TabbedPage for ArtPage {
    const PATH: &'static str = "/art";
    const TITLE: &'static str = "Art of the Week";
    const SUB: &'static str = "Highlight a member's artwork every week.";
    const NAV: NavItem = NavItem::Art;
    const AREA: &'static str = "Art";
    const TABS: &'static [(&'static str, &'static str)] = &[("weekly", "Weekly highlight")];

    async fn view(staff: &Staff, state: &WebState, _tab: &'static str, _q: &Fields) -> Result<View, crate::Error> {
        let gid = staff.bot.data.home_guild.get() as i64;
        let chans = text_channels(staff);
        let names = Names::of(staff);
        let s = store::settings(&state.db, gid).await?;
        let days: Vec<(String, String)> = DAYS.iter().enumerate().map(|(i, d)| (i.to_string(), d.to_string())).collect();
        let body = switch("on", "Art of the Week on", "", s.enabled)
            + &field("ac", "Channel where members post art", &channel_select("ac", "ac", &chans, s.art_channel, "#"))
            + &field("sc", "Channel where the winner is shown", &channel_select("sc", "sc", &chans, s.showcase_channel, "#"))
            + &field("dy", "Day", &select("dy", "dy", &days, &s.day.to_string()))
            + &field("hr", "Hour (server timezone, 0 to 23)", &num("hr", "hr", s.hour.into(), "o'clock"))
            + &field("em", "Voting emoji", &text("em", "em", &s.emoji));
        let pick = field("pl", "Post link (leave empty for the current leader)", &text("pl", "pl", "")) + &switch("pk", "Post an Art of the Week when I save", "", false);
        let past = store::winners(&state.db, gid, 10).await?;
        let rows: Vec<Vec<String>> = past.iter().map(|(u, c, m, v)| vec![esc(&names.user(*u)), v.to_string(), format!(r#"<a href="https://discord.com/channels/{gid}/{c}/{m}" rel="noreferrer">Open post</a>"#)]).collect();
        let board = if rows.is_empty() { r#"<p class="sub">No winners yet.</p>"#.to_string() } else { table(&[("Artist", false), ("Votes", true), ("Post", false)], &rows) };
        Ok(View {
            html: row("Weekly highlight", "Every picture posted in the art channel is an entry. Members vote with the emoji; the most-voted post of the last 7 days is shown. Ties are settled at random. Artists' own votes don't count.", None, &body)
                + &row("Pick now", "Highlight a post straight away, without waiting for the weekly time.", None, &pick)
                + &row("Past winners", "The last 10.", None, &board),
            shown: format!("{}|{:?}|{:?}|{}|{}|{}", s.enabled, s.art_channel, s.showcase_channel, s.day, s.hour, s.emoji),
            editable: true,
        })
    }

    async fn save(staff: &Staff, state: &WebState, inv: &Invoker<'_>, _tab: &'static str, _q: &Fields, form: &Fields, done: &mut Vec<String>) -> Result<(), crate::Error> {
        let gid = staff.bot.data.home_guild.get() as i64;
        let chans = text_channels(staff);
        let s = store::settings(&state.db, gid).await?;
        let en = on(form, "on");
        let art = chosen(form, "ac", &chans, s.art_channel);
        let show = chosen(form, "sc", &chans, s.showcase_channel);
        let day = int(form, "dy").unwrap_or(s.day.into());
        let hour = int(form, "hr").unwrap_or(s.hour.into());
        let emoji = form.get("em").map_or(s.emoji.clone(), |e| e.trim().to_string());
        if en != s.enabled || art != s.art_channel || show != s.showcase_channel || day != i64::from(s.day) || hour != i64::from(s.hour) || emoji != s.emoji {
            let _ = ac::setup_core(inv, ac::SetupArgs { enabled: Some(en), art_channel: art, showcase_channel: show, day: Some(day), hour: Some(hour), emoji: Some(emoji) }).await?;
            done.push("Art of the Week saved".into());
        }
        if on(form, "pk") {
            let _ = ac::pick_core(inv, form.get("pl").map(String::as_str)).await?;
            done.push("Art of the Week posted".into());
        }
        Ok(())
    }
}

pub async fn get(staff: Staff, State(state): State<WebState>, Query(q): Query<Fields>) -> HttpResponse {
    tabbed::get::<ArtPage>(&staff, &state, &q).await
}

pub async fn post(staff: Staff, State(state): State<WebState>, Query(q): Query<Fields>, Form(form): Form<Fields>) -> HttpResponse {
    tabbed::post::<ArtPage>(&staff, &state, &q, &form).await
}
