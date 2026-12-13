use aio_bot::changes::{list, ChangeBy, ChangeFilter, Source};
use aio_bot::utility::community::store::*;
use sqlx::PgPool;

fn by() -> ChangeBy {
    ChangeBy { user: 5, source: Source::Slash }
}

fn form(name: &str, once: bool) -> Form {
    Form { id: 0, guild_id: 1, name: name.into(), title: "T".into(), questions: vec!["Q1".into(), "Q2".into()], long_answer: vec![false, true], channel_id: 9, once, enabled: true }
}

#[sqlx::test(migrations = "./migrations")]
async fn settings_roundtrip_logged(pool: PgPool) {
    let mut s = settings(&pool, 1).await.unwrap();
    assert!(s.suggestions_enabled && !s.tickets_enabled && s.afk_enabled && s.tickets_max_open == 1 && s.tickets_staff_roles.is_empty());
    s.suggestions_channel = Some(7);
    s.tickets_staff_roles = vec![3, 4];
    s.tickets_max_open = 2;
    save_settings(&pool, &s, &by()).await.unwrap();
    assert_eq!(settings(&pool, 1).await.unwrap(), s);
    let rows = list(&pool, 1, &ChangeFilter::default(), None, 50).await.unwrap();
    let keys: Vec<&str> = rows.iter().map(|r| r.key.as_str()).collect();
    assert!(keys.contains(&"suggestions_channel") && keys.contains(&"tickets_staff_roles") && rows.iter().all(|r| r.area == "Community"), "{keys:?}");
}

#[sqlx::test(migrations = "./migrations")]
async fn suggestions_votes_and_decisions(pool: PgPool) {
    let id = create_suggestion(&pool, 1, 9, 5, "More cats").await.unwrap();
    set_suggestion_message(&pool, id, 77).await.unwrap();
    assert_eq!(undecided_count(&pool, 1, 5).await.unwrap(), 1);
    assert_eq!(vote(&pool, id, 10, 1).await.unwrap(), Some((1, 0)));
    assert_eq!(vote(&pool, id, 11, -1).await.unwrap(), Some((1, 1)));
    assert_eq!(vote(&pool, id, 10, -1).await.unwrap(), Some((0, 2)), "switching replaces the vote");
    assert_eq!(vote(&pool, id, 10, -1).await.unwrap(), Some((0, 1)), "same again withdraws");
    assert_eq!(suggestion_counts(&pool, id).await.unwrap(), (0, 1));
    let s = decide_suggestion(&pool, 1, id, "considered", "Trying it", 6).await.unwrap().unwrap();
    assert_eq!((s.status.as_str(), s.reason.as_str(), s.decided_by), ("considered", "Trying it", Some(6)));
    assert!(vote(&pool, id, 12, 1).await.unwrap().is_some(), "votes still open while considered");
    assert_eq!(undecided_count(&pool, 1, 5).await.unwrap(), 1);
    assert!(decide_suggestion(&pool, 1, id, "approved", "", 6).await.unwrap().is_some());
    assert!(decide_suggestion(&pool, 1, id, "denied", "", 6).await.unwrap().is_none(), "a decision is final");
    assert_eq!(vote(&pool, id, 13, 1).await.unwrap(), None, "no votes after the decision");
    assert_eq!(undecided_count(&pool, 1, 5).await.unwrap(), 0);
    assert!(decide_suggestion(&pool, 2, id, "denied", "", 6).await.unwrap().is_none(), "other guilds can't touch it");
    assert_eq!(recent_suggestions(&pool, 1, 10).await.unwrap().len(), 1);
}

#[sqlx::test(migrations = "./migrations")]
async fn suggestion_limit_and_response_lookup(pool: PgPool) {
    let (p1, p2) = (pool.clone(), pool.clone());
    let (a, b) = tokio::join!(create_suggestion_limited(&p1, 1, 9, 5, "a", 1), create_suggestion_limited(&p2, 1, 9, 5, "b", 1));
    assert_eq!([a.unwrap(), b.unwrap()].iter().filter(|x| x.is_some()).count(), 1, "two quick submits make one");
    let id = save_form(&pool, &form("f", true), &by()).await.unwrap();
    let f = get_form(&pool, id).await.unwrap().unwrap();
    assert!(!has_responded(&pool, id, 5).await.unwrap());
    add_response(&pool, &f, 5, &["a".to_string(), "b".to_string()]).await.unwrap();
    assert!(has_responded(&pool, id, 5).await.unwrap() && !has_responded(&pool, id, 6).await.unwrap());
}

#[sqlx::test(migrations = "./migrations")]
async fn forms_and_responses(pool: PgPool) {
    let id = save_form(&pool, &form("feedback", true), &by()).await.unwrap();
    assert!(form_by_name(&pool, 1, "feedback").await.unwrap().is_some());
    let f = get_form(&pool, id).await.unwrap().unwrap();
    assert_eq!(f.long_answer, vec![false, true]);
    let a = vec!["a".to_string(), "b".to_string()];
    assert!(add_response(&pool, &f, 5, &a).await.unwrap());
    assert!(!add_response(&pool, &f, 5, &a).await.unwrap(), "once per member");
    assert!(add_response(&pool, &f, 6, &a).await.unwrap());
    let mut f2 = f.clone();
    f2.title = "New".into();
    f2.once = false;
    save_form(&pool, &f2, &by()).await.unwrap();
    let f = get_form(&pool, id).await.unwrap().unwrap();
    for _ in 0..501 {
        add_response(&pool, &f, 7, &a).await.unwrap();
    }
    assert_eq!(response_count(&pool, id).await.unwrap(), MAX_ANSWERS_PER_FORM, "oldest answers go first");
    assert_eq!(responses(&pool, id, 5).await.unwrap().len(), 5);
    let mut ghost = form("ghost", false);
    ghost.id = 9_999;
    assert!(save_form(&pool, &ghost, &by()).await.is_err());
    assert!(delete_form(&pool, 1, id, &by()).await.unwrap().is_some() && delete_form(&pool, 1, id, &by()).await.unwrap().is_none());
    assert_eq!(response_count(&pool, id).await.unwrap(), 0, "answers go with the form");
    let rows = list(&pool, 1, &ChangeFilter::default(), None, 50).await.unwrap();
    assert!(rows.iter().any(|r| r.area == "Forms"));
}

#[sqlx::test(migrations = "./migrations")]
async fn tickets_limit_close_once(pool: PgPool) {
    let a = open_ticket(&pool, 1, 5, "help", 1).await.unwrap().unwrap();
    assert_eq!(open_ticket(&pool, 1, 5, "again", 1).await.unwrap(), None, "limit holds");
    let (p1, p2) = (pool.clone(), pool.clone());
    let (x, y) = tokio::join!(open_ticket(&p1, 1, 6, "x", 1), open_ticket(&p2, 1, 6, "y", 1));
    assert_eq!([x.unwrap(), y.unwrap()].iter().filter(|t| t.is_some()).count(), 1, "two quick presses open one");
    set_ticket_channel(&pool, a, 55).await.unwrap();
    assert_eq!(ticket_by_channel(&pool, 55).await.unwrap().unwrap().id, a);
    assert_eq!(open_tickets(&pool, 1).await.unwrap().len(), 2);
    let t = close_ticket(&pool, a, 9, "done").await.unwrap().unwrap();
    assert_eq!((t.status.as_str(), t.closed_by, t.close_reason.as_str()), ("closed", Some(9), "done"));
    assert!(close_ticket(&pool, a, 9, "again").await.unwrap().is_none(), "closing twice does nothing");
    assert!(ticket_by_channel(&pool, 55).await.unwrap().is_none());
    assert!(open_ticket(&pool, 1, 5, "new", 1).await.unwrap().is_some(), "a closed ticket frees the slot");
    prune_tickets(&pool).await.unwrap();
}

#[sqlx::test(migrations = "./migrations")]
async fn lists_and_items(pool: PgPool) {
    let l = MemberList { id: 0, guild_id: 1, name: "todo".into(), open: true, created_by: 5 };
    let id = save_list(&pool, &l, &by()).await.unwrap();
    assert_eq!(save_list(&pool, &MemberList { open: false, ..l.clone() }, &by()).await.unwrap(), id, "same name updates");
    assert!(!list_by_name(&pool, 1, "todo").await.unwrap().unwrap().open);
    assert_eq!(add_item(&pool, id, "milk", 5, 2).await.unwrap(), Some(1));
    assert_eq!(add_item(&pool, id, "eggs", 5, 2).await.unwrap(), Some(2));
    assert_eq!(add_item(&pool, id, "bread", 5, 2).await.unwrap(), None, "item limit");
    let it = items(&pool, id).await.unwrap();
    assert_eq!(it.iter().map(|i| i.text.as_str()).collect::<Vec<_>>(), ["milk", "eggs"]);
    set_item_done(&pool, it[0].id, true).await.unwrap();
    remove_item(&pool, it[1].id).await.unwrap();
    let it = items(&pool, id).await.unwrap();
    assert!(it.len() == 1 && it[0].done);
    assert_eq!(lists(&pool, 1).await.unwrap().len(), 1);
    assert!(delete_list(&pool, 1, "todo", &by()).await.unwrap() && !delete_list(&pool, 1, "todo", &by()).await.unwrap());
    assert!(items(&pool, id).await.unwrap().is_empty());
    let rows = list(&pool, 1, &ChangeFilter::default(), None, 50).await.unwrap();
    assert!(rows.iter().any(|r| r.area == "Lists"));
}

#[sqlx::test(migrations = "./migrations")]
async fn afk_set_clear(pool: PgPool) {
    set_afk(&pool, 1, 5, "lunch").await.unwrap();
    set_afk(&pool, 1, 6, "").await.unwrap();
    assert_eq!(afks_of(&pool, 1, &[5, 7]).await.unwrap().iter().map(|a| a.reason.as_str()).collect::<Vec<_>>(), ["lunch"]);
    assert_eq!(all_afk_users(&pool, 1).await.unwrap().len(), 2);
    set_afk(&pool, 1, 5, "dentist").await.unwrap();
    assert_eq!(clear_afk(&pool, 1, 5).await.unwrap().unwrap().reason, "dentist");
    assert!(clear_afk(&pool, 1, 5).await.unwrap().is_none());
}
