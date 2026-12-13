use aio_bot::changes::{list, ChangeBy, ChangeFilter, Source};
use aio_bot::engage::community::store::*;
use sqlx::PgPool;

fn by() -> ChangeBy {
    ChangeBy { user: 5, source: Source::Slash }
}

#[sqlx::test(migrations = "./migrations")]
async fn settings_are_logged(pool: PgPool) {
    let mut s = settings(&pool, 1).await.unwrap();
    assert!(!s.qotd_enabled && s.star_threshold == 3 && s.intro_prompts.lines().count() == 3 && s.boost_text.contains("{user}"));
    s.qotd_enabled = true;
    s.qotd_channel = Some(10);
    s.announce_channels = vec![7, 8];
    save_settings(&pool, &s, &by()).await.unwrap();
    assert_eq!(settings(&pool, 1).await.unwrap(), s);
    let rows = list(&pool, 1, &ChangeFilter::default(), None, 50).await.unwrap();
    assert!(rows.iter().any(|r| r.area == "Engagement" && r.key == "qotd_enabled"));
}

#[sqlx::test(migrations = "./migrations")]
async fn markers_claim_once(pool: PgPool) {
    settings(&pool, 1).await.unwrap();
    assert!(claim_daily(&pool, 1, "2026-12-13").await.unwrap());
    assert!(!claim_daily(&pool, 1, "2026-12-13").await.unwrap(), "second claim of the same day loses");
    assert!(claim_daily(&pool, 1, "2026-12-14").await.unwrap());
    assert!(claim_weekly(&pool, 1, "2026-W50").await.unwrap() && !claim_weekly(&pool, 1, "2026-W50").await.unwrap());
}

#[sqlx::test(migrations = "./migrations")]
async fn questions_pick_without_repeat_then_reset(pool: PgPool) {
    for t in ["a", "b", "c"] {
        add_question(&pool, 1, "daily", t, &by(), 5).await.unwrap().unwrap();
    }
    add_question(&pool, 1, "weekly", "w", &by(), 5).await.unwrap().unwrap();
    assert_eq!(question_counts(&pool, 1, "daily").await.unwrap(), (3, 3));
    let mut seen = std::collections::HashSet::new();
    for _ in 0..3 {
        assert!(seen.insert(pick_question(&pool, 1, "daily").await.unwrap().unwrap().text));
    }
    assert_eq!(question_counts(&pool, 1, "daily").await.unwrap(), (3, 0));
    assert!(pick_question(&pool, 1, "daily").await.unwrap().is_some(), "the bank starts over");
    assert_eq!(question_counts(&pool, 1, "daily").await.unwrap(), (3, 2));
    assert!(pick_question(&pool, 2, "daily").await.unwrap().is_none(), "empty bank");
    assert_eq!(add_question(&pool, 1, "daily", "d", &by(), 3).await.unwrap(), None, "limit");
    let id = questions(&pool, 1, "weekly").await.unwrap()[0].id;
    assert!(!remove_question(&pool, 2, id, &by()).await.unwrap(), "other guild can't remove");
    assert!(remove_question(&pool, 1, id, &by()).await.unwrap());
    let rows = list(&pool, 1, &ChangeFilter::default(), None, 50).await.unwrap();
    assert!(rows.iter().any(|r| r.key == "question removed"));
}

#[sqlx::test(migrations = "./migrations")]
async fn intros_and_stars_and_mail(pool: PgPool) {
    save_intro(&pool, 1, 9, 100, 200).await.unwrap();
    save_intro(&pool, 1, 9, 100, 201).await.unwrap();
    assert_eq!(get_intro(&pool, 1, 9).await.unwrap().unwrap().message_id, 201, "one per member");
    assert!(delete_intro(&pool, 1, 9).await.unwrap().is_some() && delete_intro(&pool, 1, 9).await.unwrap().is_none());

    assert!(claim_star(&pool, 1, 500, 40, 9).await.unwrap());
    assert!(!claim_star(&pool, 1, 500, 40, 9).await.unwrap(), "only one claimer posts");
    set_star_message(&pool, 500, Some(600), 4).await.unwrap();
    let p = get_star(&pool, 500).await.unwrap().unwrap();
    assert_eq!((p.star_message_id, p.stars), (Some(600), 4));
    delete_star(&pool, 500).await.unwrap();
    assert!(get_star(&pool, 500).await.unwrap().is_none());

    assert_eq!(subscribe(&pool, 1, 1, 2).await.unwrap(), Subscribed::Added);
    assert_eq!(subscribe(&pool, 1, 1, 2).await.unwrap(), Subscribed::Already);
    assert_eq!(subscribe(&pool, 1, 2, 2).await.unwrap(), Subscribed::Added);
    assert_eq!(subscribe(&pool, 1, 3, 2).await.unwrap(), Subscribed::Full);
    assert_eq!(subscribers(&pool, 1).await.unwrap(), vec![1, 2]);
    assert!(unsubscribe(&pool, 1, 1).await.unwrap() && !unsubscribe(&pool, 1, 1).await.unwrap());
}
