use aio_bot::changes::{list, ChangeBy, ChangeFilter, Source};
use aio_bot::fun::store::*;
use chrono::{Duration, Utc};
use sqlx::PgPool;

fn by() -> ChangeBy {
    ChangeBy { user: 5, source: Source::Slash }
}

#[sqlx::test(migrations = "./migrations")]
async fn settings_are_logged(pool: PgPool) {
    let mut s = settings(&pool, 1).await.unwrap();
    assert!(!s.counting_enabled && s.counting_every == 100 && !s.counting_double && s.trivia_secs == 20 && s.trivia_channel.is_none());
    s.counting_enabled = true;
    s.counting_channel = Some(10);
    s.trivia_secs = 30;
    save_settings(&pool, &s, &by()).await.unwrap();
    assert_eq!(settings(&pool, 1).await.unwrap(), s);
    let rows = list(&pool, 1, &ChangeFilter::default(), None, 50).await.unwrap();
    assert!(rows.iter().any(|r| r.area == "Fun" && r.key == "counting_enabled"));
}

#[sqlx::test(migrations = "./migrations")]
async fn counting_follows_the_rules(pool: PgPool) {
    assert_eq!(count_step(&pool, 1, 1, 7, false).await.unwrap(), Step::Counted { n: 1, record: true });
    assert_eq!(count_step(&pool, 1, 2, 7, false).await.unwrap(), Step::Twice, "same member twice");
    assert_eq!(count_step(&pool, 1, 2, 8, false).await.unwrap(), Step::Counted { n: 2, record: true });
    assert_eq!(count_step(&pool, 1, 3, 8, true).await.unwrap(), Step::Counted { n: 3, record: true }, "allowed when the setting says so");
    assert_eq!(count_step(&pool, 1, 9, 7, false).await.unwrap(), Step::Ruined { expected: 4, run: 3 });
    let c = counting(&pool, 1).await.unwrap();
    assert_eq!((c.current, c.last_user, c.best), (0, None, 3), "starts over, best kept");
    assert_eq!(count_step(&pool, 1, 1, 7, false).await.unwrap(), Step::Counted { n: 1, record: false });
    let top = counting_top(&pool, 1, 10).await.unwrap();
    assert_eq!(top, vec![(7, 2, 1), (8, 2, 0)], "tied counts sort by member");
    reset_counting(&pool, 1).await.unwrap();
    assert_eq!(counting(&pool, 1).await.unwrap().current, 0);
    assert_eq!(count_step(&pool, 2, 1, 7, false).await.unwrap(), Step::Counted { n: 1, record: true }, "each server counts on its own");
}

#[sqlx::test(migrations = "./migrations")]
async fn two_members_posting_at_once_count_only_once(pool: PgPool) {
    let (a, b) = tokio::join!(count_step(&pool, 1, 1, 7, false), count_step(&pool, 1, 1, 8, false));
    let counted = [a.unwrap(), b.unwrap()].iter().filter(|s| matches!(s, Step::Counted { .. })).count();
    assert_eq!(counted, 1, "only one of two identical numbers is right");
}

#[sqlx::test(migrations = "./migrations")]
async fn trivia_runs_once_per_channel_and_scores(pool: PgPool) {
    let opts: Vec<String> = ["a", "b", "c", "d"].iter().map(|s| s.to_string()).collect();
    let g = NewGame { guild_id: 1, channel_id: 9, category: "Art", difficulty: "hard", question: "Q?", options: &opts, correct_idx: 2, ends_at: Utc::now() + Duration::seconds(20) };
    let id = start_game(&pool, &g).await.unwrap().unwrap();
    assert!(start_game(&pool, &g).await.unwrap().is_none(), "one open question per channel");
    assert_eq!(open_game(&pool, 9).await.unwrap(), Some(id));
    assert!(answer(&pool, id, 7, 2).await.unwrap());
    assert!(!answer(&pool, id, 7, 1).await.unwrap(), "one answer each");
    assert!(answer(&pool, id, 8, 0).await.unwrap());
    assert!(due_games(&pool, Utc::now()).await.unwrap().is_empty());
    assert_eq!(due_games(&pool, Utc::now() + Duration::seconds(30)).await.unwrap().len(), 1);
    assert!(claim_resolve(&pool, id).await.unwrap() && !claim_resolve(&pool, id).await.unwrap(), "closed once");
    assert!(!answer(&pool, id, 9, 1).await.unwrap(), "no answers after it closes");
    let given = answers(&pool, id).await.unwrap();
    assert_eq!(given, vec![(7, 2), (8, 0)]);
    for (u, c) in given {
        score(&pool, 1, u, c == 2, 3).await.unwrap();
    }
    score(&pool, 1, 7, false, 3).await.unwrap();
    let top = trivia_top(&pool, 1, 10).await.unwrap();
    assert_eq!(top, vec![(7, 3, 1, 2), (8, 0, 0, 1)]);
    assert!(open_game(&pool, 9).await.unwrap().is_none());
    assert!(start_game(&pool, &g).await.unwrap().is_some(), "a new question can start after the last closed");
    prune_games(&pool).await.unwrap();
}

#[sqlx::test(migrations = "./migrations")]
async fn an_unposted_question_is_dropped(pool: PgPool) {
    let opts: Vec<String> = ["a", "b"].iter().map(|s| s.to_string()).collect();
    let g = NewGame { guild_id: 1, channel_id: 9, category: "Art", difficulty: "easy", question: "Q?", options: &opts, correct_idx: 0, ends_at: Utc::now() + Duration::seconds(20) };
    let id = start_game(&pool, &g).await.unwrap().unwrap();
    drop_game(&pool, id).await.unwrap();
    assert!(game(&pool, id).await.unwrap().is_none() && start_game(&pool, &g).await.unwrap().is_some());
}
