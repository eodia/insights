//! Les sources en natif, sur le vrai catalogue et les bases de démo (:55434, :57017). Rien n'est
//! modifié sur les sources existantes : les sources de test sont des copies, supprimées à la fin.

use axum::http::{Method, StatusCode};
use eodia_base::db::{self, Row};
use eodia_base::params;
use eodia_base::testing::{test_app, Caller, TestApp};
use eodia_base::Shared;
use eodia_sources::{catalogs, datasources as ds, drivers, sync};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use tokio_util::sync::CancellationToken;

const BOUTIQUE: &str = "5cda1956-65b0-4bef-8766-685ab739da90";
const SUPPORT: &str = "b94caee2-fe64-4627-a1ab-541806f4076e";
const NOWHERE: &str = "00000000-0000-4000-8000-000000000000";

async fn many(st: &Shared, sql: &str, params: &[db::Param]) -> Vec<Row> {
    let c = st.db().await.expect("catalogue");
    db::many(&c, sql, params).await.expect(sql)
}

fn demo_pg() -> Value {
    json!({ "host": "localhost", "port": 55434, "database": "boutique", "user": "lecteur", "password": "lecteur", "ssl": false })
}

#[tokio::test]
async fn input_is_checked_before_the_session() {
    let Some(app) = test_app(eodia_sources::routes()).await else { return };
    let nobody = Caller::nobody();
    let (status, _) = app.get("/api/v1/engines", &nobody).await;
    assert_eq!(status, StatusCode::OK, "les moteurs sont publics");
    let (status, body) = app.post("/api/v1/datasources", &json!({ "name": "" }), &nobody).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let (status, _) = app.post("/api/v1/datasources/test", &json!({}), &nobody).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    for path in ["/api/v1/datasources", "/api/v1/tables", "/api/v1/jobs/999999999"] {
        let (status, _) = app.get(path, &nobody).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{path}");
    }
}

#[tokio::test]
async fn an_analyst_reads_but_does_not_administer() {
    let Some(app) = test_app(eodia_sources::routes()).await else { return };
    let analyste = app.login("analyste@eodia.local", "").await;
    let (status, body) = app.post("/api/v1/datasources/test", &json!({ "name": "Essai", "engine": "postgresql", "config": demo_pg() }), &analyste).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, _) = app.post(&format!("/api/v1/datasources/{BOUTIQUE}/sync"), &json!({}), &analyste).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let table = first_table(&app.st, BOUTIQUE).await;
    let (status, _) = app.call(Method::PATCH, &format!("/api/v1/tables/{table}"), Some(&json!({ "label": "x" })), &analyste).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, tables) = app.get(&format!("/api/v1/tables?datasource={BOUTIQUE}"), &analyste).await;
    assert_eq!(status, StatusCode::OK, "{tables}");
    assert!(!tables.as_array().unwrap().is_empty());
}

async fn first_table(st: &Shared, ds: &str) -> String {
    let rows = many(st, "SELECT id::text FROM db_table WHERE datasource_id = $1 AND status = 'active' ORDER BY schema_name, name LIMIT 1", &params![ds]).await;
    rows[0]["id"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn an_admin_reads_the_structure() {
    let Some(app) = test_app(eodia_sources::routes()).await else { return };
    let admin = app.login("admin@eodia.local", "").await;
    let (status, engines) = app.get("/api/v1/engines", &admin).await;
    assert_eq!(status, StatusCode::OK);
    assert!(engines.as_array().is_some_and(|e| !e.is_empty()), "{engines}");

    let (status, list) = app.get("/api/v1/datasources", &admin).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert!(list.as_array().unwrap().iter().any(|d| d["id"] == BOUTIQUE));

    let (status, tables) = app.get(&format!("/api/v1/tables?datasource={BOUTIQUE}&columns=1"), &admin).await;
    assert_eq!(status, StatusCode::OK, "{tables}");
    let tables = tables.as_array().unwrap();
    assert!(tables.iter().all(|t| t["columns"].is_array()));
    let id = tables[0]["id"].as_str().unwrap();
    let (status, table) = app.get(&format!("/api/v1/tables/{id}"), &admin).await;
    assert_eq!(status, StatusCode::OK, "{table}");
    assert!(table["columns"].as_array().is_some_and(|c| !c.is_empty()));
    let (status, config) = app.get(&format!("/api/v1/tables/{id}/config"), &admin).await;
    assert_eq!(status, StatusCode::OK, "{config}");

    let (status, _) = app.get(&format!("/api/v1/tables/{NOWHERE}"), &admin).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = app.get("/api/v1/jobs/999999999", &admin).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = app.get(&format!("/api/v1/datasources/{NOWHERE}"), &admin).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_connection_is_tried_natively() {
    let Some(app) = test_app(eodia_sources::routes()).await else { return };
    let admin = app.login("admin@eodia.local", "").await;
    let (status, ok) = app.post("/api/v1/datasources/test", &json!({ "name": "Essai", "engine": "postgresql", "config": demo_pg() }), &admin).await;
    assert_eq!(status, StatusCode::OK, "{ok}");
    assert_eq!(ok["ok"], true, "{ok}");
    assert!(ok["version"].as_str().is_some_and(|v| v.contains("PostgreSQL")), "{ok}");
    let mut wrong = demo_pg();
    wrong["password"] = json!("pas-le-bon");
    let (status, ko) = app.post("/api/v1/datasources/test", &json!({ "name": "Essai", "engine": "postgresql", "config": wrong }), &admin).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ko["ok"], false, "{ko}");
    assert!(ko["error"].as_str().is_some_and(|e| e.contains("password authentication failed")), "{ko}");
    // The saved secrets of a source are tried when left blank.
    let mut blank = demo_pg();
    blank["password"] = json!("");
    let (status, ok) = app.post("/api/v1/datasources/test", &json!({ "id": BOUTIQUE, "name": "Boutique", "engine": "postgresql", "config": blank }), &admin).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ok["ok"], true, "{ok}");
}

/// The native read of the demo sources, sorted; written to the file `EODIA_DUMP_INTROSPECTION`
/// names, to compare with what `introspect` of `packages/drivers` gives on the same settings.
#[tokio::test]
async fn the_demo_sources_are_introspected() {
    let Some(app) = test_app(eodia_sources::routes()).await else { return };
    let mut out = Map::new();
    for (id, engine) in [(BOUTIQUE, "postgresql"), (SUPPORT, "mongodb")] {
        let settings = ds::datasource_settings(&app.st, id).await.expect("réglages");
        let opts = drivers::IntrospectOptions { schemas: vec![], timeout_ms: Some(30_000), catalog: None };
        let mut got = drivers::introspect(&app.st, engine, &settings, &opts).await.expect(engine);
        got.tables.sort_by(|a, b| (&a.schema, &a.name).cmp(&(&b.schema, &b.name)));
        got.columns.sort_by(|a, b| (&a.schema, &a.table, &a.name).cmp(&(&b.schema, &b.table, &b.name)));
        got.foreign_keys.sort_by(|a, b| (&a.schema, &a.table, &a.column).cmp(&(&b.schema, &b.table, &b.column)));
        assert!(!got.tables.is_empty(), "{engine}");
        if engine == "postgresql" {
            assert!(got.columns.iter().any(|c| c.pk));
            assert!(!got.foreign_keys.is_empty());
        }
        out.insert(engine.into(), serde_json::to_value(&got).unwrap());
    }
    if let Ok(path) = std::env::var("EODIA_DUMP_INTROSPECTION") {
        std::fs::write(path, serde_json::to_string_pretty(&out).unwrap()).unwrap();
    }
}

// ── Synchronisation : Node et Rust sur deux copies d'une même source ─────────────

/// A copy of `from` under a fresh catalog, scheduled by hand: nothing syncs it unasked.
async fn copy_source(st: &Shared, from: &str, tag: &str) -> (String, String) {
    let suffix = format!("{:x}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis());
    let catalog = format!("t_rust_{tag}_{suffix}");
    let rows = many(
        st,
        "INSERT INTO datasource (name, engine, catalog, config, secret, secret_keys, options, schedule, workspace_id)
         SELECT $2, engine, $3, config, secret, secret_keys, options, 'manual', workspace_id FROM datasource WHERE id = $1 RETURNING id::text",
        &params![from, format!("Test sources Rust ({catalog})"), catalog],
    )
    .await;
    let id = rows[0]["id"].as_str().unwrap().to_string();
    let row = many(st, "SELECT engine, options FROM datasource WHERE id = $1", &params![id]).await.remove(0);
    let settings = ds::datasource_settings(st, &id).await.expect("réglages");
    let options = row["options"].as_object().cloned().unwrap_or_default();
    let def = ds::catalog_definition(&catalog, row["engine"].as_str().unwrap(), &options, settings);
    catalogs::put_catalog(st, &def).await.expect("catalogue Trino");
    (id, catalog)
}

async fn drop_source(st: &Shared, id: &str, catalog: &str) {
    let c = st.db().await.expect("catalogue");
    let _ = db::exec(&c, "DELETE FROM job WHERE kind = 'sync' AND payload->>'datasource' = $1", &params![id]).await;
    let _ = db::exec(&c, "DELETE FROM datasource WHERE id = $1", &params![id]).await;
    let _ = catalogs::drop_catalog(st, catalog).await;
}

/// What a sync leaves in the catalogue, ids and instants aside.
async fn synced(st: &Shared, id: &str) -> Value {
    let strip = |mut r: Row| {
        r.retain(|k, _| !(k == "id" || k.ends_with("_id") || k.ends_with("_at")));
        Value::Object(r)
    };
    let schemas: Vec<Value> = many(st, "SELECT to_jsonb(s) AS r FROM db_schema s WHERE datasource_id = $1 ORDER BY name", &params![id])
        .await
        .into_iter()
        .map(|r| strip(r["r"].as_object().cloned().unwrap()))
        .collect();
    let mut tables = BTreeMap::new();
    for r in many(st, "SELECT to_jsonb(t) AS r FROM db_table t WHERE datasource_id = $1", &params![id]).await {
        let r = r["r"].as_object().cloned().unwrap();
        tables.insert(format!("{}.{}", r["schema_name"].as_str().unwrap(), r["name"].as_str().unwrap()), strip(r));
    }
    let mut columns = BTreeMap::new();
    for r in many(
        st,
        "SELECT t.schema_name || '.' || t.name || '.' || c.name AS k, to_jsonb(c) AS r,
                (SELECT jsonb_agg(jsonb_build_array(v.value, v.count) ORDER BY v.value) FROM column_value v WHERE v.column_id = c.id) AS vals,
                (SELECT bool_and(v.count <= COALESCE(w.count, v.count)) FROM column_value v
                   LEFT JOIN column_value w ON w.column_id = v.column_id AND w.position = v.position - 1 WHERE v.column_id = c.id) AS ranked
         FROM db_column c JOIN db_table t ON t.id = c.table_id WHERE t.datasource_id = $1",
        &params![id],
    )
    .await
    {
        let mut c = strip(r["r"].as_object().cloned().unwrap());
        // Positions follow the counts; Trino orders equal counts as it pleases.
        assert_ne!(r["ranked"], json!(false), "{}", r["k"]);
        c["values"] = r["vals"].clone();
        columns.insert(r["k"].as_str().unwrap().to_string(), c);
    }
    let relations: Vec<Value> = many(
        st,
        "SELECT ft.schema_name || '.' || ft.name || '.' || f.name AS from, tt.schema_name || '.' || tt.name || '.' || t.name AS to, r.origin
         FROM db_relation r JOIN db_column f ON f.id = r.from_column_id JOIN db_table ft ON ft.id = f.table_id
         JOIN db_column t ON t.id = r.to_column_id JOIN db_table tt ON tt.id = t.table_id
         WHERE ft.datasource_id = $1 ORDER BY 1",
        &params![id],
    )
    .await
    .into_iter()
    .map(Value::Object)
    .collect();
    json!({ "schemas": schemas, "tables": tables, "columns": columns, "relations": relations })
}

fn diff(path: &str, a: &Value, b: &Value, out: &mut Vec<String>) {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for k in x.keys().chain(y.keys().filter(|k| !x.contains_key(*k))) {
                diff(&format!("{path}.{k}"), x.get(k).unwrap_or(&Value::Null), y.get(k).unwrap_or(&Value::Null), out);
            }
        }
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
            for (i, (p, q)) in x.iter().zip(y).enumerate() {
                diff(&format!("{path}[{i}]"), p, q, out);
            }
        }
        _ if a != b => out.push(format!("{path}: node={a} rust={b}")),
        _ => {}
    }
}

async fn compare_syncs(app: &TestApp, from: &str, tag: &str) {
    let st = &app.st;
    let (node_id, node_catalog) = copy_source(st, from, &format!("{tag}n")).await;
    let (rust_id, rust_catalog) = copy_source(st, from, &format!("{tag}r")).await;
    let outcome = async {
        // Node's worker (the API on :4100) runs the queued job; Rust's sync runs here.
        let job = eodia_base::jobs::enqueue(st, "sync", &json!({ "datasource": node_id }), Default::default()).await.expect("job");
        let rust = sync::sync_source(st.clone(), json!({ "datasource": rust_id }), sync::Steps::Quiet, CancellationToken::new()).await;
        assert!(rust.is_ok(), "{rust:?}");
        let mut node_status = String::new();
        for _ in 0..240 {
            let rows = many(st, "SELECT status, error FROM job WHERE id = $1", &params![job]).await;
            node_status = rows[0]["status"].as_str().unwrap_or_default().to_string();
            if node_status == "done" || node_status == "failed" {
                assert_eq!(node_status, "done", "{:?}", rows[0]["error"]);
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        }
        if node_status != "done" {
            eprintln!("le worker de Node n'a pas pris la synchro : comparaison ignorée");
            return;
        }
        // The job followed live, once done: one event, then the stream ends.
        let admin = app.login("admin@eodia.local", "").await;
        let (status, headers, bytes) = app.raw(Method::GET, &format!("/api/v1/jobs/{job}/events"), None, &admin).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(headers["content-type"], "text/event-stream");
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.starts_with("event: progress\ndata: {") && text.contains("\"status\":\"done\""), "{text}");

        let node = synced(st, &node_id).await;
        let rust = synced(st, &rust_id).await;
        let mut out = Vec::new();
        diff("", &node, &rust, &mut out);
        assert!(out.is_empty(), "{} différences :\n{}", out.len(), out.join("\n"));
        assert!(node["columns"].as_object().is_some_and(|c| !c.is_empty()));
    };
    let result = futures_util::FutureExt::catch_unwind(std::panic::AssertUnwindSafe(outcome)).await;
    drop_source(st, &node_id, &node_catalog).await;
    drop_source(st, &rust_id, &rust_catalog).await;
    if let Err(e) = result {
        std::panic::resume_unwind(e);
    }
}

/// Needs Node's API (and its worker) on :4100: `cargo test -p eodia-sources -- --ignored`.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn node_and_rust_sync_a_postgres_source_alike() {
    let Some(app) = test_app(eodia_sources::routes()).await else { return };
    compare_syncs(&app, BOUTIQUE, "pg").await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn node_and_rust_sync_a_mongo_source_alike() {
    let Some(app) = test_app(eodia_sources::routes()).await else { return };
    compare_syncs(&app, SUPPORT, "mg").await;
}
