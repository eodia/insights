//! `apps/mcp/src/tools.ts` : les douze outils. Chacun appelle l'API sous le jeton de l'appelant :
//! ce que l'assistant voit est exactement ce que son propriétaire voit dans l'application, lignes
//! et colonnes filtrées par Trino comprises.
//!
//! Les descriptions et schémas JSON annoncés (`tools/list`) sont ceux de Node, tels que le SDK les
//! produit de zod (`assets/tools.json`) ; la validation des arguments refait les mêmes schémas
//! zod (`eodia_contracts::zod`), pour les mêmes messages d'erreur.

use std::collections::HashMap;
use std::sync::OnceLock;

use base64::Engine as _;
use eodia_contracts::zod::{array, boolean, enumeration, number, object, record, string, union, Schema};
use serde_json::{json, Map, Value};

use crate::api::{is_syntax, Api, ApiError};
use crate::format::{cell, fold, fold_value, names, result_markdown, table, MAX_ROWS};
use crate::js::{
    encode_uri_component as enc, get, items, join, len, nullish, s, slice16, starts_with_keyword, strict_eq, strip_leading_comments, sv,
    trim, truthy,
};
use crate::render::chart_png;

/// `tools/list`, as Node lists it.
pub const TOOLS_JSON: &str = include_str!("../assets/tools.json");

pub fn listed() -> &'static Value {
    static TOOLS: OnceLock<Value> = OnceLock::new();
    TOOLS.get_or_init(|| serde_json::from_str(TOOLS_JSON).expect("tools.json"))
}

/// The URI of the chart view (`CHART_URI` of `app.ts`).
pub const CHART_URI: &str = "ui://eodia/chart.html";

/// Rows handed to the chart view: enough for any chart, light enough for the conversation.
const CHART_ROWS: usize = 1000;

const TIME_UNITS: [&str; 5] = ["day", "week", "month", "quarter", "year"];

/// What a tool runs with: the API under the caller's token, and the web application's address.
#[derive(Clone)]
pub struct Ctx {
    pub api: Api,
    pub web: String,
}

enum Failure {
    Input(String),
    Api(ApiError),
    Other(String),
}

impl From<ApiError> for Failure {
    fn from(e: ApiError) -> Self {
        if is_syntax(&e) {
            Failure::Other(e.message)
        } else {
            Failure::Api(e)
        }
    }
}

type Out = Result<String, Failure>;

fn text(body: String) -> Value {
    json!({ "content": [{ "type": "text", "text": body }] })
}

pub fn failure(message: &str) -> Value {
    json!({ "content": [{ "type": "text", "text": message }], "isError": true })
}

/// `guarded`: errors become a readable tool result, the assistant can correct its call.
fn guarded(out: Out) -> Value {
    match out {
        Ok(body) => text(body),
        Err(Failure::Input(m)) => failure(&m),
        Err(Failure::Api(e)) => {
            let hint = match e.status {
                401 => " Vérifiez que le jeton est valide et autorisé pour la surface MCP.",
                403 => " Le propriétaire du jeton n'a pas ce droit.",
                _ => "",
            };
            failure(&format!("Erreur {} : {}{hint}", e.code, e.message))
        }
        Err(Failure::Other(m)) => failure(&format!("Erreur : {m}")),
    }
}

fn input<T>(m: impl Into<String>) -> Result<T, Failure> {
    Err(Failure::Input(m.into()))
}

/// `${x ?? ''}`.
fn or_empty(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        some => s(some),
    }
}

/// `x ?? ''` as a cell value.
fn or_empty_value(v: Option<&Value>) -> Option<Value> {
    match v {
        None | Some(Value::Null) => Some(json!("")),
        Some(x) => Some(x.clone()),
    }
}

fn str_of<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    get(v, key).and_then(Value::as_str)
}

// ── Schémas d'entrée ────────────────────────────────────────────────────────

fn filter_ops() -> Vec<&'static str> {
    vec![
        "is", "is_not", "contains", "not_contains", "starts_with", "ends_with", "eq", "ne", "gt", "gte", "lt", "lte", "between", "date",
        "before", "after", "true", "false", "has_any", "has_all", "has_none", "empty", "not_empty",
    ]
}

fn chart_types() -> Vec<&'static str> {
    vec![
        "table", "scalar", "trend", "progress", "gauge", "bar", "row", "line", "area", "combo", "pie", "scatter", "bubble", "funnel", "radar",
        "polar", "bar_race", "line_race", "treemap", "sankey", "candlestick", "calendar",
    ]
}

fn parameters() -> Schema {
    record(string(), union(vec![string(), array(string())])).optional()
}

fn input_schema(tool: &str) -> Option<Schema> {
    let fields = match tool {
        "whoami" | "list_datasources" | "list_metrics" => vec![],
        "search_schema" => vec![("query", string().min(1))],
        "describe_table" => vec![("table_id", string())],
        "query_metric" => {
            let filter = object(vec![
                ("column", string()),
                ("table_id", string().optional()),
                ("op", enumeration(&filter_ops())),
                ("values", array(union(vec![string(), number(), boolean()])).default(json!([]))),
            ]);
            vec![
                ("metric_id", string()),
                ("group_by", object(vec![("column", string()), ("table_id", string().optional())]).optional()),
                ("time_unit", enumeration(&TIME_UNITS).optional()),
                ("time_column", string().optional()),
                ("filters", array(filter).max(10).optional()),
            ]
        }
        "list_questions" => vec![("search", string().max(200).optional())],
        "run_question" => vec![("question_id", string()), ("parameters", parameters())],
        "run_sql" => vec![("sql", string().min(1).max(100_000)), ("limit", number().int().positive().max(10_000).optional())],
        "get_dashboard" => vec![("dashboard_id", string())],
        "show_chart" => vec![
            ("question_id", string().optional()),
            ("parameters", parameters()),
            ("sql", string().min(1).max(100_000).optional()),
            ("visualization", enumeration(&chart_types()).optional()),
            ("stack", enumeration(&["none", "stacked", "percent"]).optional()),
            ("title", string().max(200).optional()),
        ],
        "save_question" => vec![
            ("name", string().min(1).max(200)),
            ("sql", string().min(1).max(100_000)),
            ("visualization", enumeration(&chart_types()).optional()),
            ("description", string().max(2000).optional()),
            ("folder_id", string().optional()),
        ],
        _ => return None,
    };
    Some(object(fields))
}

fn schemas() -> &'static HashMap<&'static str, Schema> {
    static SCHEMAS: OnceLock<HashMap<&'static str, Schema>> = OnceLock::new();
    SCHEMAS.get_or_init(|| {
        listed()
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| t["name"].as_str())
            .filter_map(|n| {
                let name: &'static str = Box::leak(n.to_string().into_boxed_str());
                input_schema(name).map(|s| (name, s))
            })
            .collect()
    })
}

/// zod's `getDotPath`: `a.b[0].c`.
fn dot_path(path: &[Value]) -> String {
    let mut out = String::new();
    for (i, seg) in path.iter().enumerate() {
        match seg {
            Value::Number(n) if i > 0 => out.push_str(&format!("[{}]", sv(&Value::Number(n.clone())))),
            Value::String(x) if i > 0 => {
                out.push('.');
                out.push_str(x);
            }
            other => out.push_str(&sv(other)),
        }
    }
    out
}

/// The names `this._registeredTools[name]` finds on `Object.prototype`: a « tool » that is not one.
const PROTOTYPE_KEYS: [&str; 12] = [
    "constructor",
    "hasOwnProperty",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "toLocaleString",
    "toString",
    "valueOf",
    "__proto__",
    "__defineGetter__",
    "__defineSetter__",
    "__lookupGetter__",
    "__lookupSetter__",
];

/// `tools/call` once its request is valid: `McpServer`'s handler, errors as tool results.
pub async fn call(ctx: &Ctx, name: &str, arguments: Option<&Value>) -> Value {
    let Some(schema) = schemas().get(name) else {
        if PROTOTYPE_KEYS.contains(&name) {
            return failure(&format!("MCP error -32602: Tool {name} disabled"));
        }
        return failure(&format!("MCP error -32602: Tool {name} not found"));
    };
    let args = match schema.parse(arguments.unwrap_or(&json!({}))) {
        Ok(a) => a,
        Err(issues) => {
            let message = issues
                .iter()
                .map(|i| {
                    let path = i["path"].as_array().map(Vec::as_slice).unwrap_or(&[]);
                    let msg = i["message"].as_str().unwrap_or("");
                    if path.is_empty() {
                        msg.to_string()
                    } else {
                        format!("{msg} at {}", dot_path(path))
                    }
                })
                .collect::<Vec<_>>()
                .join("\n");
            return failure(&format!("MCP error -32602: Input validation error: Invalid arguments for tool {name}: {message}"));
        }
    };
    match name {
        "whoami" => guarded(whoami(ctx).await),
        "list_datasources" => guarded(list_datasources(ctx).await),
        "search_schema" => guarded(search_schema(ctx, &args).await),
        "describe_table" => guarded(describe_table(ctx, &args).await),
        "list_metrics" => guarded(list_metrics(ctx).await),
        "query_metric" => guarded(query_metric(ctx, &args).await),
        "list_questions" => guarded(list_questions(ctx, &args).await),
        "run_question" => guarded(run_question(ctx, &args).await),
        "run_sql" => guarded(run_sql(ctx, &args).await),
        "get_dashboard" => guarded(get_dashboard(ctx, &args).await),
        "show_chart" => show_chart(ctx, &args).await,
        "save_question" => guarded(save_question(ctx, &args).await),
        _ => failure(&format!("MCP error -32602: Tool {name} not found")),
    }
}

/// When a `tools/call` answers without waiting on the API, the round of microtasks its answer
/// takes in Node, against `protocol::Step::Reply`'s levels: an unknown tool (2), invalid
/// arguments (4), a refusal before any call — `run_sql`, `save_question` (5), `show_chart` (6).
pub fn early_level(name: &str, arguments: Option<&Value>) -> u8 {
    match schemas().get(name) {
        None => 2,
        Some(schema) if schema.parse(arguments.unwrap_or(&json!({}))).is_err() => 4,
        Some(_) if name == "show_chart" => 6,
        Some(_) => 5,
    }
}

// ── Structure ───────────────────────────────────────────────────────────────

/// Finds a column by its physical name or its label, accents and case aside.
fn find_column(t: &Value, wanted: &str) -> Result<Value, Failure> {
    let cols = items(get(t, "columns"));
    let w = fold(trim(wanted));
    let found = cols
        .iter()
        .find(|c| str_of(c, "name") == Some(wanted))
        .or_else(|| cols.iter().find(|c| fold_value(get(c, "name")) == w))
        .or_else(|| cols.iter().find(|c| fold_value(get(c, "label")) == w));
    match found {
        Some(c) => Ok(c.clone()),
        None => input(format!("Colonne « {wanted} » introuvable dans {}. Colonnes : {}.", s(get(t, "label")), names(cols, "name", ", "))),
    }
}

fn is_temporal(c: &Value) -> bool {
    let t = s(get(c, "type"));
    t.starts_with("date") || t.starts_with("timestamp")
}

fn describe_column(c: &Value) -> Vec<Option<Value>> {
    let mut notes: Vec<Value> = vec![
        json!(if truthy(get(c, "pk")) { "clé primaire" } else { "" }),
        if truthy(get(c, "fk")) {
            let fk = &c["fk"];
            json!(format!("→ {} (table {})", s(get(fk, "name")), s(get(fk, "table"))))
        } else {
            json!("")
        },
        if !strict_eq(get(c, "visibility"), Some(&json!("normal"))) { get(c, "visibility").cloned().unwrap_or(Value::Null) } else { json!("") },
        nullish(nullish(get(c, "description"), get(c, "native_comment")), Some(&json!(""))).cloned().unwrap_or(Value::Null),
    ];
    notes.retain(|n| truthy(Some(n)));
    vec![
        get(c, "name").cloned(),
        get(c, "label").cloned(),
        get(c, "type").cloned(),
        or_empty_value(get(c, "semantic")),
        Some(json!(join(&notes, " · "))),
    ]
}

/// Builds the columns a metric query cites. The metric's own table is read once; another table
/// is reached by a foreign key of the source, joined once whatever the number of uses.
struct MetricQueryBuilder<'a> {
    api: &'a Api,
    source_table: Option<String>,
    tables: HashMap<String, Value>,
    joins: Vec<Value>,
}

impl<'a> MetricQueryBuilder<'a> {
    async fn table(&mut self, id: &str) -> Result<Value, Failure> {
        if let Some(t) = self.tables.get(id) {
            return Ok(t.clone());
        }
        let t = self.api.get(&format!("/v1/tables/{}", enc(id))).await?;
        self.tables.insert(id.to_string(), t.clone());
        Ok(t)
    }

    /// `{ ref, meta }`: the column's reference in the query, and its metadata when known.
    async fn column(&mut self, column: &str, table_id: Option<&str>) -> Result<(Value, Option<Value>), Failure> {
        // A metric built on a saved question: its columns are named as the question names them.
        let Some(source_table) = self.source_table.clone() else {
            if table_id.is_some_and(|t| !t.is_empty()) {
                return input(
                    "Cette métrique repose sur une question enregistrée : seules ses propres colonnes sont utilisables, sans table_id.",
                );
            }
            return Ok((json!({ "field": column }), None));
        };
        let table_id = match table_id.filter(|t| !t.is_empty()) {
            Some(t) if t != source_table => t,
            _ => {
                let meta = find_column(&self.table(&source_table).await?, column)?;
                return Ok((json!({ "field": meta.get("name").cloned().unwrap_or(Value::Null) }), Some(meta)));
            }
        };
        let source = self.table(&source_table).await?;
        let target = self.table(table_id).await?;
        let key = items(get(&source, "columns"))
            .iter()
            .find(|c| get(c, "fk").is_some_and(|fk| str_of(fk, "table") == Some(table_id)))
            .cloned();
        let Some(key) = key.filter(|k| truthy(get(k, "fk"))) else {
            let (sl, tl) = (s(get(&source, "label")), s(get(&target, "label")));
            return input(format!(
                "Aucune clé étrangère de {sl} ne mène à {tl} : regroupez par une colonne de {sl} ou d'une table qu'elle référence."
            ));
        };
        let alias = match self.joins.iter().find(|j| str_of(&j["source"], "kind") == Some("table") && str_of(&j["source"], "id") == Some(table_id)) {
            Some(j) => j["alias"].clone(),
            None => {
                let alias = json!(format!("j{}", self.joins.len() + 1));
                self.joins.push(json!({
                    "alias": alias,
                    "source": { "kind": "table", "id": table_id },
                    "kind": "left",
                    "left": { "field": key.get("name").cloned().unwrap_or(Value::Null) },
                    "right": key["fk"].get("name").cloned().unwrap_or(Value::Null),
                }));
                alias
            }
        };
        let meta = find_column(&target, column)?;
        Ok((json!({ "join": alias, "field": meta.get("name").cloned().unwrap_or(Value::Null) }), Some(meta)))
    }

    /// The source's date column a period grouping falls back on: an event date first.
    async fn default_time_column(&mut self) -> Result<String, Failure> {
        let Some(source_table) = self.source_table.clone() else {
            return input("Précisez time_column : la métrique repose sur une question enregistrée.");
        };
        let t = self.table(&source_table).await?;
        let cols: Vec<&Value> = items(get(&t, "columns")).iter().filter(|c| is_temporal(c)).collect();
        let best = cols
            .iter()
            .find(|c| str_of(c, "semantic") == Some("event_at"))
            .or_else(|| cols.iter().find(|c| str_of(c, "semantic") == Some("created_at")))
            .or_else(|| cols.first());
        match best {
            Some(c) => Ok(s(get(c, "name"))),
            None => input("La table de la métrique n’a aucune colonne de date : time_unit est inutilisable."),
        }
    }
}

// ── Les outils ──────────────────────────────────────────────────────────────

async fn whoami(ctx: &Ctx) -> Out {
    let me = ctx.api.get("/v1/me").await?;
    let can = me.get("can").cloned().unwrap_or(Value::Null);
    let role = if truthy(get(&me, "is_admin")) {
        "administrateur"
    } else if truthy(get(&can, "manage_metadata")) {
        "curateur"
    } else {
        "analyste"
    };
    let workspace = me.get("workspace").cloned().unwrap_or(Value::Null);
    let others: Vec<Value> = items(get(&me, "workspaces"))
        .iter()
        .filter(|w| !strict_eq(get(w, "id"), get(&workspace, "id")))
        .map(|w| get(w, "name").cloned().unwrap_or(Value::Null))
        .collect();
    let groups = names(items(get(&me, "groups")), "name", ", ");
    let description = if truthy(get(&workspace, "description")) { format!(" — {}", s(get(&workspace, "description"))) } else { String::new() };
    Ok([
        format!("**{}** ({}), {role}.", s(get(&me, "name")), s(get(&me, "email"))),
        format!("Espace : **{}**{description}.", s(get(&workspace, "name"))),
        format!("Groupes dans cet espace : {}.", if groups.is_empty() { "aucun" } else { &groups }),
        format!("SQL : {}.", if truthy(get(&can, "use_sql")) { "autorisé" } else { "non" }),
        if others.is_empty() {
            "La personne n’a pas d’autre espace.".to_string()
        } else {
            format!(
                "Autres espaces de la personne : {} — leurs données ne sont pas visibles avec ce jeton : il en faut un créé dans chacun.",
                join(&others, ", ")
            )
        },
    ]
    .join("\n"))
}

async fn list_datasources(ctx: &Ctx) -> Out {
    let list = ctx.api.get("/v1/datasources").await?;
    let list = items(Some(&list));
    if list.is_empty() {
        return Ok("Aucune source de données accessible dans cet espace.".into());
    }
    let rows: Vec<Vec<Option<Value>>> = list
        .iter()
        .map(|d| {
            vec![
                get(d, "name").cloned(),
                get(d, "engine").cloned(),
                get(d, "catalog").cloned(),
                get(d, "stats").and_then(|x| get(x, "tables")).cloned(),
                get(d, "sync").and_then(|x| get(x, "status")).cloned(),
                Some(json!(if truthy(get(d, "shared")) {
                    format!("partagée par « {} »", s(get(d, "workspace").and_then(|w| get(w, "name"))))
                } else {
                    "cet espace".to_string()
                })),
                or_empty_value(get(d, "description")),
                get(d, "id").cloned(),
            ]
        })
        .collect();
    Ok(table(&["Nom", "Moteur", "Catalogue Trino", "Tables", "Synchro", "Provenance", "Description", "id"], &rows, MAX_ROWS))
}

async fn search_schema(ctx: &Ctx, args: &Value) -> Out {
    let query = s(get(args, "query"));
    let tables = ctx.api.get("/v1/tables?columns=1").await?;
    let folded = fold(&query);
    let words: Vec<&str> = folded.split(crate::js::is_js_space).filter(|w| !w.is_empty()).collect();
    let mut hits: Vec<(&Value, Vec<&Value>, i64)> = items(Some(&tables))
        .iter()
        .filter(|t| str_of(t, "status") == Some("active") && str_of(t, "visibility") != Some("hidden"))
        .map(|t| {
            let own = fold(&format!(
                "{} {} {} {} {}",
                s(get(t, "name")),
                s(get(t, "label")),
                or_empty(get(t, "description")),
                or_empty(get(t, "native_comment")),
                or_empty(get(t, "entity"))
            ));
            let cols: Vec<&Value> = items(get(t, "columns"))
                .iter()
                .filter(|c| str_of(c, "status") == Some("active") && str_of(c, "visibility") != Some("hidden"))
                .collect();
            let matching: Vec<&Value> = cols
                .into_iter()
                .filter(|c| {
                    let hay = fold(&format!(
                        "{} {} {} {} {}",
                        s(get(c, "name")),
                        s(get(c, "label")),
                        or_empty(get(c, "description")),
                        or_empty(get(c, "native_comment")),
                        or_empty(get(c, "semantic"))
                    ));
                    words.iter().any(|w| hay.contains(w))
                })
                .collect();
            // A word found in the table itself weighs more than one found in a column.
            let score = words
                .iter()
                .map(|w| {
                    let in_table = if own.contains(w) { 3 } else { 0 };
                    let in_cols = matching.iter().any(|c| {
                        fold(&format!("{} {} {}", s(get(c, "name")), s(get(c, "label")), or_empty(get(c, "description")))).contains(w)
                    });
                    in_table + i64::from(in_cols)
                })
                .sum();
            (t, matching, score)
        })
        .filter(|h| h.2 > 0)
        .collect();
    hits.sort_by_key(|h| std::cmp::Reverse(h.2));
    hits.truncate(20);
    if hits.is_empty() {
        return Ok(format!("Aucune table ni colonne ne correspond à « {query} »."));
    }
    Ok(hits
        .iter()
        .map(|(t, matching, _)| {
            let rows = get(t, "row_count").filter(|v| !v.is_null()).map(|v| format!(" — ~{} lignes", sv(v))).unwrap_or_default();
            let head = format!("- **{}** `{}` — id `{}`{rows}", s(get(t, "label")), s(get(t, "qualified")), s(get(t, "id")));
            let desc = if truthy(get(t, "description")) { format!("\n  {}", cell(get(t, "description"))) } else { String::new() };
            let cols = if matching.is_empty() {
                String::new()
            } else {
                let listed: Vec<String> = matching
                    .iter()
                    .take(12)
                    .map(|c| {
                        let label = if strict_eq(get(c, "label"), get(c, "name")) { String::new() } else { format!(", « {} »", s(get(c, "label"))) };
                        format!("{} ({}{label})", s(get(c, "name")), s(get(c, "type")))
                    })
                    .collect();
                format!("\n  Colonnes : {}", listed.join(", "))
            };
            head + &desc + &cols
        })
        .collect::<Vec<_>>()
        .join("\n"))
}

async fn describe_table(ctx: &Ctx, args: &Value) -> Out {
    let t = ctx.api.get(&format!("/v1/tables/{}", enc(&s(get(args, "table_id"))))).await?;
    let cols: Vec<&Value> = items(get(&t, "columns")).iter().filter(|c| str_of(c, "status") == Some("active")).collect();
    let rows = get(&t, "row_count").filter(|v| !v.is_null()).map(|v| format!(" · ~{} lignes", sv(v))).unwrap_or_default();
    let entity = if truthy(get(&t, "entity")) { format!(" · entité {}", s(get(&t, "entity"))) } else { String::new() };
    let mut parts = vec![format!("# {}", s(get(&t, "label"))), format!("`{}`{rows}{entity}", s(get(&t, "qualified")))];
    let about = nullish(get(&t, "description"), get(&t, "native_comment"));
    if truthy(about) {
        parts.push(cell(about));
    }
    let described: Vec<Vec<Option<Value>>> = cols.iter().map(|c| describe_column(c)).collect();
    parts.push(table(&["Colonne", "Libellé", "Type", "Sémantique", "Notes"], &described, 200));
    // Category values in parallel, a dozen columns at most: enough to write a filter.
    let valued: Vec<&Value> = cols.iter().filter(|c| truthy(get(c, "has_values")) && str_of(c, "visibility") != Some("hidden")).take(12).copied().collect();
    let lines = futures_util::future::join_all(valued.iter().map(|c| async move {
        let v = ctx.api.get(&format!("/v1/columns/{}/values", enc(&s(get(c, "id"))))).await.ok()?;
        let values = get(&v, "values")?.as_array()?;
        let shown: Vec<Value> = values
            .iter()
            .take(25)
            .map(|x| {
                if truthy(get(x, "label")) && !strict_eq(get(x, "label"), get(x, "value")) {
                    json!(format!("{} (« {} »)", s(get(x, "value")), s(get(x, "label"))))
                } else {
                    get(x, "value").cloned().unwrap_or(Value::Null)
                }
            })
            .collect();
        let more = if values.len() > 25 || !truthy(get(&v, "complete")) { ", …" } else { "" };
        Some(format!("- **{}** : {}{more}", s(get(c, "name")), join(&shown, ", ")))
    }))
    .await;
    let lines: Vec<String> = lines.into_iter().flatten().collect();
    if !lines.is_empty() {
        parts.push(format!("## Valeurs\n{}", lines.join("\n")));
    }
    Ok(parts.join("\n\n"))
}

async fn list_metrics(ctx: &Ctx) -> Out {
    let list = ctx.api.get("/v1/metrics").await?;
    let list = items(Some(&list));
    if list.is_empty() {
        return Ok("Aucune métrique accessible.".into());
    }
    let rows: Vec<Vec<Option<Value>>> =
        list.iter().map(|m| vec![get(m, "name").cloned(), or_empty_value(get(m, "description")), get(m, "id").cloned()]).collect();
    Ok(table(&["Nom", "Description", "id"], &rows, MAX_ROWS))
}

async fn query_metric(ctx: &Ctx, args: &Value) -> Out {
    let metric = ctx.api.get(&format!("/v1/questions/{}", enc(&s(get(args, "metric_id"))))).await?;
    let name = s(get(&metric, "name"));
    if str_of(&metric, "type") != Some("metric") {
        return input(format!("« {name} » n'est pas une métrique : utilisez run_question."));
    }
    let query = metric.get("query").cloned().unwrap_or(Value::Null);
    if str_of(&query, "kind") != Some("builder") {
        return input(format!("La métrique « {name} » n'est pas construite avec l'éditeur visuel."));
    }
    let source = query.get("source").cloned().unwrap_or(Value::Null);
    let source_table = if str_of(&source, "kind") == Some("table") { str_of(&source, "id").filter(|x| !x.is_empty()).map(String::from) } else { None };
    let mut b = MetricQueryBuilder { api: &ctx.api, source_table, tables: HashMap::new(), joins: Vec::new() };

    let mut breakouts: Vec<Value> = Vec::new();
    let time_column = get(args, "time_column").and_then(Value::as_str);
    let unit = str_of(args, "time_unit").or(if time_column.is_some_and(|c| !c.is_empty()) { Some("month") } else { None });
    if let Some(unit) = unit {
        let column = match time_column {
            Some(c) => c.to_string(),
            None => b.default_time_column().await?,
        };
        let (mut r, meta) = b.column(&column, None).await?;
        if let Some(meta) = meta.filter(|m| !is_temporal(m)) {
            return input(format!("{} n'est pas une date ({}).", s(get(&meta, "name")), s(get(&meta, "type"))));
        }
        r["unit"] = json!(unit);
        breakouts.push(r);
    }
    if let Some(g) = get(args, "group_by") {
        breakouts.push(b.column(&s(get(g, "column")), str_of(g, "table_id")).await?.0);
    }
    let mut extra = Vec::new();
    for f in items(get(args, "filters")) {
        let (r, _) = b.column(&s(get(f, "column")), str_of(f, "table_id")).await?;
        extra.push(json!({ "column": r, "op": f["op"], "values": f["values"] }));
    }
    let mut q = Map::new();
    q.insert("kind".into(), json!("builder"));
    q.insert("source".into(), source);
    if !b.joins.is_empty() {
        q.insert("joins".into(), Value::Array(b.joins.clone()));
    }
    if !extra.is_empty() {
        q.insert("filters".into(), Value::Array(extra));
    }
    let mut aggregation = Map::new();
    aggregation.insert("fn".into(), json!("metric"));
    if let Some(id) = get(&metric, "id") {
        aggregation.insert("metric".into(), id.clone());
    }
    if let Some(n) = get(&metric, "name") {
        aggregation.insert("label".into(), n.clone());
    }
    q.insert("aggregations".into(), json!([aggregation]));
    let grouped = !breakouts.is_empty();
    if grouped {
        q.insert("breakouts".into(), Value::Array(breakouts));
    }
    // Periods read in time order; otherwise the largest values first.
    if grouped && unit.is_none() {
        q.insert("sort".into(), json!([{ "target": { "kind": "aggregation", "index": 0 }, "desc": true }]));
    }
    let result = ctx.api.post("/v1/query", &json!({ "query": q, "limit": 2000 })).await?;
    let description = if truthy(get(&metric, "description")) { format!(" — {}", s(get(&metric, "description"))) } else { String::new() };
    Ok(format!("**{name}**{description}\n\n{}", result_markdown(&result, true)))
}

async fn list_questions(ctx: &Ctx, args: &Value) -> Out {
    let search = str_of(args, "search");
    let found = ctx.api.get(&format!("/v1/search?q={}", enc(search.unwrap_or("")))).await?;
    let list = items(get(&found, "items"));
    if list.is_empty() {
        return Ok(match search.filter(|x| !x.is_empty()) {
            Some(x) => format!("Rien ne correspond à « {x} »."),
            None => "Aucun élément accessible.".into(),
        });
    }
    let rows: Vec<Vec<Option<Value>>> = list
        .iter()
        .map(|i| vec![get(i, "kind").cloned(), get(i, "name").cloned(), or_empty_value(get(i, "description")), get(i, "id").cloned()])
        .collect();
    Ok(table(&["Type", "Nom", "Description", "id"], &rows, MAX_ROWS))
}

/// `{ parameters }` when given, `{}` otherwise.
fn run_body(args: &Value) -> Value {
    match get(args, "parameters") {
        Some(p) => json!({ "parameters": p }),
        None => json!({}),
    }
}

async fn run_question(ctx: &Ctx, args: &Value) -> Out {
    let id = enc(&s(get(args, "question_id")));
    let (path, run, body) = (format!("/v1/questions/{id}"), format!("/v1/questions/{id}/run"), run_body(args));
    let (q, result) = tokio::try_join!(ctx.api.get(&path), ctx.api.post(&run, &body))?;
    let description = if truthy(get(&q, "description")) { format!(" — {}", s(get(&q, "description"))) } else { String::new() };
    Ok(format!("**{}**{description}\n\n{}", s(get(&q, "name")), result_markdown(&result, false)))
}

async fn run_sql(ctx: &Ctx, args: &Value) -> Out {
    let sql = s(get(args, "sql"));
    // Trino refuses writes through the access control anyway; refusing here first gives a
    // clearer message and keeps a read-only tool honest about what it runs.
    if !starts_with_keyword(strip_leading_comments(&sql), &["select", "with", "show", "describe", "explain", "values", "table"]) {
        return input("run_sql est en lecture seule : SELECT, WITH, SHOW, DESCRIBE, EXPLAIN, VALUES ou TABLE uniquement.");
    }
    let limit = get(args, "limit").filter(|v| !v.is_null()).cloned().unwrap_or(json!(200));
    let result = ctx.api.post("/v1/query", &json!({ "query": { "kind": "sql", "sql": sql }, "limit": limit })).await?;
    Ok(result_markdown(&result, false))
}

/// `a.y - b.y || a.x - b.x`, numbers read as JavaScript reads them.
fn num(v: Option<&Value>) -> f64 {
    match v {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Value::Null) => 0.0,
        Some(Value::Bool(b)) => f64::from(u8::from(*b)),
        Some(Value::String(x)) => eodia_base::jsnum::js_number(x).unwrap_or(f64::NAN),
        _ => f64::NAN,
    }
}

async fn get_dashboard(ctx: &Ctx, args: &Value) -> Out {
    let d = ctx.api.get(&format!("/v1/dashboards/{}", enc(&s(get(args, "dashboard_id"))))).await?;
    let cards = items(get(&d, "cards"));
    let mut ids: Vec<String> = Vec::new();
    for c in cards {
        if truthy(get(c, "question")) {
            let id = s(get(c, "question"));
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
    }
    let fetched = futures_util::future::join_all(ids.iter().map(|id| async move {
        // A card on a question the reader cannot open stays listed, without its name.
        ctx.api.get(&format!("/v1/questions/{}", enc(id))).await.ok().map(|q| (id.clone(), q))
    }))
    .await;
    let names: HashMap<String, Value> = fetched.into_iter().flatten().collect();
    let mut parts = vec![format!("# {}", s(get(&d, "name")))];
    if truthy(get(&d, "description")) {
        parts.push(s(get(&d, "description")));
    }
    let params = items(get(&d, "parameters"));
    if !params.is_empty() {
        let rows: Vec<Vec<Option<Value>>> = params
            .iter()
            .map(|p| vec![get(p, "id").cloned(), get(p, "label").cloned(), get(p, "type").cloned(), or_empty_value(get(p, "default"))])
            .collect();
        parts.push(format!("## Filtres\n{}", table(&["id", "Libellé", "Type", "Défaut"], &rows, MAX_ROWS)));
    }
    let tabs_given = len(get(&d, "tabs")) > 0;
    let fallback = vec![json!({ "id": null, "label": "Cartes" })];
    let tabs = if tabs_given { items(get(&d, "tabs")) } else { fallback.as_slice() };
    let pane_ids: std::collections::HashSet<&str> =
        cards.iter().filter_map(|c| get(c, "group").and_then(|g| get(g, "panes"))).flat_map(|p| items(Some(p)).iter()).filter_map(|p| get(p, "id").and_then(Value::as_str)).collect();
    for tab in tabs {
        let on_tab: Vec<&Value> = cards
            .iter()
            .filter(|c| if tabs_given { strict_eq(get(c, "tab"), get(tab, "id")) } else { !get(c, "tab").and_then(Value::as_str).is_some_and(|t| pane_ids.contains(t)) })
            .collect();
        // A group's cards follow it, named after their pane.
        let mut placed: Vec<(&Value, String)> = vec![];
        fn lay<'a>(list: Vec<&'a Value>, all: &'a [Value], prefix: &str, out: &mut Vec<(&'a Value, String)>, depth: usize) {
            let mut list = list;
            list.sort_by(|a, b| {
                let dy = num(get(a, "y")) - num(get(b, "y"));
                let r = if dy != 0.0 && !dy.is_nan() { dy } else { num(get(a, "x")) - num(get(b, "x")) };
                r.partial_cmp(&0.0).unwrap_or(std::cmp::Ordering::Equal)
            });
            for c in list {
                out.push((c, prefix.to_string()));
                if depth >= 4 {
                    continue;
                }
                for pane in items(get(c, "group").and_then(|g| get(g, "panes"))) {
                    let inside: Vec<&Value> = all.iter().filter(|x| strict_eq(get(x, "tab"), get(pane, "id"))).collect();
                    lay(inside, all, &format!("{prefix}{} › ", s(get(pane, "label"))), out, depth + 1);
                }
            }
        }
        lay(on_tab, cards, "", &mut placed, 0);
        let rows: Vec<Vec<Option<Value>>> = placed
            .iter()
            .map(|(c, prefix)| {
                let c = *c;
                let q = if truthy(get(c, "question")) { names.get(&s(get(c, "question"))) } else { None };
                let kind = get(c, "kind");
                let title = if truthy(get(c, "title")) {
                    get(c, "title").cloned()
                } else if let Some(n) = q.and_then(|q| get(q, "name")).filter(|n| truthy(Some(n))) {
                    Some(n.clone())
                } else if matches!(kind.and_then(Value::as_str), Some("heading" | "text")) {
                    Some(json!(slice16(&or_empty(get(c, "text")), 80)))
                } else {
                    kind.cloned()
                };
                let what = if kind.and_then(Value::as_str) == Some("question") {
                    Some(json!(match q {
                        Some(q) => format!("{}, {}", s(get(q, "type")), s(get(q, "visualization").and_then(|v| get(v, "type")))),
                        None if truthy(get(c, "question")) => "question inaccessible".into(),
                        None => "requête intégrée".into(),
                    }))
                } else {
                    kind.cloned()
                };
                vec![title.map(|t| if prefix.is_empty() { t } else { json!(format!("{prefix}{}", s(Some(&t)))) }), what, or_empty_value(get(c, "question"))]
            })
            .collect();
        let body = if rows.is_empty() { "_Aucune carte._".to_string() } else { table(&["Carte", "Nature", "Question"], &rows, MAX_ROWS) };
        parts.push(format!("## {}\n{body}", s(get(tab, "label"))));
    }
    Ok(parts.join("\n\n"))
}

/// `show_chart`: the text of `guarded`, then the chart for the view and as an image.
async fn show_chart(ctx: &Ctx, args: &Value) -> Value {
    let mut structured: Option<Value> = None;
    let out = guarded(chart_data(ctx, args, &mut structured).await);
    let Some(structured) = structured.filter(|_| out.get("isError").is_none()) else { return out };
    // For clients without MCP Apps (Open WebUI…): the chart as an image too, beside its text.
    let mut content = Vec::new();
    if let Some(png) = chart_png(&structured).await {
        content.push(json!({ "type": "image", "data": base64::engine::general_purpose::STANDARD.encode(png), "mimeType": "image/png" }));
    }
    content.extend(out["content"].as_array().cloned().unwrap_or_default());
    json!({ "content": content, "structuredContent": structured })
}

async fn chart_data(ctx: &Ctx, args: &Value, structured: &mut Option<Value>) -> Out {
    let question_id = str_of(args, "question_id").filter(|x| !x.is_empty());
    let sql = str_of(args, "sql").filter(|x| !x.is_empty());
    if question_id.is_none() && sql.is_none() {
        return input("Donnez question_id ou sql.");
    }
    let result: Value;
    let name: String;
    let mut subtitle: Option<Value> = None;
    let mut viz: Option<Map<String, Value>> = None;
    let mut url: Option<String> = None;
    let web = &ctx.web;
    if let Some(question_id) = question_id {
        let id = enc(question_id);
        let (path, run, body) = (format!("/v1/questions/{id}"), format!("/v1/questions/{id}/run"), run_body(args));
        let (q, r) = tokio::try_join!(ctx.api.get(&path), ctx.api.post(&run, &body))?;
        result = r;
        name = s(get(&q, "name"));
        subtitle = get(&q, "description").filter(|d| !d.is_null()).cloned();
        let visualization = get(&q, "visualization");
        let mut v = Map::new();
        v.insert("type".into(), visualization.and_then(|v| get(v, "type")).cloned().unwrap_or(Value::Null));
        if let Some(settings) = visualization.and_then(|v| get(v, "settings")).filter(|x| truthy(Some(x))) {
            v.insert("settings".into(), settings.clone());
        }
        viz = Some(v);
        if !web.is_empty() {
            url = Some(format!("{web}/question/{}", s(get(&q, "id"))));
        }
    } else {
        let sql = sql.unwrap_or_default();
        if !starts_with_keyword(strip_leading_comments(sql), &["select", "with", "values", "table"]) {
            return input("show_chart lit des données : SELECT, WITH, VALUES ou TABLE uniquement.");
        }
        result = ctx.api.post("/v1/query", &json!({ "query": { "kind": "sql", "sql": sql }, "limit": CHART_ROWS })).await?;
        name = "Requête SQL".into();
        if !web.is_empty() {
            url = Some(format!("{web}/question/new?sql={}", enc(sql)));
        }
    }
    if let Some(visualization) = get(args, "visualization") {
        let mut v = Map::new();
        v.insert("type".into(), visualization.clone());
        if let Some(previous) = &viz {
            if strict_eq(previous.get("type"), Some(visualization)) && truthy(previous.get("settings")) {
                v.insert("settings".into(), previous["settings"].clone());
            }
        }
        viz = Some(v);
    }
    if let Some(stack) = get(args, "stack") {
        let ty = nullish(viz.as_ref().and_then(|v| v.get("type")), Some(&json!("bar"))).cloned().unwrap_or(Value::Null);
        let mut settings = match viz.as_ref().and_then(|v| v.get("settings")) {
            Some(Value::Object(o)) => o.clone(),
            _ => Map::new(),
        };
        settings.insert("stack".into(), stack.clone());
        let mut v = Map::new();
        v.insert("type".into(), ty);
        v.insert("settings".into(), Value::Object(settings));
        viz = Some(v);
    }
    let all = items(get(&result, "rows"));
    let rows: Vec<Value> = all.iter().take(CHART_ROWS).cloned().collect();
    let title = get(args, "title").cloned().unwrap_or_else(|| json!(name));
    let mut out = Map::new();
    out.insert("title".into(), title.clone());
    if let Some(sub) = subtitle.filter(|x| truthy(Some(x))) {
        out.insert("subtitle".into(), sub);
    }
    if let Some(u) = &url {
        out.insert("url".into(), json!(u));
    }
    if let Some(v) = &viz {
        out.insert("visualization".into(), Value::Object(v.clone()));
    }
    let mut r = Map::new();
    if let Some(columns) = get(&result, "columns") {
        r.insert("columns".into(), columns.clone());
    }
    r.insert("rows".into(), Value::Array(rows.clone()));
    if truthy(get(&result, "looks")) {
        r.insert("looks".into(), result["looks"].clone());
    }
    r.insert("truncated".into(), json!(truthy(get(&result, "truncated")) || all.len() > rows.len()));
    out.insert("result".into(), Value::Object(r));
    *structured = Some(Value::Object(out));
    let shape = viz.as_ref().map(|v| format!(" ({})", s(v.get("type")))).unwrap_or_default();
    Ok(format!("**{}**{shape} — graphique affiché à la personne.\n\n{}", sv(&title), result_markdown(&result, false)))
}

/// `sql.trim().replace(/;+\s*$/, '')`.
fn without_final_semicolons(sql: &str) -> String {
    let t = trim(sql);
    for (i, c) in t.char_indices() {
        if c == ';' && t[i..].trim_start_matches(';').chars().all(crate::js::is_js_space) {
            return t[..i].to_string();
        }
    }
    t.to_string()
}

async fn save_question(ctx: &Ctx, args: &Value) -> Out {
    let sql = s(get(args, "sql"));
    if !starts_with_keyword(strip_leading_comments(&sql), &["select", "with", "values", "table"]) {
        return input("save_question enregistre une lecture : SELECT, WITH, VALUES ou TABLE uniquement.");
    }
    let body = without_final_semicolons(&sql);
    // Run once first: a question that fails is not saved.
    let check = ctx.api.post("/v1/query", &json!({ "query": { "kind": "sql", "sql": body }, "limit": 1 })).await?;
    let folder_id = get(args, "folder_id");
    let folder = match folder_id {
        Some(f) => Some(f.clone()),
        None => ctx.api.get("/v1/me").await?.get("personal_folder").cloned(),
    };
    let visualization = str_of(args, "visualization").unwrap_or("table");
    let mut q = Map::new();
    q.insert("name".into(), get(args, "name").cloned().unwrap_or(Value::Null));
    if truthy(get(args, "description")) {
        q.insert("description".into(), args["description"].clone());
    }
    if let Some(f) = folder {
        q.insert("folder".into(), f);
    }
    q.insert("query".into(), json!({ "kind": "sql", "sql": body }));
    q.insert("visualization".into(), json!({ "type": visualization }));
    let saved = ctx.api.post("/v1/questions", &Value::Object(q)).await?;
    let place = if truthy(folder_id) { "" } else { " dans le dossier personnel" };
    let web = &ctx.web;
    Ok([
        format!(
            "Question **{}** enregistrée{place} ({visualization}, {} colonne(s)).",
            s(get(&saved, "name")),
            len(get(&check, "columns"))
        ),
        if web.is_empty() { format!("Identifiant : {}", s(get(&saved, "id"))) } else { format!("Ouvrir : {web}/question/{}", s(get(&saved, "id"))) },
    ]
    .join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_listed_tool_has_its_schema() {
        let listed = listed().as_array().unwrap();
        assert_eq!(listed.len(), 12);
        for t in listed {
            assert!(schemas().contains_key(t["name"].as_str().unwrap()), "{}", t["name"]);
        }
        // The enums announced are the ones checked.
        let chart = listed.iter().find(|t| t["name"] == "show_chart").unwrap();
        assert_eq!(chart["inputSchema"]["properties"]["visualization"]["enum"], json!(chart_types()));
        let metric = listed.iter().find(|t| t["name"] == "query_metric").unwrap();
        assert_eq!(metric["inputSchema"]["properties"]["filters"]["items"]["properties"]["op"]["enum"], json!(filter_ops()));
    }

    #[tokio::test]
    async fn validation_messages_as_the_sdk() {
        let ctx = Ctx { api: Api::new(crate::api::Backend::http("http://127.0.0.1:9"), "x"), web: String::new() };
        let r = call(&ctx, "run_sql", Some(&json!({ "sql": "", "limit": -1.5 }))).await;
        assert_eq!(
            r["content"][0]["text"],
            "MCP error -32602: Input validation error: Invalid arguments for tool run_sql: Too small: expected string to have >=1 characters at sql\nInvalid input: expected int, received number at limit"
        );
        let r = call(&ctx, "show_chart", Some(&json!({ "parameters": { "a": 1, "b": ["x", 2] } }))).await;
        assert_eq!(
            r["content"][0]["text"],
            "MCP error -32602: Input validation error: Invalid arguments for tool show_chart: Invalid input at parameters.a\nInvalid input at parameters.b"
        );
        assert_eq!(call(&ctx, "nope", None).await, failure("MCP error -32602: Tool nope not found"));
        assert_eq!(call(&ctx, "toString", None).await, failure("MCP error -32602: Tool toString disabled"));
        let r = call(&ctx, "run_sql", Some(&json!({ "sql": "  -- x\ndelete from t" }))).await;
        assert_eq!(r["content"][0]["text"], "run_sql est en lecture seule : SELECT, WITH, SHOW, DESCRIBE, EXPLAIN, VALUES ou TABLE uniquement.");
        let r = call(&ctx, "whoami", None).await;
        assert_eq!(r["content"][0]["text"], "Erreur UNREACHABLE : API eodia insights injoignable (http://127.0.0.1:9) : fetch failed");
    }

    #[test]
    fn semicolons_and_paths() {
        assert_eq!(without_final_semicolons(" select 1 ;; \n"), "select 1 ");
        assert_eq!(without_final_semicolons("a;; ;"), "a;; ");
        assert_eq!(dot_path(&[json!("filters"), json!(0), json!("op")]), "filters[0].op");
    }
}
