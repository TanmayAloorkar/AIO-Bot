//! The Voice & backups category of the Utility panel. Ids are `ut:vb:<inner>` (see `VId`).

use super::commands as vc;
use super::{restore, store};
use crate::invoker::Invoker;
use crate::moderation::perms::require_manage_server;
use crate::panel::flows::{modal_values, outcome_of};
use crate::reply::Tone;
use crate::utility::panel::{back, pick_row, picked, respond, single, UtId};
use crate::{Data, Error, UserError};
use poise::serenity_prelude::{
    self as serenity, ButtonStyle, ChannelType, ComponentInteraction, CreateActionRow, CreateEmbed, CreateInputText, CreateInteractionResponse, CreateInteractionResponseFollowup,
    CreateInteractionResponseMessage, CreateModal, CreateSelectMenu, CreateSelectMenuKind, InputTextStyle, MessageFlags, ModalInteraction,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VKind {
    Temp,
    Links,
    Backups,
}

impl VKind {
    fn token(self) -> &'static str {
        match self {
            VKind::Temp => "t",
            VKind::Links => "l",
            VKind::Backups => "b",
        }
    }

    fn from_token(t: &str) -> Option<Self> {
        Some(match t {
            "t" => VKind::Temp,
            "l" => VKind::Links,
            "b" => VKind::Backups,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VId {
    Home,
    List(VKind),
    /// A voice-channel pick that adds a creator or a link.
    Add(VKind),
    /// A pick that removes a creator, link or backup.
    Del(VKind),
    /// A pick that restores a backup (shows the preview).
    Restore,
    /// Posts the voice links in this channel.
    PostHere,
    /// Opens the "save a backup" pop-up.
    Save,
    /// The pop-up's own id.
    Modal,
}

impl VId {
    pub fn encode(self) -> String {
        match self {
            VId::Home => "h".into(),
            VId::List(k) => format!("l:{}", k.token()),
            VId::Add(k) => format!("a:{}", k.token()),
            VId::Del(k) => format!("d:{}", k.token()),
            VId::Restore => "r".into(),
            VId::PostHere => "p".into(),
            VId::Save => "s".into(),
            VId::Modal => "m".into(),
        }
    }

    pub fn decode(s: &str) -> Option<Self> {
        match s {
            "h" => return Some(VId::Home),
            "r" => return Some(VId::Restore),
            "p" => return Some(VId::PostHere),
            "s" => return Some(VId::Save),
            "m" => return Some(VId::Modal),
            _ => {}
        }
        let (head, tok) = s.split_once(':')?;
        let k = VKind::from_token(tok)?;
        Some(match head {
            "l" => VId::List(k),
            "a" => VId::Add(k),
            "d" => VId::Del(k),
            _ => return None,
        })
    }

    pub fn ut(self) -> String {
        UtId::Voice(self).encode()
    }
}

type Views = (CreateEmbed, Vec<CreateActionRow>);

fn vbtn(id: VId, label: &str, style: ButtonStyle) -> serenity::CreateButton {
    serenity::CreateButton::new(id.ut()).label(label).style(style)
}

fn voice_pick(id: VId, placeholder: &str, kinds: Vec<ChannelType>) -> CreateActionRow {
    CreateActionRow::SelectMenu(CreateSelectMenu::new(id.ut(), CreateSelectMenuKind::Channel { channel_types: Some(kinds), default_channels: None }).placeholder(placeholder))
}

fn name_of(inv: &Invoker<'_>, id: i64) -> String {
    inv.ctx.cache.guild(inv.guild_id).and_then(|g| g.channels.get(&serenity::ChannelId::new(id as u64)).map(|c| c.name.clone())).unwrap_or_else(|| format!("deleted ({id})"))
}

pub fn home() -> Views {
    let e = CreateEmbed::new()
        .colour(Tone::Channels.colour())
        .title("🔊 Voice & backups")
        .description("Rooms that make themselves, links into voice channels, and saved copies of the server. Everything here can also be done with slash commands; the dashboard has every option.")
        .field("For everyone", "**Voice links** — buttons that jump into voice channels", false)
        .field("Staff (Manage Server)", "**Temporary voice** — creator channels\n**Backups** — save, delete, and restore (Administrator) with a preview", false);
    (
        e,
        vec![CreateActionRow::Buttons(vec![vbtn(VId::List(VKind::Links), "Voice links", ButtonStyle::Primary), vbtn(VId::List(VKind::Temp), "Temporary voice", ButtonStyle::Secondary), vbtn(VId::List(VKind::Backups), "Backups", ButtonStyle::Secondary), back(UtId::Home)])],
    )
}

async fn view(inv: &Invoker<'_>, k: VKind) -> Result<Views, Error> {
    let gid = inv.guild_id.get() as i64;
    let db = &inv.data.db;
    let staff = require_manage_server(inv).await.is_ok();
    let mut rows: Vec<CreateActionRow> = vec![];
    let embed = match k {
        VKind::Temp => {
            require_manage_server(inv).await?;
            rows.push(voice_pick(VId::Add(k), "Add a creator channel…", vec![ChannelType::Voice]));
            let opts: Vec<(String, String)> = store::creators(db, gid).await?.iter().map(|c| (c.channel_id.to_string(), name_of(inv, c.channel_id))).collect();
            rows.extend(pick_row(UtId::Voice(VId::Del(k)), "Remove a creator channel…", &opts));
            vc::tempvoice_view(inv).await?
        }
        VKind::Links => {
            let (e, link_rows) = vc::voicelink_show(inv).await?;
            rows.extend(link_rows);
            if staff {
                rows.push(voice_pick(VId::Add(k), "Add a voice link…", vec![ChannelType::Voice, ChannelType::Stage]));
                let opts: Vec<(String, String)> = store::links(db, gid).await?.iter().map(|l| (l.channel_id.to_string(), name_of(inv, l.channel_id))).collect();
                rows.extend(pick_row(UtId::Voice(VId::Del(k)), "Remove a voice link…", &opts));
            }
            e
        }
        VKind::Backups => {
            require_manage_server(inv).await?;
            rows.push(CreateActionRow::Buttons(vec![vbtn(VId::Save, "Save a backup", ButtonStyle::Primary)]));
            let opts: Vec<(String, String)> = store::backups(db, gid).await?.iter().map(|b| (b.name.clone(), b.name.clone())).collect();
            rows.extend(pick_row(UtId::Voice(VId::Restore), "Restore a backup (Administrator)…", &opts));
            rows.extend(pick_row(UtId::Voice(VId::Del(k)), "Delete a backup…", &opts));
            vc::backups_view(inv).await?
        }
    };
    if k == VKind::Links && staff {
        // The link buttons take up to two rows, so "post here" shares the back row.
        rows.push(CreateActionRow::Buttons(vec![vbtn(VId::PostHere, "Post here", ButtonStyle::Secondary), vbtn(VId::Home, "← Back", ButtonStyle::Secondary)]));
    } else {
        rows.push(CreateActionRow::Buttons(vec![vbtn(VId::Home, "← Back", ButtonStyle::Secondary)]));
    }
    rows.truncate(5);
    Ok((embed, rows))
}

pub async fn on_component(ctx: &serenity::Context, data: &Data, ci: &ComponentInteraction, id: VId) -> Result<(), Error> {
    let inv = Invoker::from_interaction(ctx, data, ci.guild_id.expect("checked in handle"), &ci.user);
    let eph = ci.message.flags.is_some_and(|f| f.contains(MessageFlags::EPHEMERAL));
    let first = picked(ci).into_iter().next().unwrap_or_default();
    if id == VId::Save {
        let r = match require_manage_server(&inv).await {
            Ok(()) => CreateInteractionResponse::Modal(CreateModal::new(VId::Modal.ut(), "Save a backup").components(vec![CreateActionRow::InputText(CreateInputText::new(InputTextStyle::Short, "Name (lowercase letters, digits, - _)", "a").max_length(32).required(true))])),
            Err(e) => single(outcome_of(id.encode(), false, Err(e))),
        };
        ci.create_response(&ctx.http, r).await?;
        return Ok(());
    }
    if id == VId::Restore {
        let r = match restore::start(&inv, &first).await {
            Ok((e, rows)) => CreateInteractionResponse::Message(CreateInteractionResponseMessage::new().embed(e).components(rows).ephemeral(true)),
            Err(e) => single(outcome_of(id.encode(), false, Err(e))),
        };
        ci.create_response(&ctx.http, r).await?;
        return Ok(());
    }
    if id == VId::PostHere {
        ci.defer_ephemeral(&ctx.http).await?;
        let res = vc::voicelink_post_core(&inv, ci.channel_id.get() as i64).await;
        ci.create_followup(&ctx.http, CreateInteractionResponseFollowup::new().embed(outcome_of(id.encode(), false, res)).ephemeral(true).allowed_mentions(serenity::CreateAllowedMentions::new())).await?;
        return Ok(());
    }
    let res: Result<Views, Error> = async {
        match id {
            VId::Home => Ok(home()),
            VId::List(k) => view(&inv, k).await,
            VId::Add(k) => {
                let c = first.parse::<i64>().map_err(|_| UserError("Pick a channel.".into()))?;
                match k {
                    VKind::Temp => drop(vc::tempvoice_add_core(&inv, c, "{user}'s room", 0).await?),
                    VKind::Links => drop(vc::voicelink_add_core(&inv, c, "").await?),
                    VKind::Backups => return Err(UserError("This button is out of date.".into()).into()),
                }
                view(&inv, k).await
            }
            VId::Del(k) => {
                match k {
                    VKind::Temp => drop(vc::tempvoice_remove_core(&inv, first.parse::<i64>().map_err(|_| UserError("Pick a channel.".into()))?).await?),
                    VKind::Links => drop(vc::voicelink_remove_core(&inv, first.parse::<i64>().map_err(|_| UserError("Pick a channel.".into()))?).await?),
                    VKind::Backups => drop(vc::backup_delete_core(&inv, &first).await?),
                }
                view(&inv, k).await
            }
            _ => Err(UserError("This button is out of date. Open the panel again.".into()).into()),
        }
    }
    .await;
    let r = match res {
        Ok(v) => respond(eph, v),
        Err(e) => single(outcome_of(id.encode(), false, Err(e))),
    };
    ci.create_response(&ctx.http, r).await?;
    Ok(())
}

pub async fn on_modal(ctx: &serenity::Context, data: &Data, mi: &ModalInteraction) -> Result<(), Error> {
    mi.defer_ephemeral(&ctx.http).await?;
    let inv = Invoker::from_interaction(ctx, data, mi.guild_id.expect("checked in handle"), &mi.user);
    let name = modal_values(mi).first().cloned().unwrap_or_default();
    let res = vc::backup_create_core(&inv, &name).await;
    mi.create_followup(&ctx.http, CreateInteractionResponseFollowup::new().embed(outcome_of("backup modal", false, res)).ephemeral(true).allowed_mentions(serenity::CreateAllowedMentions::new())).await?;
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
        let mut all = vec![VId::Home, VId::Restore, VId::PostHere, VId::Save, VId::Modal];
        for k in [VKind::Temp, VKind::Links, VKind::Backups] {
            all.extend([VId::List(k), VId::Add(k), VId::Del(k)]);
        }
        for id in all {
            assert_eq!(VId::decode(&id.encode()), Some(id), "{}", id.encode());
            assert!(id.ut().len() <= 100);
            assert_eq!(UtId::decode(&id.ut()), Some(UtId::Voice(id)));
        }
        assert_eq!((VId::decode("zz"), VId::decode("l:z"), VId::decode("a")), (None, None, None));
    }

    #[test]
    fn home_links_every_list() {
        let got = ids(&home().1);
        for k in [VKind::Temp, VKind::Links, VKind::Backups] {
            assert!(got.contains(&VId::List(k).ut()), "{got:?}");
        }
        assert!(got.contains(&UtId::Home.encode()));
    }
}
