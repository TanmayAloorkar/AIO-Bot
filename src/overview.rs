//! Figures for the dashboard Overview (spec §6.3). Database only; the page adds what needs the cache.
use chrono::{DateTime, Duration, NaiveDate, Utc};
use sqlx::PgPool;

#[derive(Debug, Clone, PartialEq)]
pub struct OverviewData {
    pub open_tickets: i64,
    pub oldest_ticket: Option<DateTime<Utc>>,
    pub cases_7d: i64,
    pub cases_prev_7d: i64,
    /// Rule kind and actions in the last 7 days, most first.
    pub automod_7d: Vec<(String, i64)>,
    /// From staff status rows: people who have set a status.
    pub staff_available: i64,
    pub staff_total: i64,
    pub on_standby: i64,
    /// The last 14 days, oldest first, today last; days with no cases are 0.
    pub cases_per_day: Vec<(NaiveDate, i64)>,
}

pub async fn overview_data(db: &PgPool, guild: i64, now: DateTime<Utc>) -> sqlx::Result<OverviewData> {
    let (open_tickets, oldest_ticket): (i64, Option<DateTime<Utc>>) =
        sqlx::query_as("SELECT count(*), min(created_at) FROM tickets WHERE guild_id = $1 AND status IN ('waiting','open')").bind(guild).fetch_one(db).await?;
    let count_cases = |from: DateTime<Utc>, to: DateTime<Utc>| {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM cases WHERE guild_id = $1 AND removed_at IS NULL AND created_at >= $2 AND created_at < $3")
            .bind(guild)
            .bind(from)
            .bind(to)
            .fetch_one(db)
    };
    let cases_7d = count_cases(now - Duration::days(7), now).await?;
    let cases_prev_7d = count_cases(now - Duration::days(14), now - Duration::days(7)).await?;
    let today = now.date_naive();
    let automod_7d = sqlx::query_as("SELECT kind, sum(hits)::bigint FROM automod_hits WHERE guild_id = $1 AND day > $2 GROUP BY kind ORDER BY 2 DESC, kind")
        .bind(guild)
        .bind(today - Duration::days(7))
        .fetch_all(db)
        .await?;
    let (staff_available, staff_total): (i64, i64) =
        sqlx::query_as("SELECT count(*) FILTER (WHERE status = 'available'), count(*) FROM staff_status WHERE guild_id = $1").bind(guild).fetch_one(db).await?;
    let on_standby = sqlx::query_scalar("SELECT count(*) FROM standby_sessions WHERE guild_id = $1 AND ended_at IS NULL").bind(guild).fetch_one(db).await?;
    let first = today - Duration::days(13);
    let per_day: Vec<(NaiveDate, i64)> = sqlx::query_as(
        "SELECT (created_at AT TIME ZONE 'UTC')::date AS d, count(*) FROM cases WHERE guild_id = $1 AND removed_at IS NULL AND created_at >= $2 GROUP BY d",
    )
    .bind(guild)
    .bind(first.and_hms_opt(0, 0, 0).expect("midnight").and_utc())
    .fetch_all(db)
    .await?;
    let cases_per_day = (0..14).map(|i| first + Duration::days(i)).map(|d| (d, per_day.iter().find(|(x, _)| *x == d).map_or(0, |(_, n)| *n))).collect();
    Ok(OverviewData { open_tickets, oldest_ticket, cases_7d, cases_prev_7d, automod_7d, staff_available, staff_total, on_standby, cases_per_day })
}
