//! Le moteur d'exécution de `packages/core/src/query/run.ts` : compiler (builder, SQL, SQL
//! natif, variables, snippets, filtres de tableau de bord), exécuter dans Trino **sous l'identité
//! de la personne** (`id@espace` : l'OPA décide de chaque table, colonne et ligne), mettre en
//! cache, habiller (métadonnées, apparences des valeurs), journaliser — puis, pour une question
//! comparée, la même requête sur la période d'avant.
//!
//! Une source déléguée à son hôte se lit avec les droits que l'hôte donne à chacun
//! (`eodia_base::host`) : en cache pour la personne seule, jamais par un lien public. Un catalogue
//! que Trino a perdu est recréé, puis la requête relancée une fois. Une valeur de filtre ou une
//! contrainte hors schéma se lit comme JavaScript la lit (`compiler::analytics`) : même résultat,
//! même 400, ou le même 500 là où Node lève une `TypeError`.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use eodia_base::actor::Via;
use eodia_base::cache::{cache_get, cache_key, cache_put};
use eodia_base::db;
use eodia_base::decide::{access_fingerprint, can_query, column_access, native_allowed, query_level, table_access};
use eodia_base::error::internal;
use eodia_base::params;
use eodia_base::rows::kind_of_trino_type;
use eodia_base::snapshot::{ColumnAccess, DataAccess, QueryLevel, Snapshot};
use eodia_base::state::{Running, Shared};
use eodia_base::trino::{self, TrinoError};
use eodia_base::{Actor, AppError};
use eodia_content::items::{get_dashboard, get_question, metric_definition};
use eodia_contracts::types::{
    BuilderQuery, CardMapping, Constraint, DashboardParameter, ParameterTarget, ParameterValue, QuestionQuery, ResultColumn,
    SourceRef, SqlVariable, TableSearch,
};
use serde_json::{json, Map, Value};
use tokio_util::sync::CancellationToken;

use crate::compiler::analytics::{
    apply_constraints, card_constraints, compare_label, compared_query, condition_card, constraints_of, merge_compared, param_of,
    parse_condition_card_id, ValueError,
};
use crate::compiler::{
    compile_builder, expand_snippets, render_sql, snippet_names, ColumnInfo, CompileContext, CompiledSource, Error as CompileError,
    MetricInfo, TableInfo,
};
use crate::run::{catalog_missing, clean_statement, humanize, map_error, native_sql, normalize, searched, sql_columns, Registered};

/// Why a run did not end here.
#[derive(Debug)]
pub enum Failure {
    /// The refusal or error Node gives.
    App(AppError),
}

impl From<AppError> for Failure {
    fn from(e: AppError) -> Self {
        Failure::App(e)
    }
}

pub type Outcome<T> = Result<T, Failure>;

/// Saved JSON (a metric, a question, a dashboard's filters) this engine cannot read: written
/// through Node's schemas, it never is — were it, JavaScript would throw on it (500).
fn unreadable(e: impl std::fmt::Display) -> Failure {
    Failure::App(internal(format!("JSON enregistré illisible : {e}")))
}

/// A JavaScript `TypeError` on a value it cannot read: Node answers 500.
fn type_error(_: ValueError) -> Failure {
    Failure::App(internal("TypeError"))
}

/// Constraints as a request carries them (`array(any)`), for a query of this kind.
pub fn constraints_for(raw: &[Value], query: &QuestionQuery) -> Outcome<Vec<Constraint>> {
    constraints_of(raw, matches!(query, QuestionQuery::Builder(_))).map_err(type_error)
}

/// Where a run comes from (`Origin`), as `query_execution.origin` records it.
pub type Origin = &'static str;

/// `RunInput`.
#[derive(Debug, Clone)]
pub struct RunInput {
    pub query: QuestionQuery,
    pub parameters: HashMap<String, ParameterValue>,
    pub constraints: Vec<Constraint>,
    pub fresh: bool,
    /// A result past its cache duration will do, marked `stale`.
    pub stale: bool,
    pub limit: Option<usize>,
    pub origin: Origin,
    /// Written by the caller, not read from a saved question: their query level applies.
    pub adhoc: bool,
    pub question_id: Option<String>,
    pub dashboard_id: Option<String>,
    pub cache_ttl: Option<f64>,
    /// A key the caller may cancel the execution with.
    pub execution_id: Option<String>,
    /// Column metadata of a model, applied to the result.
    pub columns_meta: Option<Map<String, Value>>,
    pub search: Option<TableSearch>,
    pub compare: Option<String>,
}

impl RunInput {
    pub fn new(query: QuestionQuery, origin: Origin, adhoc: bool) -> Self {
        RunInput {
            query,
            parameters: HashMap::new(),
            constraints: vec![],
            fresh: false,
            stale: false,
            limit: None,
            origin,
            adhoc,
            question_id: None,
            dashboard_id: None,
            cache_ttl: None,
            execution_id: None,
            columns_meta: None,
            search: None,
            compare: None,
        }
    }
}

/// `today()`: the UTC day, as Node's `new Date().toISOString().slice(0, 10)`.
pub fn today() -> String {
    chrono::Utc::now().format("%Y-%m-%d").to_string()
}

const MAX_SOURCE_DEPTH: usize = 4;

/// JavaScript's truthiness of a JSON value.
pub fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

fn text(v: &Value) -> Option<String> {
    v.as_str().map(str::to_string)
}

/// `compareOf`: a visualization's comparison, when it asks for one.
pub fn compare_of(visualization: &Value) -> Option<String> {
    match visualization.get("settings").and_then(|s| s.get("compare")).and_then(Value::as_str) {
        Some(m @ ("previous_year" | "previous_period")) => Some(m.to_string()),
        _ => None,
    }
}

/// `Number(v)` as JavaScript reads a setting.
fn js_number_of(v: Option<&Value>) -> f64 {
    match v {
        None => f64::NAN,
        Some(Value::Null) => 0.0,
        Some(Value::Bool(b)) => f64::from(u8::from(*b)),
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Value::String(s)) => eodia_base::jsnum::js_number(s).unwrap_or(f64::NAN),
        Some(Value::Array(a)) => match a.len() {
            0 => 0.0,
            1 => js_number_of(a.first()),
            _ => f64::NAN,
        },
        Some(Value::Object(_)) => f64::NAN,
    }
}

/// `rowLimitOf`: the rows a question reads, as its table's « Limite de lignes » sets them.
pub fn row_limit_of(visualization: &Value) -> Option<usize> {
    let n = js_number_of(visualization.get("settings").and_then(|s| s.get("max_rows")));
    (n.is_finite() && n.fract() == 0.0 && n > 0.0).then(|| n.min(100_000.0) as usize)
}

// ── Contexte de compilation ─────────────────────────────────────────────────

#[derive(Default, Clone)]
struct Prepared {
    tables: HashMap<String, TableInfo>,
    questions: HashMap<String, CompiledSource>,
    metrics: HashMap<String, MetricInfo>,
    /// In the order met (a set).
    datasources: Vec<String>,
}

impl Prepared {
    fn context(&self, allow_sql: bool) -> CompileContext {
        CompileContext {
            tables: self.tables.clone(),
            questions: self.questions.clone(),
            metrics: self.metrics.clone(),
            today: today(),
            week_start: 1,
            allow_sql,
        }
    }
}

struct CompiledQuery {
    sql: String,
    columns: Option<Vec<ResultColumn>>,
}

fn compile_failure(e: CompileError) -> Failure {
    match e {
        CompileError::Compile(m) => Failure::App(AppError::new("INVALID_INPUT", m)),
        // A RangeError of the compiler: Node answers 500.
        CompileError::Range => Failure::App(internal("RangeError")),
        // A TypeError of JavaScript on a value it cannot read: 500 as well.
        CompileError::Type => Failure::App(internal("TypeError")),
    }
}

async fn load_table(st: &Shared, snap: &Snapshot, who: &str, id: &str, prepared: &mut Prepared) -> Outcome<()> {
    if prepared.tables.contains_key(id) {
        return Ok(());
    }
    let c = st.db().await?;
    let t = db::one(
        &c,
        "SELECT t.id, t.datasource_id, d.catalog, t.schema_name, t.name, t.label FROM db_table t JOIN datasource d ON d.id = t.datasource_id WHERE t.id = $1",
        &params![id],
    )
    .await?;
    let Some(t) = t else { return Err(denied()) };
    let ds = t["datasource_id"].as_str().unwrap_or_default().to_string();
    let schema = t["schema_name"].as_str().unwrap_or_default();
    let tid = t["id"].as_str().unwrap_or_default();
    if table_access(snap, who, &ds, schema, Some(tid)).access == DataAccess::None {
        return Err(denied());
    }
    let snap_table = snap.tables.get(id);
    let cols = db::many(
        &c,
        "SELECT id, name, data_type, label, semantic_type, format, fingerprint FROM db_column WHERE table_id = $1 AND status = 'active' ORDER BY position",
        &params![id],
    )
    .await?;
    if !prepared.datasources.contains(&ds) {
        prepared.datasources.push(ds);
    }
    let columns = cols
        .into_iter()
        .filter(|c| {
            let name = c["name"].as_str().unwrap_or_default();
            snap_table.is_none_or(|t| column_access(snap, who, t, name).access != ColumnAccess::Hidden)
        })
        .map(|c| ColumnInfo {
            name: text(&c["name"]).unwrap_or_default(),
            data_type: text(&c["data_type"]).unwrap_or_default(),
            label: text(&c["label"]),
            id: text(&c["id"]),
            semantic: text(&c["semantic_type"]),
            format: c["format"].as_object().cloned(),
            fingerprint: c.get("fingerprint").filter(|f| !f.is_null()).cloned(),
        })
        .collect();
    prepared.tables.insert(
        id.to_string(),
        TableInfo {
            id: tid.to_string(),
            catalog: text(&t["catalog"]).unwrap_or_default(),
            schema: schema.to_string(),
            name: text(&t["name"]).unwrap_or_default(),
            label: text(&t["label"]),
            columns,
        },
    );
    Ok(())
}

fn denied() -> Failure {
    Failure::App(AppError::new("DATA_ACCESS_DENIED", "Accès aux données refusé : table introuvable ou non autorisée."))
}

/// Result columns of a statement without running it: `LIMIT 0` returns the types.
async fn describe(st: &Shared, who: &str, sql: &str) -> Outcome<Vec<ColumnInfo>> {
    let statement = format!("SELECT * FROM (\n{sql}\n) LIMIT 0");
    match trino::run(st.clone(), &statement, who, usize::MAX, 60_000, CancellationToken::new(), None).await {
        Ok(res) => Ok(res
            .columns
            .into_iter()
            .map(|(name, ty)| ColumnInfo {
                label: Some(humanize(&name)),
                name,
                data_type: ty,
                id: None,
                semantic: None,
                format: None,
                fingerprint: None,
            })
            .collect()),
        // Not an `AppError` in Node: its 500 (a lost catalog too: only the run recreates them).
        Err(e) => Err(Failure::App(internal(format!("{e:?}")))),
    }
}

/// A measure written by hand (`fn: custom`): its result column is `custom`, `custom#2`…
fn is_custom_measure(c: &ResultColumn) -> bool {
    c.role == "metric" && (c.name == "custom" || c.name.strip_prefix("custom#").is_some_and(|n| n.parse::<u32>().is_ok()))
}

fn source_column(c: &ResultColumn) -> ColumnInfo {
    let ty = match c.kind.as_str() {
        "number" => "double",
        "date" => "date",
        "datetime" => "timestamp(3)",
        "boolean" => "boolean",
        _ => "varchar",
    };
    ColumnInfo {
        name: c.name.clone(),
        data_type: ty.into(),
        label: Some(c.label.clone()),
        id: c.extra.get("source").and_then(|s| s.get("column")).filter(|v| truthy(Some(v))).and_then(text),
        semantic: c.extra.get("semantic").filter(|v| truthy(Some(v))).and_then(text),
        format: c.extra.get("format").filter(|v| truthy(Some(v))).and_then(Value::as_object).cloned(),
        fingerprint: None,
    }
}

type Pinned<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

fn prepare<'a>(
    st: &'a Shared,
    actor: &'a Actor,
    snap: &'a Snapshot,
    query: &'a BuilderQuery,
    prepared: &'a mut Prepared,
    depth: usize,
) -> Pinned<'a, Outcome<()>> {
    Box::pin(async move {
        if depth > MAX_SOURCE_DEPTH {
            return Err(AppError::new("INVALID_INPUT", "Trop de questions imbriquées.").into());
        }
        let who = actor.principal();
        let mut refs: Vec<SourceRef> = vec![query.source.clone()];
        refs.extend(query.joins.iter().flatten().map(|j| j.source.clone()));
        for a in query.aggregations.iter().flatten() {
            let Some(metric) = a.metric.as_ref().filter(|m| a.func == "metric" && !m.is_empty()) else { continue };
            if prepared.metrics.contains_key(metric) {
                continue;
            }
            let Some(m) = metric_definition(st, actor, metric).await else {
                return Err(AppError::new("NOT_FOUND", "Métrique introuvable ou inaccessible.").into());
            };
            fn read<T: serde::de::DeserializeOwned>(m: &Value, k: &str) -> Outcome<T> {
                serde_json::from_value(m.get(k).cloned().unwrap_or(Value::Null)).map_err(unreadable)
            }
            let info = MetricInfo {
                id: text(&m["id"]).unwrap_or_default(),
                name: text(&m["name"]).unwrap_or_default(),
                source: read(&m, "source")?,
                aggregation: read(&m, "aggregation")?,
                filters: serde_json::from_value(m.get("filters").filter(|f| !f.is_null()).cloned().unwrap_or(json!([])))
                    .map_err(unreadable)?,
            };
            refs.push(info.source.clone());
            prepared.metrics.insert(info.id.clone(), info);
        }
        for r in refs {
            match r {
                SourceRef::Table { id } => load_table(st, snap, &who, &id, prepared).await?,
                SourceRef::Question { id } => {
                    if prepared.questions.contains_key(&id) {
                        continue;
                    }
                    let q = get_question(st, actor, &id).await?;
                    let inner: QuestionQuery = serde_json::from_value(q["query"].clone()).map_err(unreadable)?;
                    let compiled = compile_query(st, actor, snap, &inner, &HashMap::new(), &[], prepared, depth + 1).await?;
                    let columns: Vec<ColumnInfo> = match &inner {
                        QuestionQuery::Builder(_) => compiled.columns.iter().flatten().map(source_column).collect(),
                        _ => describe(st, &who, &compiled.sql).await?,
                    };
                    // A model's own column metadata wins.
                    let meta = q.get("columns_meta").and_then(Value::as_object);
                    let columns = columns
                        .into_iter()
                        .map(|mut c| {
                            let Some(m) = meta.and_then(|m| m.get(&c.name)).filter(|m| truthy(Some(m))) else { return c };
                            if truthy(m.get("label")) {
                                c.label = text(&m["label"]);
                            }
                            if let Some(s) = m.get("semantic") {
                                c.semantic = text(s);
                            }
                            if truthy(m.get("format")) {
                                c.format = m["format"].as_object().cloned();
                            }
                            c
                        })
                        .collect();
                    prepared.questions.insert(id, CompiledSource { sql: compiled.sql, label: text(&q["name"]), columns });
                }
            }
        }
        Ok(())
    })
}

#[allow(clippy::too_many_arguments)]
fn compile_query<'a>(
    st: &'a Shared,
    actor: &'a Actor,
    snap: &'a Snapshot,
    query: &'a QuestionQuery,
    parameters: &'a HashMap<String, ParameterValue>,
    constraints: &'a [Constraint],
    prepared: &'a mut Prepared,
    depth: usize,
) -> Pinned<'a, Outcome<CompiledQuery>> {
    Box::pin(async move {
        let who = actor.principal();
        let (sql, variables, native) = match query {
            QuestionQuery::Builder(b) => {
                prepare(st, actor, snap, b, prepared, depth).await?;
                let allow_sql = prepared.datasources.iter().all(|ds| can_query(snap, &who, ds, QueryLevel::Sql));
                let applied;
                let q = if constraints.is_empty() {
                    b
                } else {
                    applied = apply_constraints(b, constraints);
                    &applied
                };
                let out = compile_builder(q, &prepared.context(allow_sql)).map_err(compile_failure)?;
                return Ok(CompiledQuery { sql: out.sql, columns: Some(out.columns) });
            }
            QuestionQuery::Sql(q) => (&q.sql, q.variables.as_deref(), None),
            QuestionQuery::Native(q) => (&q.sql, q.variables.as_deref(), Some(&q.datasource)),
        };
        let names = snippet_names(sql);
        let mut text = sql.clone();
        if !names.is_empty() {
            let c = st.db().await?;
            let rows =
                db::many(&c, "SELECT name, content FROM snippet WHERE name = ANY($1) AND workspace_id = $2", &params![names, actor.workspace_id])
                    .await?;
            let by_name: HashMap<String, String> =
                rows.iter().filter_map(|r| Some((r["name"].as_str()?.to_string(), r["content"].as_str()?.to_string()))).collect();
            text = expand_snippets(&text, |n| by_name.get(n).cloned()).map_err(compile_failure)?;
        }
        let empty: Vec<SqlVariable> = vec![];
        let rendered = render_sql(&text, variables.unwrap_or(&empty), parameters, &today(), 1, constraints).map_err(compile_failure)?;
        let rendered = clean_statement(&rendered);
        let mut sql = rendered.clone();
        if let Some(id) = native {
            let Some(ds) = snap.datasources.get(id) else { return Err(AppError::new("NOT_FOUND", "Source introuvable.").into()) };
            if ds.schemas.is_some() {
                return Err(AppError::new("DATA_ACCESS_DENIED", "Le SQL natif est indisponible sur une source limitée à certaines bases.").into());
            }
            if !native_allowed(snap, &who, &ds.id) {
                return Err(AppError::new(
                    "DATA_ACCESS_DENIED",
                    "Le SQL natif est réservé aux personnes sans restriction de ligne ni de colonne sur cette source.",
                )
                .into());
            }
            sql = native_sql(&ds.catalog, &rendered);
        }
        // A dashboard filter tied to a result column: the statement becomes the source of a
        // question that filters it, as a question built on a SQL question would.
        let on_columns: Vec<Constraint> = constraints
            .iter()
            .filter(|c| matches!(&c.target, ParameterTarget::Column { column } if column.join.as_deref().unwrap_or("").is_empty()))
            .cloned()
            .collect();
        if !on_columns.is_empty() {
            let inner = "__sql";
            let mut scoped = prepared.clone();
            let columns = describe(st, &who, &sql).await?;
            scoped.questions.insert(inner.into(), CompiledSource { sql: sql.clone(), label: Some(String::new()), columns });
            let base: BuilderQuery =
                serde_json::from_value(json!({ "source": { "kind": "question", "id": inner } })).map_err(|e| Failure::App(internal(e)))?;
            let out = compile_builder(&apply_constraints(&base, &on_columns), &scoped.context(true)).map_err(compile_failure)?;
            sql = out.sql;
        }
        Ok(CompiledQuery { sql, columns: None })
    })
}

// ── Exécution ───────────────────────────────────────────────────────────────

/// `runQuery`: the query — and, compared, the same over the period before, set beside it.
pub async fn run_query(st: &Shared, actor: &Actor, input: &RunInput) -> Outcome<Map<String, Value>> {
    let main = run_once(st, actor, input).await?;
    let (Some(mode), QuestionQuery::Builder(b)) = (&input.compare, &input.query) else { return Ok(main) };
    let Some((query, constraints, shift)) = compared_query(b, &input.constraints, mode, &today()) else { return Ok(main) };
    let mut rest = input.clone();
    rest.execution_id = None;
    rest.compare = None;
    rest.query = QuestionQuery::Builder(query);
    rest.constraints = constraints;
    Ok(match run_once(st, actor, &rest).await {
        Ok(previous) => merge_compared(main, &previous, shift, compare_label(mode)),
        Err(_) => main,
    })
}

/// The Trino statement a query of the person's compiles to, without running it — what a
/// question proposed by the copilot is checked with (`EXPLAIN`, under the same identity).
pub async fn statement_of(st: &Shared, actor: &Actor, query: &QuestionQuery) -> Outcome<String> {
    eodia_base::host::delegated_rights(st, actor).await;
    let snap = st.snapshot().await?;
    let who = actor.principal();
    let mut prepared = Prepared::default();
    let compiled = compile_query(st, actor, &snap, query, &HashMap::new(), &[], &mut prepared, 0).await?;
    if matches!(query, QuestionQuery::Builder(_)) && prepared.datasources.iter().any(|ds| !can_query(&snap, &who, ds, QueryLevel::Builder)) {
        return Err(AppError::new("FORBIDDEN", "Vous n'avez pas le droit d'interroger cette source.").into());
    }
    Ok(compiled.sql)
}

async fn run_once(st: &Shared, actor: &Actor, input: &RunInput) -> Outcome<Map<String, Value>> {
    // The person's rights at the host known before deciding (from memory, mostly).
    eodia_base::host::delegated_rights(st, actor).await;
    let snap = st.snapshot().await?;
    let who = actor.principal();
    let mut prepared = Prepared::default();
    if input.adhoc {
        let needed = match input.query {
            QuestionQuery::Builder(_) => QueryLevel::Builder,
            QuestionQuery::Sql(_) => QueryLevel::Sql,
            QuestionQuery::Native(_) => QueryLevel::Native,
        };
        if !snap.datasources.keys().any(|ds| query_level(&snap, &who, ds) >= needed) {
            return Err(AppError::new(
                "FORBIDDEN",
                match needed {
                    QueryLevel::Builder => "Vous n'avez le droit d'interroger aucune source.",
                    QueryLevel::Sql => "Vous n'avez pas le droit d'écrire du SQL.",
                    _ => "Vous n'avez pas le droit d'écrire du SQL natif.",
                },
            )
            .into());
        }
    }
    let compiled = compile_query(st, actor, &snap, &input.query, &input.parameters, &input.constraints, &mut prepared, 0).await?;
    if input.adhoc && matches!(input.query, QuestionQuery::Builder(_)) {
        for ds in &prepared.datasources {
            if !can_query(&snap, &who, ds, QueryLevel::Builder) {
                return Err(AppError::new("FORBIDDEN", "Vous n'avez pas le droit d'interroger cette source.").into());
            }
        }
    }
    let limit = input.limit.unwrap_or(st.cfg.max_rows).min(1_000_000);
    let statement = match &input.search {
        Some(s) => searched(&compiled.sql, &s.text, &s.columns),
        None => compiled.sql.clone(),
    };
    // What reads a delegated source is read with each one's own rights: cached for the person alone.
    let person = prepared.datasources.iter().any(|ds| snap.datasources.get(ds).is_some_and(|d| d.delegated))
        || eodia_base::host::reads_delegated(&snap, &statement);
    // A public link reads as its author: a delegated source is read by the person themselves only.
    if person && actor.via == Via::Share {
        return Err(AppError::new("FORBIDDEN", "Les données de l'application hôte ne se lisent pas par un lien public.").into());
    }
    let key = cache_key(&statement, &access_fingerprint(&snap, &who, person), limit as u64);
    drop(snap);
    if input.origin != "editor" && !input.fresh {
        let stale = if input.stale { st.cfg.cache_stale_ttl } else { 0.0 };
        if let Some(Value::Object(mut hit)) = cache_get(st, &key, stale).await? {
            let ms = hit.get("duration_ms").and_then(Value::as_f64).unwrap_or(0.0);
            let rows = hit.get("rows").and_then(Value::as_array).map_or(0, Vec::len);
            log_execution(st, actor, input, &statement, ms as i64, Some(rows as i64), None, true);
            hit.insert("sql".into(), json!(statement));
            return Ok(hit);
        }
    }

    let started = Instant::now();
    let cancel = CancellationToken::new();
    let slot = Arc::new(Mutex::new(None));
    let exec_key = input.execution_id.as_ref().filter(|e| !e.is_empty()).map(|e| format!("{}:{e}", actor.user_id));
    if let Some(k) = &exec_key {
        st.running.lock().unwrap().insert(k.clone(), Running { cancel: cancel.clone(), query_id: slot.clone() });
    }
    let _registered = Registered { st, key: exec_key };
    let run = || trino::run(st.clone(), &statement, &who, limit, st.cfg.query_timeout_ms, cancel.clone(), Some(slot.clone()));
    let first = run().await;
    let outcome = match first {
        // Trino restarted and lost its catalogs (catalog.store=memory): recreate, then once more.
        Err(TrinoError::Query { ref message, .. }) if catalog_missing(message) => {
            if eodia_sources::datasources::ensure_catalogs(st).await?.created.is_empty() {
                first
            } else {
                run().await
            }
        }
        other => other,
    };
    let res = match outcome {
        Ok(res) => res,
        Err(err) => {
            let mapped = map_error(err, st.cfg.query_timeout_ms);
            log_execution(st, actor, input, &statement, started.elapsed().as_millis() as i64, None, Some(mapped.message.clone()), false);
            return Err(mapped.into());
        }
    };
    let columns: Vec<Value> = match compiled.columns {
        Some(cols) => cols
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let mut v = serde_json::to_value(c).unwrap_or(Value::Null);
                // A custom measure is whatever its expression returns: a number, a text, a date…
                if is_custom_measure(c) {
                    if let Some((_, ty)) = res.columns.get(i) {
                        let kind = kind_of_trino_type(ty);
                        v["type"] = json!(if kind == "other" { "text" } else { kind });
                    }
                }
                v
            })
            .collect(),
        None => sql_columns(&res.columns),
    };
    // The column metadata of a model, or of a saved question, dresses its result.
    let dressed: Vec<Value> = match &input.columns_meta {
        None => columns,
        Some(meta) => columns
            .into_iter()
            .map(|mut c| {
                let name = c["name"].as_str().unwrap_or_default().to_string();
                let Some(m) = meta.get(&name).filter(|m| truthy(Some(m))) else { return c };
                if let Some(o) = c.as_object_mut() {
                    for k in ["label", "semantic", "format"] {
                        if truthy(m.get(k)) {
                            o.insert(k.into(), m[k].clone());
                        }
                    }
                }
                c
            })
            .collect(),
    };
    let kinds: Vec<String> = dressed.iter().map(|c| c["type"].as_str().unwrap_or("text").to_string()).collect();
    let rows: Vec<Value> = res
        .data
        .into_iter()
        .map(|row| {
            let mut cells = row.into_iter();
            Value::Array(kinds.iter().map(|k| normalize(cells.next().unwrap_or(Value::Null), k)).collect())
        })
        .collect();
    let count = rows.len();
    let ms = started.elapsed().as_millis() as i64;
    let ids: Vec<String> = dressed
        .iter()
        .filter_map(|c| c.get("source").and_then(|s| s.get("column")).filter(|v| truthy(Some(v))).and_then(text))
        .collect();
    let mut out = Map::new();
    out.insert("columns".into(), Value::Array(dressed));
    out.insert("rows".into(), Value::Array(rows));
    out.insert("truncated".into(), json!(res.truncated));
    out.insert("duration_ms".into(), json!(ms));
    out.insert("sql".into(), json!(statement));
    let looks = match value_looks(st, &ids).await {
        Ok(l) => l,
        Err(e) => {
            let mapped = AppError::new("QUERY_FAILED", e.message.clone());
            log_execution(st, actor, input, &statement, ms, None, Some(mapped.message.clone()), false);
            return Err(mapped.into());
        }
    };
    if !looks.is_empty() {
        out.insert("looks".into(), Value::Object(looks));
    }
    if input.origin != "editor" {
        let ttl = ttl_for(st, input, &prepared).await?;
        if ttl != Some(0.0) {
            cache_put(st, &key, &out, ttl).await;
        }
    }
    log_execution(st, actor, input, &statement, ms, Some(count as i64), None, false);
    Ok(out)
}

/// `valueLooks`: the label, colour and pictogram of the values of these columns, by column id.
pub async fn value_looks(st: &Shared, column_ids: &[String]) -> Result<Map<String, Value>, AppError> {
    let mut out = Map::new();
    if column_ids.is_empty() {
        return Ok(out);
    }
    let c = st.db().await?;
    let rows = db::many(
        &c,
        "SELECT column_id, value, label, color, icon, image_url FROM column_value
     WHERE column_id = ANY($1) AND (label IS NOT NULL OR color IS NOT NULL OR icon IS NOT NULL OR image_url IS NOT NULL)",
        &params![column_ids],
    )
    .await?;
    for mut r in rows {
        let id = r.remove("column_id").and_then(|v| text(&v)).unwrap_or_default();
        if let Value::Array(list) = out.entry(id).or_insert_with(|| json!([])) {
            list.push(Value::Object(r));
        }
    }
    Ok(out)
}

/// `ttlFor`: how long the result is kept; `None`: adaptive.
async fn ttl_for(st: &Shared, input: &RunInput, prepared: &Prepared) -> Result<Option<f64>, AppError> {
    if let Some(t) = input.cache_ttl {
        return Ok(Some(t));
    }
    let c = st.db().await?;
    if !prepared.datasources.is_empty() {
        let rows =
            db::many(&c, "SELECT (options->>'cache_ttl')::int AS ttl FROM datasource WHERE id = ANY($1)", &params![prepared.datasources]).await?;
        let min = rows.iter().filter_map(|r| r["ttl"].as_f64()).fold(None, |m: Option<f64>, t| Some(m.map_or(t, |m| m.min(t))));
        if min.is_some() {
            return Ok(min);
        }
    }
    let setting = db::one(&c, "SELECT value FROM instance_setting WHERE key = 'cache'", &[]).await?;
    let value = setting.as_ref().and_then(|s| s.get("value"));
    if truthy(value.and_then(|v| v.get("adaptive"))) {
        return Ok(None);
    }
    Ok(Some(value.and_then(|v| v.get("ttl")).and_then(Value::as_f64).unwrap_or(st.cfg.default_cache_ttl)))
}

#[allow(clippy::too_many_arguments)]
fn log_execution(st: &Shared, actor: &Actor, input: &RunInput, sql: &str, ms: i64, rows: Option<i64>, error: Option<String>, cached: bool) {
    let pool = st.pool.clone();
    let user = (actor.via != Via::System).then(|| actor.user_id.clone());
    let workspace = Some(actor.workspace_id.clone()).filter(|w| !w.is_empty());
    let (origin, question, dashboard, sql) = (input.origin.to_string(), input.question_id.clone(), input.dashboard_id.clone(), sql.to_string());
    let (ms, rows) = (ms as i32, rows.map(|r| r as i32));
    tokio::spawn(async move {
        let Ok(c) = pool.get().await else { return };
        let _ = c
            .execute(
                "INSERT INTO query_execution (user_id, origin, question_id, dashboard_id, sql, duration_ms, row_count, error, cached, workspace_id)
                 VALUES ($1::text::uuid, $2, $3::text::uuid, $4::text::uuid, $5, $6, $7, $8, $9, $10::text::uuid)",
                &[&user, &origin, &question, &dashboard, &sql, &ms, &rows, &error, &cached, &workspace],
            )
            .await;
    });
}

// ── Questions et cartes ─────────────────────────────────────────────────────

/// `runQuestion`'s options.
#[derive(Debug, Clone, Default)]
pub struct QuestionRun {
    pub parameters: HashMap<String, ParameterValue>,
    /// As the request carries them: read once the question's kind is known.
    pub constraints: Vec<Value>,
    pub fresh: bool,
    pub stale: bool,
    pub origin: Option<Origin>,
    pub dashboard_id: Option<String>,
    pub execution_id: Option<String>,
    pub limit: Option<usize>,
    pub search: Option<TableSearch>,
}

fn query_of(v: &Value) -> Outcome<QuestionQuery> {
    serde_json::from_value(v.clone()).map_err(unreadable)
}

/// `runQuestion`: a saved question, as its author saved it — rows, cache, metadata, comparison.
pub async fn run_question(st: &Shared, actor: &Actor, id: &str, opts: QuestionRun) -> Outcome<Map<String, Value>> {
    let q = get_question(st, actor, id).await?;
    let mut input = RunInput::new(query_of(&q["query"])?, opts.origin.unwrap_or("question"), false);
    input.question_id = Some(id.to_string());
    input.parameters = opts.parameters;
    input.constraints = constraints_for(&opts.constraints, &input.query)?;
    input.fresh = opts.fresh;
    input.stale = !opts.fresh && opts.stale;
    input.dashboard_id = opts.dashboard_id.filter(|d| !d.is_empty());
    input.execution_id = opts.execution_id.filter(|e| !e.is_empty());
    input.search = opts.search;
    input.limit = opts.limit.or_else(|| row_limit_of(&q["visualization"])).filter(|l| *l > 0);
    input.cache_ttl = q.get("cache_ttl").and_then(Value::as_f64);
    input.columns_meta = q.get("columns_meta").and_then(Value::as_object).cloned();
    input.compare = compare_of(&q["visualization"]);
    run_query(st, actor, &input).await
}

/// `runCard`'s options.
#[derive(Debug, Clone, Default)]
pub struct CardRun {
    pub fresh: bool,
    pub stale: bool,
    pub origin: Option<Origin>,
    /// Values the caller cannot change (a public link's).
    pub locked: Map<String, Value>,
    /// An export's rows, rather than the card's own.
    pub limit: Option<usize>,
    pub search: Option<TableSearch>,
    /// Filters a person sets in passing (a click on a chart no dashboard filter is tied to):
    /// they narrow the card further, over those the dashboard ties to it.
    pub constraints: Vec<Value>,
}

/// Values as a request carries them (`record(any)`), `null` dropped: what is neither a text nor
/// a list is kept, read as JavaScript reads it once a filter uses it.
pub fn values_of(values: &Map<String, Value>) -> HashMap<String, ParameterValue> {
    values.iter().filter_map(|(k, v)| param_of(v).map(|p| (k.clone(), p))).collect()
}

/// `runCard`: a card of a dashboard with the filters' values — the filters it is tied to read
/// from the dashboard itself: a caller never lifts what a card filters, it may only narrow it
/// (`opts.constraints`).
pub async fn run_card(st: &Shared, actor: &Actor, dashboard_id: &str, card_id: &str, values: &Map<String, Value>, opts: CardRun) -> Outcome<Map<String, Value>> {
    let d = get_dashboard(st, actor, dashboard_id).await?;
    let empty = vec![];
    let cards = d.get("cards").and_then(Value::as_array).unwrap_or(&empty);
    let tabs = d.get("tabs").and_then(Value::as_array).unwrap_or(&empty);
    let by_id = |list: &'_ Vec<Value>, id: &str| -> Option<Value> { list.iter().find(|c| c.get("id").and_then(Value::as_str) == Some(id)).cloned() };
    // A query rule of a card's or a tab's display condition runs as a card of its own.
    let card: Option<Value> = match parse_condition_card_id(card_id) {
        Some((owner, index)) => {
            let condition = by_id(cards, &owner)
                .and_then(|c| c.get("condition").filter(|v| !v.is_null()).cloned())
                .or_else(|| by_id(tabs, &owner).and_then(|t| t.get("condition").filter(|v| !v.is_null()).cloned()))
                .or_else(|| {
                    // A pane of a group of cards, conditioned as a tab is.
                    let panes: Vec<Value> = cards.iter().filter_map(|c| c.get("group")?.get("panes")?.as_array()).flatten().cloned().collect();
                    by_id(&panes, &owner).and_then(|p| p.get("condition").filter(|v| !v.is_null()).cloned())
                });
            let rule = condition.as_ref().and_then(|c| c.get("rules")).and_then(|r| r.get(index)).cloned();
            match rule {
                Some(rule) if rule.get("kind").and_then(Value::as_str) == Some("query") => {
                    let variables: Option<Vec<SqlVariable>> = match rule.get("variables").filter(|v| !v.is_null()) {
                        Some(v) => Some(serde_json::from_value(v.clone()).map_err(unreadable)?),
                        None => None,
                    };
                    let mappings: Option<Vec<CardMapping>> = match rule.get("mappings").filter(|v| !v.is_null()) {
                        Some(v) => Some(serde_json::from_value(v.clone()).map_err(unreadable)?),
                        None => None,
                    };
                    let sql = rule.get("sql").and_then(Value::as_str).ok_or_else(|| unreadable("sql"))?;
                    Some(Value::Object(condition_card(&owner, index, sql, variables.as_ref(), mappings.as_ref())))
                }
                _ => None,
            }
        }
        None => by_id(cards, card_id),
    };
    let Some(card) = card.filter(|c| c.get("kind").and_then(Value::as_str) == Some("question")) else {
        return Err(AppError::new("NOT_FOUND", "Carte introuvable.").into());
    };
    let mut merged = values.clone();
    for (k, v) in &opts.locked {
        merged.insert(k.clone(), v.clone());
    }
    let merged = values_of(&merged);
    let mappings: Vec<CardMapping> = match card.get("mappings").filter(|v| !v.is_null()) {
        Some(m) => serde_json::from_value(m.clone()).map_err(unreadable)?,
        None => vec![],
    };
    let parameters: Vec<DashboardParameter> = match d.get("parameters").filter(|v| !v.is_null()) {
        Some(p) => serde_json::from_value(p.clone()).map_err(unreadable)?,
        None => vec![],
    };
    let constraints = card_constraints(&mappings, &parameters, &merged).map_err(type_error)?;
    let dashboard_ttl = d.get("cache_ttl").and_then(Value::as_f64);
    let card_viz = card.get("visualization").filter(|v| !v.is_null());
    let common = |query: QuestionQuery, viz: &Value| -> Outcome<RunInput> {
        let mut all = constraints.clone();
        all.extend(constraints_for(&opts.constraints, &query)?);
        let mut input = RunInput::new(query, opts.origin.unwrap_or("card"), false);
        input.dashboard_id = Some(dashboard_id.to_string());
        input.constraints = all;
        input.fresh = opts.fresh;
        input.stale = !opts.fresh && opts.stale;
        input.search = opts.search.clone();
        input.limit = opts.limit.or_else(|| row_limit_of(viz)).filter(|l| *l > 0);
        input.compare = compare_of(viz);
        Ok(input)
    };
    if let Some(qid) = card.get("question").filter(|v| truthy(Some(v))).and_then(Value::as_str) {
        let q = get_question(st, actor, qid).await?;
        let viz = card_viz.unwrap_or(&q["visualization"]);
        let mut input = common(query_of(&q["query"])?, viz)?;
        input.question_id = text(&q["id"]);
        input.cache_ttl = q.get("cache_ttl").and_then(Value::as_f64).or(dashboard_ttl);
        input.columns_meta = q.get("columns_meta").and_then(Value::as_object).cloned();
        return run_query(st, actor, &input).await;
    }
    let Some(query) = card.get("query").filter(|v| truthy(Some(v))) else {
        return Err(AppError::new("NOT_FOUND", "Carte sans question.").into());
    };
    let mut input = common(query_of(query)?, card_viz.unwrap_or(&Value::Null))?;
    input.cache_ttl = dashboard_ttl;
    run_query(st, actor, &input).await
}

/// `prewarmDashboards`: the cache of the dashboards marked « préchargés » warmed, as their author.
pub async fn prewarm_dashboards(st: &Shared) -> Result<u64, AppError> {
    let c = st.db().await?;
    let dashboards = db::many(
        &c,
        "SELECT id, created_by, workspace_id, cards, parameters FROM dashboard WHERE preload AND NOT archived AND created_by IS NOT NULL",
        &[],
    )
    .await?;
    drop(c);
    let mut n = 0;
    for d in dashboards {
        let actor = Actor::new(text(&d["created_by"]).unwrap_or_default(), text(&d["workspace_id"]).unwrap_or_default(), Via::System);
        let values: Map<String, Value> = d["parameters"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| Some((p.get("id")?.as_str()?.to_string(), p.get("default").cloned().unwrap_or(Value::Null))))
            .collect();
        let id = text(&d["id"]).unwrap_or_default();
        for card in d["cards"].as_array().into_iter().flatten() {
            if card.get("kind").and_then(Value::as_str) != Some("question") {
                continue;
            }
            let Some(cid) = card.get("id").and_then(Value::as_str) else { continue };
            let opts = CardRun { fresh: true, origin: Some("card"), ..Default::default() };
            if run_card(st, &actor, &id, cid, &values, opts).await.is_ok() {
                n += 1;
            }
        }
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_settings_as_node() {
        assert_eq!(row_limit_of(&json!({ "settings": { "max_rows": "250" } })), Some(250));
        assert_eq!(row_limit_of(&json!({ "settings": { "max_rows": 500_000 } })), Some(100_000));
        assert_eq!(row_limit_of(&json!({ "settings": { "max_rows": 2.5 } })), None);
        assert_eq!(row_limit_of(&json!({ "settings": { "max_rows": 0 } })), None);
        assert_eq!(row_limit_of(&json!({ "settings": { "max_rows": [7] } })), Some(7));
        assert_eq!(row_limit_of(&Value::Null), None);
        assert_eq!(compare_of(&json!({ "settings": { "compare": "previous_year" } })).as_deref(), Some("previous_year"));
        assert_eq!(compare_of(&json!({ "settings": { "compare": "next_year" } })), None);
    }

    #[test]
    fn keeps_every_filter_value_but_null() {
        let all = values_of(json!({ "a": "x", "b": ["1", "2"], "c": [1, null], "d": null, "e": 5, "f": { "x": 1 } }).as_object().unwrap());
        assert_eq!(all.len(), 5);
        assert_eq!(all["e"], ParameterValue::Other(json!(5)));
    }
}
