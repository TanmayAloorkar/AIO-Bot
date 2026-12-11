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
