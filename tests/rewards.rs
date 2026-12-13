use aio_bot::changes::{list, ChangeBy, ChangeFilter, Source};
use aio_bot::engage::rewards::store::*;
use chrono::{Duration, Utc};
use sqlx::PgPool;

fn by() -> ChangeBy {
    ChangeBy { user: 5, source: Source::Slash }
}

#[sqlx::test(migrations = "./migrations")]
async fn settings_logged_and_xp_levels_claim_once(pool: PgPool) {
    let mut s = settings(&pool, 1).await.unwrap();
    assert!(!s.xp_enabled && s.xp_min == 15 && s.xp_max == 25 && s.xp_cooldown == 60 && s.levelup_text.contains("{level}"));
    s.xp_enabled = true;
    s.ignored_channels = vec![3, 4];
    save_settings(&pool, &s, &by()).await.unwrap();
    assert!(list(&pool, 1, &ChangeFilter::default(), None, 50).await.unwrap().iter().any(|r| r.area == "Rewards" && r.key == "xp_enabled"));

    assert_eq!(award_xp(&pool, 1, 9, 20).await.unwrap(), (20, 0));
    assert_eq!(award_xp(&pool, 1, 9, 100).await.unwrap(), (120, 0));
    let p1 = pool.clone();
    let p2 = pool.clone();
    let (a, b) = tokio::join!(claim_level(&p1, 1, 9, 1), claim_level(&p2, 1, 9, 1));
    assert_eq!([a.unwrap(), b.unwrap()].iter().filter(|x| **x).count(), 1, "one announcement per level");
    assert!(!claim_level(&pool, 1, 9, 1).await.unwrap() && claim_level(&pool, 1, 9, 2).await.unwrap());
    let st = stats(&pool, 1, 9).await.unwrap().unwrap();
    assert_eq!((st.xp, st.level, st.messages, st.period_xp), (120, 2, 2, 120));
    award_xp(&pool, 1, 10, 500).await.unwrap();
    assert_eq!(xp_rank(&pool, 1, 120).await.unwrap(), 2);
    assert_eq!(top(&pool, 1, Board::Xp, 10).await.unwrap(), vec![(10, 500), (9, 120)]);
    assert!(reset_xp(&pool, 1, 9).await.unwrap());
    assert_eq!(stats(&pool, 1, 9).await.unwrap().unwrap().xp, 0);
    set_profile(&pool, 1, 9, "hi", Some(0x112233)).await.unwrap();
    let st = stats(&pool, 1, 9).await.unwrap().unwrap();
    assert_eq!((st.bio.as_str(), st.colour), ("hi", Some(0x112233)));
}

#[sqlx::test(migrations = "./migrations")]
async fn milestone_roles_limit_and_log(pool: PgPool) {
    assert!(set_level_role(&pool, 1, 5, 50, &by(), 2).await.unwrap());
    assert!(set_level_role(&pool, 1, 10, 100, &by(), 2).await.unwrap());
    assert!(!set_level_role(&pool, 1, 20, 200, &by(), 2).await.unwrap(), "limit");
    assert!(set_level_role(&pool, 1, 5, 51, &by(), 2).await.unwrap(), "changing a level's role isn't a new milestone");
    assert_eq!(level_roles(&pool, 1).await.unwrap(), vec![(5, 51), (10, 100)]);
    assert!(remove_level_role(&pool, 1, 10, &by()).await.unwrap() && !remove_level_role(&pool, 1, 10, &by()).await.unwrap());
    assert!(list(&pool, 1, &ChangeFilter::default(), None, 50).await.unwrap().iter().any(|r| r.key == "milestone"));
}

#[sqlx::test(migrations = "./migrations")]
async fn points_never_go_negative_and_are_logged(pool: PgPool) {
    assert_eq!(adjust_points(&pool, 1, 9, 100, "event", 5).await.unwrap(), Ok(100));
    assert_eq!(adjust_points(&pool, 1, 9, -30, "oops", 5).await.unwrap(), Ok(70));
    assert_eq!(adjust_points(&pool, 1, 9, -71, "too much", 5).await.unwrap(), Err(PointsError::Insufficient));
    assert_eq!(points_of(&pool, 1, 9).await.unwrap(), 70);
    assert_eq!(set_points(&pool, 1, 9, 500, "reset", 5).await.unwrap(), 500);
    let log = points_log(&pool, 1, 9, 10).await.unwrap();
    assert_eq!(log.iter().map(|e| e.delta).collect::<Vec<_>>(), vec![430, -30, 100]);
    assert_eq!(top(&pool, 1, Board::Points, 5).await.unwrap(), vec![(9, 500)]);
    let (p1, p2) = (pool.clone(), pool.clone());
    let (a, b) = tokio::join!(adjust_points(&p1, 1, 9, -300, "a", 5), adjust_points(&p2, 1, 9, -300, "b", 5));
    assert_eq!([a.unwrap().is_ok(), b.unwrap().is_ok()].iter().filter(|x| **x).count(), 1, "two quick takes can't overdraw");
}

#[sqlx::test(migrations = "./migrations")]
async fn reputation_cooldown_is_atomic(pool: PgPool) {
    assert_eq!(give_rep(&pool, 1, 1, 2, 24).await.unwrap(), Rep::Given(1));
    assert!(matches!(give_rep(&pool, 1, 1, 3, 24).await.unwrap(), Rep::Wait(s) if s > 86_000 && s <= 86_400));
    assert_eq!(give_rep(&pool, 1, 3, 2, 24).await.unwrap(), Rep::Given(2), "another giver");
    let (p1, p2) = (pool.clone(), pool.clone());
    let (a, b) = tokio::join!(give_rep(&p1, 1, 7, 2, 24), give_rep(&p2, 1, 7, 2, 24));
    assert_eq!([a.unwrap(), b.unwrap()].iter().filter(|r| matches!(r, Rep::Given(_))).count(), 1, "double press gives once");
    assert_eq!(rep_of(&pool, 1, 2).await.unwrap(), 3);
    assert_eq!(top(&pool, 1, Board::Rep, 5).await.unwrap(), vec![(2, 3)]);
    assert!(matches!(give_rep(&pool, 1, 1, 2, 0).await.unwrap(), Rep::Given(_)), "no cooldown when 0 hours");
}

#[sqlx::test(migrations = "./migrations")]
async fn badges_events_and_spotlight(pool: PgPool) {
    let id = create_badge(&pool, 1, "Helper", "🤝", &by(), 2).await.unwrap().unwrap();
    assert_eq!(create_badge(&pool, 1, "helper", "x", &by(), 2).await.unwrap(), None, "names are unique ignoring case");
    create_badge(&pool, 1, "Artist", "🎨", &by(), 2).await.unwrap().unwrap();
    assert_eq!(create_badge(&pool, 1, "Third", "x", &by(), 2).await.unwrap(), None, "limit");
    assert!(give_badge(&pool, 1, 9, id).await.unwrap() && !give_badge(&pool, 1, 9, id).await.unwrap());
    assert_eq!(badges_of(&pool, 1, 9).await.unwrap().len(), 1);
    assert!(take_badge(&pool, 1, 9, id).await.unwrap());
    give_badge(&pool, 1, 9, id).await.unwrap();
    assert!(delete_badge(&pool, 1, "HELPER", &by()).await.unwrap());
    assert!(badges_of(&pool, 1, 9).await.unwrap().is_empty(), "deleting a badge removes it from members");

    let e = create_event(&pool, 1, "Movie night", 50, 10, 77, None, Utc::now() + Duration::hours(2)).await.unwrap();
    let (p1, p2) = (pool.clone(), pool.clone());
    let (a, b) = tokio::join!(check_in(&p1, e, 9), check_in(&p2, e, 9));
    assert_eq!([a.unwrap(), b.unwrap()].iter().filter(|x| **x).count(), 1, "double press counts once");
    assert!(check_in(&pool, e, 10).await.unwrap());
    assert_eq!(checkin_count(&pool, e).await.unwrap(), 2);
    assert!(end_event(&pool, 1, e).await.unwrap() && !end_event(&pool, 1, e).await.unwrap());
    assert!(!check_in(&pool, e, 11).await.unwrap(), "ended events take no check-ins");
    let past = create_event(&pool, 1, "Old", 5, 0, 77, None, Utc::now() - Duration::minutes(1)).await.unwrap();
    assert!(!check_in(&pool, past, 9).await.unwrap(), "lapsed events take no check-ins");
    assert_eq!(lapsed_events(&pool, 1).await.unwrap().iter().map(|e| e.id).collect::<Vec<_>>(), vec![past]);

    award_xp(&pool, 1, 20, 300).await.unwrap();
    award_xp(&pool, 1, 21, 900).await.unwrap();
    assert_eq!(pick_spotlight(&pool, 1, "xp", None).await.unwrap(), Some((21, 900)));
    assert_eq!(pick_spotlight(&pool, 1, "xp", Some(21)).await.unwrap(), Some((20, 300)), "never the last winner twice");
    settings(&pool, 1).await.unwrap();
    assert!(claim_spotlight(&pool, 1, "2026-12-14").await.unwrap() && !claim_spotlight(&pool, 1, "2026-12-14").await.unwrap());
    finish_period(&pool, 1, Some(21)).await.unwrap();
    assert_eq!(spotlight_state(&pool, 1).await.unwrap(), ("2026-12-14".to_string(), Some(21)));
    assert_eq!(pick_spotlight(&pool, 1, "xp", None).await.unwrap(), None, "a fresh period starts empty");
    adjust_points(&pool, 1, 30, 40, "x", 5).await.unwrap().unwrap();
    assert_eq!(pick_spotlight(&pool, 1, "points", None).await.unwrap(), Some((30, 40)));
}
