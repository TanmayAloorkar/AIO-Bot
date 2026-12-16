//! Live behaviour: activity checks (posting, check-ins, closing).

use super::logic;
use super::store;
use crate::reply::{self, Tone};
use crate::{Data, Error, UserError};
use chrono::{Duration as Span, Utc};
use poise::serenity_prelude::{
    self as serenity, ChannelId, CreateAllowedMentions, CreateEmbed, CreateInteractionResponse, CreateInteractionResponseMessage, CreateMessage, EditMessage, GuildId, MessageId,
};
use std::time::Duration;

/// Posts a check with a button, pays each member who presses it once, and closes it on time.
pub async fn start_check(ctx: &serenity::Context, data: &Data, guild: GuildId, channel: ChannelId, reward: i64, minutes: i64) -> Result<CreateEmbed, Error> {
    let s = store::settings(&data.db, guild.get() as i64).await?;
    let ends = Utc::now() + Span::minutes(minutes);
    let id = store::start_check(&data.db, guild.get() as i64, channel.get() as i64, reward as i32, ends).await?;
    let m = CreateMessage::new().embed(logic::check_embed(&s.symbol, &s.name, reward, ends.timestamp(), None)).components(logic::check_buttons(id, false)).allowed_mentions(CreateAllowedMentions::new());
    match channel.send_message(&ctx.http, m).await {
        Ok(sent) => store::set_check_message(&data.db, id, sent.id.get() as i64).await?,
        Err(_) => {
            store::drop_check(&data.db, id).await?;
            return Err(UserError("I couldn't post in that channel. Check my permissions there.".into()).into());
        }
    }
    let (ctx, data, wait) = (ctx.clone(), data.clone(), Duration::from_secs(minutes as u64 * 60 + 1));
    tokio::spawn(async move {
        tokio::time::sleep(wait).await;
        close_check(&ctx, &data, id).await;
    });
    Ok(reply::done(Tone::Panel, "Activity check started", &[("Channel", format!("<#{}>", channel.get())), ("Reward", logic::money(&s.symbol, &s.name, reward)), ("Open for", format!("{minutes} minutes"))], None))
}

pub async fn close_check(ctx: &serenity::Context, data: &Data, id: i64) {
    match store::claim_close(&data.db, id).await {
        Ok(true) => {}
        Ok(false) => return,
        Err(e) => return tracing::warn!("economy: closing check {id} failed: {e}"),
    }
    let Ok(Some(c)) = store::check(&data.db, id).await else { return };
    let Some(m) = c.message_id else { return };
    let (Ok(s), Ok(n)) = (store::settings(&data.db, c.guild_id).await, store::check_count(&data.db, id).await) else { return };
    let e = logic::check_embed(&s.symbol, &s.name, i64::from(c.reward), 0, Some(n));
    let _ = ChannelId::new(c.channel_id as u64).edit_message(&ctx.http, MessageId::new(m as u64), EditMessage::new().embed(e).components(logic::check_buttons(id, true))).await;
}

/// Checks left open by a restart are closed on the next tick.
pub async fn tick(ctx: &serenity::Context, data: &Data) {
    for c in store::due_checks(&data.db, Utc::now()).await.unwrap_or_default() {
        close_check(ctx, data, c.id).await;
    }
}

pub async fn handle(ctx: &serenity::Context, data: &Data, interaction: &serenity::Interaction) {
    let serenity::Interaction::Component(ci) = interaction else { return };
    if !ci.data.custom_id.starts_with("ec:ck:") || ci.guild_id != Some(data.home_guild) {
        return;
    }
    let Some(id) = logic::parse_check(&ci.data.custom_id) else { return };
    let guild = data.home_guild.get() as i64;
    let user = ci.user.id.get() as i64;
    let quarantined = crate::safety::store::quarantine_get(&data.db, guild, user).await.map(|q| q.is_some()).unwrap_or(true);
    let text = if quarantined {
        "You can't check in while you're in quarantine.".to_string()
    } else {
        match (store::check_in(&data.db, id, guild, user).await, store::settings(&data.db, guild).await) {
            (Ok(Some((paid, balance))), Ok(s)) => format!("Checked in! You earned {}. You now have {}.", logic::money(&s.symbol, &s.name, paid), logic::money(&s.symbol, &s.name, balance)),
            (Ok(None), _) => "You already checked in, or the check is over.".to_string(),
            _ => "Something went wrong. Try again.".to_string(),
        }
    };
    let r = CreateInteractionResponse::Message(CreateInteractionResponseMessage::new().content(text).ephemeral(true));
    if let Err(e) = ci.create_response(&ctx.http, r).await {
        tracing::warn!("economy: answering a check-in failed: {e}");
    }
}
