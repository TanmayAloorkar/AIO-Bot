//! The Engagement panel: a home and the Community interaction category. Ids are `en:pn:<inner>` (see `PId`).

use super::community::commands as cc;
use super::community::commands::Feature;
use super::community::store;
use super::giveaways::{commands as gc, store as gs};
use super::rewards::{commands as rc, logic as rl, store as rs};
use crate::invoker::Invoker;
use crate::moderation::perms::require_manage_server;
use crate::panel::flows::{modal_values, outcome_of};
use crate::reply::{self, Tone};
use crate::utility::panel::{picked, respond, single};
use crate::{Context, Data, Error, UserError};
use poise::serenity_prelude::{
    self as serenity, ButtonStyle, ChannelType, ComponentInteraction, CreateActionRow, CreateButton, CreateEmbed, CreateInputText, CreateInteractionResponse, CreateInteractionResponseFollowup, CreateMessage, CreateModal,
    CreateSelectMenu, CreateSelectMenuKind, CreateSelectMenuOption, InputTextStyle, MessageFlags, ModalInteraction,
};

/// A switch on a feature.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum T {
    Daily,
    Weekly,
    Intros,
    Star,
    Mail,
    Boost,
}

/// A channel pick that saves a setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum P {
    Announce,
    Daily,
    Weekly,
    Intros,
    Star,
    Mail,
    Boost,
}

/// Something posted in the channel the panel is used in, or now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum X {
    Daily,
    Weekly,
    IntroButton,
}

/// A rewards feature page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RF {
    Levels,
    Points,
    Rep,
    Badges,
    Events,
    Spotlight,
}

/// A switch in rewards.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RT {
    Xp,
    Announce,
    Replace,
    Rep,
    Spot,
}

/// A channel pick in rewards.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RP {
    LevelUp,
    Spot,
}

/// A member's own view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Me {
    Profile,
    Rank,
    BoardXp,
    BoardPoints,
    BoardRep,
    Points,
    Rep,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PId {
    Home,
    Community,
    Rewards,
    Giveaways,
    /// Opens the "start a giveaway" pop-up.
    GStart,
    /// End, cancel or reroll the giveaway picked from a menu.
    GEnd,
    GCancel,
    GReroll,
    R(RF),
    RTog(RT),
    RPick(RP),
    Me(Me),
    /// Opens the "add a milestone role" pop-up.
    AddMs,
    /// The role pick that finishes a milestone for this level.
    Ms(i32),
    /// Removes a milestone role.
    RmMs,
    /// Opens the "start an event reward" pop-up.
    EvStart,
    SpotNow,
    F(Feature),
    Tog(T),
    Pick(P),
    /// Removes a designated announcement channel.
    AnnDel,
    /// Starts an announcement in the first designated channel.
    AnnNew,
    /// The role pick that adds a mail ping role.
    MailRole,
    /// Removes a mail ping role.
    MailRoleDel,
    Post(X),
    /// Opens the "add a question" pop-up (true = weekly).
    AddQ(bool),
    /// Opens the "edit the boost text" pop-up.
    EditBoost,
    /// A pop-up's own id.
    Modal(M),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum M {
    Daily,
    Weekly,
    Boost,
    Milestone,
    Event,
    Giveaway,
}

fn f_tok(f: Feature) -> &'static str {
    match f {
        Feature::Announce => "a",
        Feature::Questions => "q",
        Feature::Intros => "i",
        Feature::Starboard => "s",
        Feature::Mail => "m",
        Feature::Boost => "b",
    }
}

fn f_from(t: &str) -> Option<Feature> {
    Some(match t {
        "a" => Feature::Announce,
        "q" => Feature::Questions,
        "i" => Feature::Intros,
        "s" => Feature::Starboard,
        "m" => Feature::Mail,
        "b" => Feature::Boost,
        _ => return None,
    })
}

const TS: [(T, &str); 6] = [(T::Daily, "d"), (T::Weekly, "w"), (T::Intros, "i"), (T::Star, "s"), (T::Mail, "m"), (T::Boost, "b")];
const PS: [(P, &str); 7] = [(P::Announce, "a"), (P::Daily, "d"), (P::Weekly, "w"), (P::Intros, "i"), (P::Star, "s"), (P::Mail, "m"), (P::Boost, "b")];
const XS: [(X, &str); 3] = [(X::Daily, "d"), (X::Weekly, "w"), (X::IntroButton, "i")];
const MS: [(M, &str); 6] = [(M::Daily, "d"), (M::Weekly, "w"), (M::Boost, "b"), (M::Milestone, "l"), (M::Event, "e"), (M::Giveaway, "g")];
const RFS: [(RF, &str); 6] = [(RF::Levels, "l"), (RF::Points, "p"), (RF::Rep, "r"), (RF::Badges, "b"), (RF::Events, "e"), (RF::Spotlight, "s")];
const RTS: [(RT, &str); 5] = [(RT::Xp, "x"), (RT::Announce, "a"), (RT::Replace, "r"), (RT::Rep, "p"), (RT::Spot, "s")];
const RPS: [(RP, &str); 2] = [(RP::LevelUp, "l"), (RP::Spot, "s")];
const MES: [(Me, &str); 7] = [(Me::Profile, "p"), (Me::Rank, "r"), (Me::BoardXp, "x"), (Me::BoardPoints, "o"), (Me::BoardRep, "e"), (Me::Points, "b"), (Me::Rep, "u")];

fn tok<A: Copy + PartialEq>(table: &[(A, &'static str)], a: A) -> &'static str {
    table.iter().find(|(x, _)| *x == a).map(|(_, t)| *t).unwrap_or("?")
}

fn untok<A: Copy>(table: &[(A, &str)], t: &str) -> Option<A> {
    table.iter().find(|(_, x)| *x == t).map(|(a, _)| *a)
}

impl PId {
    pub fn encode(self) -> String {
        let s = match self {
            PId::Home => "h".to_string(),
            PId::Community => "c".to_string(),
            PId::Rewards => "rw".to_string(),
            PId::Giveaways => "gv".to_string(),
            PId::GStart => "gs".to_string(),
            PId::GEnd => "ge".to_string(),
            PId::GCancel => "gc".to_string(),
            PId::GReroll => "gr".to_string(),
            PId::R(f) => format!("r:{}", tok(&RFS, f)),
            PId::RTog(t) => format!("rt:{}", tok(&RTS, t)),
            PId::RPick(p) => format!("rp:{}", tok(&RPS, p)),
            PId::Me(m) => format!("me:{}", tok(&MES, m)),
            PId::AddMs => "am".to_string(),
            PId::Ms(l) => format!("ms:{l}"),
            PId::RmMs => "rm".to_string(),
            PId::EvStart => "es".to_string(),
            PId::SpotNow => "sn".to_string(),
            PId::F(f) => format!("f:{}", f_tok(f)),
            PId::Tog(t) => format!("t:{}", tok(&TS, t)),
            PId::Pick(p) => format!("p:{}", tok(&PS, p)),
            PId::AnnDel => "ad".to_string(),
            PId::AnnNew => "an".to_string(),
            PId::MailRole => "mr".to_string(),
            PId::MailRoleDel => "md".to_string(),
            PId::Post(x) => format!("x:{}", tok(&XS, x)),
            PId::AddQ(w) => format!("q:{}", if w { "w" } else { "d" }),
            PId::EditBoost => "eb".to_string(),
            PId::Modal(m) => format!("m:{}", tok(&MS, m)),
        };
        format!("en:pn:{s}")
    }

    pub fn decode(s: &str) -> Option<Self> {
        let s = s.strip_prefix("en:pn:")?;
        match s {
            "h" => return Some(PId::Home),
            "c" => return Some(PId::Community),
            "rw" => return Some(PId::Rewards),
            "gv" => return Some(PId::Giveaways),
            "gs" => return Some(PId::GStart),
            "ge" => return Some(PId::GEnd),
            "gc" => return Some(PId::GCancel),
            "gr" => return Some(PId::GReroll),
            "am" => return Some(PId::AddMs),
            "rm" => return Some(PId::RmMs),
            "es" => return Some(PId::EvStart),
            "sn" => return Some(PId::SpotNow),
            "ad" => return Some(PId::AnnDel),
            "an" => return Some(PId::AnnNew),
            "mr" => return Some(PId::MailRole),
            "md" => return Some(PId::MailRoleDel),
            "eb" => return Some(PId::EditBoost),
            _ => {}
        }
        let (head, t) = s.split_once(':')?;
        Some(match head {
            "f" => PId::F(f_from(t)?),
            "r" => PId::R(untok(&RFS, t)?),
            "rt" => PId::RTog(untok(&RTS, t)?),
            "rp" => PId::RPick(untok(&RPS, t)?),
            "me" => PId::Me(untok(&MES, t)?),
            "ms" => PId::Ms(t.parse().ok()?),
            "t" => PId::Tog(untok(&TS, t)?),
            "p" => PId::Pick(untok(&PS, t)?),
            "x" => PId::Post(untok(&XS, t)?),
            "q" => PId::AddQ(match t {
                "d" => false,
                "w" => true,
                _ => return None,
            }),
            "m" => PId::Modal(untok(&MS, t)?),
            _ => return None,
        })
    }
}

type Views = (CreateEmbed, Vec<CreateActionRow>);

fn btn(id: PId, label: &str, style: ButtonStyle) -> CreateButton {
    CreateButton::new(id.encode()).label(label).style(style)
}

fn back(to: PId) -> CreateActionRow {
    CreateActionRow::Buttons(vec![btn(to, "← Back", ButtonStyle::Secondary)])
}

fn channel_pick(id: PId, placeholder: &str) -> CreateActionRow {
    CreateActionRow::SelectMenu(CreateSelectMenu::new(id.encode(), CreateSelectMenuKind::Channel { channel_types: Some(vec![ChannelType::Text, ChannelType::News]), default_channels: None }).placeholder(placeholder))
}

fn string_pick(id: PId, placeholder: &str, opts: &[(String, String)]) -> Option<CreateActionRow> {
    if opts.is_empty() {
        return None;
    }
    let o = opts.iter().take(25).map(|(v, l)| CreateSelectMenuOption::new(l.chars().take(100).collect::<String>(), v.clone())).collect();
    Some(CreateActionRow::SelectMenu(CreateSelectMenu::new(id.encode(), CreateSelectMenuKind::String { options: o }).placeholder(placeholder)))
}

pub fn home() -> Views {
    let e = CreateEmbed::new()
        .colour(Tone::Panel.colour())
        .title("🌱 Engagement")
        .description("Keep the server lively. Everything here can also be done with slash commands; the dashboard has every option.")
        .field("Community interaction", "Announcements, daily and weekly questions, introductions, starboard, mail list, boost messages", false)
        .field("Rewards & progression", "Levels and milestone roles, points, reputation, badges, event rewards, member spotlight", false)
        .field("Giveaways", "Start, schedule, end and reroll giveaways with entry requirements", false);
    (e, vec![CreateActionRow::Buttons(vec![btn(PId::Community, "Community interaction", ButtonStyle::Primary), btn(PId::Rewards, "Rewards & progression", ButtonStyle::Primary), btn(PId::Giveaways, "Giveaways", ButtonStyle::Primary)])])
}

fn community() -> Views {
    let e = CreateEmbed::new()
        .colour(Tone::Panel.colour())
        .title("Community interaction")
        .description("Pick a feature. Settings are for staff (Manage Server); members use the slash commands and buttons.")
        .field("For members", "`/introduce`", false);
    let s = ButtonStyle::Secondary;
    (
        e,
        vec![
            CreateActionRow::Buttons(vec![btn(PId::F(Feature::Announce), "Announcements", s), btn(PId::F(Feature::Questions), "Questions", s), btn(PId::F(Feature::Intros), "Introductions", s)]),
            CreateActionRow::Buttons(vec![btn(PId::F(Feature::Starboard), "Starboard", s), btn(PId::F(Feature::Mail), "Mail list", s), btn(PId::F(Feature::Boost), "Boost messages", s)]),
            back(PId::Home),
        ],
    )
}

fn rewards_home() -> Views {
    let e = CreateEmbed::new()
        .colour(Tone::Panel.colour())
        .title("Rewards & progression")
        .description("Pick a feature. Settings are for staff (Manage Server); the buttons on the bottom row are for everyone.")
        .field("For members", "`/rank`, `/profile`, `/leaderboard`, `/rep give`, `/points balance`", false);
    let s = ButtonStyle::Secondary;
    (
        e,
        vec![
            CreateActionRow::Buttons(vec![btn(PId::R(RF::Levels), "Levels & milestones", s), btn(PId::R(RF::Points), "Points", s), btn(PId::R(RF::Rep), "Reputation", s), btn(PId::R(RF::Badges), "Badges", s), btn(PId::R(RF::Events), "Event rewards", s)]),
            CreateActionRow::Buttons(vec![btn(PId::R(RF::Spotlight), "Member spotlight", s), btn(PId::Me(Me::Profile), "My profile", s), btn(PId::Me(Me::Rank), "My rank", s), btn(PId::Me(Me::BoardXp), "XP leaderboard", s)]),
            back(PId::Home),
        ],
    )
}

fn role_pick(id: PId, placeholder: &str) -> CreateActionRow {
    CreateActionRow::SelectMenu(CreateSelectMenu::new(id.encode(), CreateSelectMenuKind::Role { default_roles: None }).placeholder(placeholder))
}

async fn rewards_view(inv: &Invoker<'_>, f: RF) -> Result<Views, Error> {
    let g = inv.guild_id.get() as i64;
    let s = rs::settings(&inv.data.db, g).await?;
    let sec = ButtonStyle::Secondary;
    Ok(match f {
        RF::Levels => {
            let embed = rc::levels_view_core(inv).await?;
            let map = rs::level_roles(&inv.data.db, g).await?;
            let mut rows = vec![CreateActionRow::Buttons(vec![
                btn(PId::RTog(RT::Xp), &label(s.xp_enabled, "XP"), sec),
                btn(PId::RTog(RT::Announce), &label(s.levelup_enabled, "Level-up messages"), sec),
                btn(PId::RTog(RT::Replace), if s.replace_roles { "Give all reached roles" } else { "Give only the highest role" }, sec),
                btn(PId::AddMs, "Add a milestone role", ButtonStyle::Primary),
            ])];
            rows.push(channel_pick(PId::RPick(RP::LevelUp), "Level-up channel…"));
            let opts: Vec<(String, String)> = map.iter().map(|(l, _)| (l.to_string(), format!("Level {l}"))).collect();
            rows.extend(string_pick(PId::RmMs, "Remove a milestone role…", &opts));
            rows.push(back(PId::Rewards));
            (embed, rows)
        }
        RF::Points => {
            let e = CreateEmbed::new().colour(Tone::Panel.colour()).title("Points").description("Points are given by staff and by event rewards, never by chatting. Staff use `/points give`, `/points take`, `/points set` and `/points log`.");
            (e, vec![CreateActionRow::Buttons(vec![btn(PId::Me(Me::Points), "My points", sec), btn(PId::Me(Me::BoardPoints), "Points leaderboard", sec)]), back(PId::Rewards)])
        }
        RF::Rep => {
            let e = reply::done(Tone::Config, "Reputation", &[("Reputation", if s.rep_enabled { "on" } else { "off" }.into()), ("Time between gifts", format!("{} hours", s.rep_cooldown_hours))], Some("Members give it with /rep give. Staff change the wait with /rep setup."));
            (e, vec![CreateActionRow::Buttons(vec![btn(PId::RTog(RT::Rep), &label(s.rep_enabled, "Reputation"), sec), btn(PId::Me(Me::Rep), "My reputation", sec), btn(PId::Me(Me::BoardRep), "Reputation leaderboard", sec)]), back(PId::Rewards)])
        }
        RF::Badges => (rc::badge_list_core(inv).await?, vec![back(PId::Rewards)]),
        RF::Events => (rc::event_list_core(inv).await?, vec![CreateActionRow::Buttons(vec![btn(PId::EvStart, "Start an event reward", ButtonStyle::Primary)]), back(PId::Rewards)]),
        RF::Spotlight => {
            let embed = rc::spotlight_view_core(inv).await?;
            (embed, vec![CreateActionRow::Buttons(vec![btn(PId::RTog(RT::Spot), &label(s.spotlight_enabled, "Spotlight"), sec), btn(PId::SpotNow, "Post one now", sec)]), channel_pick(PId::RPick(RP::Spot), "Spotlight channel…"), back(PId::Rewards)])
        }
    })
}

async fn giveaways_view(inv: &Invoker<'_>) -> Result<Views, Error> {
    let g = inv.guild_id.get() as i64;
    let embed = gc::list_core(inv).await?;
    let label = |x: &gs::Giveaway| (x.id.to_string(), format!("#{} {}", x.id, x.prize));
    let running: Vec<(String, String)> = gs::active(&inv.data.db, g).await?.iter().filter(|x| x.status == "running").map(label).collect();
    let scheduled_or_running: Vec<(String, String)> = gs::active(&inv.data.db, g).await?.iter().map(label).collect();
    let ended: Vec<(String, String)> = gs::recent(&inv.data.db, g, 25).await?.iter().filter(|x| x.status == "ended").map(label).collect();
    let mut rows = vec![CreateActionRow::Buttons(vec![btn(PId::GStart, "Start a giveaway", ButtonStyle::Primary)])];
    rows.extend(string_pick(PId::GEnd, "End one now and pick winners…", &running));
    rows.extend(string_pick(PId::GCancel, "Cancel one…", &scheduled_or_running));
    rows.extend(string_pick(PId::GReroll, "Reroll an ended one…", &ended));
    rows.push(back(PId::Home));
    Ok((embed, rows))
}

fn input_opt(id: &str, label: &str, max: u16) -> CreateActionRow {
    CreateActionRow::InputText(CreateInputText::new(InputTextStyle::Short, label, id).max_length(max).required(false))
}

fn num_of(t: &str) -> Result<i64, Error> {
    t.trim().replace(',', "").parse::<i64>().map_err(|_| UserError("Give whole numbers, like 50.".into()).into())
}

fn label(on: bool, what: &str) -> String {
    format!("{what}: {}", if on { "turn off" } else { "turn on" })
}

async fn feature_view(inv: &Invoker<'_>, f: Feature) -> Result<Views, Error> {
    let embed = cc::view(inv, f).await?;
    let s = store::settings(&inv.data.db, inv.guild_id.get() as i64).await?;
    let sec = ButtonStyle::Secondary;
    let mut rows: Vec<CreateActionRow> = vec![];
    match f {
        Feature::Announce => {
            rows.push(CreateActionRow::Buttons(vec![btn(PId::AnnNew, "New announcement", ButtonStyle::Primary)]));
            rows.push(channel_pick(PId::Pick(P::Announce), "Add an announcement channel…"));
            let opts: Vec<(String, String)> = s.announce_channels.iter().map(|c| (c.to_string(), name_of(inv, *c))).collect();
            rows.extend(string_pick(PId::AnnDel, "Remove an announcement channel…", &opts));
        }
        Feature::Questions => {
            rows.push(CreateActionRow::Buttons(vec![btn(PId::Tog(T::Daily), &label(s.qotd_enabled, "Daily"), sec), btn(PId::Tog(T::Weekly), &label(s.qotw_enabled, "Weekly"), sec), btn(PId::AddQ(false), "Add daily question", ButtonStyle::Primary), btn(PId::AddQ(true), "Add weekly question", ButtonStyle::Primary)]));
            rows.push(CreateActionRow::Buttons(vec![btn(PId::Post(X::Daily), "Post a daily now", sec), btn(PId::Post(X::Weekly), "Post a weekly now", sec)]));
            rows.push(channel_pick(PId::Pick(P::Daily), "Daily question channel…"));
            rows.push(channel_pick(PId::Pick(P::Weekly), "Weekly question channel…"));
        }
        Feature::Intros => {
            rows.push(CreateActionRow::Buttons(vec![btn(PId::Tog(T::Intros), &label(s.intro_enabled, "Introductions"), sec), btn(PId::Post(X::IntroButton), "Post the button here", sec)]));
            rows.push(channel_pick(PId::Pick(P::Intros), "Introductions channel…"));
        }
        Feature::Starboard => {
            rows.push(CreateActionRow::Buttons(vec![btn(PId::Tog(T::Star), &label(s.star_enabled, "Starboard"), sec)]));
            rows.push(channel_pick(PId::Pick(P::Star), "Starboard channel…"));
        }
        Feature::Mail => {
            rows.push(CreateActionRow::Buttons(vec![btn(PId::Tog(T::Mail), &label(s.mail_enabled, "Mail list"), sec)]));
            rows.push(channel_pick(PId::Pick(P::Mail), "Mail channel…"));
            rows.push(role_pick(PId::MailRole, "Add a role to ping…"));
            let opts: Vec<(String, String)> = s.mail_roles.iter().map(|r| (r.to_string(), inv.ctx.cache.guild(inv.guild_id).and_then(|g| g.roles.get(&serenity::RoleId::new(*r as u64)).map(|x| x.name.to_string())).unwrap_or_else(|| format!("deleted ({r})")))).collect();
            rows.extend(string_pick(PId::MailRoleDel, "Stop pinging a role…", &opts));
        }
        Feature::Boost => {
            rows.push(CreateActionRow::Buttons(vec![btn(PId::Tog(T::Boost), &label(s.boost_enabled, "Boost messages"), sec), btn(PId::EditBoost, "Edit the text", ButtonStyle::Primary)]));
            rows.push(channel_pick(PId::Pick(P::Boost), "Thank-you channel…"));
        }
    }
    rows.push(back(PId::Community));
    rows.truncate(5);
    Ok((embed, rows))
}

fn name_of(inv: &Invoker<'_>, id: i64) -> String {
    inv.ctx.cache.guild(inv.guild_id).and_then(|g| g.channels.get(&serenity::ChannelId::new(id as u64)).map(|c| c.name.clone())).unwrap_or_else(|| format!("deleted ({id})"))
}

fn input(id: &str, label: &str, style: InputTextStyle, max: u16) -> CreateActionRow {
    CreateActionRow::InputText(CreateInputText::new(style, label, id).max_length(max).required(true))
}

fn modal_for(id: PId) -> Option<CreateModal> {
    Some(match id {
        PId::AddQ(w) => CreateModal::new(PId::Modal(if w { M::Weekly } else { M::Daily }).encode(), if w { "Add a weekly question" } else { "Add a daily question" }).components(vec![input("q", "The question", InputTextStyle::Paragraph, 300)]),
        PId::GStart => CreateModal::new(PId::Modal(M::Giveaway).encode(), "Start a giveaway").components(vec![
            input("p", "Prize", InputTextStyle::Short, 100),
            input("d", "How long, like 2h or 1d", InputTextStyle::Short, 10),
            input("w", "Number of winners", InputTextStyle::Short, 2),
            input_opt("s", "Start later, like 3h (leave empty to start now)", 10),
        ]),
        PId::AddMs => CreateModal::new(PId::Modal(M::Milestone).encode(), "Milestone role").components(vec![input("l", "Level (1 to 500)", InputTextStyle::Short, 3)]),
        PId::EvStart => CreateModal::new(PId::Modal(M::Event).encode(), "Event reward").components(vec![
            input("n", "Event name", InputTextStyle::Short, 60),
            input("p", "Points for checking in (0 for none)", InputTextStyle::Short, 7),
            input("x", "XP for checking in (0 for none)", InputTextStyle::Short, 6),
            input("m", "Minutes the check-in stays open", InputTextStyle::Short, 4),
        ]),
        PId::EditBoost => CreateModal::new(PId::Modal(M::Boost).encode(), "Boost message").components(vec![input("t", "Text ({user} {name} {count} {server})", InputTextStyle::Paragraph, 500)]),
        _ => return None,
    })
}

pub async fn handle(ctx: &serenity::Context, data: &Data, interaction: &serenity::Interaction) {
    let res = match interaction {
        serenity::Interaction::Component(ci) if ci.data.custom_id.starts_with("en:pn:") && ci.guild_id == Some(data.home_guild) => on_component(ctx, data, ci).await,
        serenity::Interaction::Modal(mi) if mi.data.custom_id.starts_with("en:pn:") && mi.guild_id == Some(data.home_guild) => on_modal(ctx, data, mi).await,
        _ => return,
    };
    if let Err(e) = res {
        tracing::error!("engagement panel interaction failed: {e:?}");
    }
}

async fn on_component(ctx: &serenity::Context, data: &Data, ci: &ComponentInteraction) -> Result<(), Error> {
    let Some(id) = PId::decode(&ci.data.custom_id) else {
        ci.create_response(&ctx.http, single(reply::refused("This button is out of date. Open the panel again.", false))).await?;
        return Ok(());
    };
    let inv = Invoker::from_interaction(ctx, data, ci.guild_id.expect("checked in handle"), &ci.user);
    let eph = ci.message.flags.is_some_and(|f| f.contains(MessageFlags::EPHEMERAL));
    let first = picked(ci).into_iter().next().unwrap_or_default();
    // Pop-ups (staff).
    if let PId::AddQ(_) | PId::EditBoost | PId::AddMs | PId::EvStart | PId::GStart = id {
        let staff = if id == PId::GStart { gc::require_giveaway_staff(&inv).await } else { require_manage_server(&inv).await };
        let r = match staff {
            Ok(()) => CreateInteractionResponse::Modal(modal_for(id).expect("modal ids")),
            Err(e) => single(outcome_of("engage panel", false, Err(e))),
        };
        ci.create_response(&ctx.http, r).await?;
        return Ok(());
    }
    // Things that call Discord (posts) answer after a deferral.
    if let PId::Post(x) = id {
        ci.defer_ephemeral(&ctx.http).await?;
        let res = match x {
            X::Daily => cc::question_post_core(&inv, "daily").await,
            X::Weekly => cc::question_post_core(&inv, "weekly").await,
            X::IntroButton => cc::intro_post_core(&inv, ci.channel_id.get() as i64).await,
        };
        ci.create_followup(&ctx.http, CreateInteractionResponseFollowup::new().embed(outcome_of("engage panel", false, res)).ephemeral(true).allowed_mentions(serenity::CreateAllowedMentions::new())).await?;
        return Ok(());
    }
    if let PId::Me(m) = id {
        ci.defer_ephemeral(&ctx.http).await?;
        let me = ci.user.clone();
        let res = match m {
            Me::Profile => rc::profile_core(&inv, &me).await,
            Me::Rank => rc::rank_core(&inv, &me).await,
            Me::BoardXp => rc::leaderboard_core(&inv, "xp").await,
            Me::BoardPoints => rc::leaderboard_core(&inv, "points").await,
            Me::BoardRep => rc::leaderboard_core(&inv, "rep").await,
            Me::Points => rc::points_balance_core(&inv, &me).await,
            Me::Rep => rc::rep_show_core(&inv, &me).await,
        };
        let mut f = CreateInteractionResponseFollowup::new().embed(outcome_of("engage panel", false, res)).ephemeral(true).allowed_mentions(serenity::CreateAllowedMentions::new());
        if m == Me::Profile {
            f = f.components(rc::profile_buttons());
        }
        ci.create_followup(&ctx.http, f).await?;
        return Ok(());
    }
    if id == PId::SpotNow {
        ci.defer_ephemeral(&ctx.http).await?;
        let res = rc::spotlight_now_core(&inv).await;
        ci.create_followup(&ctx.http, CreateInteractionResponseFollowup::new().embed(outcome_of("engage panel", false, res)).ephemeral(true).allowed_mentions(serenity::CreateAllowedMentions::new())).await?;
        return Ok(());
    }
    if let PId::Ms(level) = id {
        let res = match first.parse::<i64>() {
            Ok(r) => rc::milestone_core(&inv, level.into(), r).await,
            Err(_) => Err(UserError("Pick a role.".into()).into()),
        };
        ci.create_response(&ctx.http, single(outcome_of("engage panel", false, res))).await?;
        return Ok(());
    }
    if let PId::GEnd | PId::GCancel | PId::GReroll = id {
        ci.defer_ephemeral(&ctx.http).await?;
        let res = match first.parse::<i64>() {
            Ok(n) => match id {
                PId::GEnd => gc::end_core(&inv, n).await,
                PId::GCancel => gc::cancel_core(&inv, n).await,
                _ => gc::reroll_core(&inv, n, None).await,
            },
            Err(_) => Err(UserError("Pick a giveaway.".into()).into()),
        };
        ci.create_followup(&ctx.http, CreateInteractionResponseFollowup::new().embed(outcome_of("engage panel", false, res)).ephemeral(true).allowed_mentions(serenity::CreateAllowedMentions::new())).await?;
        return Ok(());
    }
    if id == PId::AnnNew {
        let r = match cc::announce_start(&inv, None, None).await {
            Ok((e, rows)) => CreateInteractionResponse::Message(serenity::CreateInteractionResponseMessage::new().embed(e).components(rows).ephemeral(true)),
            Err(e) => single(outcome_of("engage panel", false, Err(e))),
        };
        ci.create_response(&ctx.http, r).await?;
        return Ok(());
    }
    let res: Result<Views, Error> = async {
        match id {
            PId::Home => Ok(home()),
            PId::Community => Ok(community()),
            PId::F(f) => feature_view(&inv, f).await,
            PId::Tog(t) => {
                let s = store::settings(&inv.data.db, inv.guild_id.get() as i64).await?;
                let f = match t {
                    T::Daily => {
                        drop(cc::question_setup_core(&inv, "daily", Some(!s.qotd_enabled), None, None, None, None, None).await?);
                        Feature::Questions
                    }
                    T::Weekly => {
                        drop(cc::question_setup_core(&inv, "weekly", Some(!s.qotw_enabled), None, None, None, None, None).await?);
                        Feature::Questions
                    }
                    T::Intros => {
                        drop(cc::intro_setup_core(&inv, Some(!s.intro_enabled), None, None, None).await?);
                        Feature::Intros
                    }
                    T::Star => {
                        drop(cc::starboard_setup_core(&inv, Some(!s.star_enabled), None, None, None).await?);
                        Feature::Starboard
                    }
                    T::Mail => {
                        drop(cc::mail_setup_core(&inv, Some(!s.mail_enabled), None, None, None).await?);
                        Feature::Mail
                    }
                    T::Boost => {
                        drop(cc::boost_setup_core(&inv, Some(!s.boost_enabled), None, None).await?);
                        Feature::Boost
                    }
                };
                feature_view(&inv, f).await
            }
            PId::Pick(p) => {
                let c = first.parse::<i64>().map_err(|_| UserError("Pick a channel.".into()))?;
                let f = match p {
                    P::Announce => {
                        let mut list = store::settings(&inv.data.db, inv.guild_id.get() as i64).await?.announce_channels;
                        if !list.contains(&c) {
                            list.push(c);
                        }
                        drop(cc::announce_channels_core(&inv, list).await?);
                        Feature::Announce
                    }
                    P::Daily => {
                        drop(cc::question_setup_core(&inv, "daily", None, Some(c), None, None, None, None).await?);
                        Feature::Questions
                    }
                    P::Weekly => {
                        drop(cc::question_setup_core(&inv, "weekly", None, Some(c), None, None, None, None).await?);
                        Feature::Questions
                    }
                    P::Intros => {
                        drop(cc::intro_setup_core(&inv, None, Some(c), None, None).await?);
                        Feature::Intros
                    }
                    P::Star => {
                        drop(cc::starboard_setup_core(&inv, None, Some(c), None, None).await?);
                        Feature::Starboard
                    }
                    P::Mail => {
                        drop(cc::mail_setup_core(&inv, None, Some(c), None, None).await?);
                        Feature::Mail
                    }
                    P::Boost => {
                        drop(cc::boost_setup_core(&inv, None, Some(c), None).await?);
                        Feature::Boost
                    }
                };
                feature_view(&inv, f).await
            }
            PId::Rewards => Ok(rewards_home()),
            PId::Giveaways => giveaways_view(&inv).await,
            PId::R(f) => rewards_view(&inv, f).await,
            PId::RTog(t) => {
                let s = rs::settings(&inv.data.db, inv.guild_id.get() as i64).await?;
                let f = match t {
                    RT::Xp => {
                        drop(rc::levels_setup_core(&inv, Some(!s.xp_enabled), None, None, None, None, None, None, None).await?);
                        RF::Levels
                    }
                    RT::Announce => {
                        drop(rc::levels_setup_core(&inv, None, None, None, None, Some(!s.levelup_enabled), None, None, None).await?);
                        RF::Levels
                    }
                    RT::Replace => {
                        drop(rc::levels_setup_core(&inv, None, None, None, None, None, None, None, Some(!s.replace_roles)).await?);
                        RF::Levels
                    }
                    RT::Rep => {
                        drop(rc::rep_setup_core(&inv, Some(!s.rep_enabled), None).await?);
                        RF::Rep
                    }
                    RT::Spot => {
                        drop(rc::spotlight_setup_core(&inv, Some(!s.spotlight_enabled), None, None, None, None).await?);
                        RF::Spotlight
                    }
                };
                rewards_view(&inv, f).await
            }
            PId::RPick(p) => {
                let c = first.parse::<i64>().map_err(|_| UserError("Pick a channel.".into()))?;
                let f = match p {
                    RP::LevelUp => {
                        drop(rc::levels_setup_core(&inv, None, None, None, None, None, Some(c), None, None).await?);
                        RF::Levels
                    }
                    RP::Spot => {
                        drop(rc::spotlight_setup_core(&inv, None, Some(c), None, None, None).await?);
                        RF::Spotlight
                    }
                };
                rewards_view(&inv, f).await
            }
            PId::RmMs => {
                let l = first.parse::<i64>().map_err(|_| UserError("Pick a milestone.".into()))?;
                drop(rc::milestone_remove_core(&inv, l).await?);
                rewards_view(&inv, RF::Levels).await
            }
            PId::MailRole | PId::MailRoleDel => {
                let r = first.parse::<i64>().map_err(|_| UserError("Pick a role.".into()))?;
                let (add, remove) = if id == PId::MailRole { (Some(r), None) } else { (None, Some(r)) };
                drop(cc::mail_setup_core(&inv, None, None, add, remove).await?);
                feature_view(&inv, Feature::Mail).await
            }
            PId::AnnDel => {
                let c = first.parse::<i64>().map_err(|_| UserError("Pick a channel.".into()))?;
                let mut list = store::settings(&inv.data.db, inv.guild_id.get() as i64).await?.announce_channels;
                list.retain(|x| *x != c);
                drop(cc::announce_channels_core(&inv, list).await?);
                feature_view(&inv, Feature::Announce).await
            }
            _ => Err(UserError("This button is out of date. Open the panel again.".into()).into()),
        }
    }
    .await;
    let r = match res {
        Ok(v) => respond(eph, v),
        Err(e) => single(outcome_of("engage panel", false, Err(e))),
    };
    ci.create_response(&ctx.http, r).await?;
    Ok(())
}

async fn on_modal(ctx: &serenity::Context, data: &Data, mi: &ModalInteraction) -> Result<(), Error> {
    let Some(PId::Modal(m)) = PId::decode(&mi.data.custom_id) else { return Ok(()) };
    mi.defer_ephemeral(&ctx.http).await?;
    let inv = Invoker::from_interaction(ctx, data, mi.guild_id.expect("checked in handle"), &mi.user);
    let v = modal_values(mi);
    let get = |i: usize| v.get(i).cloned().unwrap_or_default();
    let mut components: Vec<CreateActionRow> = vec![];
    let res: Result<CreateEmbed, Error> = match m {
        M::Daily => cc::question_add_core(&inv, "daily", &get(0)).await,
        M::Weekly => cc::question_add_core(&inv, "weekly", &get(0)).await,
        M::Boost => cc::boost_setup_core(&inv, None, None, Some(&get(0))).await,
        M::Milestone => match async { Ok::<i32, Error>(rl::validate_milestone_level(num_of(&get(0))?)?) }.await {
            Ok(l) => match require_manage_server(&inv).await {
                Ok(()) => {
                    components = vec![role_pick(PId::Ms(l), "Role to give at this level…")];
                    Ok(reply::done(Tone::Panel, "Pick the role", &[("Level", l.to_string())], Some("Choose the role from the menu below.")))
                }
                Err(e) => Err(e),
            },
            Err(e) => Err(e),
        },
        M::Giveaway => match num_of(&get(2)) {
            Ok(w) => gc::start_core(&inv, gs::settings(&inv.data.db, inv.guild_id.get() as i64).await?.default_channel.or(Some(mi.channel_id.get() as i64)), &get(0), &get(1), w, (None, 0, 0, 0), Some(&get(3))).await,
            Err(e) => Err(e),
        },
        M::Event => match async { Ok::<_, Error>((num_of(&get(1))?, num_of(&get(2))?, num_of(&get(3))?)) }.await {
            Ok((p, x, mins)) => rc::event_start_core(&inv, mi.channel_id.get() as i64, &get(0), p, x, mins, None).await,
            Err(e) => Err(e),
        },
    };
    let mut f = CreateInteractionResponseFollowup::new().embed(outcome_of("engage panel modal", false, res)).ephemeral(true).allowed_mentions(serenity::CreateAllowedMentions::new());
    if !components.is_empty() {
        f = f.components(components);
    }
    mi.create_followup(&ctx.http, f).await?;
    Ok(())
}

/// Staff: post the Engagement panel.
#[poise::command(slash_command, guild_only, subcommands("engage_panel"), default_member_permissions = "MANAGE_GUILD", rename = "engage")]
pub async fn engage(_: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Post the Engagement panel in a channel.
#[poise::command(slash_command, guild_only, rename = "panel")]
async fn engage_panel(ctx: Context<'_>, #[description = "Channel to post it in"] #[channel_types("Text", "News")] channel: serenity::GuildChannel) -> Result<(), Error> {
    let inv = Invoker::from_poise(ctx)?;
    require_manage_server(&inv).await?;
    let (e, rows) = home();
    channel.id.send_message(ctx.http(), CreateMessage::new().embed(e).components(rows)).await.map_err(|e| UserError(format!("I couldn't post in <#{}>: {e}", channel.id)))?;
    reply::send(ctx, reply::done(Tone::Panel, "Engagement panel posted", &[("Channel", format!("<#{}>", channel.id))], None)).await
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
        let mut all = vec![PId::Home, PId::Community, PId::AnnDel, PId::AnnNew, PId::MailRole, PId::MailRoleDel, PId::EditBoost, PId::AddQ(false), PId::AddQ(true)];
        for f in [Feature::Announce, Feature::Questions, Feature::Intros, Feature::Starboard, Feature::Mail, Feature::Boost] {
            all.push(PId::F(f));
        }
        all.extend(TS.iter().map(|(t, _)| PId::Tog(*t)));
        all.extend(PS.iter().map(|(p, _)| PId::Pick(*p)));
        all.extend(XS.iter().map(|(x, _)| PId::Post(*x)));
        all.extend(MS.iter().map(|(m, _)| PId::Modal(*m)));
        all.extend([PId::Giveaways, PId::GStart, PId::GEnd, PId::GCancel, PId::GReroll, PId::Rewards, PId::AddMs, PId::RmMs, PId::EvStart, PId::SpotNow, PId::Ms(25), PId::Ms(500)]);
        all.extend(RFS.iter().map(|(f, _)| PId::R(*f)));
        all.extend(RTS.iter().map(|(t, _)| PId::RTog(*t)));
        all.extend(RPS.iter().map(|(p, _)| PId::RPick(*p)));
        all.extend(MES.iter().map(|(m, _)| PId::Me(*m)));
        for id in all {
            assert_eq!(PId::decode(&id.encode()), Some(id), "{}", id.encode());
            assert!(id.encode().len() <= 100);
        }
        assert_eq!((PId::decode("en:pn:zz"), PId::decode("en:pn:f:z"), PId::decode("ut:h"), PId::decode("en:pn:ms:x"), PId::decode("en:pn:r:z")), (None, None, None, None, None));
    }

    #[test]
    fn home_and_community_link_every_feature() {
        assert!(ids(&home().1).contains(&PId::Community.encode()));
        assert!(ids(&home().1).contains(&PId::Rewards.encode()));
        assert!(ids(&home().1).contains(&PId::Giveaways.encode()));
        let got = ids(&community().1);
        for f in [Feature::Announce, Feature::Questions, Feature::Intros, Feature::Starboard, Feature::Mail, Feature::Boost] {
            assert!(got.contains(&PId::F(f).encode()), "{got:?}");
        }
        assert!(got.contains(&PId::Home.encode()));
    }

    #[test]
    fn rewards_home_links_every_page() {
        let got = ids(&rewards_home().1);
        for f in [RF::Levels, RF::Points, RF::Rep, RF::Badges, RF::Events, RF::Spotlight] {
            assert!(got.contains(&PId::R(f).encode()), "{got:?}");
        }
        assert!(got.contains(&PId::Me(Me::Profile).encode()) && got.contains(&PId::Home.encode()));
        assert!(serde_json::to_value(rewards_home().1).unwrap().as_array().unwrap().len() <= 5);
    }

    #[test]
    fn pop_ups_exist_for_their_buttons() {
        for id in [PId::AddQ(false), PId::AddQ(true), PId::EditBoost, PId::AddMs, PId::EvStart, PId::GStart] {
            let m = serde_json::to_value(modal_for(id).unwrap()).unwrap();
            let target = PId::decode(m["custom_id"].as_str().unwrap());
            assert!(matches!(target, Some(PId::Modal(_))), "{id:?}");
            assert!(m["components"].as_array().unwrap().len() <= 5);
        }
        assert!(modal_for(PId::Home).is_none());
    }
}
