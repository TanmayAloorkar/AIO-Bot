//! The ticket channel's button bar, kept as the last message (spec §4.3).
use super::modmail::bar_message;
use super::store::{self, Ticket};
use crate::{Data, Error};
use poise::serenity_prelude::{self as serenity, ChannelId, MessageId};
use std::time::Duration;

const DEBOUNCE: Duration = Duration::from_secs(3);

/// Re-posts the bar once 3 s pass with no newer bump, so a burst costs one re-post. Returns at once; the wait runs in a task.
pub fn bump(ctx: &serenity::Context, data: &Data, t: &Ticket) {
    let Some(ch) = t.channel_id.map(|c| c as u64) else { return };
    let generation = {
        let mut m = data.staff.sticky.lock().expect("sticky lock");
        let g = m.entry(ch).or_insert(0);
        *g += 1;
        *g
    };
    let (ctx, data, gid, number) = (ctx.clone(), data.clone(), t.guild_id, t.number);
    tokio::spawn(async move {
        tokio::time::sleep(DEBOUNCE).await;
        if data.staff.sticky.lock().expect("sticky lock").get(&ch) != Some(&generation) {
            return;
        }
        if let Err(e) = repost(&ctx, &data, gid, number).await {
            tracing::warn!("sticky bar re-post for ticket {number} failed: {e:?}");
        }
    });
}

async fn repost(ctx: &serenity::Context, data: &Data, gid: i64, number: i32) -> Result<(), Error> {
    // Re-read: the stored bar id survives restarts and the ticket may have closed meanwhile.
    let Some(t) = store::ticket(&data.db, gid, number).await? else { return Ok(()) };
    let Some(ch) = t.channel_id.filter(|_| t.status == "open") else { return Ok(()) };
    if let Some(old) = t.sticky_message {
        // Already gone (deleted by hand) is fine: a new bar is posted either way.
        if let Err(e) = ChannelId::new(ch as u64).delete_message(&ctx.http, MessageId::new(old as u64)).await {
            tracing::debug!("old sticky bar delete failed: {e}");
        }
    }
    post(ctx, data, &t).await
}

/// Posts a fresh bar at the bottom and stores its id.
pub async fn post(ctx: &serenity::Context, data: &Data, t: &Ticket) -> Result<(), Error> {
    let Some(ch) = t.channel_id else { return Ok(()) };
    let m = ChannelId::new(ch as u64).send_message(&ctx.http, bar_message(t.number)).await?;
    store::set_sticky(&data.db, t.guild_id, t.number, Some(m.id.get() as i64)).await?;
    Ok(())
}
