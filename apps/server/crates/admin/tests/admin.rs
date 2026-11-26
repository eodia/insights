//! Administration sur le vrai catalogue (ignorés quand il ne répond pas). Chaque test ne touche
//! qu'à ce qu'il crée — personnes, groupes, espaces `zz-rust-admin-…` — et le supprime ensuite ;
//! les comptes de démonstration et leurs droits ne sont jamais modifiés.

use axum::http::{Method, StatusCode};
use eodia_base::testing::{test_app, test_app_with, Caller, TestApp};
use serde_json::{json, Value};

const ADMIN: &str = "admin@eodia.local";
const ANALYST: &str = "analyste@eodia.local";
const PASSWORD: &str = "un-mot-de-passe-de-test";

fn tag(what: &str) -> String {
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    format!("zz-rust-admin-{what}-{n}")
}

fn session_of(headers: &axum::http::HeaderMap) -> Option<String> {
    headers.get_all("set-cookie").iter().filter_map(|v| v.to_str().ok()).find_map(|c| {
        let (pair, _) = c.split_once(';').unwrap_or((c, ""));
        let (name, value) = pair.split_once('=')?;
        (name == eodia_base::actor::SESSION_COOKIE && !value.is_empty()).then(|| value.to_string())
    })
}

async fn sql(app: &TestApp, q: &str, id: &str) {
    let c = app.st.db().await.unwrap();
    c.execute(q, &[&id]).await.unwrap_or_else(|e| panic!("{q} : {e}"));
}

async fn make_user(app: &TestApp, admin: &Caller, what: &str) -> (String, String) {
    let email = format!("{}@test.local", tag(what));
    let (status, body) = app.post("/api/v1/admin/users", &json!({ "email": email, "name": tag(what), "password": PASSWORD }), admin).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    (body["id"].as_str().unwrap().to_string(), email)
}

async fn drop_user(app: &TestApp, admin: &Caller, id: &str) {
    let (status, body) = app.call(Method::DELETE, &format!("/api/v1/admin/users/{id}"), None, admin).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn state_and_setup_refused() {
    let Some(app) = test_app(eodia_admin::routes()).await else { return };
    let (status, body) = app.get("/api/auth/state", &Caller::nobody()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["setup_required"], false);
    assert_eq!(body["signed_in"], false);

    let (status, body) = app.post("/api/auth/setup", &json!({ "email": "x@test.local", "name": "X", "password": PASSWORD }), &Caller::nobody()).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "CONFLICT");
    let (status, _) = app.post("/api/auth/setup", &json!({ "email": "pas-un-email" }), &Caller::nobody()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn person_profile_and_tokens() {
    let Some(app) = test_app(eodia_admin::routes()).await else { return };
    let admin = app.login(ADMIN, "").await;
    let (id, email) = make_user(&app, &admin, "user").await;

    let (status, body) = app.call(Method::PATCH, &format!("/api/v1/admin/users/{id}"), Some(&json!({ "name": "Renommée", "attributes": { "region": "Nord" } })), &admin).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, users) = app.get("/api/v1/admin/users", &admin).await;
    let me = users.as_array().unwrap().iter().find(|u| u["id"] == id.as_str()).expect("listée");
    assert_eq!(me["name"], "Renommée");
    assert_eq!(me["attributes"]["region"], "Nord");
    let (status, _) = app.call(Method::PATCH, &format!("/api/v1/admin/users/{id}"), Some(&json!({ "attributes": { "1bad": "x" } })), &admin).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Sa propre session, par le mot de passe.
    let (status, headers, _) = app.raw(Method::POST, "/api/auth/login", Some(&json!({ "email": email, "password": PASSWORD })), &Caller::nobody()).await;
    assert_eq!(status, StatusCode::OK);
    let who = Caller { cookie: session_of(&headers), ..Caller::default() };

    let (status, body) = app.call(Method::PATCH, "/api/v1/me", Some(&json!({ "password": { "current": "pas-le-bon", "next": "un-autre-mot-de-passe" } })), &who).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, body) = app.call(Method::PATCH, "/api/v1/me", Some(&json!({ "name": "Moi", "locale": "en" })), &who).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (status, body) = app.post("/api/v1/me/tokens", &json!({ "name": "test", "surfaces": ["rest"], "expires_days": 1 }), &who).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let token = body["token"].as_str().unwrap().to_string();
    let token_id = body["id"].as_str().unwrap().to_string();
    let (_, list) = app.get("/api/v1/me/tokens", &who).await;
    assert_eq!(list.as_array().map(Vec::len), Some(1), "{list}");

    let bearer = Caller { bearer: Some(token), ..Caller::default() };
    let (status, me) = app.get("/api/v1/me", &bearer).await;
    assert_eq!(status, StatusCode::OK, "{me}");
    assert_eq!(me["email"], email.as_str());
    let (status, _) = app.post("/api/v1/me/tokens", &json!({ "name": "x", "surfaces": ["rest"] }), &bearer).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, _) = app.call(Method::DELETE, &format!("/api/v1/me/tokens/{token_id}"), None, &who).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = app.get("/api/v1/me", &bearer).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // Pas soi-même.
    let (status, _) = app.call(Method::PATCH, &format!("/api/v1/admin/users/{id}"), Some(&json!({ "active": false })), &who).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    drop_user(&app, &admin, &id).await;
}

#[tokio::test]
async fn invitation_round_trip() {
    let Some(app) = test_app(eodia_admin::routes()).await else { return };
    let admin = app.login(ADMIN, "").await;
    let email = format!("{}@test.local", tag("invite"));
    let (status, body) = app.post("/api/v1/admin/invitations", &json!({ "email": email, "send": false }), &admin).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["emailed"], false);
    let invitation = body["id"].as_str().unwrap().to_string();
    let token = body["url"].as_str().unwrap().rsplit('/').next().unwrap().to_string();


    let (status, body) = app.post(&format!("/api/v1/admin/invitations/{invitation}/renew"), &json!({ "send": false }), &admin).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _) = app.get(&format!("/api/auth/invitation/{token}"), &Caller::nobody()).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "l'ancien lien ne marche plus");
    let token = body["url"].as_str().unwrap().rsplit('/').next().unwrap().to_string();

    let (status, body) = app.get(&format!("/api/auth/invitation/{token}"), &Caller::nobody()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["email"], email.as_str());
    let (status, headers, body) = app.raw(Method::POST, &format!("/api/auth/invitation/{token}"), Some(&json!({ "name": "Invitée", "password": PASSWORD })), &Caller::nobody()).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let who = Caller { cookie: session_of(&headers), ..Caller::default() };
    let (status, me) = app.get("/api/v1/me", &who).await;
    assert_eq!(status, StatusCode::OK, "{me}");
    let (status, _) = app.post(&format!("/api/auth/invitation/{token}"), &json!({ "name": "Invitée", "password": PASSWORD }), &Caller::nobody()).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "déjà acceptée");

    drop_user(&app, &admin, me["id"].as_str().unwrap()).await;
    sql(&app, "DELETE FROM invitation WHERE id = $1::text::uuid", &invitation).await;
}

#[tokio::test]
async fn password_reset_round_trip() {
    let Some(app) = test_app(eodia_admin::routes()).await else { return };
    let admin = app.login(ADMIN, "").await;
    let analyst = app.login(ANALYST, "").await;
    let (id, email) = make_user(&app, &admin, "reset").await;
    let path = format!("/api/v1/admin/users/{id}/password-reset");
    let (status, headers, _) = app.raw(Method::POST, "/api/auth/login", Some(&json!({ "email": email, "password": PASSWORD })), &Caller::nobody()).await;
    assert_eq!(status, StatusCode::OK);
    let before = Caller { cookie: session_of(&headers), ..Caller::default() };

    let (status, _) = app.post(&path, &json!({ "send": false }), &analyst).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, body) = app.post(&path, &json!({ "send": false }), &admin).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["emailed"], false);
    let first = body["url"].as_str().unwrap().rsplit('/').next().unwrap().to_string();
    let (status, body) = app.post(&path, &json!({ "send": false }), &admin).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let token = body["url"].as_str().unwrap().rsplit('/').next().unwrap().to_string();
    let (status, _) = app.get(&format!("/api/auth/password-reset/{first}"), &Caller::nobody()).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "le nouveau lien remplace l'ancien");

    let (status, body) = app.get(&format!("/api/auth/password-reset/{token}"), &Caller::nobody()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["email"], email.as_str());
    let (status, _) = app.get("/api/v1/me", &before).await;
    assert_eq!(status, StatusCode::OK, "l'ancien mot de passe vaut tant que le lien n'a pas servi");

    let (status, _) = app.post(&format!("/api/auth/password-reset/{token}"), &json!({ "password": "court" }), &Caller::nobody()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let next = "un-nouveau-mot-de-passe";
    let (status, headers, body) = app.raw(Method::POST, &format!("/api/auth/password-reset/{token}"), Some(&json!({ "password": next })), &Caller::nobody()).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let after = Caller { cookie: session_of(&headers), ..Caller::default() };
    let (status, _) = app.get("/api/v1/me", &after).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = app.get("/api/v1/me", &before).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "les autres sessions sont fermées");
    let (status, _) = app.post(&format!("/api/auth/password-reset/{token}"), &json!({ "password": next }), &Caller::nobody()).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "déjà utilisé");
    let (status, _) = app.post("/api/auth/login", &json!({ "email": email, "password": PASSWORD }), &Caller::nobody()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = app.post("/api/auth/login", &json!({ "email": email, "password": next }), &Caller::nobody()).await;
    assert_eq!(status, StatusCode::OK);

    let (status, _) = app.call(Method::PATCH, &format!("/api/v1/admin/users/{id}"), Some(&json!({ "active": false })), &admin).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = app.post(&path, &json!({ "send": false }), &admin).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "pas pour un compte désactivé");
    drop_user(&app, &admin, &id).await;
}

#[tokio::test]
async fn forgotten_password() {
    let Some(app) = test_app_with(eodia_admin::routes(), |c| c.smtp = None).await else { return };
    let (_, state) = app.get("/api/auth/state", &Caller::nobody()).await;
    assert_eq!(state["password_reset"], false, "sans SMTP, rien ne peut partir");
    let (status, _) = app.post("/api/auth/password-reset", &json!({ "email": ADMIN }), &Caller::nobody()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Un SMTP injoignable : le lien est créé, l'envoi échoue en arrière-plan sans rien dire.
    let smtp = eodia_base::config::Smtp { url: "smtp://127.0.0.1:9".into(), from: "test <test@localhost>".into() };
    let Some(app) = test_app_with(eodia_admin::routes(), |c| c.smtp = Some(smtp)).await else { return };
    let (_, state) = app.get("/api/auth/state", &Caller::nobody()).await;
    assert_eq!(state["password_reset"], true);
    let admin = app.login(ADMIN, "").await;
    let (id, email) = make_user(&app, &admin, "forgot").await;
    let links = || async {
        let c = app.st.db().await.unwrap();
        c.query_one("SELECT count(*)::int FROM password_reset WHERE user_id = $1::text::uuid AND created_by IS NULL", &[&id]).await.unwrap().get::<_, i32>(0)
    };
    let (status, _) = app.post("/api/auth/password-reset", &json!({ "email": email.to_uppercase() }), &Caller::nobody()).await;
    assert_eq!(status, StatusCode::OK);
    for _ in 0..50 {
        if links().await > 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert_eq!(links().await, 1);
    let (status, _) = app.post("/api/auth/password-reset", &json!({ "email": email }), &Caller::nobody()).await;
    assert_eq!(status, StatusCode::OK);
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(links().await, 1, "une demande par minute au plus");
    let (status, _) = app.post("/api/auth/password-reset", &json!({ "email": "personne@inconnue.local" }), &Caller::nobody()).await;
    assert_eq!(status, StatusCode::OK, "même réponse pour une adresse inconnue");
    drop_user(&app, &admin, &id).await;
}

#[tokio::test]
async fn groups_and_data_permissions() {
    let Some(app) = test_app(eodia_admin::routes()).await else { return };
    let admin = app.login(ADMIN, "").await;
    let row = app
        .st
        .db()
        .await
        .unwrap()
        .query_opt(
            "SELECT d.id::text, t.id::text, c.id::text, c.name FROM db_column c JOIN db_table t ON t.id = c.table_id
               JOIN datasource d ON d.id = t.datasource_id JOIN app_user u ON u.workspace_id = d.workspace_id
              WHERE u.email = $1 ORDER BY t.name, c.position LIMIT 1",
            &[&ADMIN],
        )
        .await
        .unwrap();
    let Some(row) = row else { return };
    let (source, table, column, column_name): (String, String, String, String) = (row.get(0), row.get(1), row.get(2), row.get(3));
    let (user, _) = make_user(&app, &admin, "member").await;

    let name = tag("group");
    let (status, body) = app.post("/api/v1/admin/groups", &json!({ "name": name, "description": "test" }), &admin).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let group = body["id"].as_str().unwrap().to_string();
    let (status, _) = app.post("/api/v1/admin/groups", &json!({ "name": name }), &admin).await;
    assert_eq!(status, StatusCode::CONFLICT);

    let (status, body) = app.call(Method::PUT, &format!("/api/v1/admin/groups/{group}/members"), Some(&json!({ "users": [user] })), &admin).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, members) = app.get(&format!("/api/v1/admin/groups/{group}/members"), &admin).await;
    assert_eq!(members.as_array().map(Vec::len), Some(1), "{members}");

    let put = |path: &'static str, body: Value| {
        let admin = admin.clone();
        let app = &app;
        async move { app.call(Method::PUT, path, Some(&body), &admin).await }
    };
    let (status, body) = put("/api/v1/permissions/data", json!({ "group": group, "datasource": source, "schema": null, "table": table, "access": "restricted" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = put("/api/v1/permissions/query", json!({ "group": group, "datasource": source, "level": "builder" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = put("/api/v1/permissions/column", json!({ "group": group, "column": column, "access": "masked", "mask": "'***'" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _) = put("/api/v1/permissions/column", json!({ "group": group, "column": column, "access": "masked", "mask": "1; DROP TABLE x" })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    // Ce que Trino demanderait pour cette personne : l'OPA Rust lit l'instantané rechargé aussitôt.
    let names = app
        .st
        .db()
        .await
        .unwrap()
        .query_one(
            "SELECT d.catalog, t.schema_name, t.name, u.workspace_id::text FROM db_table t JOIN datasource d ON d.id = t.datasource_id, app_user u
              WHERE t.id = $1::text::uuid AND u.id = $2::text::uuid",
            &[&table, &user],
        )
        .await
        .unwrap();
    let (catalog, schema, table_name, workspace): (String, String, String, String) = (names.get(0), names.get(1), names.get(2), names.get(3));
    let row_filters = || {
        let input = json!({ "input": {
            "context": { "identity": { "user": format!("{user}@{workspace}"), "groups": [] }, "softwareStack": { "trinoVersion": "483" } },
            "action": { "operation": "GetRowFilters", "resource": { "table": { "catalogName": catalog, "schemaName": schema, "tableName": table_name } } }
        } });
        let app = &app;
        let path = format!("/internal/opa/{}/row-filters", app.st.cfg.opa_secret);
        async move { app.call(Method::POST, &path, Some(&input), &Caller::nobody()).await }
    };
    let (status, before) = row_filters().await;
    assert_eq!(status, StatusCode::OK, "{before}");

    let (status, policy) = put(
        "/api/v1/permissions/rows",
        json!({ "group": group, "table": table, "match": "all", "conditions": [{ "column": column_name, "op": "eq", "values": ["{{user.region}}"] }] }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{policy}");
    let (_, after) = row_filters().await;
    assert_ne!(after, before, "la politique de lignes posée doit être servie tout de suite à Trino ({user}@{workspace})");
    let (status, _) = put("/api/v1/permissions/rows", json!({ "group": group, "table": table, "match": "all", "conditions": [{ "column": "n_existe_pas", "op": "eq", "values": ["x"] }] })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, body) = put("/api/v1/permissions/admin", json!({ "group": group, "right": "manage_metadata", "on": true })).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (status, overview) = app.get("/api/v1/permissions", &admin).await;
    assert_eq!(status, StatusCode::OK, "{overview}");
    let mine = |k: &str| overview[k].as_array().unwrap().iter().filter(|r| r["group"] == group.as_str()).count();
    assert_eq!((mine("data"), mine("query"), mine("columns"), mine("rows"), mine("rights")), (1, 1, 1, 1, 1), "{overview}");

    let (status, secret) = app.post("/api/v1/admin/embed-secrets", &json!({ "name": name, "group": group }), &admin).await;
    assert_eq!(status, StatusCode::OK, "{secret}");
    let (_, secrets) = app.get("/api/v1/admin/embed-secrets", &admin).await;
    assert!(secrets.as_array().unwrap().iter().any(|s| s["id"] == secret["id"]), "{secrets}");
    let (status, _) = app.call(Method::DELETE, &format!("/api/v1/admin/embed-secrets/{}", secret["id"].as_str().unwrap()), None, &admin).await;
    assert_eq!(status, StatusCode::OK);

    // Ceux qui n'ont pas le droit.
    let analyst = app.login(ANALYST, "").await;
    let (status, _) = app.call(Method::PUT, "/api/v1/permissions/data", Some(&json!({ "group": group, "datasource": source, "schema": null, "table": null, "access": "none" })), &analyst).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, _) = app.call(Method::DELETE, &format!("/api/v1/permissions/rows/{}", policy["id"].as_str().unwrap()), None, &admin).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(row_filters().await.1, before);
    let (status, _) = put("/api/v1/permissions/data", json!({ "group": group, "datasource": source, "schema": null, "table": table, "access": "inherit" })).await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = app.call(Method::DELETE, &format!("/api/v1/admin/groups/{group}"), None, &admin).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _) = app.call(Method::DELETE, &format!("/api/v1/admin/groups/{group}"), None, &admin).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "déjà supprimé");
    sql(&app, "DELETE FROM embed_secret WHERE id = $1::text::uuid", secret["id"].as_str().unwrap()).await;
    drop_user(&app, &admin, &user).await;
}

#[tokio::test]
async fn workspace_and_members() {
    let Some(app) = test_app(eodia_admin::routes()).await else { return };
    let admin = app.login(ADMIN, "").await;
    let (user, _) = make_user(&app, &admin, "space").await;
    let name = tag("space");
    let (status, space) = app.post("/api/v1/workspaces", &json!({ "name": name, "color": null }), &admin).await;
    assert_eq!(status, StatusCode::OK, "{space}");
    assert_eq!(space["role"], "admin");
    let id = space["id"].as_str().unwrap().to_string();
    let (status, _) = app.post("/api/v1/workspaces", &json!({ "name": name }), &admin).await;
    assert_eq!(status, StatusCode::CONFLICT);

    let (status, body) = app.call(Method::PATCH, &format!("/api/v1/workspaces/{id}"), Some(&json!({ "description": "test" })), &admin).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["description"], "test");

    let inside = Caller { workspace: Some(id.clone()), ..admin.clone() };
    let (status, body) = app.call(Method::PUT, &format!("/api/v1/workspace/members/{user}"), Some(&json!({ "role": "member" })), &inside).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, members) = app.get("/api/v1/workspace/members", &inside).await;
    assert_eq!(members.as_array().map(Vec::len), Some(2), "{members}");
    let (status, _) = app.call(Method::PUT, &format!("/api/v1/workspace/members/{}", admin_id(&app).await), Some(&json!({ "role": null })), &inside).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "le dernier administrateur reste");
    let (status, body) = app.call(Method::PUT, &format!("/api/v1/workspace/members/{user}"), Some(&json!({ "role": null })), &inside).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (_, all) = app.get("/api/v1/workspaces/all", &admin).await;
    assert!(all.as_array().unwrap().iter().any(|w| w["id"] == id.as_str()));
    let (status, _) = app.call(Method::PATCH, &format!("/api/v1/workspaces/{}", uuid_nobody()), Some(&json!({ "name": "x" })), &admin).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "pas administrateur de cet espace");

    sql(&app, "DELETE FROM workspace WHERE id = $1::text::uuid", &id).await;
    drop_user(&app, &admin, &user).await;
}

async fn admin_id(app: &TestApp) -> String {
    let c = app.st.db().await.unwrap();
    c.query_one("SELECT id::text FROM app_user WHERE email = $1", &[&ADMIN]).await.unwrap().get(0)
}

fn uuid_nobody() -> &'static str {
    "00000000-0000-4000-8000-000000000000"
}

#[tokio::test]
async fn refusals_status_audit() {
    let Some(app) = test_app(eodia_admin::routes()).await else { return };
    let admin = app.login(ADMIN, "").await;
    let analyst = app.login(ANALYST, "").await;
    for path in ["/api/v1/admin/users", "/api/v1/admin/status", "/api/v1/admin/audit", "/api/v1/permissions", "/api/v1/admin/embed-secrets"] {
        let (status, _) = app.get(path, &Caller::nobody()).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{path}");
        let (status, body) = app.get(path, &analyst).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path} {body}");
    }
    let (status, _) = app.call(Method::PUT, "/api/v1/permissions/data", Some(&json!({})), &admin).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = app.call(Method::DELETE, &format!("/api/v1/admin/users/{}", uuid_nobody()), None, &admin).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, body) = app.get("/api/v1/admin/status", &admin).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["trino"].is_object(), "{body}");
    let (status, body) = app.get("/api/v1/admin/audit?action=auth.", &admin).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.as_array().unwrap().iter().all(|r| r["action"].as_str().unwrap().starts_with("auth.")), "{body}");
    let (status, body) = app.get("/api/v1/directory", &analyst).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn host_sign_in_without_token() {
    let Some(app) = test_app(eodia_admin::routes()).await else { return };
    let (status, headers, _) = app.raw(Method::GET, "/api/auth/host?next=//ailleurs", None, &Caller::nobody()).await;
    assert_eq!(status, StatusCode::FOUND);
    let to = headers["location"].to_str().unwrap();
    assert!(to.ends_with("/login?error=Lien%20de%20connexion%20de%20l'application%20h%C3%B4te%20invalide%20ou%20expir%C3%A9."), "{to}");
}
