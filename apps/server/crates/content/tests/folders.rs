//! Tant que ce crate ne déclare pas une route, le harnais la relaie à Node (:4100) comme le
//! serveur : ce test reste vrai une fois la route portée, et la parité le confirme.

use axum::http::StatusCode;
use eodia_base::testing::{test_app, Caller};

#[tokio::test]
async fn folders_answer_for_a_person() {
    let Some(app) = test_app(eodia_content::routes()).await else { return };
    let admin = app.login("admin@eodia.local", "").await;
    let (status, body) = app.get("/api/v1/folders", &admin).await;
    if status == StatusCode::BAD_GATEWAY {
        eprintln!("API Node injoignable : test ignoré");
        return;
    }
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.is_array() || body.is_object(), "{body}");
    let (status, _) = app.get("/api/v1/folders", &Caller::nobody()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}