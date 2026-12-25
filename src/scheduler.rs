use crate::moderation::actions::record_or_log;
use crate::moderation::cases::{Actor, CaseKind, NewCase};
use crate::moderation::jobs::{self, Job, JobKind};
use crate::moderation::perms::is_unknown_ban;
use crate::Data;
use chrono::Utc;
use poise::serenity_prelude::{self as serenity, GuildId, UserId};
use std::time::Duration;

const REASON: &str = "Tempban expired";

/// Runs due jobs every 30 s. The first tick is immediate, so jobs missed while offline run at startup.
/// Once a day: old ban records, closed modmail past 30 days, the change log past 180 days,
/// AutoMod hit counts past 90 days, and expired dashboard sessions and sign-in states.
pub async fn daily_prune(db: &sqlx::PgPool) {
    if let Err(e) = crate::utility::community::store::prune_tickets(db).await {
        tracing::warn!("scheduler: pruning tickets failed: {e}");
    }
    if let Err(e) = crate::utility::schedule::store::prune_reminders(db).await {
        tracing::warn!("scheduler: pruning reminders failed: {e}");
    }
    if let Err(e) = crate::utility::schedule::store::prune_polls(db).await {
        tracing::warn!("scheduler: pruning polls failed: {e}");
    }
    if let Err(e) = crate::protection::store::prune_bans(db, Utc::now() - chrono::Duration::days(30)).await {
        tracing::warn!("scheduler: pruning ban records failed: {e}");
    }
    // Closed modmail transcripts past their 30 days; purge_at in the past catches up after downtime.
    match crate::staff::store::purge_due(db, Utc::now()).await {
        Ok(0) => {}
        Ok(n) => tracing::info!("scheduler: purged {n} modmail tickets"),
        Err(e) => tracing::warn!("scheduler: purging modmail tickets failed: {e}"),
    }
    if let Err(e) = crate::changes::prune(db, Utc::now() - chrono::Duration::days(180)).await {
        tracing::warn!("scheduler: pruning the change log failed: {e}");
    }
    if let Err(e) = crate::automod::store::prune_hits(db, Utc::now().date_naive() - chrono::Duration::days(90)).await {
        tracing::warn!("scheduler: pruning automod hit counts failed: {e}");
    }
    if let Err(e) = crate::art::store::prune(db).await {
        tracing::warn!("scheduler: pruning art entries failed: {e}");
    }
    if let Err(e) = crate::gamealerts::store::prune(db).await {
        tracing::warn!("scheduler: pruning game alert history failed: {e}");
    }
    if let Err(e) = crate::economy::store::prune_checks(db).await {
        tracing::warn!("scheduler: pruning activity checks failed: {e}");
    }
    if let Err(e) = crate::fun::store::prune_games(db).await {
        tracing::warn!("scheduler: pruning trivia games failed: {e}");
    }
    if let Err(e) = crate::social::store::prune(db).await {
        tracing::warn!("scheduler: pruning social alert records failed: {e}");
    }
    if let Err(e) = crate::web::store::prune(db).await {
        tracing::warn!("scheduler: pruning dashboard sessions failed: {e}");
    }
}

pub async fn run(ctx: serenity::Context, data: Data) {
    let mut tick = tokio::time::interval(Duration::from_secs(30));
    let mut last_prune: Option<std::time::Instant> = None;
    loop {
        tick.tick().await;
        // Ban records only matter for 30 days; prune once a day.
        if last_prune.is_none_or(|t| t.elapsed() >= Duration::from_secs(24 * 3600)) {
            last_prune = Some(std::time::Instant::now());
            daily_prune(&data.db).await;
        }
        crate::protection::raid::tick(&ctx, &data).await;
        crate::utility::schedule::hooks::tick(&ctx, &data).await;
        crate::staff::standby::sweep(&ctx, &data).await;
        crate::staff::status::tick(&ctx, &data).await;
        crate::utility::members::hooks::tick(&ctx, &data).await;
        crate::utility::voice::hooks::sweep(&ctx, &data).await;
        crate::engage::community::hooks::tick(&ctx, &data).await;
        crate::engage::rewards::hooks::tick(&ctx, &data).await;
        crate::engage::giveaways::hooks::tick(&ctx, &data).await;
        crate::social::hooks::tick(&ctx, &data).await;
        crate::fun::hooks::tick(&ctx, &data).await;
        crate::economy::hooks::tick(&ctx, &data).await;
        crate::gamealerts::hooks::tick(&ctx, &data).await;
        crate::art::hooks::tick(&ctx, &data).await;
        match jobs::due(&data.db, Utc::now()).await {
            Ok(list) => {
                for job in list {
                    run_job(&ctx, &data, job).await;
                }
            }
            Err(e) => tracing::warn!("scheduler: loading due jobs failed: {e}"),
        }
    }
}

async fn run_job(ctx: &serenity::Context, data: &Data, job: Job) {
    match job.kind {
        JobKind::Unban => unban(ctx, data, job).await,
        JobKind::StandbyEnd | JobKind::StandbyWarn => {
            if crate::staff::standby::on_job(ctx, data, &job).await {
                if let Err(e) = jobs::mark_done(&data.db, job.id).await {
                    tracing::warn!("scheduler: marking job {} done failed: {e}", job.id);
                }
            }
        }
    }
}

async fn unban(ctx: &serenity::Context, data: &Data, job: Job) {
    let (g, t) = (GuildId::new(job.guild_id as u64), UserId::new(job.target_id as u64));
    match ctx.http.remove_ban(g, t, Some(REASON)).await {
        Ok(()) => {
            let case = NewCase {
                guild_id: job.guild_id,
                kind: CaseKind::Unban,
                target_id: job.target_id,
                actor: Actor::System,
                reason: Some(REASON.into()),
                duration_secs: None,
                expires_at: None,
                dm_failed: false,
                via_standby: false,
            };
            if let Err(e) = record_or_log(ctx, data, None, case).await {
                tracing::warn!("scheduler: unban case for job {} failed: {e}", job.id);
                return;
            }
        }
        // Already unbanned by hand: nothing to do, no case.
        Err(e) if is_unknown_ban(&e) => {}
        Err(e) => {
            tracing::warn!("scheduler: unban for job {} failed, will retry: {e}", job.id);
            return;
        }
    }
    if let Err(e) = jobs::mark_done(&data.db, job.id).await {
        tracing::warn!("scheduler: marking job {} done failed: {e}", job.id);
    }
}
