use aio_bot::changes::{list, ChangeBy, ChangeFilter, Source};
use aio_bot::utility::voice::store::*;
use sqlx::PgPool;

fn by() -> ChangeBy {
    ChangeBy { user: 5, source: Source::Slash }
}

#[sqlx::test(migrations = "./migrations")]
async fn creators_and_rooms(pool: PgPool) {
    let c = Creator { guild_id: 1, channel_id: 10, template: "{user}'s room".into(), user_limit: 0 };
    save_creator(&pool, &c, &by()).await.unwrap();
    save_creator(&pool, &Creator { user_limit: 4, ..c.clone() }, &by()).await.unwrap();
    assert_eq!(get_creator(&pool, 10).await.unwrap().unwrap().user_limit, 4);
    assert_eq!(creators(&pool, 1).await.unwrap().len(), 1);
    add_room(&pool, 100, 1, 7, 10).await.unwrap();
    add_room(&pool, 100, 1, 8, 10).await.unwrap();
    assert_eq!(room(&pool, 100).await.unwrap().unwrap().owner_id, 7, "first owner kept");
    assert_eq!(rooms(&pool, 1).await.unwrap().len(), 1);
    assert!(delete_room(&pool, 100).await.unwrap() && !delete_room(&pool, 100).await.unwrap());
    assert!(remove_creator(&pool, 1, 10, &by()).await.unwrap() && !remove_creator(&pool, 1, 10, &by()).await.unwrap());
    let rows = list(&pool, 1, &ChangeFilter::default(), None, 50).await.unwrap();
    assert!(rows.iter().any(|r| r.area == "Temp voice" && r.key == "user_limit"));
}

#[sqlx::test(migrations = "./migrations")]
async fn links_roundtrip(pool: PgPool) {
    let l = VoiceLink { guild_id: 1, channel_id: 20, label: "Lounge".into() };
    save_link(&pool, &l, &by()).await.unwrap();
    save_link(&pool, &VoiceLink { label: "Hang out".into(), ..l.clone() }, &by()).await.unwrap();
    assert_eq!(links(&pool, 1).await.unwrap()[0].label, "Hang out");
    assert!(remove_link(&pool, 1, 20, &by()).await.unwrap() && !remove_link(&pool, 1, 20, &by()).await.unwrap());
    let rows = list(&pool, 1, &ChangeFilter::default(), None, 50).await.unwrap();
    assert!(rows.iter().any(|r| r.area == "Voice links"));
}

#[sqlx::test(migrations = "./migrations")]
async fn backups_limits_and_log(pool: PgPool) {
    let id = create_backup(&pool, 1, "a", &by(), (2, 1, 3), "{\"x\":1}", 2).await.unwrap().unwrap();
    assert_eq!(create_backup(&pool, 1, "a", &by(), (0, 0, 0), "{}", 2).await.unwrap(), None, "name taken");
    assert!(create_backup(&pool, 1, "b", &by(), (0, 0, 0), "{}", 2).await.unwrap().is_some());
    assert_eq!(create_backup(&pool, 1, "c", &by(), (0, 0, 0), "{}", 2).await.unwrap(), None, "limit");
    assert!(create_backup(&pool, 2, "a", &by(), (0, 0, 0), "{}", 2).await.unwrap().is_some(), "other guild has its own");
    let info = backups(&pool, 1).await.unwrap();
    assert_eq!(info.len(), 2);
    let b = get_backup(&pool, 1, "a").await.unwrap().unwrap();
    assert_eq!((b.id, b.roles_n, b.categories_n, b.channels_n, b.data.as_str()), (id, 2, 1, 3, "{\"x\":1}"));
    assert!(get_backup_by_id(&pool, 2, id).await.unwrap().is_none(), "other guilds can't read it");
    log_restore(&pool, 1, "a", "2 roles", &by()).await.unwrap();
    assert!(delete_backup(&pool, 1, "a", &by()).await.unwrap() && !delete_backup(&pool, 1, "a", &by()).await.unwrap());
    let rows = list(&pool, 1, &ChangeFilter::default(), None, 50).await.unwrap();
    assert!(rows.iter().any(|r| r.area == "Backups" && r.key == "restored"));
    let (p1, p2, b1, b2) = (pool.clone(), pool.clone(), by(), by());
    let (x, y) = tokio::join!(create_backup(&p1, 3, "n1", &b1, (0, 0, 0), "{}", 1), create_backup(&p2, 3, "n2", &b2, (0, 0, 0), "{}", 1));
    assert_eq!([x.unwrap(), y.unwrap()].iter().filter(|r| r.is_some()).count(), 1, "the limit holds under two quick saves");
}
