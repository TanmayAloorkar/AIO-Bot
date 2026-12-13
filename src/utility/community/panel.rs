//! The Community category of the Utility panel. Ids are `ut:cm:<inner>` (see `CId`).

use super::commands as cc;
use super::store;
use crate::invoker::Invoker;
use crate::moderation::perms::require_manage_server;
use crate::panel::flows::{modal_values, outcome_of};
use crate::reply::Tone;
use crate::utility::panel::{back, channel_row, pick_row, picked, respond, single, UtId};
use crate::{Data, Error, UserError};
use poise::serenity_prelude::{
    self as serenity, ButtonStyle, ChannelType, ComponentInteraction, CreateActionRow, CreateEmbed, CreateInputText, CreateInteractionResponse, CreateInteractionResponseFollowup,
    CreateInteractionResponseMessage, CreateModal, CreateSelectMenu, CreateSelectMenuKind, InputTextStyle, MessageFlags, ModalInteraction,
};

/// The lists in the Community category.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CKind {
    Suggestions,
    Forms,
    Tickets,
    Lists,
    Afk,
}

impl CKind {
    fn token(self) -> &'static str {
        match self {
            CKind::Suggestions => "s",
            CKind::Forms => "f",
            CKind::Tickets => "t",
            CKind::Lists => "l",
            CKind::Afk => "a",
        }
    }

    fn from_token(t: &str) -> Option<Self> {
        Some(match t {
            "s" => CKind::Suggestions,
            "f" => CKind::Forms,
            "t" => CKind::Tickets,
            "l" => CKind::Lists,
            "a" => CKind::Afk,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CId {
    Home,
    List(CKind),
    /// Settings on / off (staff).
    Toggle(CKind),
    /// Opens the pop-up for adding (a suggestion, an AFK reason, a list item).
    Add(CKind),
    /// Opens the "new list" pop-up (staff).
    New(CKind),
    /// A channel (or category) pick that saves a setting.
    Channel(CKind),
    /// A pick that posts something in a channel (the ticket panel).
    Post(CKind),
    /// A pick that shows something: the form's fill-in button, a list.
    Show(CKind),
    /// A pick that removes the form or list (staff).
    Del(CKind),
    /// Posts the form picked here, in this channel (staff).
    PostHere(CKind),
    ClearAfk,
    /// A pop-up's own id.
    Modal(CKind),
}

impl CId {
    pub fn encode(self) -> String {
        match self {
            CId::Home => "h".into(),
            CId::List(k) => format!("l:{}", k.token()),
            CId::Toggle(k) => format!("t:{}", k.token()),
            CId::Add(k) => format!("a:{}", k.token()),
            CId::New(k) => format!("n:{}", k.token()),
            CId::Channel(k) => format!("c:{}", k.token()),
            CId::Post(k) => format!("p:{}", k.token()),
            CId::Show(k) => format!("w:{}", k.token()),
            CId::Del(k) => format!("d:{}", k.token()),
            CId::PostHere(k) => format!("x:{}", k.token()),
            CId::ClearAfk => "ca".into(),
            CId::Modal(k) => format!("m:{}", k.token()),
        }
    }

    pub fn decode(s: &str) -> Option<Self> {
        if s == "h" {
            return Some(CId::Home);
        }
        if s == "ca" {
            return Some(CId::ClearAfk);
        }
        let (head, tok) = s.split_once(':')?;
        let k = CKind::from_token(tok)?;
        Some(match head {
            "l" => CId::List(k),
            "t" => CId::Toggle(k),
            "a" => CId::Add(k),
            "n" => CId::New(k),
            "c" => CId::Channel(k),
            "p" => CId::Post(k),
            "w" => CId::Show(k),
            "d" => CId::Del(k),
            "x" => CId::PostHere(k),
            "m" => CId::Modal(k),
            _ => return None,
        })
    }

    pub fn ut(self) -> String {
        UtId::Community(self).encode()
    }
}

type Views = (CreateEmbed, Vec<CreateActionRow>);

fn cbtn(id: CId, label: &str, style: ButtonStyle) -> serenity::CreateButton {
    serenity::CreateButton::new(id.ut()).label(label).style(style)
}

fn cpick(id: CId, placeholder: &str, opts: &[(String, String)]) -> Option<CreateActionRow> {
    pick_row(UtId::Community(id), placeholder, opts)
}

fn category_row(id: CId, placeholder: &str) -> CreateActionRow {
    CreateActionRow::SelectMenu(CreateSelectMenu::new(id.ut(), CreateSelectMenuKind::Channel { channel_types: Some(vec![ChannelType::Category]), default_channels: None }).placeholder(placeholder))
}

pub fn home() -> Views {
    let e = CreateEmbed::new()
        .colour(Tone::Members.colour())
        .title("🤝 Community")
        .description("Things members do together. Everything here can also be done with slash commands; the dashboard has every option.")
        .field("For everyone", "**Suggestions** — suggest and vote\n**Forms** — fill one in\n**Lists** — shared lists\n**AFK** — tell others you're away", false)
        .field("Staff (Manage Server)", "**Tickets** — settings and the ticket panel\nSuggestion and form settings", false);
    let p = ButtonStyle::Primary;
    let s = ButtonStyle::Secondary;
    (
        e,
        vec![
            CreateActionRow::Buttons(vec![cbtn(CId::List(CKind::Suggestions), "Suggestions", p), cbtn(CId::List(CKind::Forms), "Forms", p), cbtn(CId::List(CKind::Lists), "Lists", p), cbtn(CId::List(CKind::Afk), "AFK", p)]),
            CreateActionRow::Buttons(vec![cbtn(CId::List(CKind::Tickets), "Tickets", s), back(UtId::Home)]),
        ],
    )
}

async fn view(inv: &Invoker<'_>, k: CKind) -> Result<Views, Error> {
    let gid = inv.guild_id.get() as i64;
    let db = &inv.data.db;
    let staff = require_manage_server(inv).await.is_ok();
    let mut rows: Vec<CreateActionRow> = vec![];
    let embed = match k {
        CKind::Suggestions => {
            let s = store::settings(db, gid).await?;
            let mut buttons = vec![cbtn(CId::Add(k), "Make a suggestion", ButtonStyle::Primary)];
            let e = if staff {
                buttons.push(cbtn(CId::Toggle(k), if s.suggestions_enabled { "Turn off" } else { "Turn on" }, ButtonStyle::Secondary));
                cc::suggestions_view(inv).await?
            } else {
                crate::reply::done(Tone::Panel, "Suggestions", &[("State", if s.suggestions_enabled { "Open".into() } else { "Closed".into() })], Some("Press the button to suggest something. Members vote with the buttons on the post."))
            };
            rows.push(CreateActionRow::Buttons(buttons));
            if staff {
                rows.push(channel_row(UtId::Community(CId::Channel(k)), "Suggestions channel…"));
            }
            e
        }
        CKind::Forms => {
            let all = store::forms(db, gid).await?;
            let opts: Vec<(String, String)> = all.iter().filter(|f| f.enabled).map(|f| (f.name.clone(), f.title.clone())).collect();
            rows.extend(cpick(CId::Show(k), "Fill in a form…", &opts));
            let e = if staff {
                let all_opts: Vec<(String, String)> = all.iter().map(|f| (f.name.clone(), f.name.clone())).collect();
                rows.extend(cpick(CId::PostHere(k), "Post a form here…", &all_opts));
                rows.extend(cpick(CId::Del(k), "Remove a form…", &all_opts));
                cc::forms_view(inv).await?
            } else {
                crate::reply::done(Tone::Panel, "Forms", &[("Open forms", all.iter().filter(|f| f.enabled).count().to_string())], Some("Pick a form to fill in."))
            };
            e
        }
        CKind::Tickets => {
            require_manage_server(inv).await?;
            let s = store::settings(db, gid).await?;
            rows.push(CreateActionRow::Buttons(vec![cbtn(CId::Toggle(k), if s.tickets_enabled { "Turn off" } else { "Turn on" }, ButtonStyle::Secondary)]));
            rows.push(category_row(CId::Channel(k), "Category for ticket channels…"));
            rows.push(channel_row(UtId::Community(CId::Post(k)), "Post the ticket panel in…"));
            cc::tickets_view(inv).await?
        }
        CKind::Lists => {
            let all = store::lists(db, gid).await?;
            let opts: Vec<(String, String)> = all.iter().map(|l| (l.name.clone(), l.name.clone())).collect();
            rows.extend(cpick(CId::Show(k), "Show a list…", &opts));
            let mut buttons = vec![cbtn(CId::Add(k), "Add an item", ButtonStyle::Primary)];
            if staff {
                buttons.push(cbtn(CId::New(k), "New list", ButtonStyle::Secondary));
            }
            rows.push(CreateActionRow::Buttons(buttons));
            if staff {
                rows.extend(cpick(CId::Del(k), "Delete a list…", &opts));
            }
            cc::lists_view(inv).await?
        }
        CKind::Afk => {
            let s = store::settings(db, gid).await?;
            let mine = store::afks_of(db, gid, &[inv.user.id.get() as i64]).await?;
            let mut buttons = vec![cbtn(CId::Add(k), "Set AFK", ButtonStyle::Primary)];
            if !mine.is_empty() {
                buttons.push(cbtn(CId::ClearAfk, "Clear my AFK", ButtonStyle::Secondary));
            }
            if staff {
                buttons.push(cbtn(CId::Toggle(k), if s.afk_enabled { "Turn off for the server" } else { "Turn on for the server" }, ButtonStyle::Secondary));
            }
            rows.push(CreateActionRow::Buttons(buttons));
            let state = match mine.first() {
                Some(a) => format!("You're AFK{}", if a.reason.is_empty() { String::new() } else { format!(": {}", a.reason) }),
                None => "You're here".to_string(),
            };
            crate::reply::done(Tone::Panel, "AFK", &[("You", state), ("Server", if s.afk_enabled { "On".into() } else { "Off".into() })], Some("AFK clears when you next post. Mentions of you get an away reply."))
        }
    };
    rows.push(CreateActionRow::Buttons(vec![cbtn(CId::Home, "← Back", ButtonStyle::Secondary)]));
    Ok((embed, rows))
}

fn input(id: &str, label: &str, style: InputTextStyle, max: u16, required: bool) -> CreateActionRow {
    CreateActionRow::InputText(CreateInputText::new(style, label, id).max_length(max).required(required))
}

fn modal_for(id: CId) -> Option<CreateModal> {
    let short = InputTextStyle::Short;
    let para = InputTextStyle::Paragraph;
    let (k, title, rows) = match id {
        CId::Add(CKind::Suggestions) => (CKind::Suggestions, "Make a suggestion", vec![input("a", "Your suggestion", para, 1000, true)]),
        CId::Add(CKind::Afk) => (CKind::Afk, "Set AFK", vec![input("a", "Why you're away (optional)", short, 100, false)]),
        CId::Add(CKind::Lists) => (CKind::Lists, "Add an item", vec![input("a", "List name", short, 32, true), input("b", "The item", short, 200, true)]),
        CId::New(CKind::Lists) => (CKind::Lists, "New list", vec![input("a", "Name (lowercase letters, digits, - _)", short, 32, true), input("b", "Anyone can edit? yes or no", short, 3, false)]),
        _ => return None,
    };
    // `New` and `Add` for lists share a kind; the pop-up's id tells them apart by its field count (2 fields each), so New gets its own marker.
    let cid = if matches!(id, CId::New(_)) { format!("{}n", CId::Modal(k).ut()) } else { CId::Modal(k).ut() };
    Some(CreateModal::new(cid, title).components(rows))
}

pub async fn on_component(ctx: &serenity::Context, data: &Data, ci: &ComponentInteraction, id: CId) -> Result<(), Error> {
    let inv = Invoker::from_interaction(ctx, data, ci.guild_id.expect("checked in handle"), &ci.user);
    let eph = ci.message.flags.is_some_and(|f| f.contains(MessageFlags::EPHEMERAL));
    let first = picked(ci).into_iter().next().unwrap_or_default();
    // Pop-ups.
    if let CId::Add(_) | CId::New(CKind::Lists) = id {
        let gate = if matches!(id, CId::New(_)) { require_manage_server(&inv).await } else { Ok(()) };
        let r = match gate {
            Ok(()) => CreateInteractionResponse::Modal(modal_for(id).ok_or_else(|| UserError("This button is out of date.".into()))?),
            Err(e) => single(outcome_of(id, false, Err(e))),
        };
        ci.create_response(&ctx.http, r).await?;
        return Ok(());
    }
    // A pick that answers with an embed (and maybe a button) of its own.
    if let CId::Show(k) = id {
        let r = match k {
            CKind::Forms => match cc::form_fill_view(&inv, &first).await {
                Ok((e, rows)) => CreateInteractionResponse::Message(CreateInteractionResponseMessage::new().embed(e).components(rows).ephemeral(true)),
                Err(e) => single(outcome_of(id, false, Err(e))),
            },
            CKind::Lists => single(outcome_of(id, false, cc::list_show_core(&inv, &first).await)),
            _ => single(outcome_of(id, false, Err(UserError("This button is out of date.".into()).into()))),
        };
        ci.create_response(&ctx.http, r).await?;
        return Ok(());
    }
    // Discord calls (posting messages) answer after a deferral.
    if let CId::Post(_) | CId::PostHere(_) = id {
        ci.defer_ephemeral(&ctx.http).await?;
        let res = match id {
            CId::Post(CKind::Tickets) => match first.parse::<i64>() {
                Ok(c) => cc::ticket_panel_core(&inv, c).await,
                Err(_) => Err(UserError("Pick a channel.".into()).into()),
            },
            CId::PostHere(CKind::Forms) => cc::form_post_core(&inv, &first, ci.channel_id.get() as i64).await,
            _ => Err(UserError("This button is out of date.".into()).into()),
        };
        ci.create_followup(&ctx.http, CreateInteractionResponseFollowup::new().embed(outcome_of(id, false, res)).ephemeral(true).allowed_mentions(serenity::CreateAllowedMentions::new())).await?;
        return Ok(());
    }
    let res: Result<Views, Error> = async {
        match id {
            CId::Home => Ok(home()),
            CId::List(k) => view(&inv, k).await,
            CId::Toggle(k) => {
                let s = store::settings(&inv.data.db, inv.guild_id.get() as i64).await?;
                match k {
                    CKind::Suggestions => drop(cc::suggestions_set_core(&inv, Some(!s.suggestions_enabled), None).await?),
                    CKind::Tickets => drop(cc::tickets_set_core(&inv, Some(!s.tickets_enabled), None, None, None, None).await?),
                    CKind::Afk => drop(cc::afk_enabled_core(&inv, !s.afk_enabled).await?),
                    _ => return Err(UserError("This button is out of date.".into()).into()),
                }
                view(&inv, k).await
            }
            CId::Channel(k) => {
                let c = first.parse::<i64>().map_err(|_| UserError("Pick a channel.".into()))?;
                match k {
                    CKind::Suggestions => drop(cc::suggestions_set_core(&inv, None, Some(c)).await?),
                    CKind::Tickets => drop(cc::tickets_set_core(&inv, None, Some(c), None, None, None).await?),
                    _ => return Err(UserError("This button is out of date.".into()).into()),
                }
                view(&inv, k).await
            }
            CId::Del(k) => {
                match k {
                    CKind::Forms => drop(cc::form_delete_core(&inv, &first).await?),
                    CKind::Lists => drop(cc::list_delete_core(&inv, &first).await?),
                    _ => return Err(UserError("This button is out of date.".into()).into()),
                }
                view(&inv, k).await
            }
            CId::ClearAfk => {
                drop(cc::afk_clear_core(&inv).await?);
                view(&inv, CKind::Afk).await
            }
            _ => Err(UserError("This button is out of date. Open the panel again.".into()).into()),
        }
    }
    .await;
    let r = match res {
        Ok(v) => respond(eph, v),
        Err(e) => single(outcome_of(id, false, Err(e))),
    };
    ci.create_response(&ctx.http, r).await?;
    Ok(())
}

/// A pop-up answer: the id ends in `n` for the "new list" pop-up.
pub fn modal_target(custom_id: &str) -> Option<(CId, bool)> {
    let rest = custom_id.strip_prefix("ut:cm:")?;
    let (is_new, rest) = match rest.strip_suffix('n') {
        Some(r) if r.starts_with("m:") => (true, r),
        _ => (false, rest),
    };
    CId::decode(rest).map(|c| (c, is_new))
}

pub async fn on_modal(ctx: &serenity::Context, data: &Data, mi: &ModalInteraction, id: CId, is_new: bool) -> Result<(), Error> {
    mi.defer_ephemeral(&ctx.http).await?;
    let inv = Invoker::from_interaction(ctx, data, mi.guild_id.expect("checked in handle"), &mi.user);
    let v = modal_values(mi);
    let get = |i: usize| v.get(i).map(|x| x.trim().to_string()).unwrap_or_default();
    let res: Result<CreateEmbed, Error> = async {
        match id {
            CId::Modal(CKind::Suggestions) => cc::suggest_core(&inv, v.first().map_or("", |s| s.as_str())).await,
            CId::Modal(CKind::Afk) => cc::afk_set_core(&inv, &get(0)).await,
            CId::Modal(CKind::Lists) if is_new => cc::list_create_core(&inv, &get(0), !matches!(get(1).to_lowercase().as_str(), "no" | "n" | "false" | "off")).await,
            CId::Modal(CKind::Lists) => cc::list_add_core(&inv, &get(0), &get(1)).await,
            _ => Err(UserError("This pop-up is out of date.".into()).into()),
        }
    }
    .await;
    mi.create_followup(&ctx.http, CreateInteractionResponseFollowup::new().embed(outcome_of(id, false, res)).ephemeral(true).allowed_mentions(serenity::CreateAllowedMentions::new())).await?;
    Ok(())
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
        use CKind::*;
        let mut all = vec![CId::Home, CId::ClearAfk];
        for k in [Suggestions, Forms, Tickets, Lists, Afk] {
            all.extend([CId::List(k), CId::Toggle(k), CId::Add(k), CId::New(k), CId::Channel(k), CId::Post(k), CId::Show(k), CId::Del(k), CId::PostHere(k), CId::Modal(k)]);
        }
        for id in all {
            assert_eq!(CId::decode(&id.encode()), Some(id), "{}", id.encode());
            assert!(id.ut().len() <= 100);
            assert_eq!(UtId::decode(&id.ut()), Some(UtId::Community(id)));
        }
        assert_eq!((CId::decode("zz"), CId::decode("l:z"), CId::decode("m")), (None, None, None));
    }

    #[test]
    fn home_links_every_list() {
        let got = ids(&home().1);
        for k in [CKind::Suggestions, CKind::Forms, CKind::Tickets, CKind::Lists, CKind::Afk] {
            assert!(got.contains(&CId::List(k).ut()), "{got:?}");
        }
        assert!(got.contains(&UtId::Home.encode()));
    }

    #[test]
    fn modals_and_their_targets() {
        for id in [CId::Add(CKind::Suggestions), CId::Add(CKind::Afk), CId::Add(CKind::Lists), CId::New(CKind::Lists)] {
            let m = serde_json::to_value(modal_for(id).unwrap()).unwrap();
            assert!(m["components"].as_array().unwrap().len() <= 5);
            let target = modal_target(m["custom_id"].as_str().unwrap()).unwrap();
            assert_eq!(target, (CId::Modal(match id { CId::Add(k) | CId::New(k) => k, _ => unreachable!() }), matches!(id, CId::New(_))), "{id:?}");
            assert!(m["custom_id"].as_str().unwrap().len() <= 100);
        }
        assert!(modal_for(CId::Add(CKind::Tickets)).is_none() && modal_target("ut:cm:h").map(|t| t.1) == Some(false));
    }
}
