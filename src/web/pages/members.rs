//! Utility › Members: welcome, goodbye, auto roles, member-count channels and invites.

use super::form::{area, channel_select, chosen, field, group, picked, picker, row, select, switch, text, text_channels};
use super::permissions::assignable_roles;
use super::tabbed::{self, Fields, TabbedPage, View};
use super::Names;
use crate::invoker::Invoker;
use crate::utility::members::commands::{self as mc, KINDS, MAX_COUNTERS};
use crate::utility::members::render::{ago, fill, fmt_count, Vars};
use crate::utility::members::store::{self, MemberSettings};
use crate::web::auth::Staff;
use crate::web::html::{esc, NavItem};
use crate::web::WebState;
use axum::extract::{Query, State};
use axum::response::Response;
use axum::Form;

pub struct Members;

/// Discord-style preview of the welcome or goodbye, filled with the viewer's name and today's count.
pub fn preview(s: &MemberSettings, v: &Vars, goodbye: bool) -> String {
    let body = |t: &str| esc(&fill(t, v)).replace('\n', "<br>");
    let (embed, title, text, colour) = if goodbye { (s.goodbye_embed, String::new(), &s.goodbye_text, 0xbaa3ff) } else { (s.welcome_embed, s.welcome_title.clone(), &s.welcome_text, s.welcome_colour) };
    let content = if embed {
        let t = if title.is_empty() { String::new() } else { format!(r#"<div class="et">{}</div>"#, body(&title)) };
        let foot = match (&v.inviter, goodbye) {
            (Some(i), false) => format!(r#"<div class="efo">Invited by {}</div>"#, esc(i)),
            _ => String::new(),
        };
        let mention = if goodbye { String::new() } else { format!(r#"<div class="dt">{}</div>"#, esc(&v.mention)) };
        let thumb = if !goodbye && s.welcome_thumbnail && !v.avatar.is_empty() { format!(r#"<img class="ethumb" src="{}" alt="">"#, esc(&v.avatar)) } else { String::new() };
        let image = if !goodbye && !s.welcome_image.is_empty() { image_box(&s.welcome_image) } else { String::new() };
        let foot = if !goodbye && !s.welcome_footer.trim().is_empty() { format!(r#"<div class="efo">{}</div>"#, body(&s.welcome_footer)) } else { foot };
        format!(r#"{mention}<div class="emb" style="border-left-color:#{colour:06x}">{thumb}{t}<div class="ed">{}</div>{image}{foot}</div>"#, body(text))
    } else {
        format!(r#"<div class="dt">{}</div>"#, body(text))
    };
    let button = if !goodbye && !s.welcome_button_label.is_empty() { format!(r#"<div class="btns"><span class="db">{} ↗</span></div>"#, esc(&s.welcome_button_label)) } else { String::new() };
    format!(r#"<div class="dc" aria-label="Preview"><div class="msg"><div class="bot" aria-hidden="true">E</div><div><div class="who">Ellyith <span class="tag">APP</span></div>{content}{button}</div></div></div>"#)
}

/// The embed image in the preview. The page may only load Discord's own image host, so any other link shows as a labelled box.
fn image_box(url: &str) -> String {
    if url.starts_with("https://cdn.discordapp.com/") {
        format!(r#"<img class="eimg" src="{}" alt="Embed image">"#, esc(url))
    } else {
        let host = url.split('/').nth(2).unwrap_or("link");
        format!(r#"<div class="eimg ph">Image from {}</div>"#, esc(host))
    }
}

fn vars(staff: &Staff, server: &str, count: u64) -> Vars {
    Vars {
        user: staff.member.display_name().to_string(),
        mention: format!("@{}", staff.member.display_name()),
        server: server.to_string(),
        count,
        inviter: None,
        age: ago(*staff.member.user.id.created_at(), chrono::Utc::now()),
        avatar: staff.member.user.face(),
    }
}

fn style_select(id: &str, embed: bool) -> String {
    select(id, id, &[("embed".into(), "Embed".into()), ("plain".into(), "Plain text".into())], if embed { "embed" } else { "plain" })
}

fn count_of(staff: &Staff) -> (String, u64) {
    staff.bot.ctx.cache.guild(staff.bot.data.home_guild).map_or((String::new(), 0), |g| (g.name.to_string(), g.member_count))
}

impl TabbedPage for Members {
    const PATH: &'static str = "/members";
    const TITLE: &'static str = "Members";
    const SUB: &'static str = "Welcome and goodbye messages, auto roles, member counts and who invited whom.";
    const NAV: NavItem = NavItem::Members;
    const AREA: &'static str = "Members";
    const TABS: &'static [(&'static str, &'static str)] = &[("welcome", "Welcome"), ("goodbye", "Goodbye"), ("roles", "Auto roles"), ("counts", "Member counts"), ("invites", "Invites")];

    async fn view(staff: &Staff, state: &WebState, tab: &'static str, _q: &Fields) -> Result<View, crate::Error> {
        let gid = staff.bot.data.home_guild.get() as i64;
        let s = store::get(&state.db, gid).await?;
        let chans = text_channels(staff);
        let (server, count) = count_of(staff);
        let v = vars(staff, &server, count);
        let vars_help = "Variables: {user} {mention} {server} {count} {inviter} {age}. Embed style gives a title, colour, large image, avatar and footer, like a welcome card.";
        Ok(match tab {
            "welcome" => View {
                html: row(
                    "Welcome message",
                    &format!("Posted when someone joins, unless Protection removed them. {vars_help}"),
                    None,
                    &(switch("on", "Welcome new members", "", s.welcome_enabled)
                        + &field("ch", "Channel", &channel_select("ch", "ch", &chans, s.welcome_channel, "#"))
                        + &field("st", "Style", &style_select("st", s.welcome_embed))
                        + &field("ti", "Title (embed only)", &text("ti", "ti", &s.welcome_title))
                        + &field("tx", "Message", &area("tx", "tx", &s.welcome_text, 4))
                        + &field("co", "Colour (embed only)", &text("co", "co", &format!("#{:06x}", s.welcome_colour)))
                        + &field("im", "Large image link (optional, shown under the text)", &text("im", "im", &s.welcome_image))
                        + &switch("th", "Show the member's avatar", "A small picture in the corner of the embed.", s.welcome_thumbnail)
                        + &field("fo", "Footer (optional)", &text("fo", "fo", &s.welcome_footer))
                        + &field("bl", "Button label (optional)", &text("bl", "bl", &s.welcome_button_label))
                        + &field("bu", "Button link", &text("bu", "bu", &s.welcome_button_url))
                        + &switch("dm", "Also DM the member", "Same message, sent privately.", s.welcome_dm)),
                ) + &row("Preview", "Saved settings, with your name and today's member count. Send a real test with /welcome test.", None, &preview(&s, &v, false)),
                shown: format!("{}|{:?}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}", s.welcome_enabled, s.welcome_channel, s.welcome_embed, s.welcome_title, s.welcome_text, s.welcome_colour, s.welcome_image, s.welcome_button_label, s.welcome_button_url, s.welcome_dm, s.welcome_thumbnail, s.welcome_footer),
                editable: true,
            },
            "goodbye" => View {
                html: row(
                    "Goodbye message",
                    "Posted when someone leaves. It pings nobody. Variables: {user} {server} {count} {inviter} {age}.",
                    None,
                    &(switch("on", "Say goodbye", "", s.goodbye_enabled)
                        + &field("ch", "Channel", &channel_select("ch", "ch", &chans, s.goodbye_channel, "#"))
                        + &field("st", "Style", &style_select("st", s.goodbye_embed))
                        + &field("tx", "Message", &area("tx", "tx", &s.goodbye_text, 3))),
                ) + &row("Preview", "Saved settings, with your name.", None, &preview(&s, &v, true)),
                shown: format!("{}|{:?}|{}|{}", s.goodbye_enabled, s.goodbye_channel, s.goodbye_embed, s.goodbye_text),
                editable: true,
            },
            "roles" => {
                let verify = crate::safety::store::get_settings(&state.db, gid).await?.verify_mode;
                let sum = if verify == "off" { "Verification is off, so people get these when they join." } else { "Verification is on, so people don't get these on join: use Roles given on pass (Safety) instead. Bot roles still apply." };
                let roles = assignable_roles(staff);
                View {
                    html: row(
                        "Auto roles",
                        "Given to everyone who joins. Only roles below the bot are listed.",
                        Some(sum),
                        &(group("rh", "For people", &picker("rh", &roles, &s.autoroles_humans, "@")) + &group("rb", "For bots", &picker("rb", &roles, &s.autoroles_bots, "@"))),
                    ),
                    shown: format!("{:?}|{:?}", s.autoroles_humans, s.autoroles_bots),
                    editable: true,
                }
            }
            "counts" => {
                let list = store::counters(&state.db, gid).await?;
                let names = Names::of(staff);
                let rows: String = list
                    .iter()
                    .map(|c| {
                        let name = names.channels.get(&c.channel_id).cloned().unwrap_or_else(|| "deleted channel".into());
                        format!(r#"<tr><td>{}</td><td>{}</td><td><label class="chip"><input type="checkbox" name="rm:{}" value="1"> Remove</label></td></tr>"#, esc(&name), mc::kind_label(&c.kind), c.channel_id)
                    })
                    .collect();
                let table = if list.is_empty() { r#"<p class="sub">No count channels yet.</p>"#.to_string() } else { format!(r#"<div class="tscroll"><table class="log"><thead><tr><th>Channel name</th><th>Counts</th><th>Remove</th></tr></thead><tbody>{rows}</tbody></table></div>"#) };
                let add = if list.len() < MAX_COUNTERS {
                    let mut opts = vec![(String::new(), "Don't add one".to_string())];
                    opts.extend(KINDS.iter().map(|(k, l)| (k.to_string(), l.to_string())));
                    field("ck", "Add a counter", &select("ck", "ck", &opts, "")) + &field("ct", "Its name (put {count} where the number goes; empty for the default)", &text("ct", "ct", ""))
                } else {
                    String::new()
                };
                View {
                    html: row(
                        "Member-count channels",
                        "Locked voice channels whose name shows a live count. Renamed at most every 10 minutes. Removing one deletes the channel.",
                        Some(&format!("{} of {MAX_COUNTERS} counters used.", list.len())),
                        &(table + r#"<div style="height:14px"></div>"# + &add),
                    ),
                    shown: format!("{list:?}"),
                    editable: true,
                }
            }
            _ => {
                let top = mc::top_rows(&staff.bot.ctx, &staff.bot.data, staff.bot.data.home_guild, 25).await?;
                let names = Names::of(staff);
                let rows: String = top.iter().map(|(who, n, here)| format!(r#"<tr><td>{}</td><td class="num">{}</td><td class="num">{}</td></tr>"#, esc(&names.user(*who)), fmt_count(*n), fmt_count(*here))).collect();
                let body = if top.is_empty() {
                    r#"<p class="sub">No invites tracked yet. Joins are tracked from when the bot started watching invites.</p>"#.to_string()
                } else {
                    format!(r#"<div class="tscroll"><table class="log"><thead><tr><th>Member</th><th class="num">Joined</th><th class="num">Still here</th></tr></thead><tbody>{rows}</tbody></table></div>"#)
                };
                View { html: row("Top inviters", "Members who brought the most people in, counted from the invite each member used.", None, &body), shown: String::new(), editable: false }
            }
        })
    }

    async fn save(staff: &Staff, state: &WebState, inv: &Invoker<'_>, tab: &'static str, _q: &Fields, form: &Fields, done: &mut Vec<String>) -> Result<(), crate::Error> {
        let gid = staff.bot.data.home_guild.get() as i64;
        let old = store::get(&state.db, gid).await?;
        let mut s = old.clone();
        let chans = text_channels(staff);
        let get = |k: &str| form.get(k).cloned().unwrap_or_default();
        match tab {
            "welcome" => {
                s.welcome_enabled = form.contains_key("on");
                s.welcome_channel = chosen(form, "ch", &chans, s.welcome_channel);
                s.welcome_embed = get("st") != "plain";
                s.welcome_title = get("ti").trim().to_string();
                s.welcome_text = get("tx").replace("\r\n", "\n");
                if !get("co").trim().is_empty() {
                    s.welcome_colour = mc::parse_colour(&get("co"))?;
                }
                s.welcome_image = get("im").trim().to_string();
                s.welcome_button_label = get("bl").trim().to_string();
                s.welcome_button_url = get("bu").trim().to_string();
                s.welcome_dm = form.contains_key("dm");
                s.welcome_thumbnail = form.contains_key("th");
                s.welcome_footer = get("fo").trim().to_string();
            }
            "goodbye" => {
                s.goodbye_enabled = form.contains_key("on");
                s.goodbye_channel = chosen(form, "ch", &chans, s.goodbye_channel);
                s.goodbye_embed = get("st") == "embed";
                s.goodbye_text = get("tx").replace("\r\n", "\n");
            }
            "roles" => {
                let roles = assignable_roles(staff);
                s.autoroles_humans = picked(form, "rh", &roles, &old.autoroles_humans);
                s.autoroles_bots = picked(form, "rb", &roles, &old.autoroles_bots);
                let (mut a, mut b) = (old.autoroles_humans.clone(), old.autoroles_bots.clone());
                a.sort_unstable();
                b.sort_unstable();
                if s.autoroles_humans == a && s.autoroles_bots == b {
                    return Ok(());
                }
            }
            "counts" => {
                for c in store::counters(&state.db, gid).await? {
                    if form.contains_key(&format!("rm:{}", c.channel_id)) {
                        let _ = mc::counter_remove_core(inv, poise::serenity_prelude::ChannelId::new(c.channel_id as u64), true).await?;
                        done.push(format!("Count channel removed: {}", mc::kind_label(&c.kind)));
                    }
                }
                let kind = get("ck");
                if !kind.is_empty() {
                    let _ = mc::counter_add_core(inv, &kind, &get("ct")).await?;
                    done.push(format!("Count channel added: {}", mc::kind_label(&kind)));
                }
                return Ok(());
            }
            _ => return Ok(()),
        }
        let changes = crate::changes::diff(&old, &s);
        if changes.is_empty() {
            return Ok(());
        }
        let _ = mc::save_core(inv, s).await?;
        done.extend(changes.into_iter().map(|(k, _, new)| format!("{}: {}", k.replace('_', " "), if new.chars().count() > 60 { format!("{}…", new.chars().take(60).collect::<String>()) } else { new })));
        Ok(())
    }
}

pub async fn get(staff: Staff, State(state): State<WebState>, Query(q): Query<Fields>) -> Response {
    tabbed::get::<Members>(&staff, &state, &q).await
}

pub async fn post(staff: Staff, State(state): State<WebState>, Query(q): Query<Fields>, Form(form): Form<Fields>) -> Response {
    tabbed::post::<Members>(&staff, &state, &q, &form).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn welcome_preview_escapes() {
        let mut s = crate::utility::members::hooks::tests_support::settings();
        s.welcome_title = "Hi <b>{user}</b>".into();
        s.welcome_text = "line1\n{mention} #{count}".into();
        s.welcome_button_label = "Rules".into();
        s.welcome_colour = 0x112233;
        let v = Vars { user: "<img src=x>".into(), mention: "@N".into(), server: "S".into(), count: 1235, inviter: Some("Kai".into()), age: "1 day".into(), avatar: String::new() };
        let h = preview(&s, &v, false);
        assert!(!h.contains("<img") && !h.contains("<b>"), "{h}");
        assert!(h.contains("&lt;img src=x&gt;") && h.contains("line1<br>@N #1,235") && h.contains("#112233") && h.contains("Invited by Kai") && h.contains("Rules"), "{h}");
        let g = preview(&s, &v, true);
        assert!(!g.contains("Rules") && !g.contains("Invited by"), "{g}");
    }
}
