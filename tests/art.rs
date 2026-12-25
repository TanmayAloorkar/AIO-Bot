use aio_bot::art::store::*;
use aio_bot::changes::{list, ChangeBy, ChangeFilter, Source};
use chrono::{Duration, Utc};
use sqlx::PgPool;

#[sqlx::test(migrations = "./migrations")]
async fn settings_are_logged_and_a_week_is_claimed_once(pool: PgPool) {
    let mut s = settings(&pool, 1).await.unwrap();
    assert!(!s.enabled && s.day == 6 && s.hour == 18 && s.emoji == "⭐");
    s.art_channel = Some(10);
    save_settings(&pool, &s, &ChangeBy { user: 5, source: Source::Slash }).await.unwrap();
    assert!(list(&pool, 1, &ChangeFilter::default(), None, 50).await.unwrap().iter().any(|r| r.area == "Art" && r.key == "art_channel"));
    assert!(claim_week(&pool, 1, "2026-W52").await.unwrap());
    assert!(!claim_week(&pool, 1, "2026-W52").await.unwrap(), "once per week");
    assert!(claim_week(&pool, 1, "2026-W53").await.unwrap());
}

#[sqlx::test(migrations = "./migrations")]
async fn a_winning_post_is_not_entered_again(pool: PgPool) {
    add_entry(&pool, 1, 9, 100, 7).await.unwrap();
    add_entry(&pool, 1, 9, 100, 7).await.unwrap();
    add_entry(&pool, 1, 9, 101, 8).await.unwrap();
    add_entry(&pool, 2, 9, 102, 8).await.unwrap();
    let week = Utc::now() - Duration::days(7);
    assert_eq!(candidates(&pool, 1, week).await.unwrap().len(), 2);
    assert!(add_winner(&pool, 1, 7, 9, 100, 3).await.unwrap());
    assert!(!add_winner(&pool, 1, 7, 9, 100, 3).await.unwrap(), "a post wins once");
    assert_eq!(candidates(&pool, 1, week).await.unwrap(), vec![(9, 101, 8)]);
    assert_eq!(winners(&pool, 1, 5).await.unwrap(), vec![(7, 9, 100, 3)]);
    drop_winner(&pool, 1, 100).await.unwrap();
    assert_eq!(candidates(&pool, 1, week).await.unwrap().len(), 2, "a failed post can be picked again");
    assert!(candidates(&pool, 1, Utc::now() + Duration::minutes(1)).await.unwrap().is_empty(), "old entries don't count");
    prune(&pool).await.unwrap();
}
