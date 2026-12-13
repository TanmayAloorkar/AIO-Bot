//! Live behaviour: the scheduler tick (auto messages, reminders, birthdays, poll ends) and poll voting.

use super::logic;
use super::store::{self, AutoMessage, Poll, Reminder, ScheduleSettings};
use crate::reply;
use crate::Data;
use chrono::Utc;
use poise::serenity_prelude::{
    self as serenity, ChannelId, ComponentInteraction, CreateAllowedMentions, CreateInteractionResponse, CreateInteractionResponseMessage, CreateMessage, EditMessage, GuildId, MessageId, RoleId, UserId,
};

/// Called by the scheduler every 30 s. Finds what is due and hands the slow Discord calls to their own tasks.
pub async fn tick(ctx: &serenity::Context, data: &Data) {
    let gid = data.home_guild.get() as i64;
    let now = Utc::now();
    let s = match store::settings(&data.db, gid).await {
        Ok(s) => s,
        Err(e) => return tracing::warn!("schedule: loading settings failed: {e}"),
    };
    let quiet = logic::in_quiet(&s, now);
    match store::claim_due_autos(&data.db, now, |a| if a.quiet && quiet { None } else { Some(logic::next_run(a.every_mins, a.daily_at, now, s.utc_offset_mins)) }).await {
        Ok(list) => {
            for a in list {
                let (ctx, data) = (ctx.clone(), data.clone());
                tokio::spawn(async move { send_auto(&ctx, &data, a).await });
            }
        }
        Err(e) => tracing::warn!("schedule: claiming auto messages failed: {e}"),
    }
    match store::claim_due_reminders(&data.db, now).await {
        Ok(list) => {
            for r in list {
                let (ctx, data) = (ctx.clone(), data.clone());
                tokio::spawn(async move { deliver_reminder(&ctx, &data, r).await });
            }
        }
        Err(e) => tracing::warn!("schedule: claiming reminders failed: {e}"),
    }
    match store::claim_ended_polls(&data.db, now).await {
        Ok(list) => {
            for p in list {
                let (ctx, data) = (ctx.clone(), data.clone());
                tokio::spawn(async move { finish_poll(&ctx, &data, p).await });
            }
        }
        Err(e) => tracing::warn!("schedule: claiming ended polls failed: {e}"),
    }
    if s.birthday_enabled || s.birthday_role.is_some() {
        let (ctx, data) = (ctx.clone(), data.clone());
        tokio::spawn(async move { birthdays(&ctx, &data, &s, quiet).await });
    }
}

pub async fn send_auto(ctx: &serenity::Context, data: &Data, a: AutoMessage) {
    let channel = ChannelId::new(a.channel_id as u64);
    if a.delete_previous {
        if let Some(m) = a.last_message_id {
            let _ = channel.delete_message(&ctx.http, MessageId::new(m as u64)).await;
        }
    }
    match channel.send_message(&ctx.http, logic::auto_message(&a)).await {
        Ok(m) => {
            if let Err(e) = store::set_auto_last_message(&data.db, a.id, Some(m.id.get() as i64)).await {
                tracing::warn!("schedule: saving auto message id failed: {e}");
            }
        }
        Err(e) => tracing::warn!("schedule: auto message {} failed: {e}", a.name),
    }
}

/// DM the member; if their DMs are closed, post in the channel where they set it, mentioning only them.
async fn deliver_reminder(ctx: &serenity::Context, _data: &Data, r: Reminder) {
    let user = UserId::new(r.user_id as u64);
    let embed = logic::reminder_embed(&r.text, r.created_at);
    if let Ok(dm) = user.create_dm_channel(&ctx.http).await {
        if dm.send_message(&ctx.http, CreateMessage::new().embed(embed.clone())).await.is_ok() {
            return;
        }
    }
    let msg = CreateMessage::new().content(format!("<@{}>", r.user_id)).embed(embed).allowed_mentions(CreateAllowedMentions::new().users([user]));
    if let Err(e) = ChannelId::new(r.channel_id as u64).send_message(&ctx.http, msg).await {
        tracing::warn!("schedule: reminder {} could not be delivered: {e}", r.id);
    }
}

pub async fn finish_poll(ctx: &serenity::Context, data: &Data, p: Poll) {
    let Some(m) = p.message_id else { return };
    let votes = store::all_votes(&data.db, p.id).await.unwrap_or_default();
    let edit = EditMessage::new().embed(logic::poll_embed(&p, &votes)).components(vec![]);
    if let Err(e) = ChannelId::new(p.channel_id as u64).edit_message(&ctx.http, MessageId::new(m as u64), edit).await {
        tracing::warn!("schedule: closing poll {} failed: {e}", p.id);
    }
}

/// Announces today's birthdays (once each) and takes back yesterday's birthday role.
async fn birthdays(ctx: &serenity::Context, data: &Data, s: &ScheduleSettings, quiet: bool) {
    let guild = GuildId::new(s.guild_id as u64);
    let now = Utc::now();
    let today = logic::server_time(now, s.utc_offset_mins).date();
    let list = match store::birthdays(&data.db, s.guild_id).await {
        Ok(l) => l,
        Err(e) => return tracing::warn!("schedule: loading birthdays failed: {e}"),
    };
    for b in list {
        let user = UserId::new(b.user_id as u64);
        if logic::role_expired(&b, today) {
            let taken = match s.birthday_role {
                Some(r) => match ctx.http.remove_member_role(guild, user, RoleId::new(r as u64), Some("Birthday is over")).await {
                    Ok(()) => true,
                    Err(e) if is_gone(&e) => true,
                    Err(e) => {
                        tracing::warn!("schedule: taking back the birthday role failed, will retry: {e}");
                        false
                    }
                },
                None => true,
            };
            if taken {
                let _ = store::set_role_given(&data.db, s.guild_id, b.user_id, None).await;
            }
        }
        let Some(year) = logic::birthday_due(&b, s, now).filter(|_| s.birthday_enabled && !quiet) else { continue };
        // Claimed before sending, so overlapping ticks announce once.
        match store::claim_birthday(&data.db, s.guild_id, b.user_id, year).await {
            Ok(true) => {}
            _ => continue,
        }
        let member = match guild.member(ctx, user).await {
            Ok(m) => m,
            Err(e) => {
                tracing::warn!("schedule: birthday of {} skipped, member not found: {e}", b.user_id);
                continue;
            }
        };
        if let Some(r) = s.birthday_role {
            if crate::utility::roles::hooks::role_ok(ctx, guild, r).await && member.add_role(&ctx.http, RoleId::new(r as u64)).await.is_ok() {
                let _ = store::set_role_given(&data.db, s.guild_id, b.user_id, Some(today)).await;
            }
        }
        let Some(ch) = s.birthday_channel else { continue };
        let server = ctx.cache.guild(guild).map_or_else(String::new, |g| g.name.to_string());
        let text = logic::fill_birthday(&s.birthday_text, member.display_name(), &format!("<@{}>", b.user_id), &server);
        let msg = CreateMessage::new().content(crate::utility::roles::logic::cut(text, 2000)).allowed_mentions(CreateAllowedMentions::new().users([user]));
        if let Err(e) = ChannelId::new(ch as u64).send_message(&ctx.http, msg).await {
            tracing::warn!("schedule: birthday post failed: {e}");
        }
    }
}

/// The member or role no longer exists (HTTP 404).
fn is_gone(e: &serenity::Error) -> bool {
    matches!(e, serenity::Error::Http(h) if h.status_code().is_some_and(|c| c.as_u16() == 404))
}

// ---- Poll voting ----

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    Option(i32),
    Clear,
}

/// The member's new choices after a press, or `None` when the poll has ended.
pub fn press_outcome(p: &Poll, current: &[i32], press: Press) -> Option<Vec<i32>> {
    if p.ended {
        return None;
    }
    Some(match press {
        Press::Clear => vec![],
        Press::Option(i) => logic::apply_vote(&p.kind, current, i, p.options.len()),
    })
}

pub async fn handle(ctx: &serenity::Context, data: &Data, interaction: &serenity::Interaction) {
    if let serenity::Interaction::Component(ci) = interaction {
        if ci.data.custom_id.starts_with("pl:") && ci.guild_id == Some(data.home_guild) {
            if let Err(e) = on_poll_press(ctx, data, ci).await {
                tracing::error!("poll interaction failed: {e:?}");
            }
        }
    }
}

fn refusal(text: &str) -> CreateInteractionResponse {
    CreateInteractionResponse::Message(CreateInteractionResponseMessage::new().embed(reply::refused(text, false)).ephemeral(true))
}

async fn on_poll_press(ctx: &serenity::Context, data: &Data, ci: &ComponentInteraction) -> Result<(), crate::Error> {
    let parts: Vec<&str> = ci.data.custom_id.split(':').collect();
    let (poll_id, press) = match parts.as_slice() {
        ["pl", "v", p, i] => (p.parse::<i64>(), i.parse::<i32>().map(Press::Option)),
        ["pl", "c", p] => (p.parse::<i64>(), Ok(Press::Clear)),
        _ => return Ok(ci.create_response(&ctx.http, refusal("This poll button is out of date.")).await?),
    };
    let (Ok(poll_id), Ok(press)) = (poll_id, press) else { return Ok(ci.create_response(&ctx.http, refusal("This poll button is out of date.")).await?) };
    let Some(poll) = store::get_poll(&data.db, poll_id).await?.filter(|p| p.guild_id == data.home_guild.get() as i64) else {
        return Ok(ci.create_response(&ctx.http, refusal("This poll no longer exists.")).await?);
    };
    let user = ci.user.id.get() as i64;
    if crate::safety::store::quarantine_get(&data.db, poll.guild_id, user).await.map(|q| q.is_some()).unwrap_or(true) {
        return Ok(ci.create_response(&ctx.http, refusal("You can't vote while you're in quarantine.")).await?);
    }
    if logic::poll_closed(&poll, Utc::now()) {
        return Ok(ci.create_response(&ctx.http, refusal("This poll has ended.")).await?);
    }
    let stored = store::vote_with(&data.db, poll.id, user, |cur| press_outcome(&poll, cur, press).unwrap_or_else(|| cur.to_vec())).await?;
    if stored.is_none() {
        return Ok(ci.create_response(&ctx.http, refusal("This poll has ended.")).await?);
    }
    // Render from the poll as it is now: a manual end may have landed meanwhile, and the message must stay final.
    let poll = store::get_poll(&data.db, poll.id).await?.unwrap_or(poll);
    let votes = store::all_votes(&data.db, poll.id).await?;
    let msg = CreateInteractionResponseMessage::new().embed(logic::poll_embed(&poll, &votes)).components(logic::poll_components(&poll)).allowed_mentions(CreateAllowedMentions::new());
    ci.create_response(&ctx.http, CreateInteractionResponse::UpdateMessage(msg)).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn poll(kind: &str, ended: bool) -> Poll {
        Poll { id: 1, guild_id: 1, channel_id: 1, message_id: None, question: "Q".into(), options: vec!["a".into(), "b".into(), "c".into()], kind: kind.into(), anonymous: false, ends_at: None, ended, created_by: 1 }
    }

    #[test]
    fn press_on_ended_poll_is_refused() {
        assert_eq!(press_outcome(&poll("single", true), &[], Press::Option(0)), None);
        assert_eq!(press_outcome(&poll("single", true), &[0], Press::Clear), None);
    }

    #[test]
    fn presses_follow_the_poll_kind() {
        assert_eq!(press_outcome(&poll("single", false), &[0], Press::Option(2)), Some(vec![2]));
        assert_eq!(press_outcome(&poll("multiple", false), &[0], Press::Option(2)), Some(vec![0, 2]));
        assert_eq!(press_outcome(&poll("ranked", false), &[2], Press::Option(0)), Some(vec![2, 0]));
        assert_eq!(press_outcome(&poll("ranked", false), &[2, 0], Press::Clear), Some(vec![]));
    }
}
