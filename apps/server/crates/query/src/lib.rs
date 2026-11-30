//! Exécution des requêtes : compilateur (builder → SQL, [`compiler`]), moteur Trino avec cache,
//! comparaison, métadonnées et recherche ([`engine`]), exports CSV/JSON/XLSX ([`export`]),
//! historique et performance ([`history`]), préchargement des tableaux de bord (job `prewarm`).
//!
//! Routes : `POST /api/v1/query` (+ `/cancel`, `/export`), `POST /api/v1/export/table`,
//! `GET /api/v1/history`, `GET /api/v1/performance`, `POST /api/v1/questions/:id/{run,export,dataset}`,
//! `POST /api/v1/dashboards/:id/cards/:card/{run,export}`, `GET /api/v1/home/insights`
//! ([`insights`]). Une entrée hors schéma (valeurs `record(any)`, contraintes `array(any)`) se lit
//! comme JavaScript la lit : même réponse que Node, jusqu'à ses 500.

pub mod compiler;
pub mod engine;
pub mod export;
pub mod history;
pub mod insights;
pub mod run;

// Le graphe des crates (README, « Contribuer à la migration ») : ces domaines sont en dessous.
use eodia_sources as _;

use axum::body::Body;
use axum::extract::{Path, Request, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::Response;
use axum::routing::{get, post};
use eodia_base::cache::cache_purge_expired;
use eodia_base::http::{json, percent_encode};
use eodia_base::jobs::{enqueue, Enqueue, Jobs};
use eodia_base::jsnum::js_number;
use eodia_base::{ApiResult, AppError, Input, MaybeActor, Shared, ValidJson, ValidQuery, Via};
use eodia_contracts::schemas::{RUN_QUERY, TABLE_SEARCH};
use eodia_contracts::types::{ParameterValue, QuestionQuery, TableSearch};
use eodia_contracts::zod::{any, array, boolean, enumeration, object, record, string, unknown, Schema};
use engine::{CardRun, Failure, Outcome, QuestionRun, RunInput};
use regex::Regex;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, OnceLock};
use std::time::Instant;

fn answer(r: Outcome<Map<String, Value>>) -> ApiResult {
    match r {
        Ok(v) => Ok(json(&v)),
        Err(Failure::App(e)) => Err(e),
    }
}

macro_rules! body {
    ($req:expr, $schema:expr) => {
        match ValidJson::read($req, &$schema).await {
            Ok(v) => v,
            Err(refusal) => return Ok(refusal),
        }
    };
}

/// A table's search, once its schema passed (`TableSearchSchema`: Rust reads it as is).
fn search_of(body: &Value) -> Option<TableSearch> {
    body.get("search").filter(|v| !v.is_null()).and_then(|v| serde_json::from_value(v.clone()).ok())
}

fn flag(body: &Value, key: &str) -> bool {
    body.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn text(body: &Value, key: &str) -> Option<String> {
    body.get(key).and_then(Value::as_str).filter(|s| !s.is_empty()).map(String::from)
}

/// What a body carries for a run: filter values, constraints (as sent: read once the query's
/// kind is known) and search.
struct Filters {
    parameters: HashMap<String, ParameterValue>,
    constraints: Vec<Value>,
    search: Option<TableSearch>,
}

fn filters_of(body: &Value) -> Filters {
    Filters {
        parameters: body.get("parameters").and_then(Value::as_object).map(engine::values_of).unwrap_or_default(),
        constraints: body.get("constraints").and_then(Value::as_array).cloned().unwrap_or_default(),
        search: search_of(body),
    }
}

const FORMATS: &[&str] = &["csv", "json", "xlsx"];

static RUN: LazyLock<Schema> =
    LazyLock::new(|| RUN_QUERY.clone().extend(vec![("execution_id", string().max(64).optional()), ("question", string().optional())]));
static EXPORT: LazyLock<Schema> =
    LazyLock::new(|| RUN.clone().extend(vec![("format", enumeration(FORMATS)), ("name", string().max(120).optional())]));
static RUN_SAVED: LazyLock<Schema> = LazyLock::new(|| {
    object(vec![
        ("parameters", record(string(), any()).optional()),
        ("constraints", array(any()).optional()),
        ("fresh", boolean().optional()),
        ("stale", boolean().optional()),
        ("execution_id", string().max(64).optional()),
        ("search", TABLE_SEARCH.clone().optional()),
    ])
});
static QUESTION_EXPORT: LazyLock<Schema> = LazyLock::new(|| RUN_SAVED.clone().extend(vec![("format", enumeration(FORMATS))]));
static DATASET: LazyLock<Schema> = LazyLock::new(|| object(vec![("parameters", record(string(), any()).optional())]));
static CARD_RUN: LazyLock<Schema> = LazyLock::new(|| {
    object(vec![
        ("values", record(string(), any()).optional()),
        ("fresh", boolean().optional()),
        ("stale", boolean().optional()),
        ("search", TABLE_SEARCH.clone().optional()),
        ("constraints", array(any()).max(20).optional()),
    ])
});
static CARD_EXPORT: LazyLock<Schema> =
    LazyLock::new(|| CARD_RUN.clone().extend(vec![("format", enumeration(FORMATS)), ("name", string().max(200).optional())]));
static TABLE_EXPORT: LazyLock<Schema> = LazyLock::new(|| {
    object(vec![
        ("format", enumeration(&["csv", "xlsx"])),
        ("name", string().max(120).optional()),
        (
            "columns",
            array(object(vec![
                ("name", string().max(300)),
                ("label", string().max(300)),
                ("type", enumeration(&["text", "number", "date", "datetime", "boolean"])),
            ]))
            .min(1)
            .max(500),
        ),
        ("rows", array(array(unknown())).max(100_000)),
    ])
});
static CANCEL: LazyLock<Schema> = LazyLock::new(|| object(vec![("execution_id", string())]));

/// The run of an ad hoc query a body describes, once `RunQuerySchema` passed.
fn adhoc_input(body: &Value, origin: engine::Origin) -> Result<RunInput, AppError> {
    let query: QuestionQuery =
        serde_json::from_value(body.get("query").cloned().unwrap_or(Value::Null)).map_err(eodia_base::error::internal)?;
    let f = filters_of(body);
    let constraints = engine::constraints_for(&f.constraints, &query).map_err(|Failure::App(e)| e)?;
    let mut input = RunInput::new(query, origin, true);
    input.parameters = f.parameters;
    input.constraints = constraints;
    input.search = f.search;
    Ok(input)
}

/// `POST /api/v1/query`: run in Trino as the caller.
pub async fn query(State(st): State<Shared>, actor: MaybeActor, req: Request) -> ApiResult {
    let body = body!(req, RUN);
    let actor = actor.required()?;
    let origin = if actor.via == Via::Token { "api" } else { "editor" };
    let mut input = adhoc_input(&body, origin)?;
    input.fresh = flag(&body, "fresh");
    input.limit = body.get("limit").and_then(Value::as_f64).filter(|l| *l > 0.0).map(|l| l as usize);
    input.execution_id = text(&body, "execution_id");
    input.question_id = text(&body, "question");
    input.compare = text(&body, "compare");
    answer(engine::run_query(&st, &actor, &input).await)
}

/// `POST /api/v1/query/cancel`.
pub async fn cancel(State(st): State<Shared>, actor: MaybeActor, req: Request) -> ApiResult {
    let body = body!(req, CANCEL);
    let actor = actor.required()?;
    let id = body["execution_id"].as_str().unwrap_or_default();
    Ok(json(&json!({ "cancelled": run::cancel(&st, &actor, id).await })))
}

/// `download`: a result as a file, its name kept to letters, digits, spaces, `-` and `_`.
pub fn download(format: &str, name: &str, columns: &[Value], rows: &[Value]) -> Response {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"[^\p{L}\p{N} _-]+").unwrap());
    let base = if name.is_empty() { "resultat" } else { name };
    let safe = export::utf16_prefix(re.replace_all(base, "").trim(), 80);
    let safe = if safe.is_empty() { "resultat".to_string() } else { safe };
    let (body, kind): (Body, &'static str) = match format {
        "csv" => (export::to_csv(columns, rows).into(), "text/csv; charset=utf-8"),
        "json" => (export::to_json(columns, rows).into(), "application/json; charset=utf-8"),
        _ => (export::to_xlsx(columns, rows, &safe).into(), "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"),
    };
    let disposition = format!("attachment; filename*=UTF-8''{}", percent_encode(&format!("{safe}.{format}")));
    let mut res = Response::new(body);
    *res.status_mut() = StatusCode::OK;
    let h = res.headers_mut();
    if let Ok(v) = HeaderValue::from_str(&disposition) {
        h.insert(header::CONTENT_DISPOSITION, v);
    }
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(kind));
    res
}

fn downloaded(r: Outcome<Map<String, Value>>, format: &str, name: &str) -> ApiResult {
    match r {
        Ok(v) => {
            let empty = vec![];
            let columns = v.get("columns").and_then(Value::as_array).unwrap_or(&empty);
            let rows = v.get("rows").and_then(Value::as_array).unwrap_or(&empty);
            Ok(download(format, name, columns, rows))
        }
        Err(Failure::App(e)) => Err(e),
    }
}

fn str_of<'a>(body: &'a Value, key: &str) -> &'a str {
    body.get(key).and_then(Value::as_str).unwrap_or("")
}

/// `POST /api/v1/export/table`: what the person already sees, as a file — no query runs.
pub async fn export_table(actor: MaybeActor, req: Request) -> ApiResult {
    let body = body!(req, TABLE_EXPORT);
    actor.required()?;
    let columns: Vec<Value> = body["columns"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|c| {
            let mut c = c.clone();
            if let Some(o) = c.as_object_mut() {
                o.insert("role".into(), json!("field"));
            }
            c
        })
        .collect();
    let rows = body["rows"].as_array().cloned().unwrap_or_default();
    Ok(download(str_of(&body, "format"), str_of(&body, "name"), &columns, &rows))
}

/// `POST /api/v1/query/export`.
pub async fn query_export(State(st): State<Shared>, actor: MaybeActor, req: Request) -> ApiResult {
    let body = body!(req, EXPORT);
    let actor = actor.required()?;
    let mut input = adhoc_input(&body, "editor")?;
    input.limit = Some(body.get("limit").and_then(Value::as_f64).unwrap_or(100_000.0).min(100_000.0) as usize);
    downloaded(engine::run_query(&st, &actor, &input).await, str_of(&body, "format"), str_of(&body, "name"))
}

#[derive(Deserialize)]
pub struct HistoryQuery {
    all: Option<String>,
    origin: Option<String>,
    errors: Option<String>,
    before: Option<String>,
}

impl Input for HistoryQuery {
    fn schema() -> &'static Schema {
        static S: LazyLock<Schema> = LazyLock::new(|| {
            object(vec![
                ("all", enumeration(&["0", "1"]).optional()),
                ("origin", string().optional()),
                ("errors", enumeration(&["0", "1"]).optional()),
                ("before", string().optional()),
            ])
        });
        &S
    }
}

/// `GET /api/v1/history`.
pub async fn history_route(State(st): State<Shared>, actor: MaybeActor, ValidQuery(q): ValidQuery<HistoryQuery>) -> ApiResult {
    let actor = actor.required()?;
    let mut opts = history::HistoryOptions {
        all: q.all.as_deref() == Some("1"),
        origin: q.origin.filter(|o| !o.is_empty()),
        errors: q.errors.as_deref() == Some("1"),
        ..Default::default()
    };
    if let Some(b) = q.before.as_deref().filter(|b| !b.is_empty()) {
        // `Number(before)`: `NaN` and 0 filter nothing; a fraction or an infinity fails in Node.
        match js_number(b) {
            None => {}
            Some(n) if n.is_finite() && n.fract() == 0.0 && n.abs() < 9_007_199_254_740_992.0 => opts.before = Some(n as i64),
            // `invalid input syntax for type bigint` of PostgreSQL in Node.
            Some(n) => return Err(eodia_base::error::internal(format!("before={n}"))),
        }
    }
    Ok(json(&history::history(&st, &actor, &opts).await?))
}

#[derive(Deserialize)]
pub struct PerformanceQuery {
    days: Option<String>,
    all: Option<String>,
}

impl Input for PerformanceQuery {
    fn schema() -> &'static Schema {
        static S: LazyLock<Schema> =
            LazyLock::new(|| object(vec![("days", string().optional()), ("all", enumeration(&["0", "1"]).optional())]));
        &S
    }
}

/// `GET /api/v1/performance`.
pub async fn performance_route(State(st): State<Shared>, actor: MaybeActor, ValidQuery(q): ValidQuery<PerformanceQuery>) -> ApiResult {
    let actor = actor.required()?;
    let days = match q.days.as_deref().filter(|d| !d.is_empty()) {
        None => None,
        // `NaN` days end in a failure of PostgreSQL in Node (`invalid input syntax for type integer`).
        Some(d) => Some(js_number(d).ok_or_else(|| eodia_base::error::internal(format!("days={d}")))?),
    };
    Ok(json(&history::performance(&st, &actor, days, q.all.as_deref() == Some("1")).await?))
}

/// `GET /api/v1/home/insights`: the figures the home page finds alone, run as the caller.
pub async fn home_insights(State(st): State<Shared>, actor: MaybeActor) -> ApiResult {
    let actor = actor.required()?;
    Ok(json(&insights::home_insights(&st, &actor).await?))
}

fn question_run(body: &Value) -> QuestionRun {
    let f = filters_of(body);
    QuestionRun { parameters: f.parameters, constraints: f.constraints, search: f.search, ..Default::default() }
}

/// `POST /api/v1/questions/:id/run`.
pub async fn question_run_route(State(st): State<Shared>, Path(id): Path<String>, actor: MaybeActor, req: Request) -> ApiResult {
    let body = body!(req, RUN_SAVED);
    let actor = actor.required()?;
    let mut opts = question_run(&body);
    opts.origin = Some(if actor.via == Via::Token { "api" } else { "question" });
    opts.fresh = flag(&body, "fresh");
    opts.stale = flag(&body, "stale");
    opts.execution_id = text(&body, "execution_id");
    answer(engine::run_question(&st, &actor, &id, opts).await)
}

/// `POST /api/v1/questions/:id/export`.
pub async fn question_export(State(st): State<Shared>, Path(id): Path<String>, actor: MaybeActor, req: Request) -> ApiResult {
    let body = body!(req, QUESTION_EXPORT);
    let actor = actor.required()?;
    let q = eodia_content::items::get_question(&st, &actor, &id).await?;
    let mut opts = question_run(&body);
    opts.limit = Some(100_000);
    let qid = q.get("id").and_then(Value::as_str).unwrap_or(&id).to_string();
    downloaded(engine::run_question(&st, &actor, &qid, opts).await, str_of(&body, "format"), str_of(&q, "name"))
}

/// `POST /api/v1/questions/:id/dataset`: every row, fresh, columns typed.
pub async fn question_dataset(State(st): State<Shared>, Path(id): Path<String>, actor: MaybeActor, req: Request) -> ApiResult {
    let body = body!(req, DATASET);
    let actor = actor.required()?;
    let mut opts = QuestionRun { limit: Some(100_000), fresh: true, ..Default::default() };
    if let Some(m) = body.get("parameters").and_then(Value::as_object) {
        opts.parameters = engine::values_of(m);
    }
    let result = match engine::run_question(&st, &actor, &id, opts).await {
        Ok(v) => v,
        Err(Failure::App(e)) => return Err(e),
    };
    let columns: Vec<Value> = result
        .get("columns")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|c| {
            let mut o = Map::new();
            for k in ["name", "label", "type"] {
                if let Some(v) = c.get(k) {
                    o.insert(k.into(), v.clone());
                }
            }
            Value::Object(o)
        })
        .collect();
    let mut out = Map::new();
    out.insert("columns".into(), Value::Array(columns));
    out.insert("rows".into(), result.get("rows").cloned().unwrap_or(json!([])));
    if let Some(t) = result.get("truncated") {
        out.insert("truncated".into(), t.clone());
    }
    Ok(json(&out))
}

fn card_values(body: &Value) -> Map<String, Value> {
    body.get("values").and_then(Value::as_object).cloned().unwrap_or_default()
}

/// `POST /api/v1/dashboards/:id/cards/:card/run`: the filters a card is tied to read from the
/// dashboard itself.
pub async fn card_run(State(st): State<Shared>, Path((id, card)): Path<(String, String)>, actor: MaybeActor, req: Request) -> ApiResult {
    let body = body!(req, CARD_RUN);
    let actor = actor.required()?;
    let search = search_of(&body);
    let constraints = filters_of(&body).constraints;
    let opts = CardRun { fresh: flag(&body, "fresh"), stale: flag(&body, "stale"), search, constraints, ..Default::default() };
    answer(engine::run_card(&st, &actor, &id, &card, &card_values(&body), opts).await)
}

/// `POST /api/v1/dashboards/:id/cards/:card/export`.
pub async fn card_export(State(st): State<Shared>, Path((id, card)): Path<(String, String)>, actor: MaybeActor, req: Request) -> ApiResult {
    let body = body!(req, CARD_EXPORT);
    let actor = actor.required()?;
    let search = search_of(&body);
    let constraints = filters_of(&body).constraints;
    let opts = CardRun { limit: Some(100_000), search, constraints, ..Default::default() };
    downloaded(engine::run_card(&st, &actor, &id, &card, &card_values(&body), opts).await, str_of(&body, "format"), str_of(&body, "name"))
}

/// Les routes `/api/…` natives de ce domaine.
pub fn routes() -> axum::Router<Shared> {
    axum::Router::new()
        .route("/api/v1/query", post(query))
        .route("/api/v1/query/cancel", post(cancel))
        .route("/api/v1/query/export", post(query_export))
        .route("/api/v1/export/table", post(export_table))
        .route("/api/v1/history", get(history_route))
        .route("/api/v1/performance", get(performance_route))
        .route("/api/v1/home/insights", get(home_insights))
        .route("/api/v1/questions/{id}/run", post(question_run_route))
        .route("/api/v1/questions/{id}/export", post(question_export))
        .route("/api/v1/questions/{id}/dataset", post(question_dataset))
        .route("/api/v1/dashboards/{id}/cards/{card}/run", post(card_run))
        .route("/api/v1/dashboards/{id}/cards/{card}/export", post(card_export))
}

/// Expired results purged every minute; the dashboards marked « préchargés » warmed every
/// quarter of an hour (`housekeeping` in `packages/core/src/index.ts`).
async fn housekeeping(st: Shared) {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    {
        let mut last = LAST.lock().unwrap();
        if last.is_some_and(|t| t.elapsed().as_secs() < 60) {
            return;
        }
        *last = Some(Instant::now());
    }
    let _ = cache_purge_expired(&st).await;
    use chrono::Timelike;
    if chrono::Local::now().minute().is_multiple_of(15) {
        let _ = enqueue(&st, "prewarm", &json!({}), Enqueue { dedupe: Some("prewarm".into()), ..Default::default() }).await;
    }
}

/// Les jobs de ce domaine et ses tâches périodiques (voir `eodia_base::jobs`).
pub fn jobs() -> Jobs {
    Jobs::new()
        .handle("prewarm", |st, _payload, _progress, _stop| async move {
            engine::prewarm_dashboards(&st).await.map(|n| json!(n)).map_err(|e| e.message)
        })
        .every_tick("cache et préchargement", housekeeping)
}
