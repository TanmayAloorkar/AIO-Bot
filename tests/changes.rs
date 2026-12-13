use aio_bot::changes::*;
use chrono::{Duration, Utc};
use sqlx::PgPool;

struct Two {
    a: i32,
    b: i32,
}

impl Audited for Two {
    const AREA: &'static str = "Test";
    fn fields(&self) -> Vec<(&'static str, String)> {
        vec![("a", self.a.to_string()), ("b", self.b.to_string())]
    }
}

#[test]
fn diff_lists_only_changed_fields() {
    let d = diff(&Two { a: 1, b: 1 }, &Two { a: 1, b: 2 });
    assert_eq!(d, vec![("b", "1".to_string(), "2".to_string())]);
}

fn by(user: i64, source: Source) -> ChangeBy {
    ChangeBy { user, source }
}

async fn rec(pool: &PgPool, guild: i64, source: Source, key: &'static str) {
    let mut c = pool.acquire().await.unwrap();
    record(&mut c, guild, &by(5, source), "Test", &[(key, "x".into(), "y".into())]).await.unwrap();
}

#[sqlx::test(migrations = "./migrations")]
async fn record_and_list_newest_first(pool: PgPool) {
    rec(&pool, 1, Source::Slash, "k1").await;
    rec(&pool, 1, Source::Panel, "k2").await;
    rec(&pool, 1, Source::Dashboard, "k3").await;
    rec(&pool, 2, Source::Slash, "other").await;
    let all = list(&pool, 1, &ChangeFilter::default(), None, 50).await.unwrap();
    assert_eq!(all.iter().map(|c| c.key.as_str()).collect::<Vec<_>>(), ["k3", "k2", "k1"]);
    assert_eq!(all[0].source, "dashboard");
    let older = list(&pool, 1, &ChangeFilter::default(), Some(all[0].id), 50).await.unwrap();
    assert_eq!(older.len(), 2);
    let panel = list(&pool, 1, &ChangeFilter { source: Some("panel".into()), ..Default::default() }, None, 50).await.unwrap();
    assert_eq!(panel.len(), 1);
    assert_eq!(panel[0].key, "k2");
    assert_eq!(count_since(&pool, 1, Utc::now() - Duration::days(1)).await.unwrap(), 3);
}

#[sqlx::test(migrations = "./migrations")]
async fn prune_drops_old_rows(pool: PgPool) {
    rec(&pool, 1, Source::Slash, "new").await;
    rec(&pool, 1, Source::Slash, "old").await;
    sqlx::query("UPDATE settings_changes SET at = now() - interval '181 days' WHERE key = 'old'").execute(&pool).await.unwrap();
    assert_eq!(prune(&pool, Utc::now() - Duration::days(180)).await.unwrap(), 1);
    let left = list(&pool, 1, &ChangeFilter::default(), None, 50).await.unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].key, "new");
}

#[sqlx::test(migrations = "./migrations")]
async fn settings_save_records_diff(pool: PgPool) {
    let mut s = aio_bot::settings::get_or_create(&pool, 1).await.unwrap();
    s.mod_roles = vec![7];
    aio_bot::settings::save(&pool, &s, &by(5, Source::Slash)).await.unwrap();
    let rows = list(&pool, 1, &ChangeFilter::default(), None, 50).await.unwrap();
    assert_eq!(rows.len(), 1);
    let r = &rows[0];
    assert_eq!((r.area.as_str(), r.key.as_str(), r.old.as_str(), r.new.as_str(), r.source.as_str(), r.user_id), ("Moderation", "mod_roles", "—", "<@&7>", "/config", 5));
    aio_bot::settings::save(&pool, &s, &by(5, Source::Slash)).await.unwrap();
    assert_eq!(list(&pool, 1, &ChangeFilter::default(), None, 50).await.unwrap().len(), 1, "unchanged save adds nothing");
}

#[sqlx::test(migrations = "./migrations")]
async fn save_bumps_updated_at(pool: PgPool) {
    let s = aio_bot::settings::get_or_create(&pool, 1).await.unwrap();
    let before = updated_at(&pool, SettingsTable::Guild, 1).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    aio_bot::settings::save(&pool, &s, &by(5, Source::Panel)).await.unwrap();
    assert!(updated_at(&pool, SettingsTable::Guild, 1).await.unwrap() > before);
}

#[test]
fn source_names() {
    assert_eq!(Source::Dashboard.as_str(), "dashboard");
    assert_eq!(Source::Panel.as_str(), "panel");
    assert_eq!(Source::Slash.as_str(), "/config");
}

#[sqlx::test(migrations = "./migrations")]
async fn overrides_set_load_reset(pool: PgPool) {
    use aio_bot::moderation::access::{load, set, CommandKey};
    set(&pool, 1, CommandKey::Kick, Some(vec![2]), &by(5, Source::Dashboard)).await.unwrap();
    assert_eq!(load(&pool, 1).await.unwrap().0.get(&CommandKey::Kick), Some(&vec![2]));
    set(&pool, 1, CommandKey::Kick, None, &by(5, Source::Slash)).await.unwrap();
    assert!(load(&pool, 1).await.unwrap().0.is_empty());
    let rows = list(&pool, 1, &ChangeFilter::default(), None, 50).await.unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!((rows[1].area.as_str(), rows[1].key.as_str(), rows[1].old.as_str(), rows[1].new.as_str(), rows[1].source.as_str()), ("Permissions", "/kick", "all mod roles", "<@&2>", "dashboard"));
    assert_eq!(rows[0].new, "all mod roles");
}

#[sqlx::test(migrations = "./migrations")]
async fn other_writers_log_changes(pool: PgPool) {
    use aio_bot::automod::rules::{WordEntry, WordKind};
    use aio_bot::protection::store::{get_settings, save_settings, set_nuke_enabled, trust_add, trust_remove, TrustKind};
    let b = by(5, Source::Slash);
    let stale = get_settings(&pool, 1).await.unwrap();
    set_nuke_enabled(&pool, 1, true, &b).await.unwrap();
    set_nuke_enabled(&pool, 1, true, &b).await.unwrap();
    // A save from a copy read before anti-nuke was turned on must not log nuke_enabled.
    save_settings(&pool, &stale, &b).await.unwrap();
    assert!(trust_add(&pool, 1, TrustKind::Role, 9, &b).await.unwrap());
    assert!(!trust_add(&pool, 1, TrustKind::Role, 9, &b).await.unwrap());
    assert!(trust_remove(&pool, 1, TrustKind::Role, 9, &b).await.unwrap());
    let w = WordEntry { kind: WordKind::Whole, pattern: "bad".into() };
    assert_eq!(aio_bot::automod::store::add_words(&pool, 1, &[w.clone(), w.clone()], &b).await.unwrap(), 1);
    assert_eq!(aio_bot::automod::store::remove_words(&pool, 1, &[w], &b).await.unwrap(), 1);
    assert!(aio_bot::automod::store::add_site(&pool, 1, "youtube.com", &b).await.unwrap());
    assert!(aio_bot::automod::store::remove_site(&pool, 1, "youtube.com", &b).await.unwrap());
    let rows = list(&pool, 1, &ChangeFilter::default(), None, 50).await.unwrap();
    let keys: Vec<(&str, &str, &str, &str)> = rows.iter().rev().map(|r| (r.area.as_str(), r.key.as_str(), r.old.as_str(), r.new.as_str())).collect();
    assert_eq!(
        keys,
        vec![
            ("Protection", "nuke_enabled", "false", "true"),
            ("Protection", "trusted role", "—", "<@&9>"),
            ("Protection", "trusted role", "<@&9>", "—"),
            ("AutoMod // words", "word", "—", "bad"),
            ("AutoMod // words", "word", "bad", "—"),
            ("AutoMod // links", "allowed site", "—", "youtube.com"),
            ("AutoMod // links", "allowed site", "youtube.com", "—"),
        ]
    );
}
