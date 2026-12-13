//! The Engagement panel: a home and the Community interaction category. Ids are `en:pn:<inner>` (see `PId`).

use super::community::commands as cc;
use super::community::commands::Feature;
use super::community::store;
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
    MailPanel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PId {
    Home,
    Community,
    F(Feature),
    Tog(T),
    Pick(P),
    /// Removes a designated announcement channel.
    AnnDel,
    /// Starts an announcement in the first designated channel.
    AnnNew,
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
const XS: [(X, &str); 4] = [(X::Daily, "d"), (X::Weekly, "w"), (X::IntroButton, "i"), (X::MailPanel, "m")];
const MS: [(M, &str); 3] = [(M::Daily, "d"), (M::Weekly, "w"), (M::Boost, "b")];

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
            PId::F(f) => format!("f:{}", f_tok(f)),
            PId::Tog(t) => format!("t:{}", tok(&TS, t)),
            PId::Pick(p) => format!("p:{}", tok(&PS, p)),
            PId::AnnDel => "ad".to_string(),
            PId::AnnNew => "an".to_string(),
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
            "ad" => return Some(PId::AnnDel),
            "an" => return Some(PId::AnnNew),
            "eb" => return Some(PId::EditBoost),
            _ => {}
        }
        let (head, t) = s.split_once(':')?;
        Some(match head {
            "f" => PId::F(f_from(t)?),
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
        .field("Community interaction", "Announcements, daily and weekly questions, introductions, starboard, mail list, boost messages", false);
    (e, vec![CreateActionRow::Buttons(vec![btn(PId::Community, "Community interaction", ButtonStyle::Primary)])])
}

fn community() -> Views {
    let e = CreateEmbed::new()
        .colour(Tone::Panel.colour())
        .title("Community interaction")
        .description("Pick a feature. Settings are for staff (Manage Server); members use the slash commands and buttons.")
        .field("For members", "`/introduce`, `/mail subscribe`", false);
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
            rows.push(CreateActionRow::Buttons(vec![btn(PId::Tog(T::Mail), &label(s.mail_enabled, "Mail list"), sec), btn(PId::Post(X::MailPanel), "Post the subscribe buttons here", sec)]));
            rows.push(channel_pick(PId::Pick(P::Mail), "Mail channel…"));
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
    if let PId::AddQ(_) | PId::EditBoost = id {
        let r = match require_manage_server(&inv).await {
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
            X::MailPanel => cc::mail_panel_core(&inv, ci.channel_id.get() as i64).await,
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
                        drop(cc::mail_setup_core(&inv, Some(!s.mail_enabled), None).await?);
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
                        drop(cc::mail_setup_core(&inv, None, Some(c)).await?);
                        Feature::Mail
                    }
                    P::Boost => {
                        drop(cc::boost_setup_core(&inv, None, Some(c), None).await?);
                        Feature::Boost
                    }
                };
                feature_view(&inv, f).await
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
    let text = modal_values(mi).first().cloned().unwrap_or_default();
    let res = match m {
        M::Daily => cc::question_add_core(&inv, "daily", &text).await,
        M::Weekly => cc::question_add_core(&inv, "weekly", &text).await,
        M::Boost => cc::boost_setup_core(&inv, None, None, Some(&text)).await,
    };
    mi.create_followup(&ctx.http, CreateInteractionResponseFollowup::new().embed(outcome_of("engage panel modal", false, res)).ephemeral(true).allowed_mentions(serenity::CreateAllowedMentions::new())).await?;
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
        let mut all = vec![PId::Home, PId::Community, PId::AnnDel, PId::AnnNew, PId::EditBoost, PId::AddQ(false), PId::AddQ(true)];
        for f in [Feature::Announce, Feature::Questions, Feature::Intros, Feature::Starboard, Feature::Mail, Feature::Boost] {
            all.push(PId::F(f));
        }
        all.extend(TS.iter().map(|(t, _)| PId::Tog(*t)));
        all.extend(PS.iter().map(|(p, _)| PId::Pick(*p)));
        all.extend(XS.iter().map(|(x, _)| PId::Post(*x)));
        all.extend(MS.iter().map(|(m, _)| PId::Modal(*m)));
        for id in all {
            assert_eq!(PId::decode(&id.encode()), Some(id), "{}", id.encode());
            assert!(id.encode().len() <= 100);
        }
        assert_eq!((PId::decode("en:pn:zz"), PId::decode("en:pn:f:z"), PId::decode("ut:h")), (None, None, None));
    }

    #[test]
    fn home_and_community_link_every_feature() {
        assert!(ids(&home().1).contains(&PId::Community.encode()));
        let got = ids(&community().1);
        for f in [Feature::Announce, Feature::Questions, Feature::Intros, Feature::Starboard, Feature::Mail, Feature::Boost] {
            assert!(got.contains(&PId::F(f).encode()), "{got:?}");
        }
        assert!(got.contains(&PId::Home.encode()));
    }

    #[test]
    fn pop_ups_exist_for_their_buttons() {
        for id in [PId::AddQ(false), PId::AddQ(true), PId::EditBoost] {
            let m = serde_json::to_value(modal_for(id).unwrap()).unwrap();
            let target = PId::decode(m["custom_id"].as_str().unwrap());
            assert!(matches!(target, Some(PId::Modal(_))), "{id:?}");
            assert!(m["components"].as_array().unwrap().len() <= 5);
        }
        assert!(modal_for(PId::Home).is_none());
    }
}
