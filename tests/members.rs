use aio_bot::changes::{list, ChangeBy, ChangeFilter, Source};
use aio_bot::utility::members::store::*;
use sqlx::PgPool;

fn by() -> ChangeBy {
    ChangeBy { user: 5, source: Source::Slash }
}

#[sqlx::test(migrations = "./migrations")]
async fn settings_default_and_roundtrip_logs_change(pool: PgPool) {
    let mut s = get(&pool, 1).await.unwrap();
    assert!(!s.welcome_enabled && s.welcome_channel.is_none() && !s.welcome_dm);
    assert!(s.welcome_text.contains("{mention}"));
    s.welcome_enabled = true;
    s.welcome_channel = Some(77);
    s.autoroles_humans = vec![3];
    save(&pool, &s, &by()).await.unwrap();
    assert_eq!(get(&pool, 1).await.unwrap(), s);
    let rows = list(&pool, 1, &ChangeFilter::default(), None, 50).await.unwrap();
    let keys: Vec<&str> = rows.iter().map(|r| r.key.as_str()).collect();
    assert!(keys.contains(&"welcome_channel") && keys.contains(&"autoroles_humans"), "{keys:?}");
    assert!(rows.iter().all(|r| r.area == "Members"));
}

#[sqlx::test(migrations = "./migrations")]
async fn counters_add_remove_logged(pool: PgPool) {
    let c = Counter { channel_id: 9, kind: "humans".into(), template: "Humans: {count}".into() };
    assert!(add_counter(&pool, 1, &c, &by()).await.unwrap());
    assert_eq!(counters(&pool, 1).await.unwrap(), vec![c.clone()]);
    assert!(remove_counter(&pool, 1, 9, &by()).await.unwrap());
    assert!(!remove_counter(&pool, 1, 9, &by()).await.unwrap());
    assert!(counters(&pool, 1).await.unwrap().is_empty());
    let rows = list(&pool, 1, &ChangeFilter::default(), None, 50).await.unwrap();
    assert_eq!(rows.len(), 2);
}

#[sqlx::test(migrations = "./migrations")]
async fn invite_counts_by_inviter(pool: PgPool) {
    for (user, inviter) in [(10, Some(1)), (11, Some(1)), (12, Some(2)), (13, None)] {
        aio_bot::protection::store::record_member_invite(&pool, 1, user, Some("abc"), inviter).await.unwrap();
    }
    assert_eq!(invited_by(&pool, 1, 1).await.unwrap(), vec![10, 11]);
    let top = top_inviters(&pool, 1, 10).await.unwrap();
    assert_eq!(top, vec![(1, vec![10, 11]), (2, vec![12])]);
}
