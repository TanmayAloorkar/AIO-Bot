//! Utility › Voice & backups: temporary voice channels, voice links and server backups.

use super::form::{channel_select, chosen, field, int, num, on, row, text, voice_channels};
use super::roles::table;
use super::tabbed::{self, Fields, TabbedPage, View};
use super::Names;
use crate::invoker::Invoker;
use crate::utility::voice::commands as vc;
use crate::utility::voice::store;
use crate::web::auth::Staff;
use crate::web::html::{esc, NavItem};
use crate::web::WebState;
use axum::extract::{Query, State};
use axum::response::Response as HttpResponse;
use axum::Form;

pub struct VoicePage;

fn rm_tick(name: &str) -> String {
    format!(r#"<label class="btn ghost rm"><input type="checkbox" name="{name}" value="1"><span class="off">Remove</span><span class="on">Undo</span></label>"#)
}

fn chan_name(names: &Names, id: i64) -> String {
    esc(&names.channels.get(&id).map_or("deleted".to_string(), |c| format!("#{c}")))
}

impl TabbedPage for VoicePage {
    const PATH: &'static str = "/voice";
    const TITLE: &'static str = "Voice & backups";
    const SUB: &'static str = "Temporary voice channels, voice links and server backups.";
    const NAV: NavItem = NavItem::Voice;
    const AREA: &'static str = "Voice";
    const TABS: &'static [(&'static str, &'static str)] = &[("temp", "Temporary voice"), ("links", "Voice links"), ("backups", "Backups")];

    async fn view(staff: &Staff, state: &WebState, tab: &'static str, _q: &Fields) -> Result<View, crate::Error> {
        let gid = staff.bot.data.home_guild.get() as i64;
        let names = Names::of(staff);
        let voices = voice_channels(staff);
        Ok(match tab {
            "temp" => {
                let all = store::creators(&state.db, gid).await?;
                let rooms = store::rooms(&state.db, gid).await?;
                let rows: Vec<Vec<String>> = all.iter().map(|c| vec![chan_name(&names, c.channel_id), format!("<code>{}</code>", esc(&c.template)), c.user_limit.to_string(), rm_tick(&format!("rmc:{}", c.channel_id))]).collect();
                let list = if rows.is_empty() { r#"<p class="sub">No creator channels yet.</p>"#.to_string() } else { table(&[("Creator channel", false), ("Room name", false), ("Limit", true), ("Remove", false)], &rows) };
                let add = field("tv", "Voice channel", &channel_select("tv", "tv", &voices, None, "")) + &field("tt", "Room name ({user} and {number} are filled in)", &text("tt", "tt", "{user}'s room")) + &field("tl", "Member limit (0 = none)", &num("tl", "tl", 0, "members"));
                View {
                    html: row("Temporary voice", "A member who joins a creator channel gets their own room, which is deleted 5 seconds after it empties.", Some(&format!("{} of 5 creators. {} room{} open now.", all.len(), rooms.len(), if rooms.len() == 1 { "" } else { "s" })), &list)
                        + &row("Add or change a creator", "Leave the channel empty to change nothing here. Picking a creator that exists changes its name and limit.", None, &add),
                    shown: format!("{all:?}"),
                    editable: true,
                }
            }
            "links" => {
                let all = store::links(&state.db, gid).await?;
                let rows: Vec<Vec<String>> = all.iter().map(|l| vec![chan_name(&names, l.channel_id), esc(&l.label), rm_tick(&format!("rml:{}", l.channel_id))]).collect();
                let list = if rows.is_empty() { r#"<p class="sub">No voice links yet.</p>"#.to_string() } else { table(&[("Channel", false), ("Label", false), ("Remove", false)], &rows) };
                let add = field("lv", "Voice channel", &channel_select("lv", "lv", &voices, None, "")) + &field("ll", "Button label (optional)", &text("ll", "ll", ""));
                View {
                    html: row("Voice links", "Members press a button that opens the channel. Staff post them with /voicelink post.", Some(&format!("{} of 10 links.", all.len())), &list) + &row("Add or change a link", "Leave the channel empty to change nothing here.", None, &add),
                    shown: format!("{all:?}"),
                    editable: true,
                }
            }
            _ => {
                let all = store::backups(&state.db, gid).await?;
                let rows: Vec<Vec<String>> = all
                    .iter()
                    .map(|b| vec![format!("<code>{}</code>", esc(&b.name)), b.roles_n.to_string(), b.categories_n.to_string(), b.channels_n.to_string(), b.created_at.format("%d %b %H:%M").to_string(), rm_tick(&format!("rmb:{}", b.id))])
                    .collect();
                let list = if rows.is_empty() { r#"<p class="sub">No backups yet.</p>"#.to_string() } else { table(&[("Name", false), ("Roles", true), ("Categories", true), ("Channels", true), ("Saved (UTC)", false), ("Remove", false)], &rows) };
                let add = field("bn", "Name (lowercase letters, digits, - and _)", &text("bn", "bn", ""));
                View {
                    html: row("Backups", "Roles, categories and channels. Restoring only creates what is missing and is done in Discord with /backup restore, where you see a preview first.", Some(&format!("{} of 10 backups.", all.len())), &list)
                        + &row("Save a backup", "Takes the server as it is now. Leave the name empty to change nothing here.", None, &add),
                    shown: format!("{:?}", all.iter().map(|b| (b.id, &b.name)).collect::<Vec<_>>()),
                    editable: true,
                }
            }
        })
    }

    async fn save(staff: &Staff, state: &WebState, inv: &Invoker<'_>, tab: &'static str, _q: &Fields, form: &Fields, done: &mut Vec<String>) -> Result<(), crate::Error> {
        let gid = staff.bot.data.home_guild.get() as i64;
        let voices = voice_channels(staff);
        let get = |k: &str| form.get(k).map(|v| v.trim().to_string()).unwrap_or_default();
        match tab {
            "temp" => {
                for c in store::creators(&state.db, gid).await? {
                    if on(form, &format!("rmc:{}", c.channel_id)) {
                        let _ = vc::tempvoice_remove_core(inv, c.channel_id).await?;
                        done.push("Creator channel removed".into());
                    }
                }
                if let Some(ch) = chosen(form, "tv", &voices, None) {
                    let limit = int(form, "tl").unwrap_or(0);
                    let template = if get("tt").is_empty() { "{user}'s room".to_string() } else { get("tt") };
                    let _ = vc::tempvoice_add_core(inv, ch, &template, limit).await?;
                    done.push("Creator channel saved".into());
                }
            }
            "links" => {
                for l in store::links(&state.db, gid).await? {
                    if on(form, &format!("rml:{}", l.channel_id)) {
                        let _ = vc::voicelink_remove_core(inv, l.channel_id).await?;
                        done.push("Voice link removed".into());
                    }
                }
                if let Some(ch) = chosen(form, "lv", &voices, None) {
                    let _ = vc::voicelink_add_core(inv, ch, &get("ll")).await?;
                    done.push("Voice link saved".into());
                }
            }
            _ => {
                for b in store::backups(&state.db, gid).await? {
                    if on(form, &format!("rmb:{}", b.id)) {
                        let _ = vc::backup_delete_core(inv, &b.name).await?;
                        done.push(format!("Backup deleted: {}", b.name));
                    }
                }
                let name = get("bn");
                if !name.is_empty() {
                    let _ = vc::backup_create_core(inv, &name).await?;
                    done.push(format!("Backup saved: {}", name.to_lowercase()));
                }
            }
        }
        Ok(())
    }
}

pub async fn get(staff: Staff, State(state): State<WebState>, Query(q): Query<Fields>) -> HttpResponse {
    tabbed::get::<VoicePage>(&staff, &state, &q).await
}

pub async fn post(staff: Staff, State(state): State<WebState>, Query(q): Query<Fields>, Form(form): Form<Fields>) -> HttpResponse {
    tabbed::post::<VoicePage>(&staff, &state, &q, &form).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn staged_removal_is_a_labelled_tick() {
        let t = rm_tick("rmc:3");
        assert!(t.contains(r#"name="rmc:3""#) && t.contains(">Remove<") && t.contains(">Undo<"));
    }
}
