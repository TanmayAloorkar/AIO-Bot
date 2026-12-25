//! The poller: fetches the deal list and posts new deals.

use super::{logic, store};
use crate::social::fetch;
use crate::Data;
use chrono::{Duration as Span, Utc};
use poise::serenity_prelude::{self as serenity, ChannelId, CreateAllowedMentions, CreateMessage, RoleId};
use std::sync::atomic::{AtomicBool, Ordering};

static BUSY: AtomicBool = AtomicBool::new(false);

pub async fn tick(ctx: &serenity::Context, data: &Data) {
    if BUSY.swap(true, Ordering::SeqCst) {
        return;
    }
    let (ctx, data) = (ctx.clone(), data.clone());
    tokio::spawn(async move {
        for s in store::due(&data.db, Utc::now()).await.unwrap_or_default() {
            let _ = check(&ctx, &data, &s).await;
        }
        BUSY.store(false, Ordering::SeqCst);
    });
}

/// Checks one server now. Returns how many deals were posted.
pub async fn check(ctx: &serenity::Context, data: &Data, s: &store::GameAlertSettings) -> Result<usize, String> {
    let result = run(ctx, data, s).await;
    let next = Utc::now() + Span::minutes(logic::EVERY_MINS * if result.is_ok() { 1 } else { 2 });
    let primed = s.primed || result.is_ok();
    if let Err(e) = store::finish(&data.db, s.guild_id, primed, result.as_ref().err().map(String::as_str), next).await {
        tracing::warn!("game alerts: saving the result failed: {e}");
    }
    result
}

async fn run(ctx: &serenity::Context, data: &Data, s: &store::GameAlertSettings) -> Result<usize, String> {
    let Some(channel) = s.channel else { return Err("Pick a channel first.".into()) };
    let mut deals: Vec<logic::Deal> = vec![];
    for kind in logic::kinds_of(&s.kinds) {
        let body = fetch::get(&logic::list_url(kind)).await?;
        for d in logic::parse_deals(&body).map_err(|e| e.0)? {
            if !deals.iter().any(|x| x.id == d.id) {
                deals.push(d);
            }
        }
    }
    let ids: Vec<i64> = deals.iter().map(|d| d.id).collect();
    let fresh = store::unseen(&data.db, s.guild_id, &ids).await.map_err(|e| e.to_string())?;
    // Everything is remembered, so deals that arrive in a rush don't drip out over later checks.
    store::mark_seen(&data.db, s.guild_id, &ids).await.map_err(|e| e.to_string())?;
    if !s.primed {
        return Ok(0);
    }
    let post: Vec<&logic::Deal> = deals.iter().filter(|d| fresh.contains(&d.id) && logic::platform_ok(&s.platforms, &d.platforms)).take(logic::MAX_POSTS).collect();
    let ping = s.ping_role.map(|r| format!("<@&{r}>"));
    let mut sent = 0;
    for d in post {
        let mut m = CreateMessage::new().embed(logic::deal_embed(d)).components(logic::deal_buttons(d));
        if let Some(p) = &ping {
            m = m.content(p).allowed_mentions(CreateAllowedMentions::new().roles(s.ping_role.map(|r| RoleId::new(r as u64))));
        } else {
            m = m.allowed_mentions(CreateAllowedMentions::new());
        }
        match ChannelId::new(channel as u64).send_message(&ctx.http, m).await {
            Ok(_) => sent += 1,
            Err(e) => return Err(format!("I couldn't post in the channel: {e}")),
        }
    }
    Ok(sent)
}
