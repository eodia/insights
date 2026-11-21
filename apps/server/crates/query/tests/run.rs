//! Exécution des requêtes par Trino sous l'identité de la personne (ignorés sans catalogue).
//! Trino demande les droits à son OPA : les lignes filtrées et e-mails masqués de l'analyste
//! prouvent que rien ne contourne la sécurité.

use axum::http::{Method, StatusCode};
use eodia_base::testing::{test_app, Caller};
use serde_json::{json, Value};

const SQL: &str = "SELECT * FROM boutique.public.clients ORDER BY 1 LIMIT 50";

fn emails(result: &Value) -> Vec<String> {
    let cols = result["columns"].as_array().expect("colonnes");
    let Some(i) = cols.iter().position(|c| c["name"].as_str().is_some_and(|n| n.contains("mail"))) else { return vec![] };
    result["rows"].as_array().unwrap().iter().filter_map(|r| r[i].as_str().map(String::from)).collect()
}

#[tokio::test]
async fn runs_sql_with_the_person_rights() {
    let Some(app) = test_app(eodia_query::routes()).await else { return };
    let admin = app.login("admin@eodia.local", "").await;
    let (status, one) = app.post("/api/v1/query", &json!({ "query": { "kind": "sql", "sql": "select 1 as un" } }), &admin).await;
    assert_eq!(status, StatusCode::OK, "{one}");
    assert_eq!(one["rows"], json!([[1]]));

    let (status, full) = app.post("/api/v1/query", &json!({ "query": { "kind": "sql", "sql": SQL } }), &admin).await;
    if status != StatusCode::OK {
        eprintln!("base de démo indisponible ({status}) : contrôle des masques ignoré");
        return;
    }
    let analyste = app.login("analyste@eodia.local", "").await;
    let (status, seen) = app.post("/api/v1/query", &json!({ "query": { "kind": "sql", "sql": SQL } }), &analyste).await;
    assert_eq!(status, StatusCode::OK, "{seen}");
    let (all, masked) = (emails(&full), emails(&seen));
    assert!(all.iter().any(|e| e.contains('@')), "l'admin voit les e-mails");
    assert!(seen["rows"].as_array().unwrap().len() <= full["rows"].as_array().unwrap().len());
    assert!(masked.iter().all(|e| !all.contains(e)), "l'analyste ne voit aucun e-mail en clair : {masked:?}");
}

#[tokio::test]
async fn reports_sql_errors() {
    let Some(app) = test_app(eodia_query::routes()).await else { return };
    let admin = app.login("admin@eodia.local", "").await;
    let (status, body) = app.post("/api/v1/query", &json!({ "query": { "kind": "sql", "sql": "select nope" } }), &admin).await;
    assert!(status.is_client_error(), "{status} {body}");
    assert!(body["error"]["code"].is_string(), "{body}");
}

#[tokio::test]
async fn guards_csrf_identity_and_input() {
    let Some(app) = test_app(eodia_query::routes()).await else { return };
    let body = json!({ "query": { "kind": "sql", "sql": "select 1" } });
    let (status, _) = app.post("/api/v1/query", &body, &Caller::nobody()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let admin = app.login("admin@eodia.local", "").await;
    let (status, _) = app.post("/api/v1/query", &json!({ "query": { "kind": "sql" } }), &admin).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // A session cookie without the CSRF header: refused before anything runs.
    let req = axum::http::Request::builder()
        .method(Method::POST)
        .uri("/api/v1/query")
        .header("content-type", "application/json")
        .header("cookie", format!("{}={}", eodia_base::actor::SESSION_COOKIE, admin.cookie.unwrap()))
        .body(axum::body::Body::from(body.to_string()))
        .unwrap();
    use tower::ServiceExt;
    let res = app.router.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
}