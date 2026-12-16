use aio_bot::changes::{list, ChangeBy, ChangeFilter, Source};
use aio_bot::social::store::*;
use chrono::{Duration, Utc};
use sqlx::PgPool;

fn by() -> ChangeBy {
    ChangeBy { user: 5, source: Source::Slash }
}

fn new(guild: i64, account: &str) -> NewFeed {
    NewFeed { guild_id: guild, platform: "rss".into(), account: account.into(), url: format!("https://x.test/{account}"), label: String::new(), channel_id: 9, role_id: None }
}

#[sqlx::test(migrations = "./migrations")]
async fn settings_are_logged(pool: PgPool) {
    let mut s = settings(&pool, 1).await.unwrap();
    assert!(s.bundle && s.recaps && !s.clips_enabled && s.clips_channel.is_none());
    s.clips_enabled = true;
    s.clips_channel = Some(12);
    save_settings(&pool, &s, &by()).await.unwrap();
    assert_eq!(settings(&pool, 1).await.unwrap(), s);
    let rows = list(&pool, 1, &ChangeFilter::default(), None, 50).await.unwrap();
    assert!(rows.iter().any(|r| r.area == "Social alerts" && r.key == "clips_enabled"));
}

#[sqlx::test(migrations = "./migrations")]
async fn feeds_are_added_edited_and_removed(pool: PgPool) {
    let id = add_feed(&pool, &new(1, "a"), &by()).await.unwrap().unwrap();
    let mut f = get_feed(&pool, 1, id).await.unwrap().unwrap();
    assert!(f.enabled && !f.primed && f.fails == 0);
    assert!(get_feed(&pool, 2, id).await.unwrap().is_none(), "another server can't see it");
    f.role_id = Some(30);
    f.kinds = "post".into();
    assert!(save_feed(&pool, &f, &by()).await.unwrap());
    assert_eq!(get_feed(&pool, 1, id).await.unwrap().unwrap().role_id, Some(30));
    let rows = list(&pool, 1, &ChangeFilter::default(), None, 50).await.unwrap();
    assert!(rows.iter().any(|r| r.key == "feed_added") && rows.iter().any(|r| r.key == "feed_role") && rows.iter().any(|r| r.key == "feed_kinds"));
    assert!(remove_feed(&pool, 1, id, &by()).await.unwrap() && !remove_feed(&pool, 1, id, &by()).await.unwrap());
}

#[sqlx::test(migrations = "./migrations")]
async fn a_server_can_follow_only_so_many(pool: PgPool) {
    for i in 0..MAX_FEEDS {
        assert!(add_feed(&pool, &new(1, &format!("f{i}")), &by()).await.unwrap().is_some());
    }
    assert!(add_feed(&pool, &new(1, "extra"), &by()).await.unwrap().is_none());
    assert!(add_feed(&pool, &new(2, "other"), &by()).await.unwrap().is_some(), "the limit is per server");
}

#[sqlx::test(migrations = "./migrations")]
async fn checks_back_off_and_prime(pool: PgPool) {
    let id = add_feed(&pool, &new(1, "a"), &by()).await.unwrap().unwrap();
    let now = Utc::now();
    assert_eq!(due(&pool, now, 10).await.unwrap().len(), 1, "a new feed is due at once");
    finish(&pool, id, Err("HTTP 500"), now + Duration::minutes(20)).await.unwrap();
    let f = get_feed(&pool, 1, id).await.unwrap().unwrap();
    assert_eq!((f.fails, f.last_error.as_str(), f.primed), (1, "HTTP 500", false));
    assert!(due(&pool, now, 10).await.unwrap().is_empty());
    finish(&pool, id, Ok(()), now).await.unwrap();
    let f = get_feed(&pool, 1, id).await.unwrap().unwrap();
    assert_eq!((f.fails, f.last_error.as_str(), f.primed), (0, "", true));
    let mut off = f.clone();
    off.enabled = false;
    save_feed(&pool, &off, &by()).await.unwrap();
    assert!(due(&pool, now + Duration::hours(1), 10).await.unwrap().is_empty(), "paused feeds are never due");
}

#[sqlx::test(migrations = "./migrations")]
async fn seen_items_and_deleted_feeds(pool: PgPool) {
    let id = add_feed(&pool, &new(1, "a"), &by()).await.unwrap().unwrap();
    let keys: Vec<String> = ["a", "b", "c"].iter().map(|s| s.to_string()).collect();
    mark_seen(&pool, id, &keys[..2]).await.unwrap();
    mark_seen(&pool, id, &keys[..2]).await.unwrap();
    let seen_now = seen(&pool, id, &keys).await.unwrap();
    assert!(seen_now.contains("a") && seen_now.contains("b") && !seen_now.contains("c"));
    remove_feed(&pool, 1, id, &by()).await.unwrap();
    assert!(seen(&pool, id, &keys).await.unwrap().is_empty(), "markers go with the feed");
}

#[sqlx::test(migrations = "./migrations")]
async fn live_state_and_bundling_and_templates(pool: PgPool) {
    let id = add_feed(&pool, &new(1, "a"), &by()).await.unwrap().unwrap();
    set_live(&pool, id, Utc::now(), "Chess", "Hello").await.unwrap();
    assert_eq!(miss_live(&pool, id).await.unwrap(), 1);
    assert_eq!(miss_live(&pool, id).await.unwrap(), 2);
    touch_live(&pool, id, "Go", "Hi").await.unwrap();
    let f = get_feed(&pool, 1, id).await.unwrap().unwrap();
    assert_eq!((f.live_misses, f.live_game.as_str()), (0, "Go"));
    clear_live(&pool, id).await.unwrap();
    assert!(get_feed(&pool, 1, id).await.unwrap().unwrap().live_since.is_none());

    let day_ago = Utc::now() - Duration::hours(24);
    assert!(find_post(&pool, 1, "t:abc", day_ago).await.unwrap().is_none());
    save_post(&pool, 1, "t:abc", &Posted { channel_id: 9, message_id: 70, platforms: "YouTube".into() }).await.unwrap();
    save_post(&pool, 1, "t:abc", &Posted { channel_id: 9, message_id: 70, platforms: "YouTube, X".into() }).await.unwrap();
    assert_eq!(find_post(&pool, 1, "t:abc", day_ago).await.unwrap().unwrap().platforms, "YouTube, X");
    assert!(find_post(&pool, 1, "t:abc", Utc::now() + Duration::hours(1)).await.unwrap().is_none(), "older than the window");

    assert!(set_template(&pool, 1, "youtube", Some("New: {title}"), &by()).await.unwrap());
    assert!(!set_template(&pool, 1, "youtube", Some("New: {title}"), &by()).await.unwrap(), "no change, no log row");
    assert_eq!(template(&pool, 1, "youtube").await.unwrap().as_deref(), Some("New: {title}"));
    assert!(set_template(&pool, 1, "youtube", None, &by()).await.unwrap());
    assert!(templates(&pool, 1).await.unwrap().is_empty());
    prune(&pool).await.unwrap();
}
