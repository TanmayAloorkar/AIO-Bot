use aio_bot::changes::{list, ChangeBy, ChangeFilter, Source};
use aio_bot::gamealerts::store::*;
use chrono::{Duration, Utc};
use sqlx::PgPool;

fn by() -> ChangeBy {
    ChangeBy { user: 5, source: Source::Slash }
}

#[sqlx::test(migrations = "./migrations")]
async fn settings_are_logged_and_changing_what_is_watched_starts_over(pool: PgPool) {
    let mut s = settings(&pool, 1).await.unwrap();
    assert!(!s.enabled && !s.primed && s.kinds == "game" && s.platforms.is_empty());
    s.enabled = true;
    s.channel = Some(10);
    save_settings(&pool, &s, &by()).await.unwrap();
    finish(&pool, 1, true, None, Utc::now() + Duration::minutes(30)).await.unwrap();
    assert!(settings(&pool, 1).await.unwrap().primed);
    let mut s = settings(&pool, 1).await.unwrap();
    s.platforms = "steam".into();
    save_settings(&pool, &s, &by()).await.unwrap();
    assert!(settings(&pool, 1).await.unwrap().primed, "a platform filter doesn't need a new first check");
    s.kinds = "game, loot".into();
    save_settings(&pool, &s, &by()).await.unwrap();
    let after = settings(&pool, 1).await.unwrap();
    assert!(!after.primed && after.next_check <= Utc::now(), "a new kind gets a fresh first check, at once");
    assert!(list(&pool, 1, &ChangeFilter::default(), None, 50).await.unwrap().iter().any(|r| r.area == "Game alerts" && r.key == "kinds"));
}

#[sqlx::test(migrations = "./migrations")]
async fn due_and_seen(pool: PgPool) {
    assert!(due(&pool, Utc::now()).await.unwrap().is_empty(), "off by default");
    let mut s = settings(&pool, 1).await.unwrap();
    s.enabled = true;
    s.channel = Some(10);
    save_settings(&pool, &s, &by()).await.unwrap();
    assert_eq!(due(&pool, Utc::now()).await.unwrap().len(), 1);
    finish(&pool, 1, true, Some("boom"), Utc::now() + Duration::minutes(30)).await.unwrap();
    assert!(due(&pool, Utc::now()).await.unwrap().is_empty());
    assert_eq!(settings(&pool, 1).await.unwrap().last_error.as_deref(), Some("boom"));
    assert_eq!(unseen(&pool, 1, &[3, 2, 1]).await.unwrap(), vec![3, 2, 1]);
    mark_seen(&pool, 1, &[2, 2, 5]).await.unwrap();
    assert_eq!(unseen(&pool, 1, &[3, 2, 1]).await.unwrap(), vec![3, 1]);
    assert_eq!(unseen(&pool, 2, &[2]).await.unwrap(), vec![2], "servers are separate");
    prune(&pool).await.unwrap();
}
