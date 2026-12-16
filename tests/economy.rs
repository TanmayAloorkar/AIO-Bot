use aio_bot::changes::{list, ChangeBy, ChangeFilter, Source};
use aio_bot::economy::store::*;
use chrono::{Duration, Utc};
use sqlx::PgPool;

fn by() -> ChangeBy {
    ChangeBy { user: 5, source: Source::Slash }
}

fn item(name: &str, price: i64, role: Option<i64>, stock: Option<i32>) -> Item {
    Item { id: 0, guild_id: 1, name: name.into(), description: String::new(), price, role_id: role, stock, enabled: true }
}

#[sqlx::test(migrations = "./migrations")]
async fn settings_are_logged(pool: PgPool) {
    let mut s = settings(&pool, 1).await.unwrap();
    assert_eq!((s.name.as_str(), s.daily_amount, s.slots_max_bet), ("coins", 100, 500));
    s.name = "stars".into();
    s.daily_amount = 50;
    save_settings(&pool, &s, &by()).await.unwrap();
    assert_eq!(settings(&pool, 1).await.unwrap(), s);
    assert!(list(&pool, 1, &ChangeFilter::default(), None, 50).await.unwrap().iter().any(|r| r.area == "Economy" && r.key == "name"));
}

#[sqlx::test(migrations = "./migrations")]
async fn money_moves_safely(pool: PgPool) {
    assert_eq!(wallet(&pool, 1, 7).await.unwrap().balance, 0);
    assert_eq!(grant(&pool, 1, 7, 100).await.unwrap(), 100);
    assert_eq!(transfer(&pool, 1, 7, 8, 30).await.unwrap(), Some(70));
    assert_eq!(transfer(&pool, 1, 7, 8, 71).await.unwrap(), None, "can't send more than you have");
    assert_eq!(wallet(&pool, 1, 8).await.unwrap().balance, 30);
    assert_eq!(wallet(&pool, 1, 8).await.unwrap().earned, 0, "money received isn't earned");
    assert_eq!(take(&pool, 1, 8, 500).await.unwrap(), 0, "never below zero");
    set_balance(&pool, 1, 9, 42).await.unwrap();
    assert_eq!(top(&pool, 1, 10).await.unwrap(), vec![(7, 70), (9, 42)]);
    assert_eq!(wallet(&pool, 2, 7).await.unwrap().balance, 0, "servers are separate");
}

#[sqlx::test(migrations = "./migrations")]
async fn two_spends_cannot_overdraw(pool: PgPool) {
    grant(&pool, 1, 7, 100).await.unwrap();
    let (a, b) = tokio::join!(transfer(&pool, 1, 7, 8, 80), transfer(&pool, 1, 7, 9, 80));
    assert_eq!([a.unwrap(), b.unwrap()].iter().filter(|r| r.is_some()).count(), 1);
    assert_eq!(wallet(&pool, 1, 7).await.unwrap().balance, 20);
}

#[sqlx::test(migrations = "./migrations")]
async fn daily_follows_the_streak(pool: PgPool) {
    let t0 = Utc::now();
    let pay = |streak: i32| 100 + 10 * i64::from(streak - 1);
    assert_eq!(claim_daily(&pool, 1, 7, t0, pay).await.unwrap(), Daily::Claimed { amount: 100, streak: 1, balance: 100 });
    assert!(matches!(claim_daily(&pool, 1, 7, t0 + Duration::hours(5), pay).await.unwrap(), Daily::Wait(s) if s > 14 * 3600));
    assert_eq!(claim_daily(&pool, 1, 7, t0 + Duration::hours(21), pay).await.unwrap(), Daily::Claimed { amount: 110, streak: 2, balance: 210 });
    assert_eq!(claim_daily(&pool, 1, 7, t0 + Duration::hours(21 + 60), pay).await.unwrap(), Daily::Claimed { amount: 100, streak: 1, balance: 310 }, "a missed day starts over");
    assert_eq!(wallet(&pool, 1, 7).await.unwrap().streak, 1);
}

#[sqlx::test(migrations = "./migrations")]
async fn slots_take_the_bet_and_pay_out(pool: PgPool) {
    grant(&pool, 1, 7, 100).await.unwrap();
    assert_eq!(play_slots(&pool, 1, 7, 10, 0).await.unwrap(), Some(90));
    assert_eq!(play_slots(&pool, 1, 7, 10, 50).await.unwrap(), Some(130), "bet taken, winnings added");
    assert_eq!(play_slots(&pool, 1, 7, 500, 0).await.unwrap(), None);
    assert_eq!(wallet(&pool, 1, 7).await.unwrap().balance, 130);
    assert_eq!(wallet(&pool, 1, 7).await.unwrap().earned, 100, "slots winnings aren't earnings");
}

#[sqlx::test(migrations = "./migrations")]
async fn shop_buying_rules(pool: PgPool) {
    let cookie = save_item(&pool, &item("Cookie", 20, None, Some(1)), &by()).await.unwrap().unwrap();
    let vip = save_item(&pool, &item("VIP", 50, Some(77), None), &by()).await.unwrap().unwrap();
    assert_eq!(items(&pool, 1).await.unwrap().len(), 2);
    assert_eq!(find_item(&pool, 1, "cookie").await.unwrap().unwrap().id, cookie, "any case");
    assert_eq!(find_item(&pool, 1, &format!("#{vip}")).await.unwrap().unwrap().name, "VIP");
    grant(&pool, 1, 7, 60).await.unwrap();
    assert!(matches!(buy(&pool, 1, 7, cookie).await.unwrap(), Buy::Bought { balance: 40, .. }));
    assert_eq!(buy(&pool, 1, 7, cookie).await.unwrap(), Buy::SoldOut);
    assert_eq!(buy(&pool, 1, 8, vip).await.unwrap(), Buy::NoFunds { price: 50 });
    assert_eq!(inventory(&pool, 1, 7).await.unwrap(), vec![(cookie, "Cookie".to_string(), 1)]);
    assert!(use_item(&pool, 1, 7, cookie).await.unwrap() && !use_item(&pool, 1, 7, cookie).await.unwrap());
    assert!(inventory(&pool, 1, 7).await.unwrap().is_empty());
    grant(&pool, 1, 7, 100).await.unwrap();
    let Buy::Bought { item: v, .. } = buy(&pool, 1, 7, vip).await.unwrap() else { panic!("vip") };
    assert!(inventory(&pool, 1, 7).await.unwrap().is_empty(), "role items aren't kept in the inventory");
    let before = wallet(&pool, 1, 7).await.unwrap().balance;
    refund(&pool, 1, 7, &v).await.unwrap();
    assert_eq!(wallet(&pool, 1, 7).await.unwrap().balance, before + 50);
    assert!(remove_item(&pool, 1, cookie, &by()).await.unwrap() && !remove_item(&pool, 1, cookie, &by()).await.unwrap());
    assert_eq!(buy(&pool, 1, 7, cookie).await.unwrap(), Buy::Gone);
}

#[sqlx::test(migrations = "./migrations")]
async fn same_name_replaces_and_the_shop_has_a_limit(pool: PgPool) {
    let a = save_item(&pool, &item("Cookie", 20, None, None), &by()).await.unwrap().unwrap();
    let b = save_item(&pool, &item("cookie", 25, None, None), &by()).await.unwrap().unwrap();
    assert_eq!(a, b);
    assert_eq!(items(&pool, 1).await.unwrap()[0].price, 25);
    for n in 0..24 {
        assert!(save_item(&pool, &item(&format!("Item {n}"), 5, None, None), &by()).await.unwrap().is_some());
    }
    assert!(save_item(&pool, &item("One too many", 5, None, None), &by()).await.unwrap().is_none());
}

#[sqlx::test(migrations = "./migrations")]
async fn activity_checks_pay_once_while_open(pool: PgPool) {
    let id = start_check(&pool, 1, 9, 25, Utc::now() + Duration::minutes(10)).await.unwrap();
    assert_eq!(check_in(&pool, id, 1, 7).await.unwrap(), Some((25, 25)));
    assert_eq!(check_in(&pool, id, 1, 7).await.unwrap(), None, "once each");
    assert_eq!(check_in(&pool, id, 2, 8).await.unwrap(), None, "another server's member can't claim");
    assert_eq!(check_in(&pool, id, 1, 8).await.unwrap(), Some((25, 25)));
    assert_eq!(check_count(&pool, id).await.unwrap(), 2);
    assert!(due_checks(&pool, Utc::now()).await.unwrap().is_empty());
    assert_eq!(due_checks(&pool, Utc::now() + Duration::minutes(11)).await.unwrap().len(), 1);
    assert!(claim_close(&pool, id).await.unwrap() && !claim_close(&pool, id).await.unwrap());
    assert_eq!(check_in(&pool, id, 1, 9).await.unwrap(), None, "no check-ins after it closes");
    let late = start_check(&pool, 1, 9, 25, Utc::now() - Duration::minutes(1)).await.unwrap();
    assert_eq!(check_in(&pool, late, 1, 7).await.unwrap(), None, "no check-ins after time is up");
    drop_check(&pool, late).await.unwrap();
    prune_checks(&pool).await.unwrap();
}
