//! Appeals (spec §5): the Appeal button and `appeal` keyword, the form, the yellow card, Accept and Deny.
use super::ids::StaffId;
use super::logic::{appealable, can_decide_appeal, AppealCandidate, Audience};
use super::modmail::{self, facts_of};
use super::store::{self, AlreadyPending, StaffSettings, Ticket, TicketStatus};
use super::status;
use crate::logging::{send_log, LogCategory};
use crate::moderation::actions::{self, discord_error, record_or_log, ActionRequest};
use crate::moderation::cases::{self, Actor, Case, CaseKind, NewCase};
use crate::moderation::jobs::{self, JobKind};
use crate::moderation::perms::{is_absent, is_unknown_ban};
use crate::panel::flows::{modal_values, msg, outcome_of};
use crate::reply::{ACCEPTED, APPEAL, BAR, DENIED};
use crate::{settings, Data, Error, UserError};
use chrono::{DateTime, Utc};
use poise::serenity_prelude::{
    self as serenity, ButtonStyle, ChannelId, ComponentInteraction, CreateActionRow, CreateButton, CreateEmbed, CreateInputText, CreateInteractionResponse, CreateMessage,
    CreateModal, CreateSelectMenu, CreateSelectMenuKind, CreateSelectMenuOption, EditMessage, GuildId, InputTextStyle, Message, MessageId, ModalInteraction, UserId,
};

const NOT_SET_UP: &str = "Appeals aren't set up yet.";
const PENDING: &str = "Your appeal is already with staff.";
const CANT: &str = "That punishment can't be appealed now.";
const DECIDED: &str = "That appeal was already decided.";
const BLOCKED: &str = "You can't use modmail on this server";

fn ue(s: impl Into<String>) -> Error {
    UserError(s.into()).into()
}

fn cut(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

// ---- pure builders ----

/// Punishment DMs get an Appeal button only for a moderator's ban, tempban or kick sent with the template (spec §5.1, §13).
pub fn appeal_button_for(kind: CaseKind, actor: &Actor, dm_override: bool, appeals_on: bool) -> bool {
    appeals_on && !dm_override && matches!(actor, Actor::Moderator(_)) && matches!(kind, CaseKind::Ban | CaseKind::Tempban | CaseKind::Kick)
}

pub fn appeal_row(case: i32) -> CreateActionRow {
    CreateActionRow::Buttons(vec![CreateButton::new(StaffId::AppealStart(case as u32).encode()).label("Appeal").style(ButtonStyle::Primary)])
}

/// The answers as stored (the appeal's first message) and shown on the card.
pub fn format_answers(why: &str, lift: &str, other: &str) -> String {
    let other = match other.trim() {
        "" => "—",
        o => o,
    };
    format!("**Why punished?** {}\n**Why lift?** {}\n**Else** {other}", why.trim(), lift.trim())
}

fn label(c: &AppealCandidate) -> String {
    let reason = c.reason.as_deref().filter(|r| !r.trim().is_empty()).unwrap_or("no reason");
    cut(&format!("{} · {} · \"{reason}\"", c.kind.label(), c.created_at.format("%b %-d")), 100)
}

fn note(text: &str) -> CreateEmbed {
    CreateEmbed::new().colour(BAR).title(text)
}

/// The keyword reply: none, one Appeal button, or a select of up to 25 (spec §5.2).
pub fn picker(found: &[AppealCandidate]) -> CreateMessage {
    match found {
        [] => CreateMessage::new().embed(note("Nothing to appeal.")),
        [c] => {
            let e = CreateEmbed::new().colour(BAR).title(format!("Appeal case #{} ({})", c.case_number, c.kind.as_str())).description(label(c));
            CreateMessage::new().embed(e).components(vec![appeal_row(c.case_number)])
        }
        many => {
            let options = many.iter().take(25).map(|c| CreateSelectMenuOption::new(label(c), c.case_number.to_string()).description(format!("case #{}", c.case_number))).collect();
            let menu = CreateSelectMenu::new(StaffId::AppealPick.encode(), CreateSelectMenuKind::String { options }).placeholder("Pick one…");
            CreateMessage::new().embed(note("Which punishment do you want to appeal?")).components(vec![CreateActionRow::SelectMenu(menu)])
        }
    }
}

pub fn appeal_modal(case: i32, kind: CaseKind) -> CreateModal {
    let input = |style, label: &str, id: &str, required, max| CreateActionRow::InputText(CreateInputText::new(style, label, id).required(required).max_length(max));
    CreateModal::new(StaffId::AppealModal(case as u32).encode(), format!("Appeal case #{case} ({})", kind.as_str())).components(vec![
        input(InputTextStyle::Short, "Why were you punished?", "why", true, 300),
        input(InputTextStyle::Paragraph, "Why should it be lifted?", "lift", true, 1500),
        input(InputTextStyle::Paragraph, "Anything else? (optional)", "else", false, 1000),
    ])
}

pub fn deny_modal(number: u32) -> CreateModal {
    let input = CreateInputText::new(InputTextStyle::Paragraph, "Reason (optional)", "reason").required(false).max_length(1000);
    CreateModal::new(StaffId::DenyModal(number).encode(), "Deny appeal").components(vec![CreateActionRow::InputText(input)])
}

/// "3 (1 warn, 1 timeout, 1 ban)", oldest kind first.
fn past_summary(past: &[Case]) -> String {
    let mut counts: Vec<(&str, usize)> = Vec::new();
    for c in past.iter().rev() {
        match counts.iter_mut().find(|(k, _)| *k == c.kind.as_str()) {
            Some(x) => x.1 += 1,
            None => counts.push((c.kind.as_str(), 1)),
        }
    }
    if counts.is_empty() {
        return "0".into();
    }
    format!("{} ({})", past.len(), counts.iter().map(|(k, n)| format!("{n} {k}")).collect::<Vec<_>>().join(", "))
}

/// The yellow card in the modmail channel (spec §5.3).
pub fn appeal_card(c: &Case, name: &str, past: &[Case], answers: &str) -> CreateEmbed {
    let by = match c.actor {
        Actor::Moderator(id) => format!("by <@{id}>"),
        _ => "automatically".into(),
    };
    let reason = c.reason.as_deref().filter(|r| !r.trim().is_empty()).map_or(String::new(), |r| format!(" · \"{}\"", cut(r, 300)));
    let d = format!(
        "**Member** <@{m}> ({name}) · {m}\n**Punished** <t:{ts}:d> {by}{reason}\n**Past cases** {past}\n\n{answers}",
        m = c.target_id,
        ts = c.created_at.timestamp(),
        past = past_summary(past),
    );
    CreateEmbed::new().colour(APPEAL).title(format!("Appeal · case #{} ({})", c.case_number, c.kind.as_str())).description(cut(&d, 4096))
}

fn decide_buttons(number: i32) -> Vec<CreateButton> {
    let n = number as u32;
    vec![
        CreateButton::new(StaffId::Accept(n).encode()).label("Accept").style(ButtonStyle::Success),
        CreateButton::new(StaffId::Deny(n).encode()).label("Deny").style(ButtonStyle::Danger),
    ]
}

pub fn card_rows(number: i32) -> Vec<CreateActionRow> {
    let n = number as u32;
    let mut b = decide_buttons(number);
    b.push(CreateButton::new(StaffId::CardOpen(n).encode()).label("Open").style(ButtonStyle::Primary));
    b.push(CreateButton::new(StaffId::CardHistory(n).encode()).label("History").style(ButtonStyle::Secondary));
    vec![CreateActionRow::Buttons(b)]
}

/// Accept and Deny for the ticket channel's header.
pub fn decision_row(number: i32) -> Vec<CreateActionRow> {
    vec![CreateActionRow::Buttons(decide_buttons(number))]
}

/// The card after the decision: green or red, no buttons (spec §5.4).
pub fn decided_card(case: i32, accepted: bool, by: UserId, result: &str, reason: Option<&str>, notified: bool) -> CreateEmbed {
    let (word, colour) = if accepted { ("accepted", ACCEPTED) } else { ("denied", DENIED) };
    let mut d = format!("**Decided by** <@{by}>\n**Result** {result}");
    if let Some(r) = reason {
        d.push_str(&format!("\n**Reason** {}", cut(r, 1000)));
    }
    if !notified {
        d.push_str("\nmember not notified (DMs unavailable)");
    }
    CreateEmbed::new().colour(colour).title(format!("Appeal · case #{case} · {word}")).description(d)
}

fn accept_dm(kind: CaseKind, server: &str) -> CreateEmbed {
    let d = match kind {
        CaseKind::Ban | CaseKind::Tempban => format!("Your ban from {server} has been lifted."),
        CaseKind::Timeout => format!("Your timeout in {server} has been lifted."),
        _ => format!("Your kick from {server} was removed from your record."),
    };
    CreateEmbed::new().colour(BAR).title("Your appeal was accepted").description(d)
}

fn deny_dm(reason: Option<&str>, days: i32) -> CreateEmbed {
    let mut d = reason.map_or(String::new(), |r| format!("**Reason** {}\n", cut(r, 1000)));
    d.push_str(&format!("You can appeal again in {days} day{}.", if days == 1 { "" } else { "s" }));
    CreateEmbed::new().colour(BAR).title("Your appeal was denied").description(d)
}

// ---- member side ----

/// Settings when appeals are on and the card channel is set (spec §13: modmail itself may be off).
async fn appeal_settings(data: &Data) -> Result<StaffSettings, Error> {
    let ss = store::get_settings(&data.db, data.home_guild.get() as i64).await?;
    if !ss.appeals_enabled || ss.modmail_channel.is_none() {
        return Err(ue(NOT_SET_UP));
    }
    Ok(ss)
}

/// The user's appealable punishments (spec §5.2). Non-members may appeal; blocked users may not.
async fn candidates(ctx: &serenity::Context, data: &Data, ss: &StaffSettings, user: UserId) -> Result<Vec<AppealCandidate>, Error> {
    let gid = data.home_guild;
    let (g, uid) = (gid.get() as i64, user.get() as i64);
    if store::blocked(&data.db, g, uid).await?.is_some() {
        return Err(ue(BLOCKED));
    }
    let all = cases::history(&data.db, g, uid, false).await?;
    if all.is_empty() {
        return Ok(vec![]);
    }
    let banned = gid.get_ban(&ctx.http, user).await?.is_some();
    let timed_out = match gid.member(ctx, user).await {
        Ok(m) => m.communication_disabled_until.and_then(|t| DateTime::from_timestamp(t.unix_timestamp(), 0)),
        Err(e) if is_absent(&e) => None,
        Err(e) => return Err(e.into()),
    };
    let pending: Vec<i32> = store::history(&data.db, g, uid).await?.into_iter().filter(|t| t.kind == "appeal" && matches!(t.status.as_str(), "waiting" | "open")).filter_map(|t| t.case_number).collect();
    let mut denials = Vec::new();
    for c in &all {
        if let Some(at) = store::last_denial(&data.db, g, c.case_number).await? {
            denials.push((c.case_number, at));
        }
    }
    Ok(appealable(&all, Utc::now(), banned, timed_out, &pending, &denials, ss.appeal_cooldown_days))
}

/// The case, if `user` may appeal it now; otherwise why not.
async fn appealable_case(ctx: &serenity::Context, data: &Data, ss: &StaffSettings, user: UserId, case: u32) -> Result<AppealCandidate, Error> {
    if let Some(c) = candidates(ctx, data, ss, user).await?.into_iter().find(|c| c.case_number == case as i32) {
        return Ok(c);
    }
    match store::pending_appeal(&data.db, data.home_guild.get() as i64, case as i32).await? {
        Some(t) if t.member_id == user.get() as i64 => Err(ue(PENDING)),
        _ => Err(ue(CANT)),
    }
}

/// A member DMed the `appeal` keyword while appeals are on.
pub async fn on_keyword(ctx: &serenity::Context, data: &Data, msg: &Message) {
    let reply = match appeal_settings(data).await {
        Ok(ss) => candidates(ctx, data, &ss, msg.author.id).await.map(|found| picker(&found)),
        Err(e) => Err(e),
    };
    let reply = match reply {
        Ok(m) => m,
        Err(e) => match e.downcast_ref::<UserError>() {
            Some(u) => CreateMessage::new().embed(note(&u.0)),
            None => {
                tracing::error!("appeal keyword from {} failed: {e:?}", msg.author.id);
                return;
            }
        },
    };
    if let Err(e) = msg.channel_id.send_message(&ctx.http, reply).await {
        tracing::warn!("appeal keyword reply failed: {e}");
    }
}

/// The Appeal button or a pick from the select: re-check, then the form (spec §5.3).
pub async fn start(ctx: &serenity::Context, data: &Data, ci: &ComponentInteraction, case: u32) -> Result<(), Error> {
    let found = match appeal_settings(data).await {
        Ok(ss) => appealable_case(ctx, data, &ss, ci.user.id, case).await,
        Err(e) => Err(e),
    };
    let r = match found {
        Ok(c) => CreateInteractionResponse::Modal(appeal_modal(c.case_number, c.kind)),
        Err(e) => CreateInteractionResponse::Message(msg(outcome_of(StaffId::AppealStart(case), false, Err(e)), vec![]).ephemeral(true)),
    };
    ci.create_response(&ctx.http, r).await?;
    Ok(())
}

/// The submitted form: store the appeal, post the card, ping staff.
pub async fn submit(ctx: &serenity::Context, data: &Data, mi: &ModalInteraction, case: u32) -> Result<CreateEmbed, Error> {
    let ss = appeal_settings(data).await?;
    let channel = ss.modmail_channel.ok_or_else(|| ue(NOT_SET_UP))?;
    appealable_case(ctx, data, &ss, mi.user.id, case).await?;
    let g = data.home_guild.get() as i64;
    let c = cases::get(&data.db, g, case as i32).await?.ok_or_else(|| ue(CANT))?;
    let v = modal_values(mi);
    let val = |i: usize| v.get(i).map(String::as_str).unwrap_or_default();
    let answers = format_answers(val(0), val(1), val(2));
    let t = match store::create_appeal(&data.db, g, mi.user.id.get() as i64, c.case_number, &answers).await? {
        Ok(t) => t,
        Err(AlreadyPending) => return Err(ue(PENDING)),
    };
    if let Err(e) = post_card(ctx, data, &t, &c, &mi.user.name, &answers, channel).await {
        // No card means staff never see it: drop the appeal so the member can send it again.
        store::close(&data.db, g, t.number, 0, TicketStatus::Closed, Utc::now()).await?;
        return Err(e);
    }
    Ok(CreateEmbed::new().colour(BAR).title("Appeal sent").description("Staff will review it. You'll get the decision here."))
}

async fn post_card(ctx: &serenity::Context, data: &Data, t: &Ticket, c: &Case, name: &str, answers: &str, channel: i64) -> Result<(), Error> {
    let past = cases::history(&data.db, t.guild_id, t.member_id, false).await?;
    let (content, mentions) = status::ping(ctx, data, GuildId::new(t.guild_id as u64), Audience::Modmail).await;
    let mut m = CreateMessage::new().embed(appeal_card(c, name, &past, answers)).components(card_rows(t.number)).allowed_mentions(mentions);
    if !content.is_empty() {
        m = m.content(content);
    }
    let sent = ChannelId::new(channel as u64).send_message(&ctx.http, m).await?;
    store::set_card(&data.db, t.guild_id, t.number, channel, sent.id.get() as i64).await?;
    status::refresh_board(ctx, data, GuildId::new(t.guild_id as u64)).await;
    Ok(())
}

// ---- staff side ----

/// The pending appeal and its case, if `user` may decide it (spec §5.4).
pub async fn check_decide(ctx: &serenity::Context, data: &Data, user: UserId, number: u32) -> Result<(Ticket, Case), Error> {
    let g = data.home_guild.get() as i64;
    let t = store::ticket(&data.db, g, number as i32).await?.filter(|t| t.kind == "appeal").ok_or_else(|| ue("That appeal no longer exists."))?;
    if !matches!(TicketStatus::parse(&t.status), Some(TicketStatus::Waiting | TicketStatus::Open)) {
        return Err(ue(DECIDED));
    }
    let c = cases::get(&data.db, g, t.case_number.unwrap_or_default()).await?.ok_or_else(|| ue("That case no longer exists."))?;
    let ss = store::get_settings(&data.db, g).await?;
    let gs = settings::get_or_create(&data.db, g).await?;
    if !can_decide_appeal(&facts_of(ctx, data, user).await?, &gs, &ss, c.kind) {
        return Err(ue("Only modmail staff who are mods with the punishment's permission can decide appeals."));
    }
    Ok((t, c))
}

fn server_name(ctx: &serenity::Context, gid: GuildId) -> String {
    ctx.cache.guild(gid).map_or_else(|| "the server".into(), |g| g.name.clone())
}

/// Accept: lift the punishment, soft-remove the case, then finish (spec §5.4).
pub async fn accept(ctx: &serenity::Context, data: &Data, presser: UserId, number: u32) -> Result<CreateEmbed, Error> {
    let (t, c) = check_decide(ctx, data, presser, number).await?;
    let (gid, g) = (data.home_guild, data.home_guild.get() as i64);
    let target = UserId::new(t.member_id as u64);
    let actor = Actor::Moderator(presser.get() as i64);
    let reason = Some(format!("Appeal #{} accepted", t.number));
    let lifted = match c.kind {
        CaseKind::Ban | CaseKind::Tempban => {
            match ctx.http.remove_ban(gid, target, reason.as_deref()).await {
                Ok(()) => {
                    let unban = NewCase {
                        guild_id: g,
                        kind: CaseKind::Unban,
                        target_id: t.member_id,
                        actor,
                        reason: reason.clone(),
                        duration_secs: None,
                        expires_at: None,
                        dm_failed: false,
                        via_standby: false,
                    };
                    record_or_log(ctx, data, None, unban).await?;
                }
                // Already unbanned: nothing to undo.
                Err(e) if is_unknown_ban(&e) => {}
                Err(e) => return Err(discord_error(e)),
            }
            jobs::cancel(&data.db, g, JobKind::Unban, t.member_id).await?;
            Some("Unbanned")
        }
        CaseKind::Timeout => match gid.member(ctx, target).await {
            Ok(_) => {
                let req = ActionRequest { guild_id: gid, target, kind: CaseKind::Untimeout, actor, reason, duration: None, ban_delete_days: 0, log_case: true };
                actions::execute(ctx, data, req).await?;
                Some("Timeout removed")
            }
            // Left the server: nothing to lift on Discord, the case is still removed.
            Err(e) if is_absent(&e) => None,
            Err(e) => return Err(e.into()),
        },
        _ => None,
    };
    cases::soft_remove(&data.db, g, c.case_number, presser.get() as i64).await?;
    let result = match lifted {
        Some(l) => format!("{l} · case #{} removed", c.case_number),
        None => format!("Case #{} removed", c.case_number),
    };
    finish(ctx, data, &t, &c, presser, TicketStatus::Accepted, &result, None, accept_dm(c.kind, &server_name(ctx, gid))).await
}

/// Deny: the case stays; the member may appeal it again after the cooldown.
pub async fn deny(ctx: &serenity::Context, data: &Data, presser: UserId, number: u32, reason: Option<String>) -> Result<CreateEmbed, Error> {
    let (t, c) = check_decide(ctx, data, presser, number).await?;
    let days = store::get_settings(&data.db, t.guild_id).await?.appeal_cooldown_days;
    let reason = reason.map(|r| r.trim().to_string()).filter(|r| !r.is_empty());
    let result = format!("Case #{} stays", c.case_number);
    let card = finish(ctx, data, &t, &c, presser, TicketStatus::Denied, &result, reason.as_deref(), deny_dm(reason.as_deref(), days)).await?;
    store::deny_appeal(&data.db, t.guild_id, c.case_number, Utc::now()).await?;
    Ok(card)
}

/// Closes the appeal as decided, DMs the member, removes the channel, recolours the card and logs it.
#[allow(clippy::too_many_arguments)]
async fn finish(
    ctx: &serenity::Context,
    data: &Data,
    t: &Ticket,
    c: &Case,
    by: UserId,
    status: TicketStatus,
    result: &str,
    reason: Option<&str>,
    dm: CreateEmbed,
) -> Result<CreateEmbed, Error> {
    let t = store::close(&data.db, t.guild_id, t.number, by.get() as i64, status, Utc::now()).await?.ok_or_else(|| ue(DECIDED))?;
    status::refresh_board(ctx, data, data.home_guild).await;
    // Decided now: every later step is logged, not fatal.
    let notified = match UserId::new(t.member_id as u64).direct_message(ctx, CreateMessage::new().embed(dm)).await {
        Ok(_) => true,
        Err(e) => {
            tracing::warn!("appeal #{} outcome DM failed: {e}", t.number);
            false
        }
    };
    modmail::delete_channel(ctx, data, &t).await;
    let card = decided_card(c.case_number, status == TicketStatus::Accepted, by, result, reason, notified);
    if let (Some(ch), Some(m)) = (t.card_channel, t.card_message) {
        let edit = EditMessage::new().content("").embed(card.clone()).components(vec![]);
        if let Err(e) = ChannelId::new(ch as u64).edit_message(&ctx.http, MessageId::new(m as u64), edit).await {
            tracing::warn!("appeal #{} card update failed: {e}", t.number);
        }
    }
    send_log(&ctx.http, &data.db, GuildId::new(t.guild_id as u64), LogCategory::ModActions, card.clone()).await;
    Ok(card)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    #[test]
    fn appeal_button_only_for_manual() {
        let m = Actor::Moderator(1);
        assert!(appeal_button_for(CaseKind::Ban, &m, false, true));
        assert!(appeal_button_for(CaseKind::Tempban, &m, false, true));
        assert!(appeal_button_for(CaseKind::Kick, &m, false, true));
        assert!(!appeal_button_for(CaseKind::Ban, &Actor::AutoPunishment, false, true));
        assert!(!appeal_button_for(CaseKind::Ban, &Actor::System, false, true));
        assert!(!appeal_button_for(CaseKind::Timeout, &m, false, true));
        assert!(!appeal_button_for(CaseKind::Ban, &m, true, true));
        assert!(!appeal_button_for(CaseKind::Ban, &m, false, false));
    }

    #[test]
    fn answers_format() {
        assert_eq!(format_answers("spam", "sorry", "thanks"), "**Why punished?** spam\n**Why lift?** sorry\n**Else** thanks");
        assert_eq!(format_answers(" a ", "b", "  "), "**Why punished?** a\n**Why lift?** b\n**Else** —");
    }

    fn cand(n: i32) -> AppealCandidate {
        AppealCandidate { case_number: n, kind: CaseKind::Timeout, created_at: Utc::now(), reason: Some("spam".into()) }
    }

    #[test]
    fn picker_shapes() {
        let none = serde_json::to_value(picker(&[])).unwrap();
        assert_eq!(none["embeds"][0]["title"], "Nothing to appeal.");
        let one = serde_json::to_value(picker(&[cand(7)])).unwrap();
        assert_eq!(one["components"][0]["components"][0]["custom_id"], "st:as:7");
        let many: Vec<_> = (1..=30).map(cand).collect();
        let v = serde_json::to_value(picker(&many)).unwrap();
        let menu = &v["components"][0]["components"][0];
        assert_eq!(menu["custom_id"], "st:ap");
        assert_eq!(menu["options"].as_array().unwrap().len(), 25);
        assert_eq!(menu["options"][0]["value"], "1");
        assert!(menu["options"][0]["label"].as_str().unwrap().starts_with("Timeout · "));
    }

    #[test]
    fn modal_and_card() {
        let v = serde_json::to_value(appeal_modal(118, CaseKind::Ban)).unwrap();
        assert_eq!(v["title"], "Appeal case #118 (ban)");
        let inputs: Vec<_> = v["components"].as_array().unwrap().iter().map(|r| &r["components"][0]).collect();
        let shape: Vec<_> = inputs.iter().map(|i| (i["label"].as_str().unwrap(), i["style"].as_u64().unwrap(), i["required"].as_bool().unwrap())).collect();
        assert_eq!(shape, [("Why were you punished?", 1, true), ("Why should it be lifted?", 2, true), ("Anything else? (optional)", 2, false)]);
        let case = |n, kind| Case {
            guild_id: 1,
            case_number: n,
            kind,
            target_id: 1180,
            actor: Actor::Moderator(7),
            reason: Some("Repeated spam".into()),
            duration_secs: None,
            created_at: Utc::now() - Duration::days(n as i64),
            expires_at: None,
            dm_failed: false,
            via_standby: false,
            removed_at: None,
            removed_by: None,
        };
        let past = [case(3, CaseKind::Ban), case(2, CaseKind::Timeout), case(1, CaseKind::Warn)];
        let v = serde_json::to_value(appeal_card(&past[0], "riya", &past, &format_answers("a", "b", ""))).unwrap();
        assert_eq!(v["title"], "Appeal · case #3 (ban)");
        assert_eq!(v["color"], APPEAL);
        let d = v["description"].as_str().unwrap();
        assert!(d.contains("**Member** <@1180> (riya) · 1180"), "{d}");
        assert!(d.contains("by <@7> · \"Repeated spam\""), "{d}");
        assert!(d.contains("**Past cases** 3 (1 warn, 1 timeout, 1 ban)"), "{d}");
        assert!(d.ends_with("**Else** —"), "{d}");
        let labels: Vec<String> = serde_json::to_value(card_rows(5)).unwrap()[0]["components"].as_array().unwrap().iter().map(|b| b["label"].as_str().unwrap().to_string()).collect();
        assert_eq!(labels, ["Accept", "Deny", "Open", "History"]);
    }

    #[test]
    fn decided_cards() {
        let v = serde_json::to_value(decided_card(118, true, UserId::new(7), "Unbanned · case #118 removed", None, true)).unwrap();
        assert_eq!((v["title"].as_str(), v["color"].as_u64()), (Some("Appeal · case #118 · accepted"), Some(ACCEPTED as u64)));
        assert_eq!(v["description"], "**Decided by** <@7>\n**Result** Unbanned · case #118 removed");
        let v = serde_json::to_value(decided_card(118, false, UserId::new(7), "Case #118 stays", Some("no"), false)).unwrap();
        assert_eq!(v["color"], DENIED);
        assert!(v["description"].as_str().unwrap().ends_with("**Reason** no\nmember not notified (DMs unavailable)"));
        let d = serde_json::to_value(deny_dm(None, 7)).unwrap();
        assert_eq!(d["description"], "You can appeal again in 7 days.");
    }
}
