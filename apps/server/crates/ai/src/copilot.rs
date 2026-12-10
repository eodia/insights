//! `packages/core/src/ai/copilot.ts` : le copilote. Un seul panneau, un contexte qui dépend de
//! l'écran (éditeur SQL, question, tableau de bord, Structure, assistant). Le modèle **propose**,
//! la personne **applique** — aucun outil n'écrit quoi que ce soit. La sécurité reste celle de
//! Trino : `run_query` et `show_chart` passent par le moteur de requêtes sous l'identité de la
//! personne, une proposition est vérifiée par `EXPLAIN (TYPE VALIDATE)` sous la même identité.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Instant;

use eodia_base::db::{self, Param};
use eodia_base::error::{invalid, not_found};
use eodia_base::jsnum::{js_json, js_json_number, js_number, js_to_string};
use eodia_base::trino::{self, Statement, TrinoError};
use eodia_base::{params, Actor, AppError, Shared};
use eodia_contracts::constants::{SEMANTIC_LABELS, SEMANTIC_TYPES, VISUALIZATIONS};
use eodia_contracts::schemas::QUESTION_QUERY;
use eodia_contracts::types::QuestionQuery;
use eodia_contracts::zod::{array, enumeration, number, object, record, string, unknown, Schema};
use eodia_query::compiler::dates::resolve_date_expression;
use eodia_query::engine::{self, Failure, RunInput};
use eodia_sources::metadata::{column_values, get_table, list_relations, list_tables, ListTables};
use regex::Regex;
use serde_json::{json, Map, Value};
use tokio_util::sync::CancellationToken;
use unicode_normalization::UnicodeNormalization;

use crate::attachments::attachment_blocks;
use crate::providers::{provider_for, utf16_prefix, ProviderError};

const MAX_STEPS: usize = 12;
const ROWS_SHOWN: usize = 40;

/// The frozen system prompt, as Node sends it (`SYSTEM`).
pub static SYSTEM: &str = include_str!("copilot_system.txt");

/// `TOOLS` then `FILTER_TOOLS`, as Node describes them to the model.
static ALL_TOOLS: LazyLock<Vec<Value>> =
    LazyLock::new(|| serde_json::from_str(include_str!("copilot_tools.json")).expect("outils du copilote"));

const FILTER_TOOL_NAMES: &[&str] = &["find_filter_values", "set_filters"];

/// An event of the stream (`CopilotEvent`).
pub type Emit<'a> = &'a (dyn Fn(Value) + Send + Sync);

fn ev(kind: &str, rest: Value) -> Value {
    let mut m = Map::new();
    m.insert("type".into(), json!(kind));
    if let Value::Object(o) = rest {
        m.extend(o);
    }
    Value::Object(m)
}

// ── JavaScript's ways with values ──────────────────────────────────────────

/// `String(v)` — `undefined` for a missing one.
pub fn js_str(v: Option<&Value>) -> String {
    match v {
        None => "undefined".into(),
        Some(Value::Null) => "null".into(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Number(n)) => js_to_string(n.as_f64().unwrap_or(f64::NAN)),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => a
            .iter()
            .map(|x| if x.is_null() { String::new() } else { js_str(Some(x)) })
            .collect::<Vec<_>>()
            .join(","),
        Some(Value::Object(_)) => "[object Object]".into(),
    }
}

/// `JSON.stringify(v)`.
pub fn stringify(v: &Value) -> String {
    js_json(v.clone()).to_string()
}

/// JavaScript's truthiness.
pub fn truthy(v: Option<&Value>) -> bool {
    engine::truthy(v)
}

fn text_of(v: Option<&Value>) -> Option<&str> {
    v.and_then(Value::as_str)
}

/// `.toLowerCase().normalize('NFD')`, accents dropped.
pub(crate) fn fold(s: &str) -> String {
    s.to_lowercase().nfd().filter(|c| !('\u{300}'..='\u{36f}').contains(c)).collect()
}

fn fold_opt(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(v) => fold(&js_str(Some(v))),
    }
}

fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

fn trim_semicolons(sql: &str) -> String {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r";+\s*$").unwrap());
    RE.replace(crate::attachments::js_trim(sql), "").to_string()
}

static PROPOSAL_SEQ: AtomicU64 = AtomicU64::new(0);

fn base36(mut n: u64) -> String {
    const DIGITS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    if n == 0 {
        return "0".into();
    }
    let mut out = vec![];
    while n > 0 {
        out.push(DIGITS[(n % 36) as usize]);
        n /= 36;
    }
    out.reverse();
    String::from_utf8(out).unwrap()
}

fn proposal_id() -> String {
    let now = chrono::Utc::now().timestamp_millis().max(0) as u64;
    format!("p{}{}", base36(now), base36(PROPOSAL_SEQ.fetch_add(1, Ordering::Relaxed)))
}

// ── Tool inputs ─────────────────────────────────────────────────────────────

static INPUTS: LazyLock<HashMap<&'static str, Schema>> = LazyLock::new(|| {
    let mut m = HashMap::new();
    m.insert("search_schema", object(vec![("query", string())]));
    m.insert("describe_table", object(vec![("table_id", string())]));
    m.insert("list_metrics", object(vec![]));
    m.insert("run_query", object(vec![("sql", string().min(1))]));
    m.insert(
        "propose_question",
        object(vec![
            ("name", string()),
            ("description", string().optional()),
            ("query", unknown().optional()),
            ("sql", string().optional()),
            ("visualization", enumeration(VISUALIZATIONS)),
        ]),
    );
    m.insert(
        "show_chart",
        object(vec![
            ("title", string()),
            ("description", string().optional()),
            ("query", unknown().optional()),
            ("sql", string().optional()),
            ("visualization", enumeration(VISUALIZATIONS)),
        ]),
    );
    m.insert(
        "propose_dashboard",
        object(vec![
            ("name", string()),
            (
                "cards",
                array(object(vec![
                    ("title", string()),
                    ("query", unknown().optional()),
                    ("sql", string().optional()),
                    ("visualization", enumeration(VISUALIZATIONS)),
                    ("width", number().int().min(2).max(24).optional()),
                ]))
                .min(1)
                .max(20),
            ),
        ]),
    );
    m.insert("find_filter_values", object(vec![("filter", string()), ("search", string().optional())]));
    m.insert("set_filters", object(vec![("values", record(string(), unknown())), ("summary", string().max(200))]));
    m.insert("look_at_screen", object(vec![("card", string().optional())]));
    m.insert("use_skill", object(vec![("name", string())]));
    m.insert(
        "propose_metadata",
        object(vec![
            ("table_id", string()),
            ("label", string().optional()),
            ("description", string().optional()),
            (
                "columns",
                array(object(vec![
                    ("name", string()),
                    ("label", string().optional()),
                    ("description", string().optional()),
                    ("semantic", enumeration(SEMANTIC_TYPES).optional()),
                ])),
            ),
        ]),
    );
    m
});

/// What a tool gives back to the model.
pub struct ToolOut {
    pub ok: bool,
    pub text: String,
    pub summary: String,
    /// A picture for the model to look at (an `image` block), with the text.
    pub image: Option<Value>,
}

fn out(ok: bool, text: impl Into<String>, summary: impl Into<String>) -> ToolOut {
    ToolOut { ok, text: text.into(), summary: summary.into(), image: None }
}

// ── Looking at the screen ───────────────────────────────────────────────────

/// A picture of the screen, as the browser sends it: its type and its base64 data — or why not.
pub type Capture = Result<(String, String), String>;

/// Captures asked of a person's browser, by id: whose they are, and where their picture goes.
type Awaited = (String, tokio::sync::oneshot::Sender<Capture>);
static CAPTURES: LazyLock<std::sync::Mutex<HashMap<String, Awaited>>> = LazyLock::new(Default::default);

/// How long the copilot waits for the browser's picture.
const CAPTURE_WAIT: std::time::Duration = std::time::Duration::from_secs(60);
pub const MAX_CAPTURE_BYTES: usize = 5 * 1024 * 1024;

/// Hands the browser's picture to the turn waiting for it; `false` when none waits, or not for this person.
pub fn deliver_capture(user_id: &str, id: &str, capture: Capture) -> bool {
    let mut pending = CAPTURES.lock().unwrap_or_else(|e| e.into_inner());
    if pending.get(id).is_none_or(|(owner, _)| owner != user_id) {
        return false;
    }
    let (_, tx) = pending.remove(id).expect("capture en attente");
    tx.send(capture).is_ok()
}

/// Asks the browser for a picture of the screen (or of one card), and waits for it.
async fn look_at_screen(env: &ToolEnv<'_>, card: &str) -> ToolOut {
    if !env.st.cfg.ai.vision || !truthy(env.context.get("capture")) {
        return out(false, "La capture d'écran n'est pas disponible ici.", "indisponible");
    }
    let id = eodia_base::crypto::random_token(16);
    let (tx, rx) = tokio::sync::oneshot::channel();
    CAPTURES.lock().unwrap_or_else(|e| e.into_inner()).insert(id.clone(), (env.actor.user_id.clone(), tx));
    (env.emit)(ev("capture", json!({ "id": id, "card": card })));
    let got = tokio::select! {
        r = tokio::time::timeout(CAPTURE_WAIT, rx) => r.ok().and_then(Result::ok),
        _ = env.cancel.cancelled() => None,
    };
    CAPTURES.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
    let what = if card.is_empty() { "l'écran".to_string() } else { format!("la carte « {card} »") };
    match got {
        Some(Ok((media, data))) => ToolOut {
            ok: true,
            text: format!("Capture de {what}, telle que la personne la voit :"),
            summary: if card.is_empty() { "écran".into() } else { card.into() },
            image: Some(json!({ "type": "image", "source": { "type": "base64", "media_type": media, "data": data } })),
        },
        Some(Err(e)) => out(false, format!("Capture impossible : {e}"), "capture impossible"),
        None => out(false, "La capture n'est pas arrivée : décris ce que tu peux sans elle.", "sans capture"),
    }
}

struct ToolEnv<'a> {
    st: &'a Shared,
    actor: &'a Actor,
    allow_run: bool,
    context: &'a Value,
    emit: Emit<'a>,
    call_id: Option<String>,
    cancel: &'a CancellationToken,
}

impl ToolEnv<'_> {
    fn kind(&self) -> &str {
        text_of(self.context.get("kind")).unwrap_or("")
    }
}

fn result_text(r: &Map<String, Value>) -> String {
    let head = r
        .get("columns")
        .and_then(Value::as_array)
        .map(|c| c.iter().map(|c| js_str(c.get("name"))).collect::<Vec<_>>().join(" | "))
        .unwrap_or_default();
    let rows = r.get("rows").and_then(Value::as_array).cloned().unwrap_or_default();
    let shown: Vec<String> = rows
        .iter()
        .take(ROWS_SHOWN)
        .map(|row| {
            row.as_array()
                .map(|cells| {
                    cells
                        .iter()
                        .map(|v| match v {
                            Value::Null => "∅".to_string(),
                            Value::Array(_) | Value::Object(_) => stringify(v),
                            other => js_str(Some(other)),
                        })
                        .collect::<Vec<_>>()
                        .join(" | ")
                })
                .unwrap_or_default()
        })
        .collect();
    let truncated = truthy(r.get("truncated"));
    let more = if rows.len() > ROWS_SHOWN || truncated {
        format!("\n… ({}{} lignes)", rows.len(), if truncated { "+" } else { "" })
    } else {
        String::new()
    };
    format!("{head}\n{}{more}", shown.join("\n"))
}

fn row_count(r: &Map<String, Value>) -> usize {
    r.get("rows").and_then(Value::as_array).map(Vec::len).unwrap_or(0)
}

/// `runQuery(…, { query, origin: 'copilot', adhoc: true, limit: 200 })`, its error as Node words it.
async fn run_sql(env: &ToolEnv<'_>, query: &Value) -> Result<Map<String, Value>, String> {
    let q: QuestionQuery = serde_json::from_value(query.clone()).map_err(|e| e.to_string())?;
    let mut input = RunInput::new(q, "copilot", true);
    input.limit = Some(200);
    engine::run_query(env.st, env.actor, &input).await.map_err(|Failure::App(e)| e.message)
}

static UUID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$").unwrap());

pub fn is_uuid(s: &str) -> bool {
    UUID.is_match(s)
}

/// `tableIdOf`: a table as the model names it — its id, or its full name, quoted or not.
async fn table_id_of(st: &Shared, actor: &Actor, reference: &str) -> Result<String, AppError> {
    let trimmed = crate::attachments::js_trim(reference);
    if is_uuid(trimmed) {
        let c = st.db().await?;
        let q = db::one(&c, "SELECT type, name FROM question WHERE id = $1 AND type IN ('model', 'metric')", &params![trimmed]).await?;
        if let Some(q) = q {
            let model = q.get("type").and_then(Value::as_str) == Some("model");
            return Err(invalid(
                format!(
                    "« {} » est {}, pas une table : décris les tables sur lesquelles {} repose (search_schema les donne) et écris ta requête sur elles.",
                    js_str(q.get("name")),
                    if model { "un modèle" } else { "une métrique" },
                    if model { "il" } else { "elle" }
                ),
                None,
            ));
        }
        return Ok(trimmed.to_string());
    }
    let bare = |s: &str| crate::attachments::js_trim(&s.replace('"', "")).to_lowercase();
    let wanted = bare(reference);
    let tables = list_tables(st, actor, ListTables { datasource: None, include_removed: false, with_columns: false }).await?;
    tables
        .iter()
        .find(|t| bare(&js_str(t.get("qualified"))) == wanted)
        .map(|t| js_str(t.get("id")))
        .ok_or_else(|| not_found(Some(&format!("Table « {reference} » introuvable : passe l'identifiant que donne search_schema."))))
}

/// `sqlProblem`: what is wrong with a query before it is shown — `None` when Trino accepts it,
/// checked under the person's identity by `EXPLAIN (TYPE VALIDATE)`.
async fn sql_problem(st: &Shared, actor: &Actor, sql: &str) -> Option<String> {
    static COMMENTS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"--[^\n]*|/\*[\s\S]*?\*/").unwrap());
    static READ: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(select|with|values|\()").unwrap());
    static VARS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{\{|\[\[").unwrap());
    let body = trim_semicolons(sql);
    let bare = COMMENTS.replace_all(&body, " ");
    if !READ.is_match(crate::attachments::js_trim(&bare)) {
        return Some("seul un SELECT (ou WITH …) peut être proposé".into());
    }
    if body.contains(';') {
        return Some("une seule requête à la fois".into());
    }
    if VARS.is_match(&body) {
        return None;
    }
    let statement = format!("EXPLAIN (TYPE VALIDATE) {body}");
    let user = actor.principal();
    let mut s = Statement::new(&statement, &user);
    s.timeout_ms = 30_000;
    match trino::run_statement(st.clone(), s).await {
        Ok(_) => None,
        Err(e) => Some(trino_message(e)),
    }
}

/// The message `core.engine.run` throws.
pub fn trino_message(e: TrinoError) -> String {
    match e {
        TrinoError::Query { message, .. } => message,
        TrinoError::Cancelled => "Requête annulée.".into(),
        TrinoError::Timeout(ms) => format!("Délai dépassé ({ms} ms) en attendant le coordinateur Trino."),
        TrinoError::Connection(m) => m,
    }
}

async fn run_tool(env: &ToolEnv<'_>, name: &str, raw: &Value) -> Result<ToolOut, AppError> {
    let Some(schema) = INPUTS.get(name) else {
        return Ok(out(false, format!("Outil inconnu : {name}"), "outil inconnu"));
    };
    let data = match schema.parse(raw) {
        Ok(d) => d,
        Err(issues) => {
            let message = serde_json::to_string_pretty(&Value::Array(issues)).unwrap_or_default();
            return Ok(out(false, format!("Entrée invalide : {message}"), "entrée invalide"));
        }
    };
    let (st, actor) = (env.st, env.actor);
    let s = |k: &str| text_of(data.get(k)).unwrap_or("").to_string();
    match name {
        "search_schema" => {
            let query = s("query");
            let words: Vec<String> = fold(&query).split_whitespace().filter(|w| utf16_len(w) > 1).map(String::from).collect();
            let only: Option<HashSet<String>> = env
                .context
                .get("sources")
                .and_then(Value::as_array)
                .filter(|a| env.kind() == "assistant" && !a.is_empty())
                .map(|a| a.iter().map(|x| js_str(Some(x))).collect());
            let tables = list_tables(st, actor, ListTables { datasource: None, include_removed: false, with_columns: true }).await?;
            let mut scored: Vec<(&Value, usize)> = tables
                .iter()
                .filter(|t| only.as_ref().is_none_or(|o| o.contains(&js_str(t.get("datasource")))))
                .filter(|t| t.get("visibility").and_then(Value::as_str) != Some("hidden"))
                .map(|t| {
                    let cols = t
                        .get("columns")
                        .and_then(Value::as_array)
                        .map(|c| {
                            c.iter()
                                .map(|c| format!("{} {} {}", fold_opt(c.get("name")), fold_opt(c.get("label")), fold_opt(c.get("description"))))
                                .collect::<Vec<_>>()
                                .join(" ")
                        })
                        .unwrap_or_default();
                    let hay = format!(
                        "{} {} {} {} {cols}",
                        fold_opt(t.get("name")),
                        fold_opt(t.get("label")),
                        fold_opt(t.get("description")),
                        fold_opt(t.get("native_comment"))
                    );
                    let score = if words.is_empty() { 1 } else { words.iter().filter(|w| hay.contains(w.as_str())).count() };
                    (t, score)
                })
                .filter(|x| x.1 > 0)
                .collect();
            scored.sort_by_key(|x| std::cmp::Reverse(x.1));
            scored.truncate(12);
            let models = eodia_content::items::list_by_type(st, actor, "model").await?;
            let metrics = eodia_content::items::list_by_type(st, actor, "metric").await?;
            let mut lines: Vec<String> = scored
                .iter()
                .map(|(t, _)| {
                    let desc = if truthy(t.get("description")) || truthy(t.get("native_comment")) {
                        let d = t.get("description").filter(|d| !d.is_null()).or(t.get("native_comment"));
                        format!(" — {}", js_str(d))
                    } else {
                        String::new()
                    };
                    let n = t.get("columns").and_then(Value::as_array).map(Vec::len).unwrap_or(0);
                    let rows = if truthy(t.get("row_count")) { format!(", ~{} lignes", js_str(t.get("row_count"))) } else { String::new() };
                    format!("- table {} : {} « {} »{desc} ({n} colonnes{rows})", js_str(t.get("id")), js_str(t.get("qualified")), js_str(t.get("label")))
                })
                .collect();
            for (word, list) in [("modèle", &models), ("métrique", &metrics)] {
                for m in list {
                    let desc = if truthy(m.get("description")) { format!(" — {}", js_str(m.get("description"))) } else { String::new() };
                    lines.push(format!("- {word} {} : « {} »{desc}", js_str(m.get("id")), js_str(m.get("name"))));
                }
            }
            let text = if lines.is_empty() { "Aucune table ne correspond.".to_string() } else { lines.join("\n") };
            Ok(out(true, text, format!("{} table(s)", scored.len())))
        }
        "describe_table" => {
            let id = table_id_of(st, actor, &s("table_id")).await?;
            let t = get_table(st, actor, &id, false).await?;
            let ds = js_str(t.get("datasource"));
            let relations = list_relations(st, actor, &ds).await?;
            let tables: HashMap<String, Value> = list_tables(st, actor, ListTables { datasource: Some(&ds), include_removed: false, with_columns: false })
                .await?
                .into_iter()
                .map(|x| (js_str(x.get("id")), x))
                .collect();
            let columns = t.get("columns").and_then(Value::as_array).cloned().unwrap_or_default();
            let ids: Vec<String> = columns.iter().map(|c| js_str(c.get("id"))).collect();
            let c = st.db().await?;
            let values = db::many(
                &c,
                "SELECT column_id, array_agg(quote_literal(value) || CASE WHEN label IS NOT NULL AND label <> value THEN ' « ' || label || ' »' ELSE '' END ORDER BY position) FILTER (WHERE position < 25) AS values
         FROM column_value WHERE column_id = ANY($1) GROUP BY column_id",
                &params![ids],
            )
            .await?;
            drop(c);
            let by_col: HashMap<String, Value> = values.iter().map(|v| (js_str(v.get("column_id")), v.get("values").cloned().unwrap_or(Value::Null))).collect();
            let desc = match t.get("description").filter(|d| !d.is_null()).or(t.get("native_comment")).filter(|d| !d.is_null()) {
                Some(d) => js_str(Some(d)),
                None => String::new(),
            };
            let mut lines = vec![
                format!("Table {} « {} » (id {})", js_str(t.get("qualified")), js_str(t.get("label")), js_str(t.get("id"))),
                desc,
                "Colonnes :".to_string(),
            ];
            for col in &columns {
                let rel = col.get("fk").filter(|f| truthy(Some(f))).and_then(|f| tables.get(&js_str(f.get("table"))));
                let v = by_col.get(&js_str(col.get("id"))).filter(|v| truthy(Some(v)));
                let mut line = format!("- \"{}\" {}", js_str(col.get("name")), js_str(col.get("type")));
                if col.get("label") != col.get("name") {
                    line.push_str(&format!(" « {} »", js_str(col.get("label"))));
                }
                if truthy(col.get("semantic")) {
                    line.push_str(&format!(" [{}]", js_str(SEMANTIC_LABELS.get(js_str(col.get("semantic"))))));
                }
                if truthy(col.get("pk")) {
                    line.push_str(" [clé primaire]");
                }
                if let Some(rel) = rel {
                    line.push_str(&format!(" → {}.\"{}\" (table id {})", js_str(rel.get("qualified")), js_str(col.pointer("/fk/name")), js_str(rel.get("id"))));
                }
                if truthy(col.get("description")) {
                    line.push_str(&format!(" — {}", js_str(col.get("description"))));
                }
                if let Some(v) = v {
                    let list = v.as_array().map(|a| a.iter().map(|x| js_str(Some(x))).collect::<Vec<_>>().join(", ")).unwrap_or_else(|| js_str(Some(v)));
                    line.push_str(&format!(" ; valeurs exactes (à écrire telles quelles dans le SQL, libellé entre « ») : {list}"));
                }
                lines.push(line);
            }
            let me = js_str(t.get("id"));
            let mut incoming: Vec<String> = vec![];
            for r in &relations {
                if js_str(r.pointer("/to/table")) != me {
                    continue;
                }
                if let Some(q) = tables.get(&js_str(r.pointer("/from/table"))).map(|x| x.get("qualified")).filter(|q| truthy(*q)) {
                    let q = js_str(q);
                    if !incoming.contains(&q) {
                        incoming.push(q);
                    }
                }
            }
            if !incoming.is_empty() {
                lines.push(format!("Référencée par : {}", incoming.join(", ")));
            }
            let text = lines.into_iter().filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n");
            Ok(out(true, text, js_str(t.get("label"))))
        }
        "list_metrics" => {
            let metrics = eodia_content::items::list_by_type(st, actor, "metric").await?;
            let mut lines = vec![];
            for m in &metrics {
                let def = eodia_content::items::metric_definition(st, actor, &js_str(m.get("id"))).await;
                let desc = if truthy(m.get("description")) { format!(" — {}", js_str(m.get("description"))) } else { String::new() };
                let how = match def.filter(|d| truthy(Some(d))) {
                    Some(d) => {
                        let field = d.pointer("/aggregation/column/field").filter(|f| !f.is_null()).map(|f| js_str(Some(f))).unwrap_or_else(|| "*".into());
                        let n = d.get("filters").and_then(Value::as_array).map(Vec::len).unwrap_or(0);
                        let filters = if n > 0 { format!(" avec {n} filtre(s)") } else { String::new() };
                        format!(" : {}({field}){filters}", js_str(d.pointer("/aggregation/fn")))
                    }
                    None => String::new(),
                };
                lines.push(format!("- {} (id {}){desc}{how}", js_str(m.get("name")), js_str(m.get("id"))));
            }
            let text = if lines.is_empty() { "Aucune métrique définie.".to_string() } else { lines.join("\n") };
            Ok(out(true, text, format!("{} métrique(s)", metrics.len())))
        }
        "run_query" => {
            if !env.allow_run {
                return Ok(out(
                    false,
                    "La personne n'a pas autorisé l'exécution de requêtes dans cette conversation. Propose la requête sans l'exécuter.",
                    "non autorisé",
                ));
            }
            match run_sql(env, &json!({ "kind": "sql", "sql": s("sql") })).await {
                Ok(r) => Ok(out(true, result_text(&r), format!("{} ligne(s)", row_count(&r)))),
                Err(m) => Ok(out(false, format!("Erreur : {m}"), "erreur")),
            }
        }
        "propose_question" => {
            let query = match tool_query(&data) {
                Ok(q) => q,
                Err(m) => return Ok(out(false, format!("{m}\nRien n'a été présenté : corrige puis rappelle propose_question."), "requête à corriger")),
            };
            if let Some(problem) = query_problem(st, actor, &query).await {
                return Ok(out(
                    false,
                    format!("Requête refusée, rien n'a été présenté : {problem}\nCorrige-la (describe_table donne les noms exacts des colonnes) puis rappelle propose_question."),
                    "requête à corriger",
                ));
            }
            let mut p = Map::new();
            p.insert("id".into(), json!(proposal_id()));
            p.insert("kind".into(), json!("question"));
            p.insert("name".into(), json!(s("name")));
            if !s("description").is_empty() {
                p.insert("description".into(), json!(s("description")));
            }
            p.insert("query".into(), query);
            p.insert("visualization".into(), json!({ "type": s("visualization") }));
            (env.emit)(ev("proposal", json!({ "proposal": p })));
            Ok(out(true, format!("Proposition « {} » présentée à la personne.", s("name")), s("name")))
        }
        "show_chart" => {
            let query = match tool_query(&data) {
                Ok(q) => q,
                Err(m) => return Ok(out(false, format!("{m}\nCorrige puis rappelle show_chart."), "erreur")),
            };
            let r = match run_sql(env, &query).await {
                Ok(r) => r,
                Err(m) => return Ok(out(false, format!("Erreur : {m}. Corrige la requête puis rappelle show_chart."), "erreur")),
            };
            let rows = r.get("rows").and_then(Value::as_array).cloned().unwrap_or_default();
            let empty = rows.iter().all(|row| row.as_array().is_none_or(|c| c.iter().all(Value::is_null)));
            if rows.is_empty() || empty {
                return Ok(out(
                    false,
                    format!(
                        "La requête ne renvoie {} : rien n'a été affiché. Vérifie les filtres — les valeurs exactes sont celles de describe_table, pas leurs libellés — et les dates, puis rappelle show_chart.",
                        if rows.is_empty() { "aucune ligne" } else { "que des valeurs vides" }
                    ),
                    "vide",
                ));
            }
            let mut chart = Map::new();
            chart.insert("id".into(), json!(env.call_id.clone().unwrap_or_else(proposal_id)));
            chart.insert("title".into(), json!(s("title")));
            if !s("description").is_empty() {
                chart.insert("description".into(), json!(s("description")));
            }
            chart.insert("query".into(), query);
            chart.insert("visualization".into(), json!({ "type": s("visualization") }));
            (env.emit)(ev("chart", json!({ "chart": chart })));
            let seen = if env.allow_run {
                format!("Voici ce qu'il montre, pour le commenter :\n{}", result_text(&r))
            } else {
                "Tu ne vois pas ses chiffres (la personne n'a pas autorisé leur lecture) : décris ce qu'il montre sans en citer.".to_string()
            };
            Ok(out(
                true,
                format!(
                    "Graphique « {} » affiché sous ta réponse ({} ligne(s)) ; ne recopie ni ses chiffres en tableau ni sa requête SQL (la personne peut l'ouvrir depuis le graphique). {seen}",
                    s("title"),
                    rows.len()
                ),
                s("title"),
            ))
        }
        "propose_dashboard" => {
            let cards = data.get("cards").and_then(Value::as_array).cloned().unwrap_or_default();
            let checks = futures_util::future::join_all(cards.iter().map(|c| async move {
                let title = js_str(c.get("title"));
                match tool_query(c) {
                    Ok(q) => (title, query_problem(st, actor, &q).await.map_or(Ok(q), Err)),
                    Err(m) => (title, Err(m)),
                }
            }))
            .await;
            let problems: Vec<(&String, &String)> = checks.iter().filter_map(|(t, r)| r.as_ref().err().map(|p| (t, p))).collect();
            if !problems.is_empty() {
                let list = problems.iter().map(|(t, p)| format!("- « {t} » : {p}")).collect::<Vec<_>>().join("\n");
                return Ok(out(
                    false,
                    format!("Requêtes refusées, rien n'a été présenté :\n{list}\nCorrige-les (describe_table donne les noms exacts des colonnes) puis rappelle propose_dashboard avec toutes les cartes."),
                    format!("{} carte(s) à corriger", problems.len()),
                ));
            }
            let mut p = Map::new();
            p.insert("id".into(), json!(proposal_id()));
            p.insert("kind".into(), json!("dashboard"));
            if env.kind() == "dashboard" {
                if let Some(id) = env.context.get("id") {
                    p.insert("dashboard".into(), id.clone());
                }
            }
            p.insert("name".into(), json!(s("name")));
            let shown: Vec<Value> = cards
                .iter()
                .zip(checks)
                .map(|(c, (_, q))| {
                    let viz = text_of(c.get("visualization")).unwrap_or("");
                    let w = c.get("width").cloned().unwrap_or_else(|| json!(if viz == "scalar" || viz == "trend" { 6 } else { 12 }));
                    json!({
                        "title": c.get("title"),
                        "query": q.unwrap_or(Value::Null),
                        "visualization": { "type": viz },
                        "w": w,
                    })
                })
                .collect();
            p.insert("cards".into(), Value::Array(shown));
            (env.emit)(ev("proposal", json!({ "proposal": p })));
            Ok(out(
                true,
                format!("Tableau de bord « {} » ({} cartes) présenté à la personne.", s("name"), cards.len()),
                format!("{} carte(s)", cards.len()),
            ))
        }
        "propose_metadata" => {
            if !is_uuid(&s("table_id")) {
                return Err(AppError::new("INTERNAL", format!("invalid input syntax for type uuid: \"{}\"", s("table_id"))));
            }
            get_table(st, actor, &s("table_id"), false).await?;
            let columns = data.get("columns").cloned().unwrap_or(json!([]));
            let n = columns.as_array().map(Vec::len).unwrap_or(0);
            let mut patch = Map::new();
            if !s("label").is_empty() {
                patch.insert("label".into(), json!(s("label")));
            }
            if !s("description").is_empty() {
                patch.insert("description".into(), json!(s("description")));
            }
            let p = json!({ "id": proposal_id(), "kind": "metadata", "table": s("table_id"), "patch": patch, "columns": columns });
            (env.emit)(ev("proposal", json!({ "proposal": p })));
            Ok(out(true, format!("Description de {n} colonne(s) présentée à la personne."), format!("{n} colonne(s)")))
        }
        "find_filter_values" | "set_filters" => filter_tool(env, name, &data).await,
        "look_at_screen" => Ok(look_at_screen(env, crate::attachments::js_trim(&s("card"))).await),
        "use_skill" => Ok(match crate::knowledge::skill_instructions(st, actor, &s("name")).await? {
            Some((name, instructions)) => out(true, format!("Consignes de la compétence « {name} » :\n{instructions}"), name),
            None => out(false, format!("Aucune compétence « {} » : reprends un nom de la liste du contexte.", s("name")), "compétence inconnue"),
        }),
        _ => Ok(out(false, "Outil non géré.", "")),
    }
}

/// The query a tool was given, as `QuestionQuerySchema` reads it: the visual editor's
/// (`query`) when there is one, its SQL (cleaned of its final `;`) otherwise — or what to
/// tell the model.
pub(crate) fn tool_query(input: &Value) -> Result<Value, String> {
    let read = |q: Value| QUESTION_QUERY.parse(&q).map_err(|issues| stringify(&Value::Array(issues)));
    match input.get("query").filter(|q| truthy(Some(q))) {
        Some(Value::Object(q)) => {
            let mut q = q.clone();
            q.entry("kind").or_insert(json!("builder"));
            if q.get("kind") != Some(&json!("builder")) {
                return Err("« query » est une question de l'éditeur visuel (kind « builder ») ; écris le SQL dans « sql ».".into());
            }
            let parsed = read(Value::Object(q)).map_err(|m| format!("Question de l'éditeur visuel invalide : {m}"))?;
            serde_json::from_value::<QuestionQuery>(parsed.clone()).map_err(|e| format!("Question de l'éditeur visuel invalide : {e}"))?;
            Ok(parsed)
        }
        // Some models write the object as a JSON string.
        Some(Value::String(text)) => match serde_json::from_str::<Value>(text) {
            Ok(q @ Value::Object(_)) => tool_query(&json!({ "query": q })),
            _ => Err("« query » doit être un objet JSON (la question de l'éditeur visuel).".into()),
        },
        Some(_) => Err("« query » doit être un objet JSON (la question de l'éditeur visuel).".into()),
        None => {
            let sql = trim_semicolons(text_of(input.get("sql")).unwrap_or(""));
            if sql.is_empty() {
                return Err("Donne la question de l'éditeur visuel (« query ») ou, si elle n'y suffit pas, une requête SQL (« sql »).".into());
            }
            read(json!({ "kind": "sql", "sql": sql }))
        }
    }
}

/// Why a proposed query would fail, checked under the person's identity: the SQL — written,
/// or compiled from the visual editor's question — validated by Trino.
async fn query_problem(st: &Shared, actor: &Actor, query: &Value) -> Option<String> {
    if query.get("kind").and_then(Value::as_str) == Some("sql") {
        return sql_problem(st, actor, text_of(query.get("sql")).unwrap_or("")).await;
    }
    let q: QuestionQuery = match serde_json::from_value(query.clone()) {
        Ok(q) => q,
        Err(e) => return Some(e.to_string()),
    };
    match engine::statement_of(st, actor, &q).await {
        Ok(sql) => sql_problem(st, actor, &sql).await,
        Err(Failure::App(e)) => Some(e.message),
    }
}

/// The filter `fold`: lower case, accents dropped, trimmed.
fn fold_trim(s: &str) -> String {
    crate::attachments::js_trim(&fold(s)).to_string()
}

async fn filter_values(env: &ToolEnv<'_>, f: &Value, search: &str) -> Result<Vec<Value>, AppError> {
    if !truthy(f.get("column")) {
        return Ok(vec![]);
    }
    let r = column_values(env.st, env.st, env.actor, &js_str(f.get("column")), search).await?;
    Ok(r.get("values").and_then(Value::as_array).cloned().unwrap_or_default())
}

/// `Number(x)`.
fn js_to_number(v: &Value) -> f64 {
    match v {
        Value::Null => 0.0,
        Value::Bool(b) => f64::from(u8::from(*b)),
        Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        Value::String(s) => js_number(s).unwrap_or(f64::NAN),
        Value::Array(a) if a.is_empty() => 0.0,
        Value::Array(a) if a.len() == 1 => js_to_number(&Value::String(js_str(Some(&a[0])))),
        _ => f64::NAN,
    }
}

async fn filter_tool(env: &ToolEnv<'_>, name: &str, data: &Value) -> Result<ToolOut, AppError> {
    if env.kind() != "dashboard" {
        return Ok(out(false, "Ces outils ne servent que sur un tableau de bord ouvert.", "hors tableau de bord"));
    }
    let filters: Vec<Value> = env.context.get("filters").and_then(Value::as_array).cloned().unwrap_or_default();
    let by_id = |id: &str| filters.iter().rev().find(|f| js_str(f.get("id")) == id);
    if name == "find_filter_values" {
        let filter = text_of(data.get("filter")).unwrap_or("");
        let Some(f) = by_id(filter) else {
            let ids = filters.iter().map(|x| js_str(x.get("id"))).collect::<Vec<_>>().join(", ");
            return Ok(out(false, format!("Filtre « {filter} » inconnu : ids possibles {ids}."), "filtre inconnu"));
        };
        let values = filter_values(env, f, text_of(data.get("search")).unwrap_or("")).await?;
        if values.is_empty() {
            let text = if truthy(f.get("column")) {
                "Aucune valeur trouvée."
            } else {
                "Ce filtre n'a pas de liste de valeurs connue : écris la valeur telle que la donnée l'écrit."
            };
            return Ok(out(true, text, "0 valeur"));
        }
        let text = values
            .iter()
            .take(30)
            .map(|v| {
                if truthy(v.get("label")) && v.get("label") != v.get("value") {
                    format!("{} ({})", js_str(v.get("value")), js_str(v.get("label")))
                } else {
                    js_str(v.get("value"))
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        return Ok(out(true, text, format!("{} valeur(s)", values.len())));
    }
    let values = data.get("values").and_then(Value::as_object).cloned().unwrap_or_default();
    let summary = text_of(data.get("summary")).unwrap_or("").to_string();
    let mut chosen = Map::new();
    let mut problems: Vec<String> = vec![];
    let today = engine::today();
    for (id, raw) in &values {
        let Some(f) = by_id(id).or_else(|| filters.iter().find(|x| fold_trim(&js_str(x.get("label"))) == fold_trim(id))) else {
            problems.push(format!("« {id} » n'est pas un filtre de ce tableau de bord."));
            continue;
        };
        let fid = js_str(f.get("id"));
        let label = js_str(f.get("label"));
        if raw.is_null() {
            chosen.insert(fid, Value::Null);
            continue;
        }
        match text_of(f.get("type")).unwrap_or("") {
            "category" => {
                let asked: Vec<String> = match raw {
                    Value::Array(a) => a.iter().map(|x| js_str(Some(x))).collect(),
                    other => vec![js_str(Some(other))],
                };
                let mut exact: Vec<String> = vec![];
                for a in &asked {
                    let found = filter_values(env, f, a).await?.into_iter().find(|v| {
                        fold_trim(&js_str(v.get("value"))) == fold_trim(a) || (truthy(v.get("label")) && fold_trim(&js_str(v.get("label"))) == fold_trim(a))
                    });
                    match found {
                        Some(v) => exact.push(js_str(v.get("value"))),
                        None if !truthy(f.get("column")) => exact.push(a.clone()),
                        None => problems.push(format!("« {a} » n'est pas une valeur de « {label} » (find_filter_values les donne).")),
                    }
                }
                if !exact.is_empty() {
                    if f.get("multiple") == Some(&Value::Bool(false)) {
                        exact.truncate(1);
                    }
                    chosen.insert(fid, json!(exact));
                }
            }
            "date" => {
                let text = crate::attachments::js_trim(&js_str(Some(raw))).to_string();
                if resolve_date_expression(&text, &today, 1).is_none() {
                    problems.push(format!("« {text} » n'est pas une période lisible pour « {label} »."));
                } else {
                    chosen.insert(fid, json!(text));
                }
            }
            "number" => {
                let pair: Vec<Value> = match raw {
                    Value::Array(a) => a.iter().take(2).cloned().collect(),
                    other => vec![other.clone(), other.clone()],
                };
                let nums: Vec<Option<f64>> =
                    pair.iter().map(|x| if x.is_null() || x.as_str() == Some("") { None } else { Some(js_to_number(x)) }).collect();
                if nums.iter().any(|n| n.is_some_and(|n| !n.is_finite())) {
                    problems.push(format!("« {} » n'est pas un intervalle de nombres.", stringify(raw)));
                } else {
                    chosen.insert(fid, Value::Array(nums.into_iter().map(|n| n.map(js_json_number).unwrap_or(Value::Null)).collect()));
                }
            }
            "temporal_unit" => {
                let unit = js_str(Some(raw));
                let units: Vec<String> = f.get("units").and_then(Value::as_array).map(|u| u.iter().map(|x| js_str(Some(x))).collect()).unwrap_or_default();
                if !units.is_empty() && !units.contains(&unit) {
                    problems.push(format!("« {unit} » n'est pas proposé par « {label} » ({}).", units.join(", ")));
                } else {
                    chosen.insert(fid, json!(unit));
                }
            }
            _ => {
                chosen.insert(fid, json!(js_str(Some(raw))));
            }
        }
    }
    if chosen.is_empty() {
        let text = if problems.is_empty() { "Aucun filtre à poser.".to_string() } else { problems.join("\n") };
        return Ok(out(false, text, "aucun filtre"));
    }
    (env.emit)(ev("filters", json!({ "values": chosen, "summary": summary })));
    let done = chosen
        .iter()
        .map(|(id, v)| {
            let label = by_id(id).and_then(|f| f.get("label")).filter(|l| !l.is_null()).map(|l| js_str(Some(l))).unwrap_or_else(|| id.clone());
            format!("{label} = {}", if v.is_null() { "tous".to_string() } else { stringify(v) })
        })
        .collect::<Vec<_>>()
        .join(" ; ");
    let rest = if problems.is_empty() { String::new() } else { format!("\nNon posés : {}", problems.join(" ")) };
    Ok(out(true, format!("Filtres posés sur le tableau de bord : {done}.{rest}"), summary))
}

/// `contextText`: what the screen says, sent with the person's message.
async fn context_text(st: &Shared, actor: &Actor, context: &Value) -> Result<String, AppError> {
    let mut parts = vec![format!("[Contexte] Date du jour : {}.", engine::today())];
    match text_of(context.get("kind")).unwrap_or("") {
        "sql" => {
            parts.push("La personne est dans l’éditeur SQL.".into());
            if truthy(context.get("sql")) {
                parts.push(format!("Requête en cours :\n```sql\n{}\n```", utf16_prefix(&js_str(context.get("sql")), 8000)));
            }
            if truthy(context.get("error")) {
                parts.push(format!("Dernière erreur : {}", utf16_prefix(&js_str(context.get("error")), 1000)));
            }
        }
        "question" => {
            parts.push("La personne construit une question.".into());
            if let Some(q) = context.get("query").filter(|q| truthy(Some(q))) {
                parts.push(format!("Question en cours : {}", utf16_prefix(&stringify(q), 6000)));
            }
        }
        "dashboard" => {
            parts.push(format!(
                "La personne regarde le tableau de bord {}. Pour un graphique demandé, utilise show_chart (elle l'ajoute au tableau de bord d'un clic) ; propose_dashboard seulement quand elle demande d'ajouter plusieurs cartes ou de compléter le tableau de bord.",
                js_str(context.get("id"))
            ));
            if let Some(cards) = cards_text(st, actor, &js_str(context.get("id"))).await {
                parts.push(cards);
            }
            let filters = context.get("filters").and_then(Value::as_array).cloned().unwrap_or_default();
            if !filters.is_empty() {
                parts.push("Quand elle demande de changer ce qu'affiche le tableau de bord — n'en voir qu'une partie (« seulement la Bretagne le trimestre dernier »), une autre période, retirer un filtre —, pose ses filtres avec set_filters (après find_filter_values pour une valeur de liste) : ils s'appliquent aussitôt ; réponds alors en une phrase. Pour une simple question sur les données (« quel canal vend le plus ? »), réponds sans toucher aux filtres. Pour « toutes les valeurs », retire le filtre (null) plutôt que de les choisir une à une.".into());
                let lines = filters
                    .iter()
                    .map(|f| {
                        let single = if f.get("multiple") == Some(&Value::Bool(false)) { " (une seule valeur)" } else { "" };
                        let units = match f.get("units").and_then(Value::as_array).filter(|u| !u.is_empty()) {
                            Some(u) => format!(" (unités : {})", u.iter().map(|x| js_str(Some(x))).collect::<Vec<_>>().join(", ")),
                            None => String::new(),
                        };
                        let now = match f.get("value") {
                            None | Some(Value::Null) => "tous".to_string(),
                            Some(v) => stringify(v),
                        };
                        format!("- id {} : « {} », {}{single}{units} — actuellement {now}", js_str(f.get("id")), js_str(f.get("label")), js_str(f.get("type")))
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                parts.push(format!("Ses filtres :\n{lines}"));
            }
        }
        "assistant" => {
            parts.push("La personne te parle dans l’assistant IA. Réponds en Markdown soigné (titres courts, listes, tableaux quand c'est utile) ; dès qu'il y a des données à montrer, exécute la requête puis affiche-la avec show_chart, et commente ce qu'on y voit.".into());
            if let Some(sources) = context.get("sources").and_then(Value::as_array).filter(|s| !s.is_empty()) {
                let c = st.db().await?;
                let names = db::many(&c, "SELECT name, catalog FROM datasource WHERE id = ANY($1)", &[Param::Json(Value::Array(sources.clone()))]).await?;
                let list = names.iter().map(|n| format!("{} (« {} »)", js_str(n.get("name")), js_str(n.get("catalog")))).collect::<Vec<_>>().join(", ");
                parts.push(format!("Limite-toi à ces sources (catalogues Trino) : {list}."));
            }
        }
        "structure" => {
            if let Ok(t) = get_table(st, actor, &js_str(context.get("table")), false).await {
                parts.push(format!(
                    "La personne décrit la table {} (id {}) dans l’écran Structure : utilise describe_table puis propose_metadata.",
                    js_str(t.get("qualified")),
                    js_str(t.get("id"))
                ));
            }
        }
        _ => {}
    }
    if st.cfg.ai.vision && truthy(context.get("capture")) {
        parts.push("Tu peux voir son écran avec look_at_screen (une carte par son titre, ou tout l'écran) : fais-le dès qu'on te parle d'un affichage, avant de supposer.".into());
    }
    Ok(parts.join("\n"))
}

/// The cards of the dashboard on screen: their titles, kinds of chart, and queries.
async fn cards_text(st: &Shared, actor: &Actor, id: &str) -> Option<String> {
    const PER_CARD: usize = 1500;
    const ALL: usize = 16_000;
    if !is_uuid(id) {
        return None;
    }
    let dashboard = eodia_content::items::get_dashboard(st, actor, id).await.ok()?;
    let cards = dashboard.get("cards").and_then(Value::as_array).cloned().unwrap_or_default();
    let shown = futures_util::future::join_all(cards.iter().filter(|c| truthy(c.get("query")) || truthy(c.get("question"))).map(|c| async move {
        let saved = match text_of(c.get("question")).filter(|q| is_uuid(q)) {
            Some(q) => eodia_content::items::get_question(st, actor, q).await.ok(),
            None => None,
        };
        let pick = |k: &str| c.get(k).filter(|v| truthy(Some(v))).or_else(|| saved.as_ref().and_then(|s| s.get(k)).filter(|v| truthy(Some(v))));
        let title = pick("title").or_else(|| saved.as_ref().and_then(|s| s.get("name"))).map(|t| js_str(Some(t))).unwrap_or_default();
        let viz = pick("visualization").and_then(|v| v.get("type")).map(|t| js_str(Some(t))).unwrap_or_else(|| "table".into());
        let query = match pick("query") {
            Some(q) if q.get("kind").and_then(Value::as_str) == Some("sql") => format!("\n```sql\n{}\n```", utf16_prefix(&js_str(q.get("sql")), PER_CARD)),
            Some(q) => format!(" — {}", utf16_prefix(&stringify(q), PER_CARD)),
            None => " — requête illisible pour toi".into(),
        };
        format!("- carte {} « {title} » ({viz}){query}", js_str(c.get("id")))
    }))
    .await;
    if shown.is_empty() {
        return None;
    }
    Some(utf16_prefix(&format!("Ses cartes :\n{}", shown.join("\n")), ALL))
}

/// `checkQuota`: nothing to check without `AI_HOURLY_QUOTA`.
pub async fn check_quota(st: &Shared, actor: &Actor, what: &str) -> Result<(), AppError> {
    let Some(quota) = st.cfg.ai.hourly_quota else {
        return Ok(());
    };
    let c = st.db().await?;
    let row = db::one(&c, "SELECT count(*)::int AS n FROM ai_call WHERE user_id = $1 AND at > now() - interval '1 hour'", &params![actor.user_id]).await?;
    let n = row.and_then(|r| r.get("n").and_then(Value::as_f64)).unwrap_or(0.0);
    if n >= f64::from(quota) {
        return Err(AppError::new("AI_QUOTA", format!("Quota du {what} atteint ({quota} appels par heure). Réessayez plus tard.")));
    }
    Ok(())
}

/// What a turn is asked (`copilotTurn`'s input).
pub struct TurnInput {
    pub conversation: Option<String>,
    pub context: Value,
    pub message: String,
    pub allow_run: bool,
    pub attachments: Vec<Value>,
    /// Picks up a conversation where the provider stopped (rate limit, overload): no new message,
    /// its last one — the question or the tools' results — sent again.
    pub resume: bool,
}

/// `copilotTurn`: streams text, tool activity and proposals; persists the exchange. An error
/// before the conversation starts is returned; one during it is emitted, then the exchange kept.
pub async fn copilot_turn(st: &Shared, actor: &Actor, input: TurnInput, emit: Emit<'_>, cancel: &CancellationToken) -> Result<(), AppError> {
    let Some(provider) = provider_for(&st.cfg.ai) else {
        return Err(AppError::new("AI_DISABLED", "Le copilot n'est pas configuré sur cette instance (clé de fournisseur absente)."));
    };
    check_quota(st, actor, "copilot").await?;
    let attached = attachment_blocks(&input.attachments)?;
    if !input.resume && crate::attachments::js_trim(&input.message).is_empty() && attached.is_empty() {
        return Err(invalid("Message invalide.", None));
    }
    let title = match crate::attachments::js_trim(&input.message) {
        "" => input.attachments.iter().map(|f| js_str(f.get("name"))).collect::<Vec<_>>().join(", "),
        t => t.to_string(),
    };
    let ctx = &input.context;
    let c = st.db().await?;
    let mut messages: Vec<Value>;
    let conversation_id: String;
    match input.conversation.as_deref().filter(|c| !c.is_empty()) {
        Some(id) => {
            if !is_uuid(id) {
                return Err(AppError::new("INTERNAL", format!("invalid input syntax for type uuid: \"{id}\"")));
            }
            let row = db::one(
                &c,
                "SELECT messages FROM ai_conversation WHERE id = $1 AND user_id = $2 AND workspace_id = $3",
                &params![id, actor.user_id, actor.workspace_id],
            )
            .await?
            .ok_or_else(|| not_found(Some("Conversation introuvable.")))?;
            messages = row.get("messages").and_then(Value::as_array).cloned().unwrap_or_default();
            conversation_id = id.to_string();
        }
        None => {
            let context_id = if ctx.get("id").is_some() {
                ctx.get("id").cloned().unwrap_or(Value::Null)
            } else {
                ctx.get("table").cloned().unwrap_or(Value::Null)
            };
            let row = db::one(
                &c,
                "INSERT INTO ai_conversation (user_id, context_kind, context_id, title, workspace_id) VALUES ($1, $2, $3, $4, $5) RETURNING id",
                &params![actor.user_id, ctx.get("kind").cloned().unwrap_or(Value::Null), context_id, utf16_prefix(&title, 80), actor.workspace_id],
            )
            .await?;
            conversation_id = row.map(|r| js_str(r.get("id"))).unwrap_or_default();
            messages = vec![];
        }
    }
    drop(c);
    emit(ev("conversation", json!({ "id": conversation_id })));

    let knowledge = crate::knowledge::knowledge_for(st, actor, &input.message).await?;
    if input.resume {
        if messages.last().and_then(|m| m.get("role")).and_then(Value::as_str) != Some("user") {
            return Err(invalid("Rien à reprendre dans cette conversation.", None));
        }
    } else {
        let mut context = context_text(st, actor, ctx).await?;
        if !knowledge.text.is_empty() {
            context.push('\n');
            context.push_str(&knowledge.text);
        }
        let mut first = vec![json!({ "type": "text", "text": format!("{context}\n\n{}", input.message) })];
        first.extend(attached);
        messages.push(json!({ "role": "user", "content": first }));
    }

    let kind = text_of(ctx.get("kind")).unwrap_or("");
    let allow_run = input.allow_run || kind == "assistant";
    let with_filters = kind == "dashboard" && ctx.get("filters").and_then(Value::as_array).is_some_and(|f| !f.is_empty());
    let with_eyes = st.cfg.ai.vision && truthy(ctx.get("capture"));
    let tools: Vec<Value> = ALL_TOOLS
        .iter()
        .filter(|t| {
            let name = t["name"].as_str().unwrap_or("");
            (allow_run || name != "run_query")
                && (with_filters || !FILTER_TOOL_NAMES.contains(&name))
                && (with_eyes || name != "look_at_screen")
                && (knowledge.skills || name != "use_skill")
        })
        .cloned()
        .collect();
    let mut env = ToolEnv { st, actor, allow_run, context: ctx, emit, call_id: None, cancel };
    let mut used: Vec<String> = vec![];
    let started = Instant::now();
    let (mut usage_in, mut usage_out) = (0i64, 0i64);
    let mut error: Option<String> = None;
    let run: Result<(), ProviderError> = async {
        for _ in 0..MAX_STEPS {
            let mut on_text = |delta: &str| emit(ev("text", json!({ "delta": delta })));
            let turn = provider.turn(SYSTEM, &tools, &messages, &mut on_text, cancel).await?;
            usage_in += turn.input;
            usage_out += turn.output;
            let content: Vec<Value> = turn.content.into_iter().map(js_json).collect();
            messages.push(json!({ "role": "assistant", "content": content }));
            if turn.stop_reason == "refusal" {
                emit(ev("text", json!({ "delta": "\n\n_Le modèle a décliné cette demande._" })));
                break;
            }
            let calls: Vec<Value> = content.iter().filter(|b| b.get("type").and_then(Value::as_str) == Some("tool_use")).cloned().collect();
            if turn.stop_reason != "tool_use" || calls.is_empty() {
                break;
            }
            let mut results = vec![];
            for call in &calls {
                let name = js_str(call.get("name"));
                let input = call.get("input").cloned().unwrap_or(Value::Null);
                used.push(name.clone());
                emit(ev("tool", json!({ "name": name, "input": input })));
                env.call_id = call.get("id").map(|i| js_str(Some(i)));
                let done = match run_tool(&env, &name, &input).await {
                    Ok(o) => o,
                    Err(e) => out(false, e.message, "erreur"),
                };
                emit(ev("tool_result", json!({ "name": name, "ok": done.ok, "summary": done.summary })));
                let content = match done.image {
                    Some(image) => json!([{ "type": "text", "text": done.text }, image]),
                    None => json!(done.text),
                };
                let mut block = json!({ "type": "tool_result", "tool_use_id": call.get("id"), "content": content });
                if !done.ok {
                    block["is_error"] = json!(true);
                }
                results.push(block);
            }
            messages.push(json!({ "role": "user", "content": results }));
        }
        Ok(())
    }
    .await;
    match run {
        Ok(()) => emit(ev("done", json!({}))),
        Err(e) => {
            let mut payload = json!({ "message": e.message });
            // Worth another try: the exchange is kept as it stands, a `resume` picks it up there.
            if let Some(secs) = e.retry_after {
                payload["code"] = json!("rate_limited");
                payload["retry_after"] = json!(secs);
            }
            emit(ev("error", payload));
            error = Some(e.message);
        }
    }
    let c = st.db().await?;
    db::exec(
        &c,
        "UPDATE ai_conversation SET messages = $2, updated_at = now() WHERE id = $1",
        &params![conversation_id, Value::Array(messages).to_string()],
    )
    .await?;
    db::exec(
        &c,
        "INSERT INTO ai_call (user_id, provider, model, context_kind, input_tokens, output_tokens, tools, duration_ms, error) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
        &params![
            actor.user_id,
            provider.name,
            provider.model,
            ctx.get("kind").cloned().unwrap_or(Value::Null),
            usage_in,
            usage_out,
            used,
            started.elapsed().as_millis() as u64,
            error
        ],
    )
    .await?;
    Ok(())
}

/// The shared runtime, kept for the tools that need one (`column_values`).
pub type SharedState = Arc<eodia_base::AppState>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_visual_editor_before_sql() {
        let builder = json!({
            "source": { "kind": "table", "id": "t1" },
            "aggregations": [{ "fn": "sum", "column": { "field": "montant" } }],
            "breakouts": [{ "field": "date_commande", "unit": "month" }],
        });
        let q = tool_query(&json!({ "query": builder })).unwrap();
        assert_eq!(q["kind"], "builder");
        assert_eq!(q["breakouts"][0]["unit"], "month");
        // Written as a JSON string, as some models do.
        let text = tool_query(&json!({ "query": builder.to_string() })).unwrap();
        assert_eq!(text, q);
        assert_eq!(tool_query(&json!({ "sql": "SELECT 1;" })).unwrap(), json!({ "kind": "sql", "sql": "SELECT 1" }));
        assert!(tool_query(&json!({})).is_err());
        assert!(tool_query(&json!({ "query": { "kind": "sql", "sql": "SELECT 1" } })).is_err());
        assert!(tool_query(&json!({ "query": { "aggregations": [] } })).is_err());
    }

    #[test]
    fn folds_like_javascript() {
        assert_eq!(fold("Région Étoilée"), "region etoilee");
        assert_eq!(fold_trim("  Côte "), "cote");
    }

    #[test]
    fn result_text_marks_more_rows() {
        let r = json!({ "columns": [{ "name": "a" }, { "name": "b" }], "rows": [[1, null], [2.5, { "x": 1 }]], "truncated": true });
        assert_eq!(result_text(r.as_object().unwrap()), "a | b\n1 | ∅\n2.5 | {\"x\":1}\n… (2+ lignes)");
    }

    #[test]
    fn tools_as_node_describes_them() {
        let names: Vec<&str> = ALL_TOOLS.iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert_eq!(names.len(), 12);
        assert_eq!(names[8..10], FILTER_TOOL_NAMES[..]);
        assert!(SYSTEM.starts_with("Tu es le copilot d'eodia insights"));
    }

    #[test]
    fn proposal_ids_are_base36() {
        assert_eq!(base36(0), "0");
        assert_eq!(base36(35), "z");
        assert_eq!(base36(36), "10");
        assert!(proposal_id().starts_with('p'));
    }
}
