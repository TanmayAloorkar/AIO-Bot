//! The Utility panel: a second panel message for server tools, with its own `ut:` ids.

use crate::invoker::Invoker;
use crate::moderation::perms::require_manage_server;
use crate::panel::flows::{modal_values, msg, outcome_of};
use crate::reply::{self, Tone};
use crate::utility::members::commands::{self as mc, KINDS};
use crate::utility::members::render::{serverinfo_embed, userinfo_embed};
use crate::utility::members::store::{self, MemberSettings};
use crate::{Context, Data, Error, UserError};
use poise::serenity_prelude::{
    self as serenity, ButtonStyle, ChannelId, ChannelType, ComponentInteraction, ComponentInteractionDataKind, CreateActionRow, CreateButton, CreateEmbed, CreateInputText,
    CreateInteractionResponse, CreateInteractionResponseFollowup, CreateMessage, CreateModal, CreateSelectMenu, CreateSelectMenuKind, CreateSelectMenuOption, InputTextStyle, MessageFlags,
    ModalInteraction, RoleId,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Which {
    Welcome,
    Goodbye,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UtId {
    Home,
    Members,
    UserInfo,
    UserPick,
    ServerInfo,
    Invites,
    Settings(Which),
    AutoRoles,
    Counters,
    Toggle(Which),
    Style(Which),
    Dm,
    Channel(Which),
    /// Opens the text pop-up; also the pop-up's own id.
    Edit(Which),
    Test(Which),
    RolesPeople,
    RolesBots,
    CounterAdd,
    CounterRemove,
}

fn w(x: Which) -> &'static str {
    match x {
        Which::Welcome => "w",
        Which::Goodbye => "g",
    }
}

impl UtId {
    pub fn encode(self) -> String {
        let s = match self {
            UtId::Home => "home".to_string(),
            UtId::Members => "m".into(),
            UtId::UserInfo => "ui".into(),
            UtId::UserPick => "up".into(),
            UtId::ServerInfo => "si".into(),
            UtId::Invites => "iv".into(),
            UtId::Settings(x) => format!("s:{}", w(x)),
            UtId::AutoRoles => "ar".into(),
            UtId::Counters => "mc".into(),
            UtId::Toggle(x) => format!("t:{}", w(x)),
            UtId::Style(x) => format!("y:{}", w(x)),
            UtId::Dm => "dm".into(),
            UtId::Channel(x) => format!("c:{}", w(x)),
            UtId::Edit(x) => format!("e:{}", w(x)),
            UtId::Test(x) => format!("x:{}", w(x)),
            UtId::RolesPeople => "rp".into(),
            UtId::RolesBots => "rb".into(),
            UtId::CounterAdd => "ma".into(),
            UtId::CounterRemove => "mr".into(),
        };
        format!("ut:{s}")
    }

    pub fn decode(id: &str) -> Option<Self> {
        let rest = id.strip_prefix("ut:")?;
        let which = |t: &str| match t {
            "w" => Some(Which::Welcome),
            "g" => Some(Which::Goodbye),
            _ => None,
        };
        Some(match rest.split_once(':') {
            Some(("s", t)) => UtId::Settings(which(t)?),
            Some(("t", t)) => UtId::Toggle(which(t)?),
            Some(("y", t)) => UtId::Style(which(t)?),
            Some(("c", t)) => UtId::Channel(which(t)?),
            Some(("e", t)) => UtId::Edit(which(t)?),
            Some(("x", t)) => UtId::Test(which(t)?),
            Some(_) => return None,
            None => match rest {
                "home" => UtId::Home,
                "m" => UtId::Members,
                "ui" => UtId::UserInfo,
                "up" => UtId::UserPick,
                "si" => UtId::ServerInfo,
                "iv" => UtId::Invites,
                "ar" => UtId::AutoRoles,
                "mc" => UtId::Counters,
                "dm" => UtId::Dm,
                "rp" => UtId::RolesPeople,
                "rb" => UtId::RolesBots,
                "ma" => UtId::CounterAdd,
                "mr" => UtId::CounterRemove,
                _ => return None,
            },
        })
    }
}

type Views = (CreateEmbed, Vec<CreateActionRow>);

fn btn(id: UtId, label: &str, style: ButtonStyle) -> CreateButton {
    CreateButton::new(id.encode()).label(label).style(style)
}

fn back(to: UtId) -> CreateButton {
    btn(to, "← Back", ButtonStyle::Secondary)
}

pub fn home() -> Views {
    let e = CreateEmbed::new()
        .colour(Tone::Panel.colour())
        .title("🧰 Utility panel")
        .description("Server tools. Replies are visible only to you.\n\n**👥 Members** — user and server info, invites, welcome and goodbye, auto roles, member counts");
    (e, vec![CreateActionRow::Buttons(vec![btn(UtId::Members, "👥 Members", ButtonStyle::Primary)])])
}

pub fn members() -> Views {
    let e = CreateEmbed::new()
        .colour(Tone::Members.colour())
        .title("👥 Members")
        .field("Look up", "**User info** — account age, roles, permissions, who invited them\n**Server info** — members, channels, boosts\n**Invites** — top inviters and your own count", false)
        .field("Settings (Manage Server)", "**Welcome** · **Goodbye** · **Auto roles** · **Member counts**", false);
    let p = ButtonStyle::Primary;
    let s = ButtonStyle::Secondary;
    (
        e,
        vec![
            CreateActionRow::Buttons(vec![btn(UtId::UserInfo, "User info", p), btn(UtId::ServerInfo, "Server info", p), btn(UtId::Invites, "Invites", p)]),
            CreateActionRow::Buttons(vec![
                btn(UtId::Settings(Which::Welcome), "Welcome", s),
                btn(UtId::Settings(Which::Goodbye), "Goodbye", s),
                btn(UtId::AutoRoles, "Auto roles", s),
                btn(UtId::Counters, "Member counts", s),
            ]),
            CreateActionRow::Buttons(vec![back(UtId::Home)]),
        ],
    )
}

fn settings_view(s: &MemberSettings, which: Which) -> Views {
    let (e, on, embed, ch) = match which {
        Which::Welcome => (mc::welcome_view(s), s.welcome_enabled, s.welcome_embed, s.welcome_channel),
        Which::Goodbye => (mc::goodbye_view(s), s.goodbye_enabled, s.goodbye_embed, s.goodbye_channel),
    };
    let mut first = vec![
        btn(UtId::Toggle(which), if on { "Turn off" } else { "Turn on" }, if on { ButtonStyle::Danger } else { ButtonStyle::Success }),
        btn(UtId::Style(which), if embed { "Use plain text" } else { "Use an embed" }, ButtonStyle::Secondary),
    ];
    if which == Which::Welcome {
        first.push(btn(UtId::Dm, if s.welcome_dm { "Stop the DM" } else { "Also DM them" }, ButtonStyle::Secondary));
    }
    first.push(btn(UtId::Test(which), "Send me a test", ButtonStyle::Secondary));
    let channel = CreateSelectMenu::new(
        UtId::Channel(which).encode(),
        CreateSelectMenuKind::Channel { channel_types: Some(vec![ChannelType::Text, ChannelType::News]), default_channels: ch.map(|c| vec![ChannelId::new(c as u64)]) },
    )
    .placeholder("Channel to post in");
    (
        e,
        vec![
            CreateActionRow::Buttons(first),
            CreateActionRow::SelectMenu(channel),
            CreateActionRow::Buttons(vec![btn(UtId::Edit(which), "Edit the message", ButtonStyle::Primary), back(UtId::Members)]),
        ],
    )
}

fn role_menu(id: UtId, placeholder: &str, chosen: &[i64]) -> CreateActionRow {
    let defaults = (!chosen.is_empty()).then(|| chosen.iter().map(|r| RoleId::new(*r as u64)).collect());
    CreateActionRow::SelectMenu(CreateSelectMenu::new(id.encode(), CreateSelectMenuKind::Role { default_roles: defaults }).placeholder(placeholder).min_values(0).max_values(10))
}

async fn autoroles_view(inv: &Invoker<'_>, s: &MemberSettings) -> Result<Views, Error> {
    Ok((
        mc::autoroles_view(inv, s).await?,
        vec![role_menu(UtId::RolesPeople, "Roles for people", &s.autoroles_humans), role_menu(UtId::RolesBots, "Roles for bots", &s.autoroles_bots), CreateActionRow::Buttons(vec![back(UtId::Members)])],
    ))
}

async fn counters_view(inv: &Invoker<'_>) -> Result<Views, Error> {
    let list = store::counters(&inv.data.db, inv.guild_id.get() as i64).await?;
    let mut rows = vec![];
    if list.len() < mc::MAX_COUNTERS {
        let opts = KINDS.iter().map(|(k, l)| CreateSelectMenuOption::new(*l, *k)).collect();
        rows.push(CreateActionRow::SelectMenu(CreateSelectMenu::new(UtId::CounterAdd.encode(), CreateSelectMenuKind::String { options: opts }).placeholder("Add a count channel…")));
    }
    if !list.is_empty() {
        let names: Vec<String> = inv.ctx.cache.guild(inv.guild_id).map_or(vec![], |g| list.iter().map(|c| g.channels.get(&ChannelId::new(c.channel_id as u64)).map_or_else(|| c.template.clone(), |x| x.name.clone())).collect());
        let opts = list.iter().zip(names.iter().chain(std::iter::repeat(&String::new()))).map(|(c, n)| CreateSelectMenuOption::new(if n.is_empty() { c.template.clone() } else { n.clone() }, c.channel_id.to_string()).description(mc::kind_label(&c.kind))).collect();
        rows.push(CreateActionRow::SelectMenu(CreateSelectMenu::new(UtId::CounterRemove.encode(), CreateSelectMenuKind::String { options: opts }).placeholder("Remove and delete a count channel…")));
    }
    rows.push(CreateActionRow::Buttons(vec![back(UtId::Members)]));
    Ok((mc::counters_view(inv).await?, rows))
}

fn edit_modal(s: &MemberSettings, which: Which) -> CreateModal {
    let input = |id: &str, label: &str, style, v: &str, max: u16, required: bool| {
        let i = CreateInputText::new(style, label, id).max_length(max).required(required);
        if v.is_empty() { i } else { i.value(v) }
    };
    let rows = match which {
        Which::Welcome => {
            let button = if s.welcome_button_label.is_empty() { String::new() } else { format!("{} | {}", s.welcome_button_label, s.welcome_button_url) };
            vec![
                input("title", "Title (embed only)", InputTextStyle::Short, &s.welcome_title, 256, false),
                input("text", "Message", InputTextStyle::Paragraph, &s.welcome_text, 4000, true),
                input("colour", "Colour (embed only), like #baa3ff", InputTextStyle::Short, &format!("#{:06x}", s.welcome_colour), 7, false),
                input("image", "Image link (optional)", InputTextStyle::Short, &s.welcome_image, 400, false),
                input("button", "Button: label | link (optional)", InputTextStyle::Short, &button, 500, false),
            ]
        }
        Which::Goodbye => vec![input("text", "Message", InputTextStyle::Paragraph, &s.goodbye_text, 2000, true)],
    };
    let title = match which {
        Which::Welcome => "Welcome message",
        Which::Goodbye => "Goodbye message",
    };
    CreateModal::new(UtId::Edit(which).encode(), title).components(rows.into_iter().map(CreateActionRow::InputText).collect())
}

/// Applies the pop-up's values: welcome = title, text, colour, image, "label | link"; goodbye = text.
pub fn apply_edit(s: &mut MemberSettings, which: Which, v: &[String]) -> Result<(), UserError> {
    match which {
        Which::Goodbye => s.goodbye_text = v.first().cloned().unwrap_or_default(),
        Which::Welcome => {
            let get = |i: usize| v.get(i).map(|x| x.trim().to_string()).unwrap_or_default();
            s.welcome_title = get(0);
            s.welcome_text = v.get(1).cloned().unwrap_or_default();
            if !get(2).is_empty() {
                s.welcome_colour = mc::parse_colour(&get(2))?;
            }
            s.welcome_image = get(3);
            let b = get(4);
            let (label, url) = b.split_once('|').map_or((b.as_str(), ""), |(l, u)| (l, u));
            s.welcome_button_label = label.trim().to_string();
            s.welcome_button_url = url.trim().to_string();
        }
    }
    Ok(())
}

pub async fn handle(ctx: &serenity::Context, data: &Data, interaction: &serenity::Interaction) {
    let res = match interaction {
        serenity::Interaction::Component(ci) if ci.data.custom_id.starts_with("ut:") && ci.guild_id == Some(data.home_guild) => on_component(ctx, data, ci).await,
        serenity::Interaction::Modal(mi) if mi.data.custom_id.starts_with("ut:") && mi.guild_id == Some(data.home_guild) => on_modal(ctx, data, mi).await,
        _ => return,
    };
    if let Err(e) = res {
        tracing::error!("utility panel interaction failed: {e:?}");
    }
}

fn respond(in_ephemeral: bool, (e, rows): Views) -> CreateInteractionResponse {
    if in_ephemeral {
        CreateInteractionResponse::UpdateMessage(msg(e, rows))
    } else {
        CreateInteractionResponse::Message(msg(e, rows).ephemeral(true))
    }
}

fn single(e: CreateEmbed) -> CreateInteractionResponse {
    CreateInteractionResponse::Message(msg(e, vec![]).ephemeral(true))
}

fn picked(ci: &ComponentInteraction) -> Vec<String> {
    match &ci.data.kind {
        ComponentInteractionDataKind::StringSelect { values } => values.clone(),
        ComponentInteractionDataKind::RoleSelect { values } => values.iter().map(|r| r.to_string()).collect(),
        ComponentInteractionDataKind::ChannelSelect { values } => values.iter().map(|c| c.to_string()).collect(),
        ComponentInteractionDataKind::UserSelect { values } => values.iter().map(|u| u.to_string()).collect(),
        _ => vec![],
    }
}

async fn on_component(ctx: &serenity::Context, data: &Data, ci: &ComponentInteraction) -> Result<(), Error> {
    let Some(id) = UtId::decode(&ci.data.custom_id) else {
        ci.create_response(&ctx.http, single(reply::refused("This button is out of date. Open the panel again.", false))).await?;
        return Ok(());
    };
    let eph = ci.message.flags.is_some_and(|f| f.contains(MessageFlags::EPHEMERAL));
    let inv = Invoker::from_interaction(ctx, data, ci.guild_id.expect("checked in handle"), &ci.user);
    // Slow actions (Discord calls) answer after a deferral.
    if matches!(id, UtId::Test(_) | UtId::CounterAdd | UtId::CounterRemove | UtId::UserPick) {
        ci.defer_ephemeral(&ctx.http).await?;
        let res = slow(&inv, ci, id).await;
        let e = outcome_of(id, false, res);
        ci.create_followup(&ctx.http, CreateInteractionResponseFollowup::new().embed(e).ephemeral(true).allowed_mentions(serenity::CreateAllowedMentions::new())).await?;
        return Ok(());
    }
    if let UtId::Edit(which) = id {
        let s = match require_manage_server(&inv).await {
            Ok(()) => store::get(&data.db, inv.guild_id.get() as i64).await?,
            Err(e) => return Ok(ci.create_response(&ctx.http, single(outcome_of(id, false, Err(e)))).await?),
        };
        ci.create_response(&ctx.http, CreateInteractionResponse::Modal(edit_modal(&s, which))).await?;
        return Ok(());
    }
    let r = match fast(&inv, ci, id).await {
        Ok(Some(v)) => respond(eph, v),
        Ok(None) => return Ok(()),
        Err(e) => single(outcome_of(id, false, Err(e))),
    };
    ci.create_response(&ctx.http, r).await?;
    Ok(())
}

/// Navigation and settings changes that answer with a view.
async fn fast(inv: &Invoker<'_>, ci: &ComponentInteraction, id: UtId) -> Result<Option<Views>, Error> {
    let gid = inv.guild_id.get() as i64;
    let first_id = || picked(ci).first().and_then(|v| v.parse::<i64>().ok());
    let ids = || picked(ci).iter().filter_map(|v| v.parse::<i64>().ok()).collect::<Vec<_>>();
    Ok(Some(match id {
        UtId::Home => home(),
        UtId::Members => members(),
        UtId::UserInfo => {
            let pick = CreateSelectMenu::new(UtId::UserPick.encode(), CreateSelectMenuKind::User { default_users: None }).placeholder("Pick a member");
            (CreateEmbed::new().colour(Tone::Members.colour()).title("👤 User info").description("Pick a member to look up."), vec![CreateActionRow::SelectMenu(pick), CreateActionRow::Buttons(vec![back(UtId::Members)])])
        }
        UtId::ServerInfo => {
            let f = mc::serverinfo_facts(inv.ctx, inv.guild_id).ok_or_else(|| UserError("I can't see this server's details yet. Try again in a moment.".into()))?;
            (serverinfo_embed(&f, chrono::Utc::now()), vec![CreateActionRow::Buttons(vec![back(UtId::Members)])])
        }
        UtId::Invites => {
            let mut e = mc::invites_top_core(inv).await?;
            let mine = store::invited_by(&inv.data.db, gid, inv.user.id.get() as i64).await?;
            e = e.field("Yours", format!("{} joined with your invites", crate::utility::members::render::fmt_count(mine.len() as u64)), false);
            (e, vec![CreateActionRow::Buttons(vec![back(UtId::Members)])])
        }
        UtId::Settings(which) => {
            require_manage_server(inv).await?;
            settings_view(&store::get(&inv.data.db, gid).await?, which)
        }
        UtId::Toggle(which) => settings_view(&mc::update_core(inv, |s| if which == Which::Welcome { s.welcome_enabled = !s.welcome_enabled } else { s.goodbye_enabled = !s.goodbye_enabled }).await?, which),
        UtId::Style(which) => settings_view(&mc::update_core(inv, |s| if which == Which::Welcome { s.welcome_embed = !s.welcome_embed } else { s.goodbye_embed = !s.goodbye_embed }).await?, which),
        UtId::Dm => settings_view(&mc::update_core(inv, |s| s.welcome_dm = !s.welcome_dm).await?, Which::Welcome),
        UtId::Channel(which) => {
            let c = first_id();
            settings_view(&mc::update_core(inv, |s| if which == Which::Welcome { s.welcome_channel = c.or(s.welcome_channel) } else { s.goodbye_channel = c.or(s.goodbye_channel) }).await?, which)
        }
        UtId::AutoRoles => {
            require_manage_server(inv).await?;
            autoroles_view(inv, &store::get(&inv.data.db, gid).await?).await?
        }
        UtId::RolesPeople => {
            let r = ids();
            let s = mc::update_core(inv, |s| s.autoroles_humans = r).await?;
            autoroles_view(inv, &s).await?
        }
        UtId::RolesBots => {
            let r = ids();
            let s = mc::update_core(inv, |s| s.autoroles_bots = r).await?;
            autoroles_view(inv, &s).await?
        }
        UtId::Counters => {
            require_manage_server(inv).await?;
            counters_view(inv).await?
        }
        UtId::UserPick | UtId::Test(_) | UtId::CounterAdd | UtId::CounterRemove | UtId::Edit(_) => return Ok(None),
    }))
}

/// Actions that call Discord and answer with a result embed.
async fn slow(inv: &Invoker<'_>, ci: &ComponentInteraction, id: UtId) -> Result<CreateEmbed, Error> {
    let first = picked(ci).into_iter().next().unwrap_or_default();
    match id {
        UtId::Test(which) => mc::test_core(inv, which == Which::Goodbye).await,
        UtId::CounterAdd => mc::counter_add_core(inv, &first, "").await,
        UtId::CounterRemove => {
            let c = first.parse::<u64>().map_err(|_| UserError("Pick a count channel.".into()))?;
            mc::counter_remove_core(inv, ChannelId::new(c), true).await
        }
        UtId::UserPick => {
            let u = first.parse::<u64>().map_err(|_| UserError("Pick a member.".into()))?;
            let user = serenity::UserId::new(u).to_user(inv.ctx).await?;
            let f = mc::userinfo_facts(inv.ctx, inv.data, inv.guild_id, &user).await;
            Ok(userinfo_embed(&f, chrono::Utc::now()))
        }
        _ => Err(UserError("This button is out of date. Open the panel again.".into()).into()),
    }
}

async fn on_modal(ctx: &serenity::Context, data: &Data, mi: &ModalInteraction) -> Result<(), Error> {
    let Some(UtId::Edit(which)) = UtId::decode(&mi.data.custom_id) else { return Ok(()) };
    let inv = Invoker::from_interaction(ctx, data, mi.guild_id.expect("checked in handle"), &mi.user);
    let values = modal_values(mi);
    let res = async {
        let mut s = store::get(&data.db, inv.guild_id.get() as i64).await?;
        apply_edit(&mut s, which, &values)?;
        mc::save_core(&inv, s).await
    }
    .await;
    let r = match res {
        Ok(s) if mi.message.as_ref().is_some_and(|m| m.flags.is_some_and(|f| f.contains(MessageFlags::EPHEMERAL))) => CreateInteractionResponse::UpdateMessage({
            let (e, rows) = settings_view(&s, which);
            msg(e, rows)
        }),
        Ok(s) => respond(false, settings_view(&s, which)),
        Err(e) => single(outcome_of(UtId::Edit(which), false, Err(e))),
    };
    mi.create_response(&ctx.http, r).await?;
    Ok(())
}

/// Server tools: post the Utility panel.
#[poise::command(slash_command, guild_only, subcommands("utility_panel"), default_member_permissions = "MANAGE_GUILD")]
pub async fn utility(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Post the Utility panel in a channel.
#[poise::command(slash_command, guild_only, rename = "panel")]
async fn utility_panel(
    ctx: Context<'_>,
    #[description = "Channel to post it in"]
    #[channel_types("Text", "News")]
    channel: serenity::GuildChannel,
) -> Result<(), Error> {
    let inv = Invoker::from_poise(ctx)?;
    require_manage_server(&inv).await?;
    let (e, rows) = home();
    channel.id.send_message(ctx.http(), CreateMessage::new().embed(e).components(rows)).await.map_err(|e| UserError(format!("I couldn't post in <#{}>: {e}", channel.id)))?;
    reply::send(ctx, reply::done(Tone::Panel, "Utility panel posted", &[("Channel", format!("<#{}>", channel.id))], None)).await
}


#[cfg(test)]
mod tests {
    use super::*;

    fn ids(rows: &[CreateActionRow]) -> Vec<String> {
        let v = serde_json::to_value(rows).unwrap();
        v.as_array().unwrap().iter().flat_map(|r| r["components"].as_array().unwrap().clone()).filter_map(|c| c["custom_id"].as_str().map(String::from)).collect()
    }

    #[test]
    fn ids_roundtrip() {
        use Which::*;
        let all = [
            UtId::Home, UtId::Members, UtId::UserInfo, UtId::UserPick, UtId::ServerInfo, UtId::Invites, UtId::Settings(Welcome), UtId::Settings(Goodbye), UtId::AutoRoles, UtId::Counters,
            UtId::Toggle(Welcome), UtId::Toggle(Goodbye), UtId::Style(Welcome), UtId::Style(Goodbye), UtId::Dm, UtId::Channel(Welcome), UtId::Channel(Goodbye), UtId::Edit(Welcome),
            UtId::Edit(Goodbye), UtId::Test(Welcome), UtId::Test(Goodbye), UtId::RolesPeople, UtId::RolesBots, UtId::CounterAdd, UtId::CounterRemove,
        ];
        for id in all {
            assert_eq!(UtId::decode(&id.encode()), Some(id), "{}", id.encode());
            assert!(id.encode().len() <= 100);
        }
        assert_eq!(UtId::decode("mp:home"), None);
        assert_eq!(UtId::decode("ut:nope"), None);
    }

    #[test]
    fn welcome_edit_parses_button_and_colour() {
        let mut s = crate::utility::members::hooks::tests_support::settings();
        let v = ["Hi", "Hello {user}", "#112233", "", "Rules | https://x.y"].map(String::from);
        apply_edit(&mut s, Which::Welcome, &v).unwrap();
        assert_eq!((s.welcome_colour, s.welcome_button_label.as_str(), s.welcome_button_url.as_str()), (0x112233, "Rules", "https://x.y"));
        let bad = ["Hi", "x", "purple", "", ""].map(String::from);
        assert!(apply_edit(&mut s, Which::Welcome, &bad).is_err());
    }

    #[test]
    fn home_has_members() {
        let (_, rows) = home();
        assert_eq!(ids(&rows), [UtId::Members.encode()]);
        let (_, rows) = members();
        let got = ids(&rows);
        for id in [UtId::UserInfo, UtId::ServerInfo, UtId::Invites, UtId::Settings(Which::Welcome), UtId::Settings(Which::Goodbye), UtId::AutoRoles, UtId::Counters, UtId::Home] {
            assert!(got.contains(&id.encode()), "{got:?}");
        }
    }
}
