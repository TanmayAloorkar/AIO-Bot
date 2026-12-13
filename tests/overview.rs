use aio_bot::overview::overview_data;
use chrono::{Duration, Utc};
use sqlx::PgPool;

async fn case(pool: &PgPool, n: i32, days_ago: i64) {
    sqlx::query("INSERT INTO cases (guild_id, case_number, kind, target_id, actor, moderator_id, created_at) VALUES (1, $1, 'warn', 9, 'moderator', 5, now() - make_interval(days => $2::int))")
        .bind(n)
        .bind(days_ago as i32)
        .execute(pool)
        .await
        .unwrap();
}

#[sqlx::test(migrations = "./migrations")]
async fn cases_per_day_has_14_days_with_zeros(pool: PgPool) {
    case(&pool, 1, 3).await;
    case(&pool, 2, 9).await;
    case(&pool, 3, 30).await;
    let o = overview_data(&pool, 1, Utc::now()).await.unwrap();
    assert_eq!(o.cases_per_day.len(), 14);
    assert_eq!(o.cases_per_day.iter().filter(|(_, n)| *n > 0).count(), 2);
    assert_eq!(o.cases_per_day.last().unwrap().0, Utc::now().date_naive());
    assert_eq!((o.cases_7d, o.cases_prev_7d), (1, 1));
}

#[sqlx::test(migrations = "./migrations")]
async fn tickets_hits_and_staff(pool: PgPool) {
    for (n, status, age) in [(1, "waiting", 2), (2, "open", 1), (3, "closed", 5)] {
        sqlx::query("INSERT INTO tickets (guild_id, number, member_id, kind, status, created_at) VALUES (1, $1, $1, 'ticket', $2, now() - make_interval(hours => $3::int))")
            .bind(n)
            .bind(status)
            .bind(age)
            .execute(&pool)
            .await
            .unwrap();
    }
    sqlx::query("INSERT INTO automod_hits (guild_id, day, kind, hits) VALUES (1, CURRENT_DATE, 'links', 4), (1, CURRENT_DATE - 30, 'links', 9)").execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO staff_status (guild_id, user_id, status) VALUES (1, 1, 'available'), (1, 2, 'busy')").execute(&pool).await.unwrap();
    let o = overview_data(&pool, 1, Utc::now()).await.unwrap();
    assert_eq!(o.open_tickets, 2);
    assert!(o.oldest_ticket.unwrap() < Utc::now() - Duration::minutes(110));
    assert_eq!(o.automod_7d, vec![("links".to_string(), 4)]);
    assert_eq!((o.staff_available, o.staff_total, o.on_standby), (1, 2, 0));
}
