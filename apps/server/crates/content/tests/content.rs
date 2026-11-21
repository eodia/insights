//! Le contenu en natif, sur le vrai catalogue : chaque test supprime ce qu'il crée.

use axum::http::{Method, StatusCode};
use eodia_base::testing::{test_app, Caller};
use serde_json::{json, Value};
use std::sync::Arc;

#[tokio::test]
async fn input_is_checked_before_the_session() {
    let Some(app) = test_app(eodia_content::routes()).await else { return };
    let nobody = Caller { locale: Some("fr".into()), ..Caller::nobody() };
    let (status, body) = app.call(Method::DELETE, "/api/v1/folders/00000000-0000-4000-8000-000000000000", None, &nobody).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"]["message"], "Précisez mode=move ou mode=delete.");
    let (status, _) = app.post("/api/v1/folders", &json!({ "name": "" }), &nobody).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = app.get("/api/v1/search", &nobody).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = app.get("/api/v1/search?q=x", &nobody).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_dashboard_lives_and_dies_with_its_folder() {
    let Some(app) = test_app(eodia_content::routes()).await else { return };
    let app = Arc::new(app);
    let admin = app.login("admin@eodia.local", "").await;
    let analyste = app.login("analyste@eodia.local", "").await;

    let (status, folder) = app.post("/api/v1/folders", &json!({ "name": "Test contenu (Rust)" }), &admin).await;
    assert_eq!(status, StatusCode::OK, "{folder}");
    let folder = folder["id"].as_str().unwrap().to_string();
    let task = (app.clone(), admin.clone(), analyste, folder.clone());
    let result = tokio::spawn(async move {
        let (app, admin, analyste, folder) = task;
        let (status, d) = app
            .post(
                "/api/v1/dashboards",
                &json!({ "name": "Tableau de test", "folder": folder, "cards": [{ "id": "titre", "kind": "heading", "text": "Bonjour", "x": 0, "y": 0, "w": 24, "h": 2 }] }),
                &admin,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{d}");
        let d = d["id"].as_str().unwrap().to_string();
        let (status, q) = app
            .post(
                "/api/v1/questions",
                &json!({ "name": "Question de test", "dashboard": d, "query": { "kind": "sql", "sql": "select 1" }, "visualization": { "type": "table" } }),
                &admin,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{q}");
        assert_eq!(q["dashboard"]["id"], Value::String(d.clone()));

        let (status, got) = app.get(&format!("/api/v1/dashboards/{d}"), &admin).await;
        assert_eq!(status, StatusCode::OK);
        let cards = got["cards"].as_array().unwrap();
        assert_eq!(cards.len(), 2);
        assert_eq!(cards[1]["question"], q["id"]);
        assert_eq!(cards[1]["tab"], Value::Null);

        let (status, _) = app.post(&format!("/api/v1/dashboards/{d}/comments"), &json!({ "card": "titre", "body": "  Un mot  " }), &admin).await;
        assert_eq!(status, StatusCode::OK);
        let (_, comments) = app.get(&format!("/api/v1/dashboards/{d}/comments"), &analyste).await;
        assert_eq!(comments[0]["body"], "Un mot");
        let (status, _) = app.post(&format!("/api/v1/dashboards/{d}/comments"), &json!({ "card": "nope", "body": "x" }), &admin).await;
        assert_eq!(status, StatusCode::NOT_FOUND);

        let (status, _) = app.call(Method::PATCH, &format!("/api/v1/dashboards/{d}"), Some(&json!({ "name": "Renommé" })), &admin).await;
        assert_eq!(status, StatusCode::OK);
        let (_, versions) = app.get(&format!("/api/v1/dashboards/{d}/versions"), &admin).await;
        assert!(versions.as_array().is_some_and(|v| !v.is_empty()), "{versions}");

        let (status, _) = app.call(Method::DELETE, &format!("/api/v1/folders/{folder}?mode=delete"), None, &admin).await;
        assert_eq!(status, StatusCode::OK);
        let (status, _) = app.get(&format!("/api/v1/dashboards/{d}"), &admin).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        let (status, _) = app.get(&format!("/api/v1/questions/{}", q["id"].as_str().unwrap()), &admin).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    });
    let outcome = result.await;
    app.call(Method::DELETE, &format!("/api/v1/folders/{folder}?mode=delete"), None, &admin).await;
    if let Err(e) = outcome {
        std::panic::resume_unwind(e.into_panic());
    }
}

#[tokio::test]
async fn a_personal_dashboard_is_hidden_until_shared() {
    let Some(app) = test_app(eodia_content::routes()).await else { return };
    let app = Arc::new(app);
    let admin = app.login("admin@eodia.local", "").await;
    let analyste = app.login("analyste@eodia.local", "").await;
    let (status, d) = app.post("/api/v1/dashboards", &json!({ "name": "Tableau personnel de test" }), &admin).await;
    assert_eq!(status, StatusCode::OK, "{d}");
    let d = d["id"].as_str().unwrap().to_string();
    let task = (app.clone(), admin.clone(), analyste, d.clone());
    let result = tokio::spawn(async move {
        let (app, admin, analyste, d) = task;
        let (status, _) = app.get(&format!("/api/v1/dashboards/{d}"), &analyste).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        let db = app.st.db().await.expect("catalogue");
        let row = db.query_one("SELECT id::text FROM app_user WHERE email = $1", &[&"analyste@eodia.local"]).await.expect("analyste");
        let me: String = row.get(0);
        let share = json!({ "item_kind": "dashboard", "item_id": d, "principal_kind": "user", "principal_id": me, "access": "view" });
        {
            let (status, _) = app.post("/api/v1/shares", &share, &admin).await;
            assert_eq!(status, StatusCode::OK);
            let (status, got) = app.get(&format!("/api/v1/dashboards/{d}"), &analyste).await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(got["access"], "view");
            let (status, _) = app.call(Method::PATCH, &format!("/api/v1/dashboards/{d}"), Some(&json!({ "name": "Non" })), &analyste).await;
            assert_eq!(status, StatusCode::FORBIDDEN);
            let (_, shares) = app.get(&format!("/api/v1/shares/dashboard/{d}"), &admin).await;
            let id = shares[0]["id"].as_str().unwrap().to_string();
            let (status, _) = app.call(Method::DELETE, &format!("/api/v1/shares/{id}"), None, &admin).await;
            assert_eq!(status, StatusCode::OK);
        }
    });
    let outcome = result.await;
    app.call(Method::DELETE, &format!("/api/v1/dashboards/{d}"), None, &admin).await;
    if let Err(e) = outcome {
        std::panic::resume_unwind(e.into_panic());
    }
}

