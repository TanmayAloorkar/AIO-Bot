use aio_bot::changes::{list, ChangeBy, ChangeFilter, Source};
use aio_bot::engage::giveaways::store::*;
use chrono::{Duration, Utc};
use sqlx::PgPool;

fn by() -> ChangeBy {
    ChangeBy { user: 5, source: Source::Slash }
}

fn new(guild: i64, start_in_secs: i64, dur: i64) -> NewGiveaway<'static> {
    NewGiveaway { guild, channel: 7, prize: "Nitro", winners: 2, host: 5, start_at: Utc::now() + Duration::seconds(start_in_secs), duration_secs: dur, req_role: None, req_level: 0, req_points: 0, req_days: 0 }
}

#[sqlx::test(migrations = "./migrations")]
async fn settings_logged_and_creation_limited(pool: PgPool) {
    let mut s = settings(&pool, 1).await.unwrap();
    assert!(s.dm_winners && s.manager_role.is_none());
    s.manager_role = Some(9);
    save_settings(&pool, &s, &by()).await.unwrap();
    assert!(list(&pool, 1, &ChangeFilter::default(), None, 50).await.unwrap().iter().any(|r| r.area == "Giveaways" && r.key == "manager_role"));
    for _ in 0..MAX_ACTIVE {
        assert!(create(&pool, &new(1, -1, 60), &by()).await.unwrap().is_some());
    }
    assert!(create(&pool, &new(1, -1, 60), &by()).await.unwrap().is_none(), "limit");
    assert!(create(&pool, &new(2, -1, 60), &by()).await.unwrap().is_some(), "another server");
}

#[sqlx::test(migrations = "./migrations")]
async fn start_and_end_happen_once(pool: PgPool) {
    let id = create(&pool, &new(1, -1, 3600), &by()).await.unwrap().unwrap();
    let later = create(&pool, &new(1, 3600, 60), &by()).await.unwrap().unwrap();
    assert_eq!(due_to_start(&pool, 1).await.unwrap().iter().map(|g| g.id).collect::<Vec<_>>(), vec![id]);
    let (a, b) = tokio::join!(claim_start(&pool, id), claim_start(&pool, id));
    assert_eq!([a.unwrap(), b.unwrap()].iter().filter(|x| **x).count(), 1, "posted once");
    assert!(!claim_start(&pool, later).await.unwrap(), "not yet time");
    let g = get(&pool, id).await.unwrap().unwrap();
    assert_eq!(g.status, "running");
    assert!(g.ends_at > Utc::now() + Duration::seconds(3500), "the end runs from the start");
    assert!(due_to_end(&pool, 1).await.unwrap().is_empty());
    // end races: tick and a manual end
    sqlx::query("UPDATE giveaways SET ends_at = now() - interval '1 second' WHERE id = $1").bind(id).execute(&pool).await.unwrap();
    assert_eq!(due_to_end(&pool, 1).await.unwrap().len(), 1);
    let (a, b) = tokio::join!(claim_end(&pool, id), claim_end(&pool, id));
    assert_eq!([a.unwrap(), b.unwrap()].iter().filter(|x| **x).count(), 1, "ended once");
    assert!(!cancel(&pool, 1, id, &by()).await.unwrap(), "can't cancel an ended one");
    assert!(cancel(&pool, 1, later, &by()).await.unwrap() && !cancel(&pool, 1, later, &by()).await.unwrap());
    assert_eq!(recent(&pool, 1, 10).await.unwrap().len(), 2);
    assert!(active(&pool, 1).await.unwrap().is_empty());
}

#[sqlx::test(migrations = "./migrations")]
async fn entries_and_winners(pool: PgPool) {
    let id = create(&pool, &new(1, -1, 3600), &by()).await.unwrap().unwrap();
    assert_eq!(enter(&pool, id, 10).await.unwrap(), Entered::Closed, "not started");
    claim_start(&pool, id).await.unwrap();
    let (a, b) = tokio::join!(enter(&pool, id, 10), enter(&pool, id, 10));
    let r = [a.unwrap(), b.unwrap()];
    assert_eq!(r.iter().filter(|x| **x == Entered::Added).count(), 1, "one entry per member");
    assert!(has_entered(&pool, id, 10).await.unwrap());
    for u in 11..15 {
        assert_eq!(enter(&pool, id, u).await.unwrap(), Entered::Added);
    }
    assert_eq!(entry_count(&pool, id).await.unwrap(), 5);
    assert!(leave(&pool, id, 14).await.unwrap() && !leave(&pool, id, 14).await.unwrap());
    assert_eq!(entrants(&pool, id).await.unwrap().len(), 4);

    let w = pick_random(&pool, &entrants(&pool, id).await.unwrap(), &[], 2).await.unwrap();
    assert_eq!(w.len(), 2);
    assert_ne!(w[0], w[1]);
    save_winners(&pool, id, &w).await.unwrap();
    assert_eq!(winners(&pool, id).await.unwrap().len(), 2);
    let again = pick_random(&pool, &entrants(&pool, id).await.unwrap(), &w, 5).await.unwrap();
    assert_eq!(again.len(), 2, "a reroll draws only from members who haven't won");
    assert!(again.iter().all(|u| !w.contains(u)));
    assert!(pick_random(&pool, &[], &[], 3).await.unwrap().is_empty());
    assert_eq!(pick_random(&pool, &[1, 1, 2], &[], 5).await.unwrap().len(), 2, "duplicates never count twice");

    // a failed draw puts the giveaway back so the next tick retries; one that has winners is never reopened
    save_winners(&pool, id, &[w[0], w[0]]).await.unwrap();
    assert_eq!(winners(&pool, id).await.unwrap().len(), 2, "earlier winners kept, duplicates ignored");
    claim_end(&pool, id).await.unwrap();
    assert!(!reopen(&pool, id).await.unwrap(), "has winners");
    let other = create(&pool, &new(1, -1, 3600), &by()).await.unwrap().unwrap();
    claim_start(&pool, other).await.unwrap();
    claim_end(&pool, other).await.unwrap();
    assert!(reopen(&pool, other).await.unwrap() && !reopen(&pool, other).await.unwrap());
    assert_eq!(get(&pool, other).await.unwrap().unwrap().status, "running");
    assert_eq!(enter(&pool, id, 99).await.unwrap(), Entered::Closed);
    assert!(!leave(&pool, id, 10).await.unwrap(), "no leaving after it ended");
    sqlx::query("UPDATE giveaways SET ends_at = now() - interval '40 days' WHERE id = $1").bind(id).execute(&pool).await.unwrap();
    assert_eq!(prune(&pool, 30).await.unwrap(), 1);
    assert!(entrants(&pool, id).await.unwrap().is_empty(), "entries go with the giveaway");
}
