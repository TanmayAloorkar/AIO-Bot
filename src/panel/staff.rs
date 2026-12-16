//! Panel → 🧑‍💼 Staff (spec §8). Pages are built on the staff flows; their buttons use the `st:` codec
//! and reach this module through `staff::handle`.
use super::flows::{modal_values, msg, outcome_of, show_views};
use super::id::PanelId;
use crate::invoker::Invoker;
use crate::moderation::perms::require_manage_server;
use crate::reply::Tone;
use crate::staff::config::{self as cfg, RoleChange};
use crate::staff::ids::{MemberAct, SettingKey, StaffId, StaffPage, ToggleKey};
use crate::staff::logic::{can_handle_modmail, StandbyCmd};
use crate::staff::store::{self, HandoffNote, StaffSettings, StandbySession, StatusRow, Ticket};
use crate::staff::{commands, modmail, standby, status};
use crate::{Data, Error, UserError};
use poise::serenity_prelude::{
    self as serenity, ButtonStyle, ChannelId, ChannelType, ComponentInteraction, ComponentInteractionDataKind, CreateActionRow, CreateButton, CreateEmbed,
    CreateEmbedFooter, CreateInputText, CreateInteractionResponse, CreateInteractionResponseMessage, CreateModal, CreateSelectMenu, CreateSelectMenuKind,
    CreateSelectMenuOption, EditInteractionResponse, InputTextStyle, MessageFlags, ModalInteraction, RoleId, UserId,
};

type Views = (CreateEmbed, Vec<CreateActionRow>);

const PAGES: [(StaffPage, &str, &str); 5] = [
    (StaffPage::Status, "🟢 Status", "Set yourself available, busy or unavailable."),
    (StaffPage::Standby, "⏱️ Standby", "Temporary mod permissions for helpers."),
    (StaffPage::Handoff, "📝 Handoff", "Notes for the next shift."),
    (StaffPage::Modmail, "📬 Modmail", "Waiting tickets, blocks, snippets, history."),
    (StaffPage::Settings, "⚙️ Settings", "Channels, roles, modmail and appeals · Manage Server only"),
];

fn btn(id: StaffId, label: &str, style: ButtonStyle) -> CreateButton {
    CreateButton::new(id.encode()).label(label).style(style)
}

fn back() -> CreateButton {
    btn(StaffId::Panel(StaffPage::Home), "⬅ Back", ButtonStyle::Secondary)
}

fn embed(title: &str) -> CreateEmbed {
    CreateEmbed::new().colour(Tone::Panel.colour()).title(title)
}

fn cut(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

fn ts(t: chrono::DateTime<chrono::Utc>) -> String {
    format!("<t:{}:R>", t.timestamp())
}

/// Lines joined and capped at `max` characters without cutting a line: the rest becomes "…and N more".
fn capped(lines: &[String], max: usize) -> String {
    let mut out = String::new();
    for (i, l) in lines.iter().enumerate() {
        let more = format!("\n…and {} more", lines.len() - i);
        if out.chars().count() + l.chars().count() + 1 + more.chars().count() > max {
            return out + &more;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(l);
    }
    out
}

/// The Staff category page (mockup staff 2).
pub fn home() -> Views {
    let lines: Vec<String> = PAGES.iter().map(|(_, l, d)| format!("**{l}** {d}")).collect();
    let e = embed("🧑‍💼 Staff").description(lines.join("\n"));
    let buttons = PAGES.iter().map(|(p, l, _)| btn(StaffId::Panel(*p), l, if *p == StaffPage::Settings { ButtonStyle::Secondary } else { ButtonStyle::Primary })).collect();
    let home = CreateButton::new(PanelId::Home.encode()).label("⬅ Back").style(ButtonStyle::Secondary);
    (e, vec![CreateActionRow::Buttons(buttons), CreateActionRow::Buttons(vec![home])])
}

pub fn status_page(row: Option<&StatusRow>) -> Views {
    let now = match row {
        Some(r) => format!("**{}**{}", r.status, r.note.as_deref().map(|n| format!(" · {n}")).unwrap_or_default()),
        None => "**unavailable** (not set yet)".into(),
    };
    let mut rows = status::board_rows();
    if let Some(CreateActionRow::Buttons(b)) = rows.first_mut() {
        b.pop(); // the board's "Add handoff note" (the Handoff page has its own)
        b.push(back());
    }
    (embed("🟢 Status").description(format!("Your status: {now}")), rows)
}

/// What only Manage Server sees on the Standby page.
pub struct StandbyAdmin<'a> {
    pub sessions: &'a [StandbySession],
    pub blocked: &'a [i64],
    pub settings: &'a StaffSettings,
}

pub fn standby_page(mine: Option<&StandbySession>, admin: Option<StandbyAdmin>) -> Views {
    let mut e = embed("⏱️ Standby");
    e = e.description(match mine {
        Some(s) => format!("You're on Standby until {}. Reason: {}", ts(s.ends_at), s.reason),
        None => "You're not on Standby. Start asks for a reason and how long.".into(),
    });
    let first = match mine {
        Some(s) => btn(StaffId::StandbyEnd(s.id), "⏹️ End my Standby", ButtonStyle::Danger),
        None => btn(StaffId::StandbyStartModal, "▶️ Start", ButtonStyle::Success),
    };
    let mut rows = vec![CreateActionRow::Buttons(vec![first, back()])];
    if let Some(a) = admin {
        let lines: Vec<String> = a.sessions.iter().map(|s| format!("<@{}> until {} · {}", s.user_id, ts(s.ends_at), cut(&s.reason, 80))).collect();
        e = e.field("Active sessions", if lines.is_empty() { "None.".into() } else { capped(&lines, 1024) }, false);
        let blocked: Vec<String> = a.blocked.iter().map(|u| format!("<@{u}>")).collect();
        e = e.field("Blocked", if blocked.is_empty() { "None. Unblock with /standby unblock.".into() } else { capped(&blocked, 1024) }, false);
        let s = a.settings;
        e = e.field("Settings", format!("Max {} min · role {} · commands: {}", s.standby_max_mins, s.standby_role.map_or("not set".into(), |r| format!("<@&{r}>")), s.standby_commands.join(", ")), false);
        let options = StandbyCmd::ALL
            .iter()
            .map(|c| CreateSelectMenuOption::new(c.token(), c.token()).default_selection(s.standby_commands.iter().any(|t| t == c.token())))
            .collect();
        rows.push(CreateActionRow::SelectMenu(
            CreateSelectMenu::new(StaffId::StandbyCommandsPick.encode(), CreateSelectMenuKind::String { options }).placeholder("Allowed commands").min_values(0).max_values(StandbyCmd::ALL.len() as u8),
        ));
        rows.push(CreateActionRow::SelectMenu(
            CreateSelectMenu::new(StaffId::StandbyRolePick.encode(), CreateSelectMenuKind::Role { default_roles: Some(s.standby_role.map(|r| RoleId::new(r as u64)).into_iter().collect()) })
                .placeholder("Standby role")
                .min_values(0)
                .max_values(1),
        ));
        rows.push(role_select(SettingKey::SubstaffRoles, "Helper roles (Asteria ✶)", &s.substaff_roles));
        // The presser's own session already has "End my Standby": a second button with its id would be rejected.
        let ends: Vec<CreateButton> = a.sessions.iter().filter(|s| mine.is_none_or(|m| m.id != s.id)).take(5).map(|s| btn(StaffId::StandbyEnd(s.id), &format!("End #{}", s.id), ButtonStyle::Danger)).collect();
        if !ends.is_empty() {
            rows.push(CreateActionRow::Buttons(ends));
        }
    }
    (e, rows)
}

pub fn handoff_page(notes: &[HandoffNote]) -> Views {
    let lines: Vec<String> = notes.iter().map(|n| format!("**#{}** {} · <@{}> {}", n.id, cut(&n.text, 200), n.author_id, ts(n.created_at))).collect();
    let e = embed("📝 Handoff").description(if lines.is_empty() { "No open notes.".into() } else { capped(&lines, 4000) });
    let mut rows = vec![CreateActionRow::Buttons(vec![btn(StaffId::HandoffAdd, "📝 Add note", ButtonStyle::Primary), back()])];
    rows.extend(status::resolve_menu(notes));
    (e, rows)
}

fn user_select(act: MemberAct, placeholder: &str) -> CreateActionRow {
    CreateActionRow::SelectMenu(CreateSelectMenu::new(StaffId::MemberPick(act).encode(), CreateSelectMenuKind::User { default_users: None }).placeholder(placeholder))
}

fn ticket_line(t: &Ticket) -> String {
    let what = match t.case_number {
        Some(c) if t.kind == "appeal" => format!("Appeal #{} · case #{c}", t.number),
        _ => format!("Ticket #{}", t.number),
    };
    let link = match (t.card_channel, t.card_message) {
        (Some(c), Some(m)) => format!(" · [card](https://discord.com/channels/{}/{c}/{m})", t.guild_id),
        _ => String::new(),
    };
    format!("{what} · <@{}> {}{link}", t.member_id, ts(t.created_at))
}

pub fn modmail_page(waiting: &[Ticket], snippets: &[(String, String)]) -> Views {
    let lines: Vec<String> = waiting.iter().map(ticket_line).collect();
    let mut e = embed("📬 Modmail").description(if lines.is_empty() { "Nothing waiting.".into() } else { capped(&lines, 4000) });
    let names: Vec<String> = snippets.iter().map(|(n, _)| n.clone()).collect();
    e = e.field(format!("Snippets ({}/25)", snippets.len()), if names.is_empty() { "None yet.".into() } else { cut(&names.join(", "), 1024) }, false);
    let mut rows = vec![
        user_select(MemberAct::Block, "Block a member from modmail"),
        user_select(MemberAct::Unblock, "Unblock a member"),
        user_select(MemberAct::History, "Look up a member's modmail history"),
        CreateActionRow::Buttons(vec![btn(StaffId::SnippetAdd, "➕ Add snippet", ButtonStyle::Primary), back()]),
    ];
    if !snippets.is_empty() {
        let options = snippets.iter().take(25).map(|(n, _)| CreateSelectMenuOption::new(cut(n, 100), cut(n, 100))).collect();
        rows.push(CreateActionRow::SelectMenu(CreateSelectMenu::new(StaffId::SnippetRemovePick.encode(), CreateSelectMenuKind::String { options }).placeholder("Remove a snippet")));
    }
    (e, rows)
}

fn channel_select(key: SettingKey, placeholder: &str, kind: ChannelType, current: Option<i64>) -> CreateActionRow {
    let defaults = current.map(|c| vec![ChannelId::new(c as u64)]);
    CreateActionRow::SelectMenu(
        CreateSelectMenu::new(StaffId::SettingsSelect(key).encode(), CreateSelectMenuKind::Channel { channel_types: Some(vec![kind]), default_channels: defaults })
            .placeholder(placeholder)
            .min_values(0)
            .max_values(1),
    )
}

fn role_select(key: SettingKey, placeholder: &str, current: &[i64]) -> CreateActionRow {
    let defaults = current.iter().map(|r| RoleId::new(*r as u64)).collect();
    CreateActionRow::SelectMenu(
        CreateSelectMenu::new(StaffId::SettingsSelect(key).encode(), CreateSelectMenuKind::Role { default_roles: Some(defaults) }).placeholder(placeholder).min_values(0).max_values(25),
    )
}

/// Settings (Manage Server). Helper roles live on the Standby page: Discord allows five rows.
pub fn settings_page(s: &StaffSettings) -> Views {
    let e = cfg::view_embed(s).footer(CreateEmbedFooter::new("Turning modmail or appeals on needs the modmail channel and ticket category."));
    let toggle = |k: ToggleKey, name: &str, on: bool| btn(StaffId::Toggle(k), &format!("{} {name}", if on { "Turn off" } else { "Turn on" }), if on { ButtonStyle::Danger } else { ButtonStyle::Success });
    let rows = vec![
        channel_select(SettingKey::ModmailChannel, "Modmail channel (cards)", ChannelType::Text, s.modmail_channel),
        channel_select(SettingKey::StaffChannel, "Staff channel (board, Standby)", ChannelType::Text, s.staff_channel),
        channel_select(SettingKey::TicketCategory, "Ticket category", ChannelType::Category, s.ticket_category),
        role_select(SettingKey::ModmailRoles, "Modmail roles", &s.modmail_roles),
        CreateActionRow::Buttons(vec![
            btn(StaffId::SettingsModal, "⏲️ Limits", ButtonStyle::Secondary),
            toggle(ToggleKey::Modmail, "modmail", s.modmail_enabled),
            toggle(ToggleKey::Appeals, "appeals", s.appeals_enabled),
            back(),
        ]),
    ];
    (e, rows)
}

fn input(label: &str, id: &str, style: InputTextStyle, value: Option<String>, required: bool, max: u16) -> CreateActionRow {
    let mut t = CreateInputText::new(style, label, id).required(required).max_length(max);
    if let Some(v) = value {
        t = t.value(v);
    }
    CreateActionRow::InputText(t)
}

pub fn settings_modal(s: &StaffSettings) -> CreateModal {
    CreateModal::new(StaffId::SettingsModal.encode(), "Staff limits").components(vec![
        input("Appeal cooldown (days, 0-365)", "cooldown", InputTextStyle::Short, Some(s.appeal_cooldown_days.to_string()), true, 3),
        input("Standby max (minutes, 1-1440)", "max", InputTextStyle::Short, Some(s.standby_max_mins.to_string()), true, 4),
    ])
}

pub fn standby_modal(max_mins: i32) -> CreateModal {
    CreateModal::new(StaffId::StandbyStartModal.encode(), "Start Standby").components(vec![
        input(&format!("Minutes (blank for default, max {max_mins})"), "mins", InputTextStyle::Short, None, false, 4),
        input("Reason", "reason", InputTextStyle::Paragraph, None, true, 300),
    ])
}

pub fn snippet_modal() -> CreateModal {
    CreateModal::new(StaffId::SnippetAdd.encode(), "Add snippet").components(vec![
        input("Name", "name", InputTextStyle::Short, None, true, 100),
        input("Text", "body", InputTextStyle::Paragraph, None, true, 4000),
    ])
}

// ---- interactions ----

fn ue(s: &str) -> Error {
    UserError(s.into()).into()
}

/// Builds a page for the presser, with its permission check.
async fn page(inv: &Invoker<'_>, p: StaffPage) -> Result<Views, Error> {
    let (ctx, data) = (inv.ctx, inv.data);
    status::require_staff(ctx, data, inv.user.id).await?;
    let g = inv.guild_id.get() as i64;
    let me = inv.user.id.get() as i64;
    Ok(match p {
        StaffPage::Home => home(),
        StaffPage::Status => status_page(store::statuses(&data.db, g).await?.iter().find(|r| r.user_id == me)),
        StaffPage::Standby => {
            let mine = store::active_standby(&data.db, g, me).await?;
            let s = store::get_settings(&data.db, g).await?;
            if require_manage_server(inv).await.is_ok() {
                let sessions = store::active_sessions(&data.db, g).await?;
                let blocked = store::standby_blocked_list(&data.db, g).await?;
                standby_page(mine.as_ref(), Some(StandbyAdmin { sessions: &sessions, blocked: &blocked, settings: &s }))
            } else {
                standby_page(mine.as_ref(), None)
            }
        }
        StaffPage::Handoff => handoff_page(&store::handoff_open(&data.db, g).await?),
        StaffPage::Modmail => {
            let ss = store::get_settings(&data.db, g).await?;
            if !can_handle_modmail(&modmail::facts_of(ctx, data, inv.user.id).await?, &ss) {
                return Err(ue("Only modmail staff can use the Modmail page."));
            }
            modmail_page(&store::waiting(&data.db, g).await?, &store::snippets(&data.db, g).await?)
        }
        StaffPage::Settings => {
            require_manage_server(inv).await?;
            settings_page(&store::get_settings(&data.db, g).await?)
        }
    })
}

fn in_ephemeral(ci: &ComponentInteraction) -> bool {
    ci.message.flags.is_some_and(|f| f.contains(MessageFlags::EPHEMERAL))
}

async fn refuse(ctx: &serenity::Context, ci: &ComponentInteraction, what: StaffId, e: Error) -> Result<(), Error> {
    ci.create_response(&ctx.http, CreateInteractionResponse::Message(msg(outcome_of(what, false, Err(e)), vec![]).ephemeral(true))).await?;
    Ok(())
}

/// Shows a page in place (or as a new private reply from a public message), or refuses privately.
async fn show(ctx: &serenity::Context, ci: &ComponentInteraction, what: StaffId, res: Result<Views, Error>) -> Result<(), Error> {
    match res {
        Ok(v) => {
            ci.create_response(&ctx.http, show_views(in_ephemeral(ci), v)).await?;
            Ok(())
        }
        Err(e) => refuse(ctx, ci, what, e).await,
    }
}

/// Runs an action, then re-renders `p` in place so the page shows the change.
async fn act_then_page(ctx: &serenity::Context, ci: &ComponentInteraction, inv: &Invoker<'_>, what: StaffId, p: StaffPage, res: Result<CreateEmbed, Error>) -> Result<(), Error> {
    match res {
        Ok(_) => show(ctx, ci, what, page(inv, p).await).await,
        Err(e) => refuse(ctx, ci, what, e).await,
    }
}

/// Runs an action and shows its result as a new private message.
async fn act_reply<F>(ctx: &serenity::Context, ci: &ComponentInteraction, what: StaffId, run: F) -> Result<(), Error>
where
    F: std::future::Future<Output = Result<CreateEmbed, Error>>,
{
    ci.create_response(&ctx.http, CreateInteractionResponse::Defer(CreateInteractionResponseMessage::new().ephemeral(true))).await?;
    let embed = outcome_of(what, false, run.await);
    ci.edit_response(&ctx.http, EditInteractionResponse::new().embed(embed).components(vec![]).allowed_mentions(Default::default())).await?;
    Ok(())
}

fn picked_roles(ci: &ComponentInteraction) -> Option<Vec<i64>> {
    match &ci.data.kind {
        ComponentInteractionDataKind::RoleSelect { values } => Some(values.iter().map(|r| r.get() as i64).collect()),
        _ => None,
    }
}

fn picked_channel(ci: &ComponentInteraction) -> Option<Option<i64>> {
    match &ci.data.kind {
        ComponentInteractionDataKind::ChannelSelect { values } => Some(values.first().map(|c: &ChannelId| c.get() as i64)),
        _ => None,
    }
}

fn picked_strings(ci: &ComponentInteraction) -> Option<&[String]> {
    match &ci.data.kind {
        ComponentInteractionDataKind::StringSelect { values } => Some(values),
        _ => None,
    }
}

fn picked_user(ci: &ComponentInteraction) -> Option<UserId> {
    match &ci.data.kind {
        ComponentInteractionDataKind::UserSelect { values } => values.first().copied(),
        _ => None,
    }
}

const STALE: &str = "This button is out of date.";

/// Panel page components, from the home guild only.
pub async fn on_component(ctx: &serenity::Context, data: &Data, ci: &ComponentInteraction, id: StaffId) -> Result<(), Error> {
    let Some(gid) = ci.guild_id else { return refuse(ctx, ci, id, ue(STALE)).await };
    let inv = Invoker::from_interaction(ctx, data, gid, &ci.user);
    let g = gid.get() as i64;
    match id {
        StaffId::Panel(p) => show(ctx, ci, id, page(&inv, p).await).await,
        StaffId::SettingsSelect(k) => {
            let res = match k {
                SettingKey::ModmailChannel | SettingKey::TicketCategory | SettingKey::StaffChannel => match picked_channel(ci) {
                    Some(c) => cfg::set_channel(&inv, k, c).await,
                    None => Err(ue(STALE)),
                },
                SettingKey::ModmailRoles | SettingKey::SubstaffRoles => match picked_roles(ci) {
                    Some(r) => cfg::set_roles(&inv, k, RoleChange::Set(r)).await,
                    None => Err(ue(STALE)),
                },
                SettingKey::StandbyRole => Err(ue(STALE)),
            };
            let back_to = if k == SettingKey::SubstaffRoles { StaffPage::Standby } else { StaffPage::Settings };
            act_then_page(ctx, ci, &inv, id, back_to, res).await
        }
        StaffId::Toggle(k) => {
            let s = store::get_settings(&data.db, g).await?;
            let on = match k {
                ToggleKey::Modmail => !s.modmail_enabled,
                ToggleKey::Appeals => !s.appeals_enabled,
            };
            let res = cfg::toggle(&inv, k, on).await;
            act_then_page(ctx, ci, &inv, id, StaffPage::Settings, res).await
        }
        StaffId::StandbyCommandsPick => {
            let res = match picked_strings(ci) {
                Some(v) => cfg::set_standby_commands(&inv, v.to_vec()).await,
                None => Err(ue(STALE)),
            };
            act_then_page(ctx, ci, &inv, id, StaffPage::Standby, res).await
        }
        StaffId::StandbyRolePick => {
            let res = match picked_roles(ci) {
                Some(r) => cfg::set_standby_role(&inv, r.first().copied()).await,
                None => Err(ue(STALE)),
            };
            act_then_page(ctx, ci, &inv, id, StaffPage::Standby, res).await
        }
        StaffId::SnippetRemovePick => {
            let res = match picked_strings(ci).and_then(|v| v.first()) {
                Some(n) => commands::snippet_remove_core(&inv, n).await,
                None => Err(ue(STALE)),
            };
            act_then_page(ctx, ci, &inv, id, StaffPage::Modmail, res).await
        }
        StaffId::MemberPick(a) => {
            let Some(user) = picked_user(ci) else { return refuse(ctx, ci, id, ue(STALE)).await };
            match a {
                MemberAct::Block => act_reply(ctx, ci, id, modmail::block_core(&inv, user)).await,
                MemberAct::Unblock => act_reply(ctx, ci, id, modmail::unblock_core(&inv, user)).await,
                MemberAct::History => act_reply(ctx, ci, id, modmail::history_core(ctx, data, ci.user.id, user)).await,
            }
        }
        // Pop-up openers: check access before the member types anything.
        StaffId::SettingsModal => match require_manage_server(&inv).await {
            Ok(()) => modal(ctx, ci, settings_modal(&store::get_settings(&data.db, g).await?)).await,
            Err(e) => refuse(ctx, ci, id, e).await,
        },
        StaffId::StandbyStartModal => match status::require_staff(ctx, data, ci.user.id).await {
            Ok(()) => modal(ctx, ci, standby_modal(store::get_settings(&data.db, g).await?.standby_max_mins)).await,
            Err(e) => refuse(ctx, ci, id, e).await,
        },
        StaffId::SnippetAdd => match require_snippets(&inv).await {
            Ok(()) => modal(ctx, ci, snippet_modal()).await,
            Err(e) => refuse(ctx, ci, id, e).await,
        },
        _ => refuse(ctx, ci, id, ue(STALE)).await,
    }
}

/// Snippet editing needs Manage Messages (same as `/snippet add`); checked again on submit.
async fn require_snippets(inv: &Invoker<'_>) -> Result<(), Error> {
    crate::moderation::perms::authorize(inv, serenity::Permissions::MANAGE_MESSAGES, None).await.map(drop)
}

async fn modal(ctx: &serenity::Context, ci: &ComponentInteraction, m: CreateModal) -> Result<(), Error> {
    ci.create_response(&ctx.http, CreateInteractionResponse::Modal(m)).await?;
    Ok(())
}

/// Submitted panel pop-ups; the caller has already deferred and shows the result.
pub async fn submit(ctx: &serenity::Context, data: &Data, mi: &ModalInteraction, id: StaffId) -> Result<CreateEmbed, Error> {
    let gid = mi.guild_id.ok_or_else(|| ue(STALE))?;
    let inv = Invoker::from_interaction(ctx, data, gid, &mi.user);
    let v = modal_values(mi);
    let get = |i: usize| v.get(i).map(|s| s.trim().to_string()).unwrap_or_default();
    match id {
        StaffId::SettingsModal => {
            let days = get(0).parse::<i64>().map_err(|_| ue("Appeal cooldown must be a whole number of days."))?;
            let mins = get(1).parse::<i64>().map_err(|_| ue("Standby max must be a whole number of minutes."))?;
            // Check both before saving either, so a bad second value changes nothing.
            if !(1..=cfg::STANDBY_MAX_CAP_MINS).contains(&mins) {
                return Err(ue(&format!("Standby max must be between 1 and {} minutes.", cfg::STANDBY_MAX_CAP_MINS)));
            }
            let _ = cfg::set_appeal_cooldown(&inv, days).await?;
            cfg::set_standby_max(&inv, mins).await
        }
        StaffId::StandbyStartModal => {
            let mins = match get(0).as_str() {
                "" => None,
                m => Some(m.parse::<i64>().map_err(|_| ue("Minutes must be a whole number."))?),
            };
            standby::start(&inv, mi.user.id, mins, get(1)).await
        }
        StaffId::SnippetAdd => commands::snippet_add_core(&inv, &get(0), &get(1)).await,
        _ => Err(ue(STALE)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panel::view::button_ids;
    use chrono::Utc;

    fn ids(rows: &[CreateActionRow]) -> Vec<String> {
        // Selects carry custom_ids too.
        let v = serde_json::to_value(rows).unwrap();
        v.as_array().unwrap().iter().flat_map(|r| r["components"].as_array().unwrap().clone()).filter_map(|c| c["custom_id"].as_str().map(String::from)).collect()
    }

    fn check(v: Views) {
        let rows = serde_json::to_value(&v.1).unwrap();
        assert!(rows.as_array().unwrap().len() <= 5);
        for r in rows.as_array().unwrap() {
            assert!(r["components"].as_array().unwrap().len() <= 5);
        }
        let e = serde_json::to_value(&v.0).unwrap();
        assert!(e["description"].as_str().map_or(0, |d| d.chars().count()) <= 4096);
        let all = ids(&v.1);
        let unique: std::collections::HashSet<_> = all.iter().collect();
        assert_eq!(unique.len(), all.len(), "duplicate custom_id in {all:?}");
        for id in all {
            assert!(StaffId::decode(&id).is_some() || PanelId::decode(&id).is_some(), "{id}");
        }
    }

    #[test]
    fn staff_pages_button_ids() {
        let now = Utc::now();
        let s = StaffSettings::defaults(1);
        let session = StandbySession { id: 3, guild_id: 1, user_id: 5, reason: "r".into(), started_at: now, ends_at: now, ended_at: None, ended_how: None, announce_channel: None, announce_message: None, role_id: None };
        let sessions: Vec<StandbySession> = (0..7).map(|i| StandbySession { id: i, ..session.clone() }).collect();
        let note = HandoffNote { id: 1, text: "x".repeat(500), author_id: 2, created_at: now };
        let ticket = Ticket {
            guild_id: 1, number: 4, member_id: 9, kind: "appeal".into(), case_number: Some(2), status: "waiting".into(), opened_by: None, closed_by: None, channel_id: None,
            card_channel: Some(7), card_message: Some(8), sticky_message: None, created_at: now, closed_at: None, preserved: false, purge_at: None,
        };
        let snips: Vec<(String, String)> = (0..25).map(|i| (format!("s{i}"), "b".into())).collect();
        check(home());
        check(status_page(None));
        check(standby_page(None, None));
        check(standby_page(Some(&session), Some(StandbyAdmin { sessions: &sessions, blocked: &[1, 2], settings: &s })));
        check(handoff_page(&vec![note; 30]));
        check(handoff_page(&[]));
        check(modmail_page(&vec![ticket; 200], &snips));
        check(modmail_page(&[], &[]));
        check(settings_page(&s));
        // Staff home: the five pages, then Back to the panel home.
        let h = button_ids(&home().1);
        assert_eq!(h.len(), 6);
        assert_eq!(h[5], PanelId::Home.encode());
        // Status page has no handoff button.
        assert!(!ids(&status_page(None).1).contains(&StaffId::HandoffAdd.encode()));
    }

    #[test]
    fn capped_keeps_whole_lines() {
        let lines: Vec<String> = (0..100).map(|i| format!("line {i:03}")).collect();
        let out = capped(&lines, 100);
        assert!(out.chars().count() <= 100);
        assert!(out.ends_with("more"));
        assert!(out.lines().filter(|l| l.starts_with("line")).all(|l| l.len() == 8));
    }

    #[test]
    fn modmail_line_links_card() {
        let now = Utc::now();
        let t = Ticket {
            guild_id: 1, number: 4, member_id: 9, kind: "ticket".into(), case_number: None, status: "waiting".into(), opened_by: None, closed_by: None, channel_id: None,
            card_channel: Some(7), card_message: Some(8), sticky_message: None, created_at: now, closed_at: None, preserved: false, purge_at: None,
        };
        assert!(ticket_line(&t).starts_with("Ticket #4 · <@9>"));
        assert!(ticket_line(&t).ends_with("(https://discord.com/channels/1/7/8)"));
    }
}
