//! Commands & permissions (spec §6.5): mod roles, the per-command matrix and the DM switch, one save.
use super::{can_config, check_versions, form_meta, guild_name, ids_with_prefix, log_dashboard_change, notice, refusal, savebar, shell, version, Names, HIDDEN};
use crate::changes::{updated_at, SettingsTable};
use crate::invoker::Invoker;
use crate::moderation::access::{self, roles_for, CommandKey, Overrides};
use crate::moderation::commands::config_core::{self as core, RoleList};
use crate::web::auth::{server_error, Staff};
use crate::web::html::{esc, page, NavItem};
use crate::web::WebState;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::Form;
use poise::serenity_prelude::RoleId;
use std::collections::HashMap;

pub struct Matrix<'a> {
    pub mod_roles: &'a [i64],
    pub substaff: &'a [i64],
    pub standby_cmds: &'a [String],
    pub overrides: &'a Overrides,
    pub names: &'a Names,
    pub editable: bool,
}

fn note(k: CommandKey) -> &'static str {
    match k {
        CommandKey::Timeout => "Standby cap 1 h",
        CommandKey::Purge => "Also needs Manage Messages in the channel",
        CommandKey::CaseEdit => "Edit a case's reason, or remove it",
        CommandKey::Quarantine => "Quarantine and release",
        _ => "",
    }
}

pub fn render_matrix(m: &Matrix) -> String {
    let mut head = String::from("<th>Command</th>");
    for r in m.mod_roles {
        head.push_str(&format!("<th>{}</th>", esc(&m.names.role(*r))));
    }
    for r in m.substaff {
        head.push_str(&format!(r#"<th>{} <span class="cap" style="font-size:9px">sub-staff</span></th>"#, esc(&m.names.role(*r))));
    }
    let disabled = if m.editable { "" } else { " disabled" };
    let mut rows = String::new();
    for k in CommandKey::ALL {
        let allowed = roles_for(m.overrides, k, m.mod_roles);
        let removed: Vec<String> = m.overrides.0.get(&k).map_or(vec![], |o| o.iter().filter(|r| !m.mod_roles.contains(r)).map(|r| esc(&m.names.role(*r))).collect());
        let mut small = esc(note(k));
        if !removed.is_empty() {
            small.push_str(&format!(r#" <span class="removed" title="No longer a mod role; this grants nothing">{}</span>"#, removed.join(", ")));
        }
        let mut cells = String::new();
        for r in m.mod_roles {
            let on = allowed.contains(r);
            cells.push_str(&format!(
                r#"<td><label class="cb{}"><input type="checkbox" name="p:{}:{r}" value="1"{}{disabled} aria-label="{} for {}"></label></td>"#,
                if on { " on" } else { "" },
                k.token(),
                if on { " checked" } else { "" },
                esc(k.label()),
                esc(&m.names.role(*r))
            ));
        }
        for _ in m.substaff {
            let ok = k.standby().is_some_and(|c| m.standby_cmds.iter().any(|t| t == c.token()));
            let (mark, why) = if ok { ("✓", "Allowed while on Standby (set in /config staff)") } else { ("–", "Sub-staff can't run this, even on Standby") };
            cells.push_str(&format!(r#"<td><span class="cb lock" title="{why}">{mark}</span></td>"#));
        }
        rows.push_str(&format!("<tr><th>{}<small>{small}</small></th>{cells}</tr>", esc(k.label())));
    }
    let locks: String = (0..m.mod_roles.len() + m.substaff.len()).map(|_| r#"<td><span class="cb lock" title="Manage Server only">–</span></td>"#).collect();
    rows.push_str(&format!("<tr><th>/config<small>Manage Server only</small></th>{locks}</tr>"));
    format!(
        r#"<div class="matrix"><table class="num"><thead><tr>{head}</tr></thead><tbody>{rows}</tbody></table><div class="legend"><span><span class="cb on" style="width:14px;height:14px"></span> allowed</span><span><span class="cb lock" style="width:14px;height:14px;font-size:9px">–</span> fixed by the bot's rules</span><span><span class="cb changed" style="width:14px;height:14px"></span> unsaved change</span></div></div>"#
    )
}

/// The overrides a save must write: only commands whose ticked roles differ from now.
/// All mod roles ticked means no override (`None`).
pub fn plan_overrides(ticks: &HashMap<CommandKey, Vec<i64>>, mod_roles: &[i64], current: &Overrides) -> Vec<(CommandKey, Option<Vec<i64>>)> {
    let sorted = |v: &[i64]| {
        let mut v: Vec<i64> = v.iter().copied().filter(|r| mod_roles.contains(r)).collect();
        v.sort_unstable();
        v.dedup();
        v
    };
    CommandKey::ALL
        .into_iter()
        .filter_map(|k| {
            let want = sorted(ticks.get(&k).map_or(&[][..], |v| v.as_slice()));
            if want == sorted(&roles_for(current, k, mod_roles)) {
                return None;
            }
            let all = mod_roles.iter().all(|r| want.contains(r));
            Some((k, (!all).then_some(want)))
        })
        .collect()
}

/// Roles to offer, highest first: never @everyone or integration-managed roles; with `assignable`,
/// only roles below the bot's top role (the ones the bot itself hands out).
pub fn role_choices(roles: &[(i64, u16, bool, &str)], everyone: i64, bot_top: u16, assignable: bool) -> Vec<(i64, String)> {
    let mut v: Vec<_> = roles.iter().filter(|r| r.0 != everyone && !r.2 && (!assignable || r.1 < bot_top)).collect();
    v.sort_by_key(|r| std::cmp::Reverse(r.1));
    v.into_iter().map(|r| (r.0, r.3.to_string())).collect()
}

fn roles_from_cache(staff: &Staff, assignable: bool) -> Vec<(i64, String)> {
    let Some(g) = staff.bot.ctx.cache.guild(staff.bot.data.home_guild) else { return vec![] };
    let me = staff.bot.ctx.cache.current_user().id;
    // Bot not in the member cache: offer every role; the cores still refuse roles above it.
    let top = g.members.get(&me).map_or(u16::MAX, |m| m.roles.iter().filter_map(|r| g.roles.get(r)).map(|r| r.position).max().unwrap_or(0));
    let roles: Vec<_> = g.roles.values().map(|r| (r.id.get() as i64, r.position, r.managed, r.name.as_str())).collect();
    role_choices(&roles, g.id.get() as i64, top, assignable)
}

/// Roles a member could pick for a list (mod roles, ignored roles, trusted…): not @everyone, not managed.
pub fn pickable_roles(staff: &Staff) -> Vec<(i64, String)> {
    roles_from_cache(staff, false)
}

/// Roles the bot gives or takes (verify, quarantine, Standby): also below the bot's top role.
pub fn assignable_roles(staff: &Staff) -> Vec<(i64, String)> {
    roles_from_cache(staff, true)
}

pub fn role_picker(prefix: &str, all: &[(i64, String)], chosen: &[i64], editable: bool) -> String {
    let disabled = if editable { "" } else { " disabled" };
    let chips: String = all
        .iter()
        .map(|(id, n)| format!(r#"<label class="chip"><input type="checkbox" name="{prefix}{id}" value="1"{}{disabled}> @{}</label>"#, if chosen.contains(id) { " checked" } else { "" }, esc(n)))
        .collect::<String>()
        // Chosen roles the list leaves out stay ticked, so saving the page never drops them.
        + &chosen
            .iter()
            .filter(|c| !all.iter().any(|(id, _)| id == *c))
            .map(|c| format!(r#"<label class="chip"><input type="checkbox" name="{prefix}{c}" value="1" checked{disabled}> role {c}</label>"#))
            .collect::<String>();
    format!(r#"<div class="chips" role="group">{chips}</div>"#)
}

async fn render_page(staff: &Staff, state: &WebState, saved: Option<&str>, err: Option<&str>) -> Result<String, sqlx::Error> {
    let gid = staff.bot.data.home_guild.get() as i64;
    let head = r#"<div class="title"><div><h1>Commands &amp; permissions</h1><p class="sub">Who may run each moderation command. The owner and Administrators can always run everything; so can members whose own Discord permission covers the command.</p></div></div>"#;
    if !can_config(staff) {
        return Ok(format!(r#"{head}<div class="card">{HIDDEN}</div>"#));
    }
    let s = crate::settings::get_or_create(&state.db, gid).await?;
    let ss = crate::staff::store::get_settings(&state.db, gid).await?;
    let o = access::load(&state.db, gid).await?;
    let v_guild = updated_at(&state.db, SettingsTable::Guild, gid).await?.timestamp_micros();
    let v_over = updated_at(&state.db, SettingsTable::CommandOverrides, gid).await?.timestamp_micros();
    let names = Names::of(staff);
    let substaff: Vec<i64> = ss.substaff_roles.iter().copied().filter(|r| !s.mod_roles.contains(r)).collect();
    let matrix = render_matrix(&Matrix { mod_roles: &s.mod_roles, substaff: &substaff, standby_cmds: &ss.standby_commands, overrides: &o, names: &names, editable: true });
    let picker = role_picker("mr:", &pickable_roles(staff), &s.mod_roles, true);
    let dm = if s.dm_show_moderator { " checked" } else { "" };
    Ok(format!(
        r#"{head}{}<form method="post" action="/permissions" data-savebar>{}<div class="card"><div class="row"><div><h3>Mod roles</h3><p>These roles count as moderators everywhere: panel, slash commands, health check. Add a role here to give it columns in the table below.</p></div><div><span class="f">Roles</span>{picker}</div></div><div class="row"><div><h3>Per-command access</h3><p>Tick a mod role to let it run that command. A command with every box ticked works as before. Sub-staff only get commands while on Standby.</p></div>{matrix}</div><div class="row"><div><h3>DM messages</h3><p>Saved with the rest of this page.</p></div><div><label class="sw"><span><span>Show the moderator's name in DMs</span><br><span class="sub" style="font-size:12px">Off: DMs say "a moderator".</span></span><input type="checkbox" name="dm_show" value="1"{dm}></label></div></div></div>{}</form>"#,
        notice(saved, err),
        form_meta(&staff.session.csrf, &[("v_guild", v_guild), ("v_over", v_over)]),
        savebar("commands & permissions")
    ))
}

async fn respond(staff: &Staff, state: &WebState, status: StatusCode, saved: Option<&str>, err: Option<&str>) -> Response {
    match render_page(staff, state, saved, err).await {
        Ok(body) => {
            let guild = guild_name(staff);
            (status, Html(page(&shell(staff, "Commands & permissions", NavItem::Permissions, &guild), &body))).into_response()
        }
        Err(e) => server_error(e),
    }
}

pub async fn get(staff: Staff, State(state): State<WebState>, Query(q): Query<HashMap<String, String>>) -> Response {
    let saved = q.contains_key("saved").then_some("Saved. Changes apply in Discord right away.");
    respond(&staff, &state, StatusCode::OK, saved, None).await
}

pub async fn post(staff: Staff, State(state): State<WebState>, Form(form): Form<HashMap<String, String>>) -> Response {
    if let Err(r) = staff.csrf(&form) {
        return r;
    }
    let (staff, state) = (&staff, &state);
    let refuse = |msg: String| async move { respond(staff, state, StatusCode::CONFLICT, None, Some(&msg)).await };
    if !can_config(staff) {
        return respond(staff, state, StatusCode::FORBIDDEN, None, Some("You need Manage Server to use /config.")).await;
    }
    let gid = staff.bot.data.home_guild.get() as i64;
    let loaded = [(SettingsTable::Guild, version(&form, "v_guild")), (SettingsTable::CommandOverrides, version(&form, "v_over"))];
    match check_versions(&state.db, gid, &loaded, &["Moderation", "Permissions"]).await {
        Ok(None) => {}
        Ok(Some(c)) => return refuse(c.message(&Names::of(staff))).await,
        Err(e) => return server_error(e),
    }
    let (s, o) = match (crate::settings::get_or_create(&state.db, gid).await, access::load(&state.db, gid).await) {
        (Ok(s), Ok(o)) => (s, o),
        (Err(e), _) | (_, Err(e)) => return server_error(e),
    };
    let inv = Invoker::from_dashboard(&staff.bot.ctx, &staff.bot.data, staff.bot.data.home_guild, &staff.member.user);
    let names = Names::of(staff);
    let mut done: Vec<String> = vec![];
    // Overrides first, while the old mod roles (the matrix columns) are still the mod roles.
    let ticks: HashMap<CommandKey, Vec<i64>> = CommandKey::ALL.iter().map(|k| (*k, ids_with_prefix(&form, &format!("p:{}:", k.token())))).collect();
    for (cmd, new) in plan_overrides(&ticks, &s.mod_roles, &o) {
        let r = match &new {
            None => core::permissions_reset(&inv, cmd).await,
            Some(r) => core::permissions_set(&inv, cmd, r.iter().map(|x| RoleId::new(*x as u64)).collect()).await,
        };
        if let Err(e) = r {
            return refuse(refusal(&e)).await;
        }
        let who = new.map_or("all mod roles".into(), |r| if r.is_empty() { "no mod roles".into() } else { r.iter().map(|x| names.role(*x)).collect::<Vec<_>>().join(", ") });
        done.push(format!("{}: {who}", cmd.label()));
    }
    let mods = ids_with_prefix(&form, "mr:");
    let mut old = s.mod_roles.clone();
    old.sort_unstable();
    if mods != old {
        if let Err(e) = core::set_role_list(&inv, RoleList::Mod, mods.iter().map(|x| RoleId::new(*x as u64)).collect()).await {
            return refuse(refusal(&e)).await;
        }
        done.push(format!("Mod roles: {}", if mods.is_empty() { "none".into() } else { mods.iter().map(|x| names.role(*x)).collect::<Vec<_>>().join(", ") }));
    }
    let dm = form.contains_key("dm_show");
    if dm != s.dm_show_moderator {
        if let Err(e) = core::set_dm_showmod(&inv, dm).await {
            return refuse(refusal(&e)).await;
        }
        done.push(format!("Moderator name in DMs: {}", if dm { "shown" } else { "hidden" }));
    }
    log_dashboard_change(staff, "Commands & permissions", &done).await;
    Redirect::to("/permissions?saved=1").into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn role_picker_keeps_chosen_roles_it_cannot_list() {
        // A mod role missing from the pick list must still be sent back ticked, or a save drops it.
        let h = role_picker("mr:", &[(1, "Mods".into())], &[1, 9], true);
        assert!(h.contains(r#"name="mr:9" value="1" checked"#), "{h}");
    }

    #[test]
    fn role_choices_keep_high_roles_unless_assignable() {
        let roles = [(1, 0, false, "everyone"), (2, 5, false, "Admin"), (3, 2, false, "Member"), (4, 1, true, "BotRole")];
        let all: Vec<i64> = role_choices(&roles, 1, 3, false).iter().map(|r| r.0).collect();
        assert_eq!(all, vec![2, 3]);
        let low: Vec<i64> = role_choices(&roles, 1, 3, true).iter().map(|r| r.0).collect();
        assert_eq!(low, vec![3]);
    }
    use crate::moderation::access::{CommandKey, Overrides};

    fn names() -> Names {
        let mut n = Names::default();
        n.roles.insert(1, "<b>Mod</b>".into());
        n.roles.insert(2, "Senior".into());
        n.roles.insert(9, "Old".into());
        n.roles.insert(5, "Helper".into());
        n
    }

    #[test]
    fn matrix_escapes_role_names_and_marks_removed() {
        let o = Overrides([(CommandKey::Kick, vec![2, 9])].into_iter().collect());
        let n = names();
        let html = render_matrix(&Matrix { mod_roles: &[1, 2], substaff: &[5], standby_cmds: &["warn".into()], overrides: &o, names: &n, editable: true });
        assert!(html.contains("@&lt;b&gt;Mod&lt;/b&gt;"));
        assert!(!html.contains("<b>Mod</b>"));
        assert!(html.contains(r#"class="removed""#) && html.contains("@Old"));
        assert!(!html.contains(r#"name="p:kick:9""#), "a removed role has no checkbox");
        assert!(html.contains(r#"name="p:kick:2" value="1" checked"#));
        assert!(!html.contains(r#"name="p:kick:1" value="1" checked"#));
        assert!(html.contains(r#"name="p:warn:1" value="1" checked"#), "no override: every mod role");
        assert!(html.contains("/config"), "locked config row");
    }

    #[test]
    fn plan_only_changed() {
        let mods = [1, 2];
        let o = Overrides([(CommandKey::Kick, vec![2])].into_iter().collect());
        let mut ticks: std::collections::HashMap<CommandKey, Vec<i64>> = CommandKey::ALL.iter().map(|k| (*k, vec![1, 2])).collect();
        ticks.insert(CommandKey::Kick, vec![2]);
        assert!(plan_overrides(&ticks, &mods, &o).is_empty(), "saving without changes changes nothing");
        ticks.insert(CommandKey::Kick, vec![1, 2]);
        ticks.insert(CommandKey::Ban, vec![]);
        let mut p = plan_overrides(&ticks, &mods, &o);
        p.sort_by_key(|(k, _)| k.token());
        assert_eq!(p, vec![(CommandKey::Ban, Some(vec![])), (CommandKey::Kick, None)]);
    }
}
