//! Router for `st:` buttons, selects and pop-ups, from the home guild or DMs.
use super::ids::{BarBtn, StaffId};
use super::{appeals, modmail, standby, status, store};
use crate::invoker::Invoker;
use crate::panel::flows::{modal_values, msg, outcome_of};
use crate::reply::{refused, BAR};
use crate::{Data, Error, UserError};
use poise::serenity_prelude::{
    self as serenity, ComponentInteraction, ComponentInteractionDataKind, CreateActionRow, CreateEmbed, CreateInputText, CreateInteractionResponse,
    CreateInteractionResponseMessage, CreateModal, CreateSelectMenu, CreateSelectMenuKind, CreateSelectMenuOption, EditInteractionResponse, InputTextStyle,
    ModalInteraction,
};

const STALE: &str = "This button is out of date.";

/// Handles `st:` interactions from DMs or the home guild; ignores everything else. Never returns an error.
pub async fn handle(ctx: &serenity::Context, data: &Data, interaction: &serenity::Interaction) {
    let ours = |id: &str, g: Option<serenity::GuildId>| id.starts_with("st:") && g.is_none_or(|g| g == data.home_guild);
    let res = match interaction {
        serenity::Interaction::Component(ci) if ours(&ci.data.custom_id, ci.guild_id) => on_component(ctx, data, ci).await,
        serenity::Interaction::Modal(mi) if ours(&mi.data.custom_id, mi.guild_id) => on_modal(ctx, data, mi).await,
        _ => return,
    };
    if let Err(e) = res {
        tracing::error!("staff interaction failed: {e:?}");
    }
}

fn ephemeral(e: CreateEmbed, rows: Vec<CreateActionRow>) -> CreateInteractionResponse {
    CreateInteractionResponse::Message(msg(e, rows).ephemeral(true))
}

async fn say(ctx: &serenity::Context, ci: &ComponentInteraction, text: &str) -> Result<(), Error> {
    ci.create_response(&ctx.http, ephemeral(refused(text, false), vec![])).await?;
    Ok(())
}

async fn refuse(ctx: &serenity::Context, ci: &ComponentInteraction, what: StaffId, e: Error) -> Result<(), Error> {
    ci.create_response(&ctx.http, ephemeral(outcome_of(what, false, Err(e)), vec![])).await?;
    Ok(())
}

/// Replaces the pressed message (card or file menu) on success; refuses privately otherwise.
async fn update(ctx: &serenity::Context, ci: &ComponentInteraction, what: StaffId, res: Result<(CreateEmbed, Vec<CreateActionRow>), Error>) -> Result<(), Error> {
    match res {
        Ok((e, rows)) => {
            ci.create_response(&ctx.http, CreateInteractionResponse::UpdateMessage(msg(e, rows))).await?;
            Ok(())
        }
        Err(e) => refuse(ctx, ci, what, e).await,
    }
}

/// Acknowledge, run, then show the result privately: in place of an ephemeral prompt, or as a new ephemeral message.
async fn deferred<F>(ctx: &serenity::Context, ci: &ComponentInteraction, what: StaffId, replace: bool, run: F) -> Result<(), Error>
where
    F: std::future::Future<Output = Result<CreateEmbed, Error>>,
{
    let defer = if replace { CreateInteractionResponse::Acknowledge } else { CreateInteractionResponse::Defer(CreateInteractionResponseMessage::new().ephemeral(true)) };
    ci.create_response(&ctx.http, defer).await?;
    let embed = outcome_of(what, false, run.await);
    ci.edit_response(&ctx.http, EditInteractionResponse::new().embed(embed).components(vec![]).allowed_mentions(Default::default())).await?;
    Ok(())
}

fn reply_modal(number: u32, anon: bool) -> CreateModal {
    let input = CreateInputText::new(InputTextStyle::Paragraph, "Message", "text").max_length(4000).required(true);
    CreateModal::new(StaffId::ReplyModal(number, anon).encode(), if anon { "Anonymous reply" } else { "Reply" }).components(vec![CreateActionRow::InputText(input)])
}

async fn on_component(ctx: &serenity::Context, data: &Data, ci: &ComponentInteraction) -> Result<(), Error> {
    let Some(id) = StaffId::decode(&ci.data.custom_id) else { return say(ctx, ci, STALE).await };
    match id {
        StaffId::CardOpen(n) => deferred(ctx, ci, id, false, modmail::open(ctx, data, ci, n)).await,
        StaffId::CardClose(n) => {
            let run = async {
                modmail::check_close(ctx, data, ci.user.id, n as i32).await?;
                modmail::close(ctx, data, n as i32, ci.user.id.get() as i64, None).await?;
                Ok(CreateEmbed::new().colour(BAR).title(format!("Ticket #{n} closed")))
            };
            deferred(ctx, ci, id, false, run).await
        }
        StaffId::Bar(BarBtn::Close, n) => match modmail::check_close(ctx, data, ci.user.id, n as i32).await {
            Err(e) => refuse(ctx, ci, id, e).await,
            Ok(_) => {
                // Answer first: the channel this button lives in is about to be deleted.
                ci.create_response(&ctx.http, ephemeral(modmail::closing(n), vec![])).await?;
                modmail::close(ctx, data, n as i32, ci.user.id.get() as i64, None).await
            }
        },
        StaffId::CardBlock(n) => deferred(ctx, ci, id, false, modmail::card_block(ctx, data, &ci.user, n)).await,
        StaffId::CardHistory(n) => deferred(ctx, ci, id, false, modmail::card_history(ctx, data, ci.user.id, n)).await,
        StaffId::ViewTranscript(n) => deferred(ctx, ci, id, false, modmail::view_transcript(ctx, data, &ci.user, n)).await,
        StaffId::Preserve(n, on) => update(ctx, ci, id, modmail::preserve(ctx, data, ci.user.id, n, on).await).await,
        StaffId::FilePage(n, p) => update(ctx, ci, id, modmail::file_page(ctx, data, ci.user.id, n, p).await).await,
        StaffId::FileMenu(n, _) => {
            let ComponentInteractionDataKind::StringSelect { values } = &ci.data.kind else { return say(ctx, ci, STALE).await };
            let Some(file) = values.first().and_then(|v| v.parse::<i64>().ok()) else { return say(ctx, ci, STALE).await };
            deferred(ctx, ci, id, false, modmail::file_link(ctx, data, ci.user.id, n, file)).await
        }
        StaffId::CloseTranscript(n) => {
            ci.create_response(&ctx.http, CreateInteractionResponse::Acknowledge).await?;
            modmail::close_transcript(ctx, data, ci, n).await
        }
        StaffId::Bar(b @ (BarBtn::Reply | BarBtn::Anon), n) => {
            ci.create_response(&ctx.http, CreateInteractionResponse::Modal(reply_modal(n, b == BarBtn::Anon))).await?;
            Ok(())
        }
        StaffId::Bar(b @ (BarBtn::AddStaff | BarBtn::Transfer), n) => {
            let (title, max) = if b == BarBtn::Transfer { ("Transfer — to whom?", 1) } else { ("Add staff — who?", 5) };
            let menu = CreateSelectMenu::new(StaffId::PickStaff(b, n).encode(), CreateSelectMenuKind::User { default_users: None }).placeholder("Choose staff").max_values(max);
            let e = CreateEmbed::new().colour(BAR).title(title);
            ci.create_response(&ctx.http, ephemeral(e, vec![CreateActionRow::SelectMenu(menu)])).await?;
            Ok(())
        }
        StaffId::Bar(BarBtn::Snippets, n) => {
            let Some(g) = ci.guild_id else { return say(ctx, ci, STALE).await };
            let snippets = store::snippets(&data.db, g.get() as i64).await?;
            if snippets.is_empty() {
                return say(ctx, ci, "No snippets yet. Add one with /snippet add.").await;
            }
            let options = snippets.iter().take(25).map(|(name, body)| CreateSelectMenuOption::new(cut(name, 100), cut(name, 100)).description(cut(body, 100))).collect();
            let menu = CreateSelectMenu::new(StaffId::PickSnippet(n).encode(), CreateSelectMenuKind::String { options }).placeholder("Choose a snippet");
            let e = CreateEmbed::new().colour(BAR).title("Snippets — send which?");
            ci.create_response(&ctx.http, ephemeral(e, vec![CreateActionRow::SelectMenu(menu)])).await?;
            Ok(())
        }
        StaffId::PickStaff(b, n) => deferred(ctx, ci, id, true, modmail::pick_staff(ctx, data, ci, b, n)).await,
        StaffId::PickSnippet(n) => deferred(ctx, ci, id, true, pick_snippet(ctx, data, ci, n)).await,
        StaffId::AppealStart(c) => appeals::start(ctx, data, ci, c).await,
        StaffId::AppealPick => {
            let ComponentInteractionDataKind::StringSelect { values } = &ci.data.kind else { return say(ctx, ci, STALE).await };
            let Some(c) = values.first().and_then(|v| v.parse::<u32>().ok()) else { return say(ctx, ci, STALE).await };
            appeals::start(ctx, data, ci, c).await
        }
        StaffId::Accept(n) => deferred(ctx, ci, id, false, appeals::accept(ctx, data, ci.user.id, n)).await,
        StaffId::Deny(n) => match appeals::check_decide(ctx, data, ci.user.id, n).await {
            Ok(_) => {
                ci.create_response(&ctx.http, CreateInteractionResponse::Modal(appeals::deny_modal(n))).await?;
                Ok(())
            }
            Err(e) => refuse(ctx, ci, id, e).await,
        },
        StaffId::StandbyEnd(_) | StaffId::StandbyBlock(_) | StaffId::StandbyExtend(_) => standby::on_button(ctx, data, ci, id).await,
        StaffId::Status(_) | StaffId::HandoffAdd => {
            if let Err(e) = status::require_staff(ctx, data, ci.user.id).await {
                return refuse(ctx, ci, id, e).await;
            }
            let modal = if let StaffId::Status(k) = id { status::status_modal(k) } else { status::handoff_modal() };
            ci.create_response(&ctx.http, CreateInteractionResponse::Modal(modal)).await?;
            Ok(())
        }
        StaffId::HandoffResolvePick => {
            let ComponentInteractionDataKind::StringSelect { values } = &ci.data.kind else { return say(ctx, ci, STALE).await };
            let Some(n) = values.first().and_then(|v| v.parse::<i32>().ok()) else { return say(ctx, ci, STALE).await };
            let inv = Invoker::from_interaction(ctx, data, data.home_guild, &ci.user);
            deferred(ctx, ci, id, false, status::handoff_resolve(&inv, n)).await
        }
        StaffId::Panel(_)
        | StaffId::SettingsSelect(_)
        | StaffId::SettingsModal
        | StaffId::Toggle(_)
        | StaffId::StandbyStartModal
        | StaffId::StandbyCommandsPick
        | StaffId::StandbyRolePick
        | StaffId::MemberPick(_)
        | StaffId::SnippetAdd
        | StaffId::SnippetRemovePick => crate::panel::staff::on_component(ctx, data, ci, id).await,
        _ => say(ctx, ci, STALE).await,
    }
}

fn cut(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

async fn ticket(data: &Data, guild: Option<serenity::GuildId>, number: u32) -> Result<store::Ticket, Error> {
    let g = guild.ok_or_else(|| UserError(STALE.into()))?;
    store::ticket(&data.db, g.get() as i64, number as i32).await?.ok_or_else(|| UserError("That ticket no longer exists.".into()).into())
}

async fn pick_snippet(ctx: &serenity::Context, data: &Data, ci: &ComponentInteraction, number: u32) -> Result<CreateEmbed, Error> {
    let ComponentInteractionDataKind::StringSelect { values } = &ci.data.kind else { return Err(UserError(STALE.into()).into()) };
    let t = ticket(data, ci.guild_id, number).await?;
    let name = values.first().ok_or_else(|| UserError(STALE.into()))?;
    let body = store::snippets(&data.db, t.guild_id).await?.into_iter().find(|(n, _)| n == name).map(|(_, b)| b).ok_or_else(|| UserError("That snippet was removed.".into()))?;
    modmail::send_reply(ctx, data, &t, &ci.user, &body, None, false).await?;
    Ok(modmail::reply_sent(false))
}

async fn on_modal(ctx: &serenity::Context, data: &Data, mi: &ModalInteraction) -> Result<(), Error> {
    let Some(id @ (StaffId::ReplyModal(..) | StaffId::AppealModal(_) | StaffId::DenyModal(_) | StaffId::StatusModal(_) | StaffId::HandoffModal | StaffId::SettingsModal | StaffId::StandbyStartModal | StaffId::SnippetAdd)) = StaffId::decode(&mi.data.custom_id) else {
        mi.create_response(&ctx.http, CreateInteractionResponse::Message(msg(refused(STALE, false), vec![]).ephemeral(true))).await?;
        return Ok(());
    };
    mi.create_response(&ctx.http, CreateInteractionResponse::Defer(CreateInteractionResponseMessage::new().ephemeral(true))).await?;
    let first = || modal_values(mi).into_iter().next().unwrap_or_default();
    let res = match id {
        StaffId::AppealModal(c) => appeals::submit(ctx, data, mi, c).await,
        StaffId::DenyModal(n) => appeals::deny(ctx, data, mi.user.id, n, Some(first())).await,
        StaffId::StatusModal(k) => status::set(&Invoker::from_interaction(ctx, data, data.home_guild, &mi.user), k, Some(&first())).await,
        StaffId::SettingsModal | StaffId::StandbyStartModal | StaffId::SnippetAdd => crate::panel::staff::submit(ctx, data, mi, id).await,
        StaffId::HandoffModal => status::handoff_add(&Invoker::from_interaction(ctx, data, data.home_guild, &mi.user), &first()).await,
        StaffId::ReplyModal(n, anon) => {
            async {
                let t = ticket(data, mi.guild_id, n).await?;
                modmail::send_reply(ctx, data, &t, &mi.user, &first(), None, anon).await?;
                Ok(modmail::reply_sent(anon))
            }
            .await
        }
        _ => unreachable!("filtered above"),
    };
    mi.edit_response(&ctx.http, EditInteractionResponse::new().embed(outcome_of(id, false, res)).allowed_mentions(Default::default())).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reply_modal_fits_discord() {
        let v = serde_json::to_value(reply_modal(u32::MAX, true)).unwrap();
        assert_eq!(v["custom_id"], "st:rm:4294967295:1");
        assert_eq!(v["title"], "Anonymous reply");
        let input = &v["components"][0]["components"][0];
        assert_eq!((input["style"].as_u64(), input["max_length"].as_u64()), (Some(2), Some(4000)));
    }
}
