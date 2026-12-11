use chrono::SubsecRound;
use aio_bot::staff::store::*;
use chrono::{Duration, Utc};
use sqlx::PgPool;

fn nf(name: &str) -> NewFile {
    NewFile { name: name.into(), size: 10, content_type: Some("image/png".into()), dm: Some((1, 2, 3)) }
}

#[sqlx::test(migrations = "./migrations")]
async fn settings_defaults_and_save(pool: PgPool) {
    let d = get_settings(&pool, 1).await.unwrap();
    assert_eq!(d, StaffSettings::defaults(1));
    assert!(!d.modmail_enabled && !d.appeals_enabled && d.presence_ok);
    assert_eq!(d.standby_commands, ["warn", "timeout", "purge", "voice_mute", "voice_disconnect"]);
    assert_eq!((d.standby_max_mins, d.appeal_cooldown_days), (180, 7));
    let mut c = d.clone();
    c.modmail_enabled = true;
    c.modmail_channel = Some(5);
    c.modmail_roles = vec![7, 8];
    c.standby_commands = vec!["warn".into()];
    save_settings(&pool, &c, &aio_bot::changes::ChangeBy { user: 1, source: aio_bot::changes::Source::Slash }).await.unwrap();
    assert_eq!(get_settings(&pool, 1).await.unwrap(), c);
    assert!(!get_settings(&pool, 2).await.unwrap().modmail_enabled);
}

#[sqlx::test(migrations = "./migrations")]
async fn open_or_append_creates_then_appends(pool: PgPool) {
    let (t, created) = open_or_append(&pool, 1, 42, "hi", &[nf("a.png")]).await.unwrap();
    assert!(created);
    assert_eq!((t.number, t.status.as_str(), t.kind.as_str()), (1, "waiting", "ticket"));
    let (t2, created2) = open_or_append(&pool, 1, 42, "again", &[]).await.unwrap();
    assert!(!created2);
    assert_eq!(t2.number, 1);
    let m = messages(&pool, 1, 1).await.unwrap();
    assert_eq!(m.len(), 2);
    assert_eq!(m[0].1.len(), 1);
    assert_eq!(m[0].1[0].dm, Some((1, 2, 3)));
    assert_eq!(files(&pool, 1, 1).await.unwrap().len(), 1);
    let (g, n, f) = file(&pool, m[0].1[0].id).await.unwrap().unwrap();
    assert_eq!((g, n, f.name.as_str()), (1, 1, "a.png"));
    assert_eq!(open_ticket_for(&pool, 1, 42).await.unwrap().unwrap().number, 1);
}

#[sqlx::test(migrations = "./migrations")]
async fn open_or_append_is_single_ticket(pool: PgPool) {
    let (a, b) = tokio::join!(open_or_append(&pool, 1, 42, "x", &[]), open_or_append(&pool, 1, 42, "y", &[]));
    let (a, b) = (a.unwrap(), b.unwrap());
    assert_eq!(a.0.number, b.0.number);
    assert_ne!(a.1, b.1);
    assert_eq!(history(&pool, 1, 42).await.unwrap().len(), 1);
    assert_eq!(messages(&pool, 1, a.0.number).await.unwrap().len(), 2);
}

#[sqlx::test(migrations = "./migrations")]
async fn close_sets_purge_and_is_once(pool: PgPool) {
    let (t, _) = open_or_append(&pool, 1, 42, "x", &[]).await.unwrap();
    let now = Utc::now();
    let c = close(&pool, 1, t.number, 9, TicketStatus::Closed, now).await.unwrap().unwrap();
    assert_eq!(c.status, "closed");
    assert_eq!(c.closed_by, Some(9));
    assert_eq!(c.purge_at.unwrap(), c.closed_at.unwrap() + Duration::days(30));
    assert!(close(&pool, 1, t.number, 9, TicketStatus::Closed, now).await.unwrap().is_none());
    assert!(open_ticket_for(&pool, 1, 42).await.unwrap().is_none());
    let (n, created) = open_or_append(&pool, 1, 42, "new", &[]).await.unwrap();
    assert!(created && n.number == 2);
}

#[sqlx::test(migrations = "./migrations")]
async fn preserve_and_unpreserve(pool: PgPool) {
    let (t, _) = open_or_append(&pool, 1, 42, "x", &[]).await.unwrap();
    let now = Utc::now();
    close(&pool, 1, t.number, 9, TicketStatus::Closed, now).await.unwrap();
    set_preserved(&pool, 1, t.number, true, now).await.unwrap();
    let p = ticket(&pool, 1, t.number).await.unwrap().unwrap();
    assert!(p.preserved && p.purge_at.is_none());
    let later = (now + Duration::days(5)).trunc_subsecs(6); // Postgres keeps microseconds
    set_preserved(&pool, 1, t.number, false, later).await.unwrap();
    let p = ticket(&pool, 1, t.number).await.unwrap().unwrap();
    assert!(!p.preserved);
    assert_eq!(p.purge_at.unwrap(), later + Duration::days(30));
}

#[sqlx::test(migrations = "./migrations")]
async fn purge_due_deletes_only_due_unpreserved(pool: PgPool) {
    let now = Utc::now();
    let long_ago = now - Duration::days(60);
    let mut nums = vec![];
    for m in [1, 2, 3] {
        let (t, _) = open_or_append(&pool, 1, m, "x", &[nf("f")]).await.unwrap();
        nums.push(t.number);
    }
    close(&pool, 1, nums[0], 9, TicketStatus::Closed, long_ago).await.unwrap(); // due
    close(&pool, 1, nums[1], 9, TicketStatus::Closed, long_ago).await.unwrap();
    set_preserved(&pool, 1, nums[1], true, now).await.unwrap(); // preserved
    close(&pool, 1, nums[2], 9, TicketStatus::Closed, now).await.unwrap(); // not due
    sqlx::query("INSERT INTO handoff_notes (guild_id, id, text, author_id, resolved_by, resolved_at) VALUES (1,1,'old',1,1,$1),(1,2,'fresh',1,1,$2),(1,3,'open',1,NULL,NULL)")
        .bind(long_ago).bind(now).execute(&pool).await.unwrap();
    assert_eq!(purge_due(&pool, now).await.unwrap(), 1);
    assert!(ticket(&pool, 1, nums[0]).await.unwrap().is_none());
    assert!(messages(&pool, 1, nums[0]).await.unwrap().is_empty());
    assert!(files(&pool, 1, nums[0]).await.unwrap().is_empty());
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM ticket_files").fetch_one(&pool).await.unwrap();
    assert_eq!(left, 2);
    assert!(ticket(&pool, 1, nums[1]).await.unwrap().is_some());
    assert!(ticket(&pool, 1, nums[2]).await.unwrap().is_some());
    let notes: i64 = sqlx::query_scalar("SELECT count(*) FROM handoff_notes").fetch_one(&pool).await.unwrap();
    assert_eq!(notes, 2);
}

#[sqlx::test(migrations = "./migrations")]
async fn appeal_is_separate_from_open_ticket(pool: PgPool) {
    open_or_append(&pool, 1, 42, "x", &[]).await.unwrap();
    let a = create_appeal(&pool, 1, 42, 7, "answers").await.unwrap().unwrap();
    assert_eq!((a.kind.as_str(), a.case_number, a.status.as_str()), ("appeal", Some(7), "waiting"));
    assert_eq!(history(&pool, 1, 42).await.unwrap().len(), 2);
    assert_eq!(waiting(&pool, 1).await.unwrap().len(), 2);
    assert_eq!(pending_appeal(&pool, 1, 7).await.unwrap().unwrap().number, a.number);
    assert_eq!(open_ticket_for(&pool, 1, 42).await.unwrap().unwrap().kind, "ticket");
    assert!(last_denial(&pool, 1, 7).await.unwrap().is_none());
    let now = Utc::now();
    close(&pool, 1, a.number, 9, TicketStatus::Denied, now).await.unwrap();
    deny_appeal(&pool, 1, 7, now).await.unwrap();
    assert!(pending_appeal(&pool, 1, 7).await.unwrap().is_none());
    assert!(last_denial(&pool, 1, 7).await.unwrap().is_some());
}

#[sqlx::test(migrations = "./migrations")]
async fn snippets_cap_25(pool: PgPool) {
    for i in 0..25 {
        snippet_set(&pool, 1, &format!("s{i}"), "b").await.unwrap().unwrap();
    }
    assert!(snippet_set(&pool, 1, "extra", "b").await.unwrap().is_err());
    snippet_set(&pool, 1, "s3", "new").await.unwrap().unwrap(); // edit allowed
    snippet_set(&pool, 2, "extra", "b").await.unwrap().unwrap(); // other guild
    let all = snippets(&pool, 1).await.unwrap();
    assert_eq!(all.len(), 25);
    assert!(all.contains(&("s3".to_string(), "new".to_string())));
    snippet_remove(&pool, 1, "s3").await.unwrap();
    snippet_set(&pool, 1, "extra", "b").await.unwrap().unwrap();
}

#[sqlx::test(migrations = "./migrations")]
async fn block_notified_once(pool: PgPool) {
    assert_eq!(blocked(&pool, 1, 5).await.unwrap(), None);
    assert!(block(&pool, 1, 5).await.unwrap());
    assert!(!block(&pool, 1, 5).await.unwrap());
    assert_eq!(blocked(&pool, 1, 5).await.unwrap(), Some(false));
    mark_block_notified(&pool, 1, 5).await.unwrap();
    assert_eq!(blocked(&pool, 1, 5).await.unwrap(), Some(true));
    assert!(unblock(&pool, 1, 5).await.unwrap());
    assert!(!unblock(&pool, 1, 5).await.unwrap());
    assert_eq!(blocked(&pool, 1, 5).await.unwrap(), None);
}

#[sqlx::test(migrations = "./migrations")]
async fn menu_set_returns_old(pool: PgPool) {
    open_or_append(&pool, 1, 42, "x", &[]).await.unwrap();
    assert_eq!(menu_set(&pool, 1, 1, 9, 100, 200).await.unwrap(), None);
    assert_eq!(menu_set(&pool, 1, 1, 9, 101, 201).await.unwrap(), Some((100, 200)));
    menu_remove(&pool, 1, 1, 9).await.unwrap();
    assert_eq!(menu_set(&pool, 1, 1, 9, 102, 202).await.unwrap(), None);
}

#[sqlx::test(migrations = "./migrations")]
async fn setters_and_channel_lookup(pool: PgPool) {
    let (t, _) = open_or_append(&pool, 1, 42, "x", &[]).await.unwrap();
    assert!(set_open(&pool, 1, t.number, 9, 555).await.unwrap());
    // A second Open loses the race: the first opener and channel stay.
    assert!(!set_open(&pool, 1, t.number, 11, 556).await.unwrap());
    set_card(&pool, 1, t.number, 6, 7).await.unwrap();
    set_sticky(&pool, 1, t.number, Some(8)).await.unwrap();
    let o = ticket_by_channel(&pool, 555).await.unwrap().unwrap();
    assert_eq!((o.status.as_str(), o.opened_by, o.card_channel, o.card_message, o.sticky_message), ("open", Some(9), Some(6), Some(7), Some(8)));
    set_assigned(&pool, 1, t.number, 10).await.unwrap();
    assert_eq!(ticket(&pool, 1, t.number).await.unwrap().unwrap().opened_by, Some(10));
    assert_eq!(TicketStatus::parse("accepted"), Some(TicketStatus::Accepted));
    assert_eq!(TicketKind::parse("appeal"), Some(TicketKind::Appeal));
    add_message(&pool, 1, t.number, 9, MsgKind::Internal, "note", &[]).await.unwrap();
}

#[sqlx::test(migrations = "./migrations")]
async fn active_standby_only_while_running(pool: PgPool) {
    let ins = |user: i64, ends: &str, ended: bool| {
        let q = format!("INSERT INTO standby_sessions (guild_id, user_id, reason, ends_at, ended_at) VALUES (1, {user}, 'r', now() + interval '{ends}', {})", if ended { "now()" } else { "NULL" });
        sqlx::query(Box::leak(q.into_boxed_str())).execute(&pool)
    };
    ins(1, "1 hour", false).await.unwrap();
    ins(2, "-1 hour", false).await.unwrap();
    ins(3, "1 hour", true).await.unwrap();
    assert!(active_standby(&pool, 1, 1).await.unwrap().is_some());
    assert!(active_standby(&pool, 1, 2).await.unwrap().is_none());
    assert!(active_standby(&pool, 1, 3).await.unwrap().is_none());
    assert!(active_standby(&pool, 2, 1).await.unwrap().is_none());
}

#[sqlx::test(migrations = "./migrations")]
async fn available_staff_lists_only_available(pool: PgPool) {
    for (g, u, st) in [(1, 10, "available"), (1, 11, "busy"), (1, 12, "available"), (2, 13, "available"), (1, 14, "unavailable")] {
        sqlx::query("INSERT INTO staff_status (guild_id, user_id, status) VALUES ($1,$2,$3)").bind(g as i64).bind(u as i64).bind(st).execute(&pool).await.unwrap();
    }
    let mut a = available_staff(&pool, 1).await.unwrap();
    a.sort();
    assert_eq!(a, [10, 12]);
}

#[sqlx::test(migrations = "./migrations")]
async fn close_then_purge_cascades_files(pool: PgPool) {
    let now = Utc::now();
    let (gone, _) = open_or_append(&pool, 1, 1, "x", &[nf("a"), nf("b")]).await.unwrap();
    let (kept, _) = open_or_append(&pool, 1, 2, "y", &[nf("c")]).await.unwrap();
    close(&pool, 1, gone.number, 9, TicketStatus::Closed, now - Duration::days(31)).await.unwrap();
    close(&pool, 1, kept.number, 9, TicketStatus::Closed, now).await.unwrap();
    menu_set(&pool, 1, gone.number, 9, 100, 200).await.unwrap();
    menu_set(&pool, 1, kept.number, 9, 101, 201).await.unwrap();
    let ids: Vec<i64> = files(&pool, 1, gone.number).await.unwrap().iter().map(|f| f.id).collect();
    assert_eq!(purge_due(&pool, now).await.unwrap(), 1);
    assert!(files(&pool, 1, gone.number).await.unwrap().is_empty());
    for id in ids {
        assert!(file(&pool, id).await.unwrap().is_none());
    }
    assert_eq!(files(&pool, 1, kept.number).await.unwrap().len(), 1);
    // The purged ticket's menu rows go too; a later menu_set starts fresh.
    let menus: Vec<i32> = sqlx::query_scalar("SELECT number FROM transcript_menus ORDER BY number").fetch_all(&pool).await.unwrap();
    assert_eq!(menus, vec![kept.number]);
}

#[sqlx::test(migrations = "./migrations")]
async fn drop_newest_member_message_takes_only_the_last(pool: PgPool) {
    let (t, _) = open_or_append(&pool, 1, 42, "first", &[]).await.unwrap();
    add_message(&pool, 1, t.number, 9, MsgKind::Internal, "note", &[]).await.unwrap();
    open_or_append(&pool, 1, 42, "second", &[nf("a.png")]).await.unwrap();
    add_message(&pool, 1, t.number, 9, MsgKind::Internal, "later note", &[]).await.unwrap();
    assert!(drop_newest_member_message(&pool, 1, t.number).await.unwrap());
    let left: Vec<String> = messages(&pool, 1, t.number).await.unwrap().into_iter().map(|(m, _)| m.content).collect();
    assert_eq!(left, ["first", "note", "later note"]);
    assert!(files(&pool, 1, t.number).await.unwrap().is_empty());
}

#[sqlx::test(migrations = "./migrations")]
async fn appeal_double_create_is_refused(pool: PgPool) {
    let (a, b) = tokio::join!(create_appeal(&pool, 1, 42, 7, "x"), create_appeal(&pool, 1, 42, 7, "y"));
    let made: Vec<_> = [a.unwrap(), b.unwrap()].into_iter().filter_map(Result::ok).collect();
    assert_eq!(made.len(), 1);
    assert_eq!(create_appeal(&pool, 1, 42, 7, "z").await.unwrap(), Err(AlreadyPending));
    assert_eq!(history(&pool, 1, 42).await.unwrap().len(), 1);
    // Another case, or the same case once decided, can be appealed.
    assert!(create_appeal(&pool, 1, 42, 8, "x").await.unwrap().is_ok());
    close(&pool, 1, made[0].number, 9, TicketStatus::Denied, Utc::now()).await.unwrap();
    assert!(create_appeal(&pool, 1, 42, 7, "x").await.unwrap().is_ok());
}

#[sqlx::test(migrations = "./migrations")]
async fn deny_then_cooldown(pool: PgPool) {
    use aio_bot::moderation::cases::{self, Actor, CaseKind, NewCase};
    use aio_bot::staff::logic::appealable;
    let nc = NewCase {
        guild_id: 1,
        kind: CaseKind::Kick,
        target_id: 42,
        actor: Actor::Moderator(9),
        reason: None,
        duration_secs: None,
        expires_at: None,
        dm_failed: false,
        via_standby: false,
    };
    let c = cases::create(&pool, &nc).await.unwrap();
    let now = Utc::now();
    deny_appeal(&pool, 1, c.case_number, now).await.unwrap();
    let denied = last_denial(&pool, 1, c.case_number).await.unwrap().unwrap();
    let all = cases::history(&pool, 1, 42, false).await.unwrap();
    let at = |t| appealable(&all, t, false, None, &[], &[(c.case_number, denied)], 7).len();
    assert_eq!(at(now), 0);
    assert_eq!(at(now + Duration::days(6)), 0);
    assert_eq!(at(now + Duration::days(7) + Duration::seconds(1)), 1);
}

#[sqlx::test(migrations = "./migrations")]
async fn standby_one_active_per_user(pool: PgPool) {
    let ends = Utc::now() + Duration::hours(1);
    let s = start_standby(&pool, 1, 5, "r", ends, 9).await.unwrap().unwrap();
    assert!(start_standby(&pool, 1, 5, "again", ends, 9).await.unwrap().is_err());
    // Other member and other guild are independent.
    assert!(start_standby(&pool, 1, 6, "r", ends, 9).await.unwrap().is_ok());
    assert!(start_standby(&pool, 2, 5, "r", ends, 9).await.unwrap().is_ok());
    assert_eq!(active_sessions(&pool, 1).await.unwrap().len(), 2);
    // Ended: a new one may start.
    end_standby(&pool, s.id, "self", Utc::now()).await.unwrap().unwrap();
    assert!(start_standby(&pool, 1, 5, "next", ends, 9).await.unwrap().is_ok());
}

#[sqlx::test(migrations = "./migrations")]
async fn standby_end_is_once_and_extend_needs_open(pool: PgPool) {
    let ends = Utc::now() + Duration::hours(1);
    let s = start_standby(&pool, 1, 5, "r", ends, 9).await.unwrap().unwrap();
    let longer = ends + Duration::minutes(30);
    assert_eq!(extend_standby(&pool, s.id, longer).await.unwrap().unwrap().ends_at.timestamp(), longer.timestamp());
    let e = end_standby(&pool, s.id, "admin", Utc::now()).await.unwrap().unwrap();
    assert_eq!(e.ended_how.as_deref(), Some("admin"));
    assert!(end_standby(&pool, s.id, "expired", Utc::now()).await.unwrap().is_none());
    assert!(extend_standby(&pool, s.id, longer).await.unwrap().is_none());
    assert_eq!(session(&pool, s.id).await.unwrap().unwrap().ended_how.as_deref(), Some("admin"));
    assert!(active_sessions(&pool, 1).await.unwrap().is_empty());
}

#[sqlx::test(migrations = "./migrations")]
async fn standby_blocks_and_announce(pool: PgPool) {
    assert!(!standby_blocked(&pool, 1, 5).await.unwrap());
    assert!(standby_block(&pool, 1, 5).await.unwrap());
    assert!(!standby_block(&pool, 1, 5).await.unwrap());
    assert!(standby_blocked(&pool, 1, 5).await.unwrap());
    assert!(!standby_blocked(&pool, 2, 5).await.unwrap());
    assert!(standby_unblock(&pool, 1, 5).await.unwrap());
    assert!(!standby_unblock(&pool, 1, 5).await.unwrap());
    let s = start_standby(&pool, 1, 5, "r", Utc::now() + Duration::hours(1), 9).await.unwrap().unwrap();
    set_announce(&pool, s.id, 7, 8).await.unwrap();
    let s = session(&pool, s.id).await.unwrap().unwrap();
    assert_eq!((s.announce_channel, s.announce_message), (Some(7), Some(8)));
}

#[sqlx::test(migrations = "./migrations")]
async fn standby_sweep_finds_overdue_and_extend_swaps_jobs(pool: PgPool) {
    let now = Utc::now();
    let past = start_standby(&pool, 1, 5, "r", now - Duration::minutes(1), 77).await.unwrap().unwrap();
    let ended = start_standby(&pool, 1, 6, "r", now - Duration::minutes(1), 77).await.unwrap().unwrap();
    start_standby(&pool, 1, 7, "r", now + Duration::hours(1), 77).await.unwrap().unwrap();
    end_standby(&pool, ended.id, "self", now).await.unwrap();
    let o = overdue_sessions(&pool, now).await.unwrap();
    assert_eq!(o.iter().map(|s| s.id).collect::<Vec<_>>(), [past.id]);
    assert_eq!(o[0].role_id, Some(77));
    // Extend replaces the jobs atomically: exactly one pending end job at the new time.
    use aio_bot::moderation::jobs::{due, schedule, JobKind};
    schedule(&pool, 1, JobKind::StandbyEnd, past.id, now - Duration::minutes(1)).await.unwrap();
    let new_end = now + Duration::hours(2);
    extend_standby(&pool, past.id, new_end).await.unwrap().unwrap();
    assert!(due(&pool, now).await.unwrap().is_empty());
    let jobs = due(&pool, new_end + Duration::seconds(1)).await.unwrap();
    assert_eq!(jobs.iter().filter(|j| j.kind == JobKind::StandbyEnd && j.target_id == past.id).count(), 1);
    assert_eq!(jobs.iter().filter(|j| j.kind == JobKind::StandbyWarn && j.target_id == past.id).count(), 1);
}

#[sqlx::test(migrations = "./migrations")]
async fn status_roundtrip_and_due_offline(pool: PgPool) {
    let t0 = Utc::now().trunc_subsecs(0) - Duration::minutes(20);
    set_status(&pool, 1, 10, "available", Some("hi")).await.unwrap();
    set_status(&pool, 1, 11, "busy", None).await.unwrap();
    set_status(&pool, 2, 10, "available", None).await.unwrap();
    let s = statuses(&pool, 1).await.unwrap();
    assert_eq!(s.iter().map(|r| (r.user_id, r.status.as_str(), r.note.as_deref())).collect::<Vec<_>>(), [(10, "available", Some("hi")), (11, "busy", None)]);
    // Only available members track offline time; the first offline time is kept.
    set_offline_since(&pool, 1, 10, Some(t0)).await.unwrap();
    set_offline_since(&pool, 1, 10, Some(t0 + Duration::minutes(5))).await.unwrap();
    set_offline_since(&pool, 1, 11, Some(t0)).await.unwrap();
    let s = statuses(&pool, 1).await.unwrap();
    assert_eq!((s[0].offline_since, s[1].offline_since), (Some(t0), None));
    assert!(expire_offline(&pool, t0 - Duration::seconds(1)).await.unwrap().is_empty());
    assert_eq!(expire_offline(&pool, t0 + Duration::seconds(1)).await.unwrap(), [(1, 10)]);
    let s = statuses(&pool, 1).await.unwrap().into_iter().find(|r| r.user_id == 10).unwrap();
    assert_eq!((s.status.as_str(), s.note.as_deref(), s.offline_since), ("unavailable", None, None));
    // Coming back online, or setting a status, clears the offline time.
    set_offline_since(&pool, 2, 10, Some(t0)).await.unwrap();
    set_offline_since(&pool, 2, 10, None).await.unwrap();
    assert!(expire_offline(&pool, Utc::now()).await.unwrap().is_empty());
    set_offline_since(&pool, 2, 10, Some(t0)).await.unwrap();
    set_status(&pool, 2, 10, "available", None).await.unwrap();
    assert!(expire_offline(&pool, Utc::now()).await.unwrap().is_empty());
    // Startup clears every stale offline time.
    set_offline_since(&pool, 2, 10, Some(t0)).await.unwrap();
    clear_offline(&pool).await.unwrap();
    assert!(expire_offline(&pool, Utc::now()).await.unwrap().is_empty());
}

#[sqlx::test(migrations = "./migrations")]
async fn board_message_and_presence_ok_setters(pool: PgPool) {
    let mut s = get_settings(&pool, 1).await.unwrap();
    s.modmail_channel = Some(9);
    save_settings(&pool, &s, &aio_bot::changes::ChangeBy { user: 1, source: aio_bot::changes::Source::Slash }).await.unwrap();
    set_board_message(&pool, 1, Some(55)).await.unwrap();
    set_presence_ok(&pool, 1, false).await.unwrap();
    let got = get_settings(&pool, 1).await.unwrap();
    assert_eq!((got.board_message, got.presence_ok, got.modmail_channel), (Some(55), false, Some(9)));
    // A guild with no settings row yet gets one.
    set_presence_ok(&pool, 2, false).await.unwrap();
    assert!(!get_settings(&pool, 2).await.unwrap().presence_ok);
}

#[sqlx::test(migrations = "./migrations")]
async fn handoff_ids_and_resolve(pool: PgPool) {
    assert_eq!(handoff_add(&pool, 1, 7, "a").await.unwrap(), 1);
    assert_eq!(handoff_add(&pool, 1, 7, "b").await.unwrap(), 2);
    assert_eq!(handoff_add(&pool, 2, 7, "c").await.unwrap(), 1);
    let open = handoff_open(&pool, 1).await.unwrap();
    assert_eq!(open.iter().map(|n| (n.id, n.text.as_str(), n.author_id)).collect::<Vec<_>>(), [(2, "b", 7), (1, "a", 7)]);
    let now = Utc::now();
    assert!(handoff_resolve(&pool, 1, 1, 8, now).await.unwrap());
    assert!(!handoff_resolve(&pool, 1, 1, 8, now).await.unwrap());
    assert!(!handoff_resolve(&pool, 1, 99, 8, now).await.unwrap());
    assert_eq!(handoff_open(&pool, 1).await.unwrap().iter().map(|n| n.id).collect::<Vec<_>>(), [2]);
    assert_eq!(handoff_open(&pool, 2).await.unwrap().len(), 1);
}

#[sqlx::test(migrations = "./migrations")]
async fn resolved_notes_purged_after_30d(pool: PgPool) {
    let now = Utc::now();
    for t in ["old", "recent", "open"] {
        handoff_add(&pool, 1, 7, t).await.unwrap();
    }
    handoff_resolve(&pool, 1, 1, 8, now - Duration::days(31)).await.unwrap();
    handoff_resolve(&pool, 1, 2, 8, now - Duration::days(29)).await.unwrap();
    purge_due(&pool, now).await.unwrap();
    let left: Vec<i32> = sqlx::query_scalar("SELECT id FROM handoff_notes WHERE guild_id = 1 ORDER BY id").fetch_all(&pool).await.unwrap();
    assert_eq!(left, [2, 3]);
}

#[sqlx::test(migrations = "./migrations")]
async fn save_settings_keeps_board_and_presence(pool: PgPool) {
    let stale = get_settings(&pool, 1).await.unwrap();
    set_board_message(&pool, 1, Some(42)).await.unwrap();
    set_presence_ok(&pool, 1, false).await.unwrap();
    let mut c = stale.clone();
    c.modmail_channel = Some(5);
    save_settings(&pool, &c, &aio_bot::changes::ChangeBy { user: 1, source: aio_bot::changes::Source::Slash }).await.unwrap();
    let now = get_settings(&pool, 1).await.unwrap();
    assert_eq!((now.modmail_channel, now.board_message, now.presence_ok), (Some(5), Some(42), false));
}
