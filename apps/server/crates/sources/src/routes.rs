//! Les routes HTTP des sources (`apps/api/src/routes/sources.ts`) : mêmes chemins, mêmes
//! statuts, même ordre de vérification — l'entrée validée avant l'identité, puis le droit.
//!
//! Les sources déléguées à leur hôte (`options.delegated`) suivent les droits que l'hôte donne
//! (`eodia_base::host`, `decide`) ; l'hôte pose la sienne par `PUT /api/v1/host/source`.

use crate::sync::{filters_of, linked_values};
use crate::{datasources as ds, metadata as meta, util, views};
use axum::body::{Body, Bytes};
use axum::extract::{Path, Request, State};
use axum::http::{header, Uri};
use axum::response::Response;
use axum::routing::{get, patch, post, put};
use axum::Router;
use eodia_base::actor::require_right;
use eodia_base::extract::check;
use eodia_base::http::{json, ok};
use eodia_base::jobs::job_state;
use eodia_base::{Actor, AppError, AppState, MaybeActor, Shared, ValidJson};
use eodia_contracts::constants::ENGINE_SPECS;
use eodia_contracts::schemas::{
    COLUMN_PATCH, COLUMN_VALUE, DATASOURCE_INPUT, DEPENDENCIES_INPUT, MAKE_DEPENDENCY, SOURCE_SCHEMAS_INPUT, SOURCE_VIEW_INPUT, TABLE_PATCH, VIEW_OWNERS_INPUT,
    VIEW_REFRESH_SCHEDULE,
};
use eodia_contracts::zod::{array, enumeration, object, record, string, unknown, Schema};
use serde_json::{json, Map, Value};
use std::sync::LazyLock;
use std::time::Duration;

type ApiResult = Result<Response, AppError>;

static SYNC_INPUT: LazyLock<Schema> = LazyLock::new(|| object(vec![("passes", array(enumeration(&["schema", "fingerprint", "values"])).min(1).optional())]));
static TABLES_QUERY: LazyLock<Schema> = LazyLock::new(|| {
    object(vec![
        ("datasource", string().optional()),
        ("columns", enumeration(&["0", "1"]).optional()),
        ("removed", enumeration(&["0", "1"]).optional()),
    ])
});
static TABLE_QUERY: LazyLock<Schema> = LazyLock::new(|| object(vec![("removed", enumeration(&["0", "1"]).optional())]));
static VALUES_QUERY: LazyLock<Schema> = LazyLock::new(|| object(vec![("search", string().max(200).optional())]));
static VALUES_INPUT: LazyLock<Schema> = LazyLock::new(|| object(vec![("values", array(COLUMN_VALUE.clone()).max(1000))]));
static IMPORT_INPUT: LazyLock<Schema> = LazyLock::new(|| {
    object(vec![("table", string().optional()), ("column", string().optional()), ("config", record(string(), unknown()))])
});
static TEST_INPUT: LazyLock<Schema> = LazyLock::new(|| DATASOURCE_INPUT.clone().extend(vec![("id", string().optional())]));
static SHARES_INPUT: LazyLock<Schema> = LazyLock::new(|| object(vec![("workspaces", array(string()).max(200))]));
static LINKED: LazyLock<Schema> = LazyLock::new(|| {
    object(vec![
        ("filters", array(object(vec![("column", string()), ("values", array(string()).max(500))])).max(16)),
        ("search", string().max(200).optional()),
    ])
});

/// The body validated, then the caller — as Node validates before it asks who calls.
async fn body_and_actor(actor: MaybeActor, req: Request, schema: &Schema) -> Result<(Value, Actor), Box<ApiResult>> {
    let body = match ValidJson::read(req, schema).await {
        Ok(v) => v,
        Err(refusal) => return Err(Box::new(Ok(refusal))),
    };
    match actor.required() {
        Ok(a) => Ok((body, a)),
        Err(e) => Err(Box::new(Err(e))),
    }
}

macro_rules! read {
    ($actor:expr, $req:expr, $schema:expr) => {
        match body_and_actor($actor, $req, &$schema).await {
            Ok(x) => x,
            Err(r) => return *r,
        }
    };
}

/// The query string validated, then the caller.
fn query_and_actor(actor: MaybeActor, uri: &Uri, schema: &Schema) -> Result<(Map<String, Value>, Actor), Box<ApiResult>> {
    let q = query_map(uri);
    if let Err(refusal) = check(schema, &Value::Object(q.clone())) {
        return Err(Box::new(Ok(refusal)));
    }
    match actor.required() {
        Ok(a) => Ok((q, a)),
        Err(e) => Err(Box::new(Err(e))),
    }
}

macro_rules! query {
    ($actor:expr, $uri:expr, $schema:expr) => {
        match query_and_actor($actor, &$uri, &$schema) {
            Ok(x) => x,
            Err(r) => return *r,
        }
    };
}

/// The query string as Hono reads it: every value a string, the first one when repeated.
fn query_map(uri: &Uri) -> Map<String, Value> {
    let mut map = Map::new();
    for pair in uri.query().unwrap_or("").split('&').filter(|s| !s.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let dec = |s: &str| eodia_base::http::percent_decode(&s.replace('+', " ")).unwrap_or_else(|| s.to_string());
        map.entry(dec(k)).or_insert_with(|| Value::String(dec(v)));
    }
    map
}

async fn with_right(st: &AppState, actor: Actor, right: &str) -> Result<Actor, AppError> {
    require_right(st, &actor, right).await?;
    Ok(actor)
}

fn str_of<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

fn strings(v: &Value, k: &str) -> Vec<String> {
    util::strings(v.get(k))
}

// ── Sources ────────────────────────────────────────────────────────────────

async fn engines() -> ApiResult {
    let specs: Vec<Value> = ENGINE_SPECS.as_object().map(|m| m.values().cloned().collect()).unwrap_or_default();
    Ok(json(&specs))
}

async fn list(State(st): State<Shared>, actor: Actor) -> ApiResult {
    Ok(json(&ds::list_datasources(&st, &actor).await?))
}

async fn one(State(st): State<Shared>, Path(id): Path<String>, actor: Actor) -> ApiResult {
    Ok(json(&ds::get_datasource(&st, &actor, &id).await?))
}

async fn test(State(st): State<Shared>, actor: MaybeActor, req: Request) -> ApiResult {
    let (mut body, actor) = read!(actor, req, TEST_INPUT);
    let actor = with_right(&st, actor, "manage_sources").await?;
    let id = body.as_object_mut().and_then(|o| o.shift_remove("id")).and_then(|v| v.as_str().map(String::from));
    Ok(json(&ds::test_datasource(&st, &actor, &body, id.as_deref()).await?))
}

async fn create(State(st): State<Shared>, actor: MaybeActor, req: Request) -> ApiResult {
    let (body, actor) = read!(actor, req, DATASOURCE_INPUT);
    let actor = with_right(&st, actor, "manage_sources").await?;
    Ok(json(&ds::create_datasource(&st, &actor, &body).await?))
}

async fn update(State(st): State<Shared>, Path(id): Path<String>, actor: MaybeActor, req: Request) -> ApiResult {
    let (body, actor) = read!(actor, req, DATASOURCE_INPUT);
    let actor = with_right(&st, actor, "manage_sources").await?;
    Ok(json(&ds::update_datasource(&st, &actor, &id, &body).await?))
}

async fn delete(State(st): State<Shared>, Path(id): Path<String>, actor: Actor) -> ApiResult {
    let actor = with_right(&st, actor, "manage_sources").await?;
    ds::delete_datasource(&st, &actor, &id).await?;
    Ok(ok())
}

async fn shares(State(st): State<Shared>, Path(id): Path<String>, actor: MaybeActor, req: Request) -> ApiResult {
    let (body, actor) = read!(actor, req, SHARES_INPUT);
    let actor = with_right(&st, actor, "manage_sources").await?;
    Ok(json(&ds::share_datasource(&st, &actor, &id, &strings(&body, "workspaces")).await?))
}

async fn sync(State(st): State<Shared>, Path(id): Path<String>, actor: MaybeActor, req: Request) -> ApiResult {
    let (body, actor) = read!(actor, req, SYNC_INPUT);
    let actor = with_right(&st, actor, "manage_metadata").await?;
    // A source syncs from its own space.
    ds::assert_own_source(&st, &actor, &id).await?;
    let passes = body.get("passes").map(|_| strings(&body, "passes"));
    let job = ds::request_sync(&st, &id, Some(&actor.user_id), passes.as_deref()).await?;
    Ok(json(&json!({ "job": job })))
}

async fn schemas(State(st): State<Shared>, Path(id): Path<String>, actor: Actor) -> ApiResult {
    let actor = with_right(&st, actor, "manage_metadata").await?;
    Ok(json(&ds::list_source_schemas(&st, &actor, &id).await?))
}

async fn schemas_put(State(st): State<Shared>, Path(id): Path<String>, actor: MaybeActor, req: Request) -> ApiResult {
    let (body, actor) = read!(actor, req, SOURCE_SCHEMAS_INPUT);
    let actor = with_right(&st, actor, "manage_metadata").await?;
    let job = ds::set_source_schemas(&st, &actor, &id, &body).await?;
    Ok(json(&json!({ "job": job })))
}

async fn dependencies(State(st): State<Shared>, Path(id): Path<String>, actor: Actor) -> ApiResult {
    let actor = with_right(&st, actor, "manage_sources").await?;
    Ok(json(&ds::list_dependencies(&st, &actor, &id).await?))
}

async fn dependency_create(State(st): State<Shared>, Path(id): Path<String>, actor: MaybeActor, req: Request) -> ApiResult {
    let (body, actor) = read!(actor, req, DATASOURCE_INPUT);
    let actor = with_right(&st, actor, "manage_sources").await?;
    Ok(json(&ds::create_dependency(&st, &actor, &id, &body).await?))
}

async fn dependencies_put(State(st): State<Shared>, Path(id): Path<String>, actor: MaybeActor, req: Request) -> ApiResult {
    let (body, actor) = read!(actor, req, DEPENDENCIES_INPUT);
    let actor = with_right(&st, actor, "manage_sources").await?;
    ds::set_dependencies(&st, &actor, &id, &strings(&body, "ids")).await?;
    Ok(ok())
}

async fn internal(State(st): State<Shared>, Path(id): Path<String>, actor: MaybeActor, req: Request) -> ApiResult {
    let (body, actor) = read!(actor, req, MAKE_DEPENDENCY);
    let actor = with_right(&st, actor, "manage_sources").await?;
    ds::make_dependency(&st, &actor, &id, str_of(&body, "main")).await?;
    Ok(ok())
}

async fn visible(State(st): State<Shared>, Path(id): Path<String>, actor: Actor) -> ApiResult {
    let actor = with_right(&st, actor, "manage_sources").await?;
    ds::make_visible(&st, &actor, &id).await?;
    Ok(ok())
}

/// The host's source, set by the host as a service (a token signed with the shared secret,
/// `scope=source`), outside the identity chain: its refusals as Node writes them, untranslated.
async fn host_source(State(st): State<Shared>, headers: axum::http::HeaderMap, body: Bytes) -> Response {
    let refused = |e: AppError| {
        let mut res = json(&json!({ "error": { "code": e.code, "message": e.message } }));
        *res.status_mut() = e.status_code();
        res
    };
    let auth = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).unwrap_or("");
    let trusted = match (&st.cfg.host_app, auth.strip_prefix("Bearer ")) {
        (Some(host), Some(token)) => eodia_base::host::is_host_service_token(host, token.trim()),
        _ => false,
    };
    if !trusted {
        return refused(AppError::new("UNAUTHENTICATED", "Jeton de l'application hôte invalide."));
    }
    let input: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let applied = match crate::host_source::check_host_source(&input) {
        Ok(src) => crate::host_source::apply_host_source(&st, &src).await,
        Err(e) => Err(e),
    };
    match applied {
        Ok(v) => json(&v),
        Err(e) => refused(e),
    }
}

/// The identities refused are this server's: those Trino asked it about (`OPA_URL`).
async fn view_owners(State(st): State<Shared>, Path(id): Path<String>, actor: Actor) -> ApiResult {
    let actor = with_right(&st, actor, "manage_sources").await?;
    Ok(json(&ds::view_owners_of(&st, &actor, &id).await?))
}

async fn view_owners_put(State(st): State<Shared>, Path(id): Path<String>, actor: MaybeActor, req: Request) -> ApiResult {
    let (body, actor) = read!(actor, req, VIEW_OWNERS_INPUT);
    let actor = with_right(&st, actor, "manage_sources").await?;
    ds::set_view_owners(&st, &actor, &id, &strings(&body, "owners")).await?;
    Ok(ok())
}

async fn views_list(State(st): State<Shared>, Path(id): Path<String>, actor: Actor) -> ApiResult {
    let actor = with_right(&st, actor, "manage_sources").await?;
    Ok(json(&views::list_views(&st, &actor, &id).await?))
}

async fn view_save(State(st): State<Shared>, Path(id): Path<String>, actor: MaybeActor, req: Request) -> ApiResult {
    let (body, actor) = read!(actor, req, SOURCE_VIEW_INPUT);
    let actor = with_right(&st, actor, "manage_sources").await?;
    Ok(json(&views::save_view(&st, &actor, &id, &body).await?))
}

async fn view_impact(State(st): State<Shared>, Path((id, schema, name)): Path<(String, String, String)>, actor: Actor) -> ApiResult {
    let actor = with_right(&st, actor, "manage_sources").await?;
    Ok(json(&views::view_impact(&st, &actor, &id, &schema, &name).await?))
}

async fn view_refresh(State(st): State<Shared>, Path((id, schema, name)): Path<(String, String, String)>, actor: Actor) -> ApiResult {
    let actor = with_right(&st, actor, "manage_sources").await?;
    Ok(json(&views::refresh_view(&st, &actor, &id, &schema, &name).await?))
}

async fn view_schedule(State(st): State<Shared>, Path((id, schema, name)): Path<(String, String, String)>, actor: MaybeActor, req: Request) -> ApiResult {
    let (body, actor) = read!(actor, req, VIEW_REFRESH_SCHEDULE);
    let actor = with_right(&st, actor, "manage_sources").await?;
    views::set_view_refresh(&st, &actor, &id, &schema, &name, body.get("hours").unwrap_or(&Value::Null)).await?;
    Ok(ok())
}

async fn view_drop(State(st): State<Shared>, Path((id, schema, name)): Path<(String, String, String)>, actor: Actor) -> ApiResult {
    let actor = with_right(&st, actor, "manage_sources").await?;
    Ok(json(&views::drop_view(&st, &actor, &id, &schema, &name).await?))
}

async fn sync_stop(State(st): State<Shared>, Path(id): Path<String>, actor: Actor) -> ApiResult {
    let actor = with_right(&st, actor, "manage_metadata").await?;
    ds::stop_sync(&st, &actor, &id).await?;
    Ok(ok())
}

async fn relations(State(st): State<Shared>, Path(id): Path<String>, actor: Actor) -> ApiResult {
    Ok(json(&meta::list_relations(&st, &actor, &id).await?))
}

// ── Jobs ───────────────────────────────────────────────────────────────────

async fn job(State(st): State<Shared>, Path(id): Path<String>, _actor: Actor) -> ApiResult {
    match job_state(&st, &id).await? {
        Some(state) => Ok(json(&state)),
        None => Err(AppError::new("NOT_FOUND", "Job introuvable.")),
    }
}

/// Progress as server-sent events, until the job ends (twenty minutes at most).
async fn job_events(State(st): State<Shared>, Path(id): Path<String>, _actor: Actor) -> Response {
    struct Pace {
        st: Shared,
        id: String,
        last: String,
        turn: u32,
        over: bool,
    }
    let start = Pace { st, id, last: String::new(), turn: 0, over: false };
    let events = futures_util::stream::unfold(start, |mut p| async move {
        loop {
            if p.over || p.turn >= 2400 {
                return None;
            }
            if p.turn > 0 {
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
            p.turn += 1;
            let state = match job_state(&p.st, &p.id).await {
                Ok(Some(s)) => s,
                _ => return None,
            };
            let status = state.get("status").and_then(Value::as_str).unwrap_or("");
            p.over = status == "done" || status == "failed";
            let payload = serde_json::to_string(&state).unwrap_or_default();
            if payload != p.last {
                p.last = payload.clone();
                let chunk = format!("event: progress\ndata: {payload}\n\n");
                return Some((Ok::<Bytes, std::io::Error>(Bytes::from(chunk)), p));
            }
        }
    });
    let mut res = Response::new(Body::from_stream(events));
    let h = res.headers_mut();
    h.insert(header::CONTENT_TYPE, "text/event-stream".parse().unwrap());
    // `no-transform`: a relay that compresses (Next's) would hold the events until the end.
    h.insert(header::CACHE_CONTROL, "no-cache, no-transform".parse().unwrap());
    h.insert("x-accel-buffering", "no".parse().unwrap());
    res
}

// ── Structure ──────────────────────────────────────────────────────────────

async fn schema_tree(State(st): State<Shared>, actor: Actor) -> ApiResult {
    Ok(json(&meta::schema_tree(&st, &actor).await?))
}

async fn tables(State(st): State<Shared>, actor: MaybeActor, uri: Uri) -> ApiResult {
    let (q, actor) = query!(actor, uri, TABLES_QUERY);
    let datasource = q.get("datasource").and_then(Value::as_str).filter(|d| !d.is_empty());
    let opts = meta::ListTables {
        datasource,
        with_columns: q.get("columns").and_then(Value::as_str) == Some("1"),
        include_removed: q.get("removed").and_then(Value::as_str) == Some("1"),
    };
    Ok(json(&meta::list_tables(&st, &actor, opts).await?))
}

async fn table(State(st): State<Shared>, Path(id): Path<String>, actor: MaybeActor, uri: Uri) -> ApiResult {
    let (q, actor) = query!(actor, uri, TABLE_QUERY);
    let removed = q.get("removed").and_then(Value::as_str) == Some("1");
    Ok(json(&meta::get_table(&st, &actor, &id, removed).await?))
}

async fn table_patch(State(st): State<Shared>, Path(id): Path<String>, actor: MaybeActor, req: Request) -> ApiResult {
    let (body, actor) = read!(actor, req, TABLE_PATCH);
    let actor = with_right(&st, actor, "manage_metadata").await?;
    Ok(json(&meta::patch_table(&st, &actor, &id, &body).await?))
}

async fn column_patch(State(st): State<Shared>, Path(id): Path<String>, actor: MaybeActor, req: Request) -> ApiResult {
    let (body, actor) = read!(actor, req, COLUMN_PATCH);
    let actor = with_right(&st, actor, "manage_metadata").await?;
    Ok(json(&meta::patch_column(&st, &actor, &id, &body).await?))
}

async fn column_values(State(st): State<Shared>, Path(id): Path<String>, actor: MaybeActor, uri: Uri) -> ApiResult {
    let (q, actor) = query!(actor, uri, VALUES_QUERY);
    let search = q.get("search").and_then(Value::as_str).unwrap_or("");
    Ok(json(&meta::column_values(&st, &st, &actor, &id, search).await?))
}

/// Linked filters: Trino alone decides here, under the reader's identity.
async fn values_linked(State(st): State<Shared>, Path(id): Path<String>, actor: MaybeActor, req: Request) -> ApiResult {
    let (body, actor) = read!(actor, req, LINKED);
    let filters = filters_of(body.get("filters"));
    let values = linked_values(&st, &actor.principal(), &id, &filters, str_of(&body, "search"), 200).await?;
    let values: Vec<Value> = values.into_iter().map(|value| json!({ "value": value })).collect();
    Ok(json(&json!({ "values": values })))
}

async fn values_scope(State(st): State<Shared>, Path(id): Path<String>, actor: MaybeActor, req: Request) -> ApiResult {
    let (body, actor) = read!(actor, req, LINKED);
    let filters = filters_of(body.get("filters"));
    Ok(json(&meta::scoped_column_values(&st, &st, &actor, &id, &filters, str_of(&body, "search")).await?))
}

async fn values_put(State(st): State<Shared>, Path(id): Path<String>, actor: MaybeActor, req: Request) -> ApiResult {
    let (body, actor) = read!(actor, req, VALUES_INPUT);
    let actor = with_right(&st, actor, "manage_metadata").await?;
    let values = body.get("values").and_then(Value::as_array).cloned().unwrap_or_default();
    meta::put_column_values(&st, &actor, &id, &values).await?;
    Ok(ok())
}

async fn table_config(State(st): State<Shared>, Path(id): Path<String>, actor: Actor) -> ApiResult {
    Ok(json(&meta::export_table_config(&st, &actor, &id).await?))
}

async fn column_config(State(st): State<Shared>, Path(id): Path<String>, actor: Actor) -> ApiResult {
    Ok(json(&meta::export_column_config(&st, &actor, &id).await?))
}

async fn import(State(st): State<Shared>, actor: MaybeActor, req: Request) -> ApiResult {
    let (body, actor) = read!(actor, req, IMPORT_INPUT);
    let actor = with_right(&st, actor, "manage_metadata").await?;
    let table = Some(str_of(&body, "table")).filter(|t| !t.is_empty());
    let column = Some(str_of(&body, "column")).filter(|c| !c.is_empty());
    Ok(json(&meta::import_config(&st, &actor, table, column, body.get("config").unwrap_or(&Value::Null)).await?))
}

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/api/v1/engines", get(engines))
        .route("/api/v1/datasources", get(list).post(create))
        .route("/api/v1/datasources/test", post(test))
        .route("/api/v1/datasources/{id}", get(one).put(update).delete(delete))
        .route("/api/v1/datasources/{id}/shares", put(shares))
        .route("/api/v1/datasources/{id}/sync", post(sync))
        .route("/api/v1/datasources/{id}/sync/stop", post(sync_stop))
        .route("/api/v1/datasources/{id}/schemas", get(schemas).put(schemas_put))
        .route("/api/v1/datasources/{id}/dependencies", get(dependencies).post(dependency_create).put(dependencies_put))
        .route("/api/v1/datasources/{id}/internal", post(internal))
        .route("/api/v1/datasources/{id}/visible", post(visible))
        .route("/api/v1/datasources/{id}/view-owners", get(view_owners).put(view_owners_put))
        .route(eodia_base::actor::HOST_SOURCE_PATH, put(host_source))
        .route("/api/v1/datasources/{id}/views", get(views_list).post(view_save))
        .route("/api/v1/datasources/{id}/views/{schema}/{name}", axum::routing::delete(view_drop))
        .route("/api/v1/datasources/{id}/views/{schema}/{name}/impact", get(view_impact))
        .route("/api/v1/datasources/{id}/views/{schema}/{name}/refresh", post(view_refresh))
        .route("/api/v1/datasources/{id}/views/{schema}/{name}/schedule", put(view_schedule))
        .route("/api/v1/datasources/{id}/relations", get(relations))
        .route("/api/v1/jobs/{id}", get(job))
        .route("/api/v1/jobs/{id}/events", get(job_events))
        .route("/api/v1/schema-tree", get(schema_tree))
        .route("/api/v1/tables", get(tables))
        .route("/api/v1/tables/{id}", get(table).patch(table_patch))
        .route("/api/v1/tables/{id}/config", get(table_config))
        .route("/api/v1/columns/{id}", patch(column_patch))
        .route("/api/v1/columns/{id}/values", get(column_values).put(values_put))
        .route("/api/v1/columns/{id}/values/linked", post(values_linked))
        .route("/api/v1/columns/{id}/values/scope", post(values_scope))
        .route("/api/v1/columns/{id}/config", get(column_config))
        .route("/api/v1/metadata/import", post(import))
}
