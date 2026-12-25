use aio_bot::web::{router, WebConfig, WebState};
use std::sync::Arc;

pub fn cfg() -> WebConfig {
    WebConfig { url: "http://localhost:8080".into(), port: 0, client_id: "1".into(), client_secret: "s".into(), secure_cookie: false }
}

/// Serves the router on a free local port; returns its base URL.
pub async fn serve(state: WebState) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router(state)).await.unwrap() });
    format!("http://{addr}")
}

fn lazy_state() -> WebState {
    let db = sqlx::postgres::PgPoolOptions::new().connect_lazy("postgres://unused@127.0.0.1/unused").unwrap();
    WebState { cfg: Arc::new(cfg()), db, bot: None }
}

#[tokio::test]
async fn healthz_and_404() {
    let base = serve(lazy_state()).await;
    let r = reqwest::get(format!("{base}/healthz")).await.unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.headers()["x-frame-options"], "DENY");
    assert_eq!(r.text().await.unwrap(), "ok");
    let r = reqwest::get(format!("{base}/nope")).await.unwrap();
    assert_eq!(r.status(), 404);
    let css = reqwest::get(format!("{base}/assets/app.css")).await.unwrap();
    assert!(css.headers()["content-type"].to_str().unwrap().starts_with("text/css"));
}

use aio_bot::web::store::*;
use chrono::Utc;
use sqlx::PgPool;

#[sqlx::test(migrations = "./migrations")]
async fn state_single_use(pool: PgPool) {
    let s = new_state(&pool).await.unwrap();
    assert!(s.len() >= 64);
    assert!(take_state(&pool, &s).await.unwrap());
    assert!(!take_state(&pool, &s).await.unwrap());
    let old = new_state(&pool).await.unwrap();
    sqlx::query("UPDATE oauth_states SET created_at = now() - interval '11 minutes' WHERE state = $1").bind(&old).execute(&pool).await.unwrap();
    assert!(!take_state(&pool, &old).await.unwrap());
}

#[sqlx::test(migrations = "./migrations")]
async fn session_expires_and_renews(pool: PgPool) {
    let s = create_session(&pool, 1, 5).await.unwrap();
    assert_ne!(s.id, s.csrf);
    sqlx::query("UPDATE dashboard_sessions SET expires_at = now() + interval '1 hour' WHERE id = $1").bind(&s.id).execute(&pool).await.unwrap();
    let live = session(&pool, &s.id).await.unwrap().unwrap();
    assert!(live.expires_at > Utc::now() + chrono::Duration::days(6));
    sqlx::query("UPDATE dashboard_sessions SET expires_at = now() - interval '1 second' WHERE id = $1").bind(&s.id).execute(&pool).await.unwrap();
    assert!(session(&pool, &s.id).await.unwrap().is_none());
}

#[sqlx::test(migrations = "./migrations")]
async fn end_all_only_that_user(pool: PgPool) {
    let a1 = create_session(&pool, 1, 5).await.unwrap();
    let a2 = create_session(&pool, 1, 5).await.unwrap();
    let b = create_session(&pool, 1, 6).await.unwrap();
    end_all(&pool, 1, 5).await.unwrap();
    assert!(session(&pool, &a1.id).await.unwrap().is_none());
    assert!(session(&pool, &a2.id).await.unwrap().is_none());
    assert!(session(&pool, &b.id).await.unwrap().is_some());
    assert_eq!(recent_sign_ins(&pool, 1, 10).await.unwrap().iter().map(|r| r.0).collect::<Vec<_>>(), vec![6]);
    end_everyone(&pool, 1).await.unwrap();
    assert!(session(&pool, &b.id).await.unwrap().is_none());
}

#[sqlx::test(migrations = "./migrations")]
async fn dashboard_roles_saved_and_logged(pool: PgPool) {
    let by = aio_bot::changes::ChangeBy { user: 5, source: aio_bot::changes::Source::Dashboard };
    assert_eq!(get_roles(&pool, 1).await.unwrap().0, Vec::<i64>::new());
    set_roles(&pool, 1, &[7, 8], &by).await.unwrap();
    assert_eq!(get_roles(&pool, 1).await.unwrap().0, vec![7, 8]);
    let log = aio_bot::changes::list(&pool, 1, &Default::default(), None, 10).await.unwrap();
    assert_eq!((log[0].area.as_str(), log[0].new.as_str()), ("Dashboard access", "<@&7>, <@&8>"));
}

#[sqlx::test(migrations = "./migrations")]
async fn callback_with_bad_state_is_403(pool: PgPool) {
    let base = serve(WebState { cfg: Arc::new(cfg()), db: pool, bot: None }).await;
    let r = reqwest::get(format!("{base}/auth/callback?code=x&state=forged")).await.unwrap();
    assert_eq!(r.status(), 403);
    let none = reqwest::get(format!("{base}/auth/callback?code=x")).await.unwrap();
    assert_eq!(none.status(), 403);
}

#[sqlx::test(migrations = "./migrations")]
async fn signed_out_pages_redirect_to_login(pool: PgPool) {
    let base = serve(WebState { cfg: Arc::new(cfg()), db: pool, bot: None }).await;
    let client = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build().unwrap();
    let r = client.get(format!("{base}/")).send().await.unwrap();
    assert_eq!(r.status(), 303);
    assert_eq!(r.headers()["location"], "/login");
    let r = client.get(format!("{base}/auth/start")).send().await.unwrap();
    let to = r.headers()["location"].to_str().unwrap().to_string();
    assert!(to.starts_with("https://discord.com/oauth2/authorize?"), "{to}");
    assert!(to.contains("scope=identify") && to.contains("state=") && to.contains("redirect_uri=http%3A%2F%2Flocalhost%3A8080%2Fauth%2Fcallback"), "{to}");
    let login = client.get(format!("{base}/login")).send().await.unwrap();
    assert_eq!(login.status(), 200);
}

#[sqlx::test(migrations = "./migrations")]
async fn permissions_save_conflict_refused(pool: PgPool) {
    use aio_bot::changes::{updated_at, SettingsTable};
    use aio_bot::moderation::access::{set, CommandKey};
    use aio_bot::web::pages::check_versions;
    let tables = [SettingsTable::Guild, SettingsTable::CommandOverrides];
    aio_bot::settings::get_or_create(&pool, 1).await.unwrap();
    let mut loaded = vec![];
    for t in tables {
        loaded.push((t, updated_at(&pool, t, 1).await.unwrap().timestamp_micros()));
    }
    assert_eq!(check_versions(&pool, 1, &loaded, &["Moderation", "Permissions"]).await.unwrap(), None);
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    let by = aio_bot::changes::ChangeBy { user: 5, source: aio_bot::changes::Source::Dashboard };
    set(&pool, 1, CommandKey::Kick, Some(vec![]), &by).await.unwrap();
    let c = check_versions(&pool, 1, &loaded, &["Moderation", "Permissions"]).await.unwrap().expect("conflict");
    assert_eq!(c.user, Some(5));
    let log = aio_bot::changes::list(&pool, 1, &Default::default(), None, 10).await.unwrap();
    assert_eq!(log[0].source, "dashboard");
}

#[sqlx::test(migrations = "./migrations")]
async fn changes_page_paginates(pool: PgPool) {
    use aio_bot::changes::*;
    let by = ChangeBy { user: 5, source: Source::Panel };
    let mut c = pool.acquire().await.unwrap();
    for i in 0..60 {
        record(&mut c, 1, &by, "Test", &[("k", i.to_string(), (i + 1).to_string())]).await.unwrap();
    }
    let (rows, next) = aio_bot::web::pages::changes::page_data(&pool, 1, &ChangeFilter::default(), None).await.unwrap();
    assert_eq!(rows.len(), 50);
    assert_eq!(next, Some(rows[49].id));
    let html = aio_bot::web::pages::changes::render(&rows, next, &ChangeFilter::default(), &[], &[], &Default::default(), Utc::now());
    assert!(html.contains(&format!("before={}", rows[49].id)), "load more link");
    let (rest, more) = aio_bot::web::pages::changes::page_data(&pool, 1, &ChangeFilter::default(), next).await.unwrap();
    assert_eq!((rest.len(), more), (10, None));
}

#[sqlx::test(migrations = "./migrations")]
async fn prune_drops_expired_sessions(pool: PgPool) {
    let live = create_session(&pool, 1, 5).await.unwrap();
    let dead = create_session(&pool, 1, 6).await.unwrap();
    sqlx::query("UPDATE dashboard_sessions SET expires_at = now() - interval '1 minute' WHERE id = $1").bind(&dead.id).execute(&pool).await.unwrap();
    let fresh = new_state(&pool).await.unwrap();
    let old = new_state(&pool).await.unwrap();
    sqlx::query("UPDATE oauth_states SET created_at = now() - interval '11 minutes' WHERE state = $1").bind(&old).execute(&pool).await.unwrap();
    assert_eq!(prune(&pool).await.unwrap(), 2);
    assert!(session(&pool, &live.id).await.unwrap().is_some());
    assert!(take_state(&pool, &fresh).await.unwrap());
}

#[sqlx::test(migrations = "./migrations")]
async fn daily_prune_keeps_recent(pool: PgPool) {
    sqlx::query("INSERT INTO automod_hits (guild_id, day, kind, hits) VALUES (1, CURRENT_DATE - 91, 'links', 1), (1, CURRENT_DATE - 89, 'links', 1)").execute(&pool).await.unwrap();
    aio_bot::scheduler::daily_prune(&pool).await;
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM automod_hits").fetch_one(&pool).await.unwrap();
    assert_eq!(left, 1);
}

#[sqlx::test(migrations = "./migrations")]
async fn callback_needs_state_from_this_browser(pool: PgPool) {
    let base = serve(WebState { cfg: Arc::new(cfg()), db: pool, bot: None }).await;
    let client = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build().unwrap();
    let start = client.get(format!("{base}/auth/start")).send().await.unwrap();
    let cookie = start.headers()["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_string();
    let to = start.headers()["location"].to_str().unwrap().to_string();
    let state = to.split("state=").nth(1).unwrap().split('&').next().unwrap().to_string();
    // Someone else's valid state, without this browser's cookie: refused (login CSRF).
    let r = client.get(format!("{base}/auth/callback?code=x&state={state}")).send().await.unwrap();
    assert_eq!(r.status(), 403);
    // A fresh start in the same browser passes the binding (then stops: no bot in this test).
    let start = client.get(format!("{base}/auth/start")).send().await.unwrap();
    let cookie2 = start.headers()["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_string();
    let to = start.headers()["location"].to_str().unwrap().to_string();
    let state2 = to.split("state=").nth(1).unwrap().split('&').next().unwrap().to_string();
    assert_ne!(cookie, cookie2);
    let r = client.get(format!("{base}/auth/callback?code=x&state={state2}")).header("cookie", &cookie2).send().await.unwrap();
    assert_eq!(r.status(), 503);
    assert!(r.headers()["set-cookie"].to_str().unwrap().contains("Max-Age=0"), "binding cookie cleared");
}

#[sqlx::test(migrations = "./migrations")]
async fn moderation_pages_need_sign_in(pool: PgPool) {
    let base = serve(WebState { cfg: Arc::new(cfg()), db: pool, bot: None }).await;
    let client = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build().unwrap();
    for p in ["/cases", "/safety", "/automod?tab=rules&rule=fast", "/protection?tab=nuke", "/staff", "/members?tab=invites", "/roles?tab=commands", "/schedule?tab=autos", "/community?tab=forms", "/voice?tab=temp", "/engage?tab=questions", "/rewards?tab=levels", "/giveaways?tab=running", "/alerts?tab=feeds", "/fun?tab=trivia", "/economy?tab=shop", "/art"] {
        let r = client.get(format!("{base}{p}")).send().await.unwrap();
        assert_eq!(r.status(), 303, "GET {p}");
        assert_eq!(r.headers()["location"], "/login", "GET {p}");
        let r = client.post(format!("{base}{p}")).form(&[("csrf", "x"), ("fp", "x")]).send().await.unwrap();
        assert!(r.status() == 303 || r.status() == 403, "POST {p}: {}", r.status());
    }
}
