//! Connexion, session et `me` sur le vrai catalogue (ignorés quand il ne répond pas).

use axum::http::{Method, StatusCode};
use eodia_base::testing::{test_app, Caller};
use serde_json::json;

const ADMIN: &str = "admin@eodia.local";
const PASSWORD: &str = "eodia-insights";

fn session_of(headers: &axum::http::HeaderMap) -> Option<String> {
    headers.get_all("set-cookie").iter().filter_map(|v| v.to_str().ok()).find_map(|c| {
        let (pair, _) = c.split_once(';').unwrap_or((c, ""));
        let (name, value) = pair.split_once('=')?;
        (name == eodia_base::actor::SESSION_COOKIE && !value.is_empty()).then(|| value.to_string())
    })
}

#[tokio::test]
async fn login_me_logout() {
    let Some(app) = test_app(eodia_admin::routes()).await else { return };
    let (status, headers, body) =
        app.raw(Method::POST, "/api/auth/login", Some(&json!({ "email": ADMIN, "password": PASSWORD })), &Caller::nobody()).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let token = session_of(&headers).expect("cookie de session");
    let who = Caller { cookie: Some(token), ..Caller::default() };

    let (status, me) = app.get("/api/v1/me", &who).await;
    assert_eq!(status, StatusCode::OK, "{me}");
    assert_eq!(me["email"], ADMIN);

    let (status, _) = app.post("/api/auth/logout", &json!({}), &who).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = app.get("/api/v1/me", &who).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn refuses_wrong_password_and_bad_input() {
    let Some(app) = test_app(eodia_admin::routes()).await else { return };
    let (status, body) = app.post("/api/auth/login", &json!({ "email": ADMIN, "password": "pas-le-bon" }), &Caller::nobody()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
    assert!(body["error"]["code"].is_string(), "{body}");

    let (status, body) = app.post("/api/auth/login", &json!({ "email": "x" }), &Caller::nobody()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}

#[tokio::test]
async fn me_needs_a_session() {
    let Some(app) = test_app(eodia_admin::routes()).await else { return };
    let (status, body) = app.get("/api/v1/me", &Caller::nobody()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
}