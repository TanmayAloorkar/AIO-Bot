use aio_bot::changes::{list, ChangeBy, ChangeFilter, Source};
use aio_bot::utility::schedule::store::*;
use chrono::{Duration, Utc};
use sqlx::PgPool;

fn by() -> ChangeBy {
    ChangeBy { user: 5, source: Source::Slash }
}

fn auto(name: &str, due: chrono::DateTime<Utc>) -> AutoMessage {
    AutoMessage {
        id: 0, guild_id: 1, name: name.into(), channel_id: 9, text: "hi".into(), embed: false, title: String::new(), every_mins: Some(60), daily_at: None,
        delete_previous: false, quiet: true, enabled: true, next_run: due, last_message_id: None,
    }
}

fn poll() -> Poll {
    Poll { id: 0, guild_id: 1, channel_id: 9, message_id: None, question: "Day?".into(), options: vec!["Fri".into(), "Sat".into()], kind: "single".into(), anonymous: false, ends_at: None, ended: false, created_by: 5 }
}

#[sqlx::test(migrations = "./migrations")]
async fn settings_roundtrip_logged(pool: PgPool) {
    let mut s = settings(&pool, 1).await.unwrap();
    assert!((s.utc_offset_mins, s.quiet_enabled, s.birthday_hour) == (0, false, 9) && s.birthday_text.contains("{mention}"));
    s.utc_offset_mins = 330;
    s.quiet_enabled = true;
    s.birthday_channel = Some(7);
    save_settings(&pool, &s, &by()).await.unwrap();
    assert_eq!(settings(&pool, 1).await.unwrap(), s);
    let rows = list(&pool, 1, &ChangeFilter::default(), None, 50).await.unwrap();
    let keys: Vec<&str> = rows.iter().map(|r| r.key.as_str()).collect();
    assert!(keys.contains(&"utc_offset_mins") && keys.contains(&"birthday_channel") && rows.iter().all(|r| r.area == "Scheduling"), "{keys:?}");
}

#[sqlx::test(migrations = "./migrations")]
async fn auto_messages_claim_once(pool: PgPool) {
    let now = Utc::now();
    let id = save_auto(&pool, &auto("a", now - Duration::minutes(1)), &by()).await.unwrap();
    save_auto(&pool, &auto("later", now + Duration::hours(1)), &by()).await.unwrap();
    save_auto(&pool, &auto("held", now - Duration::minutes(2)), &by()).await.unwrap();
    let got = claim_due_autos(&pool, now, |a| (a.name != "held").then_some(now + Duration::hours(1))).await.unwrap();
    assert_eq!(got.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["a"]);
    assert!(claim_due_autos(&pool, now, |a| (a.name != "held").then_some(now + Duration::hours(1))).await.unwrap().is_empty(), "second tick finds nothing new");
    let held = claim_due_autos(&pool, now, |_| Some(now + Duration::hours(2))).await.unwrap();
    assert_eq!(held.len(), 1, "a held message stays due");
    set_auto_last_message(&pool, id, Some(77)).await.unwrap();
    assert_eq!(get_auto(&pool, 1, id).await.unwrap().unwrap().last_message_id, Some(77));
    assert!(auto_by_name(&pool, 1, "a").await.unwrap().is_some());
    assert!(delete_auto(&pool, 1, id, &by()).await.unwrap().is_some() && delete_auto(&pool, 1, id, &by()).await.unwrap().is_none());
    let mut ghost = auto("ghost", now);
    ghost.id = 9_999;
    assert!(save_auto(&pool, &ghost, &by()).await.is_err(), "unknown id is not an insert");
    let rows = list(&pool, 1, &ChangeFilter::default(), None, 50).await.unwrap();
    assert!(rows.iter().any(|r| r.area == "Auto messages"));
}

#[sqlx::test(migrations = "./migrations")]
async fn reminders_due_and_cancel(pool: PgPool) {
    let now = Utc::now();
    let a = add_reminder(&pool, 1, 5, 9, "past", now - Duration::minutes(1)).await.unwrap();
    add_reminder(&pool, 1, 5, 9, "future", now + Duration::hours(1)).await.unwrap();
    let c = add_reminder(&pool, 1, 6, 9, "other", now - Duration::minutes(1)).await.unwrap();
    assert_eq!(reminders_of(&pool, 1, 5).await.unwrap().len(), 2);
    assert!(!cancel_reminder(&pool, 1, 5, c).await.unwrap(), "can't cancel someone else's");
    assert!(cancel_reminder(&pool, 1, 6, c).await.unwrap());
    let due = claim_due_reminders(&pool, now).await.unwrap();
    assert_eq!(due.iter().map(|r| r.id).collect::<Vec<_>>(), [a]);
    assert!(claim_due_reminders(&pool, now).await.unwrap().is_empty(), "claimed once");
    assert_eq!(reminders_of(&pool, 1, 5).await.unwrap().len(), 1);
}

#[sqlx::test(migrations = "./migrations")]
async fn birthdays_set_today(pool: PgPool) {
    set_birthday(&pool, 1, 5, 3, 14).await.unwrap();
    mark_announced(&pool, 1, 5, 2026).await.unwrap();
    assert_eq!(get_birthday(&pool, 1, 5).await.unwrap().unwrap().announced_year, Some(2026));
    set_birthday(&pool, 1, 5, 3, 15).await.unwrap();
    let b = get_birthday(&pool, 1, 5).await.unwrap().unwrap();
    assert_eq!((b.month, b.day, b.announced_year), (3, 15, Some(2026)), "setting it again never re-arms this year's announcement");
    set_role_given(&pool, 1, 5, Some(chrono::NaiveDate::from_ymd_opt(2026, 3, 15).unwrap())).await.unwrap();
    assert!(get_birthday(&pool, 1, 5).await.unwrap().unwrap().role_given_on.is_some());
    set_birthday(&pool, 1, 6, 1, 2).await.unwrap();
    assert_eq!(birthdays(&pool, 1).await.unwrap().iter().map(|b| b.user_id).collect::<Vec<_>>(), [6, 5]);
    assert!(remove_birthday(&pool, 1, 5).await.unwrap() && !remove_birthday(&pool, 1, 5).await.unwrap());
}

#[sqlx::test(migrations = "./migrations")]
async fn polls_votes_and_close(pool: PgPool) {
    let id = create_poll(&pool, &poll(), &by()).await.unwrap();
    assert!(set_vote(&pool, id, 5, &[1]).await.unwrap());
    assert!(set_vote(&pool, id, 5, &[0]).await.unwrap(), "changing a vote replaces it");
    assert!(set_vote(&pool, id, 6, &[1, 0]).await.unwrap());
    assert_eq!(vote_of(&pool, id, 6).await.unwrap(), vec![1, 0]);
    assert_eq!(all_votes(&pool, id).await.unwrap(), vec![(5, vec![0]), (6, vec![1, 0])]);
    assert!(set_vote(&pool, id, 6, &[]).await.unwrap());
    assert!(vote_of(&pool, id, 6).await.unwrap().is_empty());
    assert_eq!(open_polls(&pool, 1).await.unwrap().len(), 1);
    assert!(end_poll(&pool, 1, id, Some(&by())).await.unwrap().is_some());
    assert!(end_poll(&pool, 1, id, Some(&by())).await.unwrap().is_none(), "ends once");
    assert!(!set_vote(&pool, id, 7, &[0]).await.unwrap(), "no votes after the end");
    assert!(!set_vote(&pool, id, 5, &[]).await.unwrap());
    assert_eq!(vote_of(&pool, id, 5).await.unwrap(), vec![0], "ended polls keep their votes");
    let mut timed = poll();
    timed.ends_at = Some(Utc::now() - Duration::minutes(1));
    let t = create_poll(&pool, &timed, &by()).await.unwrap();
    assert_eq!(claim_ended_polls(&pool, Utc::now()).await.unwrap().iter().map(|p| p.id).collect::<Vec<_>>(), [t]);
    assert!(claim_ended_polls(&pool, Utc::now()).await.unwrap().is_empty());
    set_poll_message(&pool, id, 99).await.unwrap();
    let mut late = poll();
    late.ends_at = Some(Utc::now() - Duration::seconds(5));
    let l = create_poll(&pool, &late, &by()).await.unwrap();
    assert!(!set_vote(&pool, l, 5, &[0]).await.unwrap(), "no votes once the end time has passed, even before the tick closes it");
    assert_eq!(get_poll(&pool, id).await.unwrap().unwrap().message_id, Some(99));
}

#[sqlx::test(migrations = "./migrations")]
async fn vote_with_is_atomic_and_respects_the_end(pool: PgPool) {
    let id = create_poll(&pool, &poll(), &by()).await.unwrap();
    let toggle = |c: &[i32]| if c.contains(&1) { c.iter().copied().filter(|x| *x != 1).collect() } else { [c, &[1]].concat() };
    let tasks: Vec<_> = (0..2).map(|_| { let p = pool.clone(); tokio::spawn(async move { vote_with(&p, id, 5, |c| if c.contains(&1) { vec![] } else { vec![1] }).await.unwrap() }) }).collect();
    for t in tasks { assert!(t.await.unwrap().is_some()); }
    assert!(vote_of(&pool, id, 5).await.unwrap().is_empty(), "two presses of the same option cancel out, none lost");
    assert_eq!(vote_with(&pool, id, 5, toggle).await.unwrap(), Some(vec![1]));
    end_poll(&pool, 1, id, None).await.unwrap();
    assert_eq!(vote_with(&pool, id, 5, toggle).await.unwrap(), None, "closed polls refuse");
    let mut late = poll();
    late.ends_at = Some(Utc::now() - Duration::seconds(5));
    let l = create_poll(&pool, &late, &by()).await.unwrap();
    assert_eq!(vote_with(&pool, l, 5, toggle).await.unwrap(), None, "past the end time too");
    let mut a = auto("daily", Utc::now());
    a.every_mins = None;
    a.daily_at = Some(540);
    let aid = save_auto(&pool, &a, &by()).await.unwrap();
    let t = Utc::now() + Duration::hours(5);
    set_next_run(&pool, aid, t).await.unwrap();
    assert_eq!(get_auto(&pool, 1, aid).await.unwrap().unwrap().next_run.timestamp(), t.timestamp());
}
