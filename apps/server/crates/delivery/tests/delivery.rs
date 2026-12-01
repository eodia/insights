//! Diffusion sur le vrai catalogue (ignorés quand il ne répond pas). Chaque test ne touche qu'à
//! ce qu'il crée — abonnements et alertes désactivés, liens, secret d'intégration `zz-rust-delivery-…`
//! — et le supprime ensuite : rien n'est jamais envoyé.

use axum::http::{Method, StatusCode};
use eodia_base::crypto::{b64url, encrypt, hmac_sha256, random_token};
use eodia_base::testing::{test_app, Caller, TestApp};
use serde_json::{json, Value};

const ADMIN: &str = "admin@eodia.local";
const ANALYST: &str = "analyste@eodia.local";

fn tag(what: &str) -> String {
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    format!("zz-rust-delivery-{what}-{n}")
}

async fn id_of(app: &TestApp, q: &str, arg: &str) -> String {
    let c = app.st.db().await.unwrap();
    let row = c.query_one(q, &[&arg]).await.unwrap_or_else(|e| panic!("{q} : {e}"));
    row.get(0)
}

async fn ventes(app: &TestApp) -> String {
    id_of(app, "SELECT id::text FROM dashboard WHERE name = $1 ORDER BY created_at LIMIT 1", "Ventes de la boutique").await
}

async fn chiffre_d_affaires(app: &TestApp) -> String {
    id_of(app, "SELECT id::text FROM question WHERE name = $1 AND type = 'metric' ORDER BY created_at LIMIT 1", "Chiffre d'affaires").await
}

fn schedule() -> Value {
    json!({ "frequency": "weekly", "hour": 8, "minute": 30, "weekdays": [1], "timezone": "Europe/Paris" })
}

#[tokio::test]
async fn subscriptions_are_owned_and_checked() {
    let Some(app) = test_app(eodia_delivery::routes()).await else { return };
    let admin = app.login(ADMIN, "").await;
    let analyst = app.login(ANALYST, "").await;
    let me = id_of(&app, "SELECT id::text FROM app_user WHERE email = $1", ADMIN).await;
    let dashboard = ventes(&app).await;

    let (status, body) = app.get("/api/v1/delivery", &Caller::nobody()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");

    let base = json!({ "dashboard": dashboard, "name": tag("abo"), "schedule": schedule(), "format": "pdf", "enabled": false });
    let mut french = admin.clone();
    french.locale = Some("fr".into());
    let (status, body) = app.post("/api/v1/subscriptions", &base, &french).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"]["message"], "Choisissez au moins un destinataire ou un canal.");

    let mut input = base.clone();
    input["recipients"] = json!([me]);
    let (status, sub) = app.post("/api/v1/subscriptions", &input, &admin).await;
    assert_eq!(status, StatusCode::OK, "{sub}");
    let id = sub["id"].as_str().unwrap().to_string();
    assert_eq!(sub["enabled"], false);
    assert_eq!(sub["format"], "pdf");
    assert_eq!(sub["mine"], true);

    let (status, body) = app.call(Method::PUT, &format!("/api/v1/subscriptions/{id}"), Some(&input), &analyst).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, body) = app.post(&format!("/api/v1/subscriptions/{id}/send"), &json!({ "only_me": true }), &analyst).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(body["error"]["code"], "NOT_FOUND");

    input["dashboard"] = json!("00000000-0000-4000-8000-000000000000");
    let (status, _) = app.call(Method::PUT, &format!("/api/v1/subscriptions/{id}"), Some(&input), &admin).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, body) = app.call(Method::DELETE, &format!("/api/v1/subscriptions/{id}"), None, &admin).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, list) = app.get("/api/v1/subscriptions", &admin).await;
    assert!(!list.as_array().unwrap().iter().any(|s| s["id"] == id.as_str()));
}

#[tokio::test]
async fn alerts_check_on_demand() {
    let Some(app) = test_app(eodia_delivery::routes()).await else { return };
    let admin = app.login(ADMIN, "").await;
    let analyst = app.login(ANALYST, "").await;
    let question = chiffre_d_affaires(&app).await;

    let input = json!({ "question": question, "name": tag("alerte"), "condition": { "kind": "rows", "test": "some" }, "schedule": schedule(), "email": false, "enabled": false });
    let (status, body) = app.post("/api/v1/alerts", &input, &admin).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    let mut input = input;
    input["email"] = json!(true);
    let (status, alert) = app.post("/api/v1/alerts", &input, &admin).await;
    assert_eq!(status, StatusCode::OK, "{alert}");
    let id = alert["id"].as_str().unwrap().to_string();

    let (status, body) = app.post(&format!("/api/v1/alerts/{id}/check"), &json!({}), &analyst).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    let (status, body) = app.call(Method::DELETE, &format!("/api/v1/alerts/{id}"), None, &analyst).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");

    let (status, body) = app.call(Method::DELETE, &format!("/api/v1/alerts/{id}"), None, &admin).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn share_links_open_and_revoke() {
    let Some(app) = test_app(eodia_delivery::routes()).await else { return };
    let admin = app.login(ADMIN, "").await;
    let dashboard = ventes(&app).await;

    let unknown = json!({ "item_kind": "question", "item_id": "00000000-0000-4000-8000-000000000000", "audience": "public" });
    let (status, body) = app.post("/api/v1/share-links", &unknown, &admin).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    let input = json!({ "item_kind": "dashboard", "item_id": dashboard, "audience": "public", "locked_parameters": { "canal": ["web"] } });
    let (status, link) = app.post("/api/v1/share-links", &input, &admin).await;
    assert_eq!(status, StatusCode::OK, "{link}");
    let (id, token) = (link["id"].as_str().unwrap().to_string(), link["token"].as_str().unwrap().to_string());
    assert!(link["url"].as_str().unwrap().ends_with(&format!("/d/{token}")));

    let (status, list) = app.get(&format!("/api/v1/share-links/dashboard/{dashboard}"), &admin).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert!(list.as_array().unwrap().iter().any(|l| l["id"] == id.as_str()));

    let (status, shared) = app.get(&format!("/api/public/links/{token}"), &Caller::nobody()).await;
    assert_eq!(status, StatusCode::OK, "{shared}");
    assert_eq!(shared["dashboard"]["id"], dashboard.as_str());
    let locked = shared["dashboard"]["parameters"].as_array().unwrap();
    assert!(!locked.iter().any(|p| p["id"] == "canal"), "le paramètre verrouillé est caché");
    let cards: Vec<&Value> = shared["dashboard"]["cards"].as_array().unwrap().iter().filter(|c| c["kind"] == "question").collect();
    assert!(!cards.is_empty());
    for c in cards {
        assert!(c["title"].as_str().is_some_and(|t| !t.is_empty()), "titre de la question : {c}");
        assert!(c["visualization"]["type"].is_string(), "graphique de la question : {c}");
    }

    let (status, body) = app.post(&format!("/api/public/links/{token}/run"), &json!({}), &Caller::nobody()).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");

    let (status, body) = app.call(Method::DELETE, &format!("/api/v1/share-links/{id}"), None, &admin).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _) = app.get(&format!("/api/public/links/{token}"), &Caller::nobody()).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

fn sign(secret: &str, header: &Value, claims: &Value) -> String {
    let h = b64url(header.to_string().as_bytes());
    let c = b64url(claims.to_string().as_bytes());
    let s = b64url(&hmac_sha256(secret.as_bytes(), format!("{h}.{c}").as_bytes()));
    format!("{h}.{c}.{s}")
}

#[tokio::test]
async fn signed_embeds() {
    let Some(app) = test_app(eodia_delivery::routes()).await else { return };
    let dashboard = ventes(&app).await;
    let group = id_of(&app, "SELECT id::text FROM user_group WHERE name = $1 LIMIT 1", "Équipe régionale").await;
    let me = id_of(&app, "SELECT id::text FROM app_user WHERE email = $1", ADMIN).await;
    let secret = random_token(32);
    let sealed = encrypt(&app.st.cfg.secret_key, &secret);
    let c = app.st.db().await.unwrap();
    let kid: String = c
        .query_one(
            "INSERT INTO embed_secret (name, secret, group_id, created_by) VALUES ($1, $2, $3::text::uuid, $4::text::uuid) RETURNING id::text",
            &[&tag("embed"), &sealed, &group, &me],
        )
        .await
        .unwrap()
        .get(0);

    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    let header = json!({ "alg": "HS256", "kid": kid });
    let claims = json!({ "resource": { "dashboard": dashboard }, "user": { "id": "v1", "attributes": { "region": "Bretagne" } }, "params": { "canal": ["web"] }, "exp": now + 300 });
    let (status, body) = app.get(&format!("/api/public/embed?token={}", sign(&secret, &header, &claims)), &Caller::nobody()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["dashboard"]["access"], "view");
    assert!(!body["dashboard"]["parameters"].as_array().unwrap().iter().any(|p| p["id"] == "canal"));

    let visitor = Caller { locale: Some("fr".into()), ..Caller::default() };
    let mut expired = claims.clone();
    expired["exp"] = json!(now - 1);
    let (status, body) = app.get(&format!("/api/public/embed?token={}", sign(&secret, &header, &expired)), &visitor).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
    assert_eq!(body["error"]["message"], "Jeton d'intégration invalide ou expiré.");
    let (status, _) = app.get(&format!("/api/public/embed?token={}", sign("autre", &header, &claims)), &Caller::nobody()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, body) = app.get(&format!("/api/public/embed?token={}", sign(&secret, &json!({ "alg": "HS256" }), &claims)), &visitor).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["error"]["message"], "Jeton d'intégration inconnu (kid).");

    c.execute("DELETE FROM embed_secret WHERE id = $1::text::uuid", &[&kid]).await.unwrap();
}
