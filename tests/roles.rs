use aio_bot::changes::{list, ChangeBy, ChangeFilter, Source};
use aio_bot::utility::roles::store::*;
use sqlx::PgPool;

fn by() -> ChangeBy {
    ChangeBy { user: 5, source: Source::Slash }
}

fn menu(name: &str) -> Menu {
    Menu { id: 0, guild_id: 1, name: name.into(), kind: "buttons".into(), mode: "any".into(), channel_id: Some(9), message_id: None, title: "Pick".into(), text: "Press".into() }
}

fn resp(kind: &str, trigger: &str) -> Response {
    Response {
        id: 0, guild_id: 1, kind: kind.into(), trigger: trigger.into(), matching: "contains".into(), text: "hi".into(), embed: false, title: String::new(), colour: 0xbaa3ff,
        reply: true, delete_trigger: false, cooldown_secs: 5, channels: vec![], roles: vec![], enabled: true, uses: 0,
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn menus_roundtrip_with_roles_logged(pool: PgPool) {
    let roles = vec![MenuRole { role_id: 10, emoji: "🎨".into() }, MenuRole { role_id: 11, emoji: String::new() }];
    let id = save_menu(&pool, &menu("colours"), &roles, &by()).await.unwrap();
    let m = get_menu(&pool, 1, id).await.unwrap().unwrap();
    assert_eq!((m.name.as_str(), m.channel_id), ("colours", Some(9)));
    assert_eq!(menu_roles(&pool, id).await.unwrap(), roles);
    // Saving with the id updates in place and replaces the roles.
    let mut m2 = m.clone();
    m2.mode = "one".into();
    save_menu(&pool, &m2, &roles[..1], &by()).await.unwrap();
    assert_eq!(menu_roles(&pool, id).await.unwrap().len(), 1);
    assert_eq!(menus(&pool, 1).await.unwrap().len(), 1);
    set_menu_message(&pool, id, 1234).await.unwrap();
    assert_eq!(get_menu(&pool, 1, id).await.unwrap().unwrap().message_id, Some(1234));
    assert!(delete_menu(&pool, 1, id, &by()).await.unwrap());
    assert!(!delete_menu(&pool, 1, id, &by()).await.unwrap());
    assert!(menu_roles(&pool, id).await.unwrap().is_empty());
    let rows = list(&pool, 1, &ChangeFilter::default(), None, 50).await.unwrap();
    assert!(rows.iter().all(|r| r.area == "Role menus") && rows.len() >= 3, "{}", rows.len());
}

#[sqlx::test(migrations = "./migrations")]
async fn responses_roundtrip_and_prefix(pool: PgPool) {
    assert_eq!(prefix(&pool, 1).await.unwrap(), "!");
    set_prefix(&pool, 1, "?", &by()).await.unwrap();
    assert_eq!(prefix(&pool, 1).await.unwrap(), "?");
    let id = save_response(&pool, &resp("command", "rules"), &by()).await.unwrap();
    save_response(&pool, &resp("tag", "rules"), &by()).await.unwrap();
    assert_eq!(responses(&pool, 1).await.unwrap().len(), 2);
    let mut r = get_response(&pool, 1, id).await.unwrap().unwrap();
    r.text = "changed".into();
    assert_eq!(save_response(&pool, &r, &by()).await.unwrap(), id);
    assert_eq!(get_response(&pool, 1, id).await.unwrap().unwrap().text, "changed");
    bump_uses(&pool, id).await.unwrap();
    assert_eq!(get_response(&pool, 1, id).await.unwrap().unwrap().uses, 1);
    assert!(delete_response(&pool, 1, id, &by()).await.unwrap());
    assert!(!delete_response(&pool, 1, id, &by()).await.unwrap());
    let rows = list(&pool, 1, &ChangeFilter::default(), None, 50).await.unwrap();
    assert!(rows.iter().any(|r| r.area == "Responses"));
}

#[sqlx::test(migrations = "./migrations")]
async fn saving_a_missing_id_is_an_error_not_an_insert(pool: PgPool) {
    let mut m = menu("ghost");
    m.id = 9_999;
    assert!(save_menu(&pool, &m, &[MenuRole { role_id: 1, emoji: String::new() }], &by()).await.is_err());
    let mut r = resp("tag", "ghost");
    r.id = 9_999;
    assert!(save_response(&pool, &r, &by()).await.is_err());
    assert!(menus(&pool, 1).await.unwrap().is_empty() && responses(&pool, 1).await.unwrap().is_empty());
    let id = save_menu(&pool, &menu("m"), &[MenuRole { role_id: 1, emoji: String::new() }], &by()).await.unwrap();
    set_menu_message(&pool, id, 5).await.unwrap();
    clear_menu_message(&pool, id).await.unwrap();
    assert_eq!(get_menu(&pool, 1, id).await.unwrap().unwrap().message_id, None);
}

#[sqlx::test(migrations = "./migrations")]
async fn stickies_roundtrip(pool: PgPool) {
    let s = Sticky { guild_id: 1, channel_id: 7, text: "Read the rules".into(), embed: false, title: String::new(), colour: 0xbaa3ff, message_id: None };
    save_sticky(&pool, &s, &by()).await.unwrap();
    let mut s2 = s.clone();
    s2.text = "New".into();
    save_sticky(&pool, &s2, &by()).await.unwrap();
    assert_eq!(stickies(&pool, 1).await.unwrap().len(), 1);
    set_sticky_message(&pool, 1, 7, Some(55)).await.unwrap();
    assert_eq!(get_sticky(&pool, 7).await.unwrap().unwrap().message_id, Some(55));
    assert!(delete_sticky(&pool, 1, 7, &by()).await.unwrap());
    assert!(get_sticky(&pool, 7).await.unwrap().is_none());
}
