//! Les chiffres clés que l'accueil trouve seul (`packages/core/src/query/insights.ts`) : dans les
//! tables que la personne peut interroger, ce qui mérite d'être suivi — un montant sommé, des
//! lignes comptées, une note moyenne — mois par mois sur les douze derniers mois complets. Chacun
//! est une requête du builder ordinaire, exécutée par [`run_query`] sous l'identité de la
//! personne : Trino applique ses droits, le cache sert la visite suivante.

use crate::engine::{run_query, RunInput};
use eodia_base::jsnum::{js_json_number, js_number};
use eodia_base::{Actor, AppError, Shared};
use eodia_contracts::types::QuestionQuery;
use eodia_sources::metadata::{list_tables, ListTables};
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::sync::LazyLock;

const MONTHS: usize = 12;
/// Queries run at most for one home page.
const TRIED: usize = 8;
const KEPT: usize = 6;

static TEMPORAL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(date|timestamp)").unwrap());
static NUMERIC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(tinyint|smallint|integer|int|bigint|real|double|decimal)").unwrap());
/// The dates a table's life is read by, the most telling first.
const DATE_RANK: [Option<&str>; 3] = [Some("created_at"), Some("event_at"), None];
/// What adds up month after month…
const SUMMED: [&str; 2] = ["amount", "quantity"];
/// …and what only means something on average: a score first, then a price, a cost or a duration.
const AVERAGED: [&str; 6] = ["rating", "score", "percentage", "price", "cost", "duration"];

struct Candidate<'a> {
    table: &'a Value,
    date: &'a Value,
    func: &'static str,
    column: Option<&'a Value>,
    score: f64,
}

fn s<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str)
}

fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|n| n != 0.0 && !n.is_nan()),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

fn shown(c: &Value) -> bool {
    s(c, "visibility") == Some("normal") && s(c, "status") == Some("active")
}

fn columns(t: &Value) -> &[Value] {
    t.get("columns").and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

fn rank<T: PartialEq>(list: &[T], v: &T) -> usize {
    list.iter().position(|x| x == v).unwrap_or(usize::MAX)
}

fn date_of(t: &Value) -> Option<&Value> {
    fn semantic(c: &Value) -> Option<&str> {
        s(c, "semantic")
    }
    let mut dates: Vec<&Value> =
        columns(t).iter().filter(|c| shown(c) && TEMPORAL.is_match(s(c, "type").unwrap_or("")) && DATE_RANK.contains(&semantic(c))).collect();
    dates.sort_by_key(|c| rank(&DATE_RANK, &semantic(c)));
    dates.first().copied()
}

/// The first of the measures whose meaning `list` holds, in its order.
fn first_of<'a>(measures: &[&'a Value], list: &[&str]) -> Option<&'a Value> {
    let mut found: Vec<&Value> = measures.iter().copied().filter(|c| s(c, "semantic").is_some_and(|m| list.contains(&m))).collect();
    found.sort_by_key(|c| rank(list, &s(c, "semantic").unwrap_or("")));
    found.first().copied()
}

fn candidates(tables: &[Value]) -> Vec<Candidate<'_>> {
    let mut out = Vec::new();
    for table in tables {
        let row_count = table.get("row_count").and_then(Value::as_f64);
        if s(table, "visibility") != Some("normal") || s(table, "status") != Some("active") || row_count == Some(0.0) {
            continue;
        }
        let Some(date) = date_of(table) else { continue };
        let size = (row_count.unwrap_or(10.0) + 1.0).log10() / 10.0;
        let measures: Vec<&Value> = columns(table)
            .iter()
            .filter(|c| {
                shown(c) && !truthy(c.get("pk")) && !truthy(c.get("fk")) && NUMERIC.is_match(s(c, "type").unwrap_or("")) && truthy(c.get("semantic"))
            })
            .collect();
        if let Some(summed) = first_of(&measures, &SUMMED) {
            let score = if s(summed, "semantic") == Some("amount") { 3.0 } else { 2.0 } + size;
            out.push(Candidate { table, date, func: "sum", column: Some(summed), score });
        }
        if let Some(averaged) = first_of(&measures, &AVERAGED) {
            let score = if rank(&AVERAGED, &s(averaged, "semantic").unwrap_or("")) < 3 { 2.0 } else { 1.2 } + size;
            out.push(Candidate { table, date, func: "avg", column: Some(averaged), score });
        }
        out.push(Candidate { table, date, func: "count", column: None, score: 1.5 + size });
    }
    out.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
    out.truncate(TRIED);
    out
}

fn query_of(c: &Candidate) -> Value {
    let date = s(c.date, "name").unwrap_or_default();
    let field = c.column.map(|col| json!({ "field": s(col, "name").unwrap_or_default() }));
    let aggregations = match (c.func, field) {
        ("avg", Some(f)) => json!([{ "fn": "avg", "column": f }, { "fn": "count" }]),
        ("count", _) | (_, None) => json!([{ "fn": "count" }]),
        (_, Some(f)) => json!([{ "fn": "sum", "column": f }]),
    };
    json!({
        "kind": "builder",
        "source": { "kind": "table", "id": c.table.get("id") },
        // The month under way is not over: it would always look like a fall.
        "filters": [{ "column": { "field": date }, "op": "date", "values": ["before:thismonth"] }],
        "aggregations": aggregations,
        "breakouts": [{ "field": date, "unit": "month" }],
        "sort": [{ "target": { "kind": "breakout", "index": 0 }, "desc": true }],
        "limit": MONTHS,
    })
}

/// `num`: a number, or a numeric text; `None` otherwise.
fn num(v: Option<&Value>) -> Option<f64> {
    let n = match v {
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::String(t)) if !t.trim().is_empty() => js_number(t),
        _ => None,
    };
    n.filter(|n| n.is_finite())
}

async fn explore(st: &Shared, actor: &Actor, c: &Candidate<'_>) -> Option<Value> {
    let query = query_of(c);
    let parsed: QuestionQuery = serde_json::from_value(query.clone()).ok()?;
    let mut input = RunInput::new(parsed, "home", true);
    input.limit = Some(MONTHS);
    let res = run_query(st, actor, &input).await.ok()?;
    let cols = res.get("columns").and_then(Value::as_array)?;
    let (period, measure) = (cols.first()?, cols.get(1)?);
    let mut rows: Vec<&Value> = res.get("rows").and_then(Value::as_array).map(|r| r.iter().collect()).unwrap_or_default();
    rows.reverse();
    let values: Vec<f64> = rows.iter().map(|r| num(r.get(1)).unwrap_or(0.0)).collect();
    if values.len() < 2 || values.iter().all(|v| *v == 0.0) {
        return None;
    }
    let points: Vec<Value> =
        rows.iter().zip(&values).map(|(r, v)| json!({ "period": r.get(0).cloned().unwrap_or(Value::Null), "value": js_json_number(*v) })).collect();
    let value = if c.func == "avg" {
        let (mut weight, mut total) = (0.0, 0.0);
        for r in &rows {
            let Some(avg) = num(r.get(1)) else { continue };
            let n = num(r.get(2)).unwrap_or(0.0);
            total += avg * n;
            weight += n;
        }
        if weight == 0.0 {
            return None;
        }
        total / weight
    } else {
        values.iter().sum()
    };
    let last = values[values.len() - 1];
    let before = values[values.len() - 2];
    let column = c.column.map_or(Value::Null, |col| json!({ "name": col.get("name"), "label": col.get("label") }));
    let id = format!("{}:{}:{}", s(c.table, "id").unwrap_or_default(), c.func, c.column.and_then(|col| s(col, "name")).unwrap_or(""));
    let mut out = Map::new();
    out.insert("id".into(), json!(id));
    out.insert("table".into(), json!({ "id": c.table.get("id"), "label": c.table.get("label"), "qualified": c.table.get("qualified") }));
    out.insert("fn".into(), json!(c.func));
    out.insert("column".into(), column);
    out.insert("value".into(), js_json_number(value));
    out.insert("delta".into(), if before == 0.0 { Value::Null } else { js_json_number((last - before) / before.abs()) });
    out.insert("points".into(), Value::Array(points));
    out.insert("value_column".into(), measure.clone());
    out.insert("period_column".into(), period.clone());
    out.insert("query".into(), query);
    out.insert("sql".into(), res.get("sql").cloned().unwrap_or(Value::Null));
    Some(Value::Object(out))
}

/// `homeInsights`: at most six figures, two per table at most — the page shows the base, not
/// one table.
pub async fn home_insights(st: &Shared, actor: &Actor) -> Result<Vec<Value>, AppError> {
    let tables = list_tables(st, actor, ListTables { datasource: None, include_removed: false, with_columns: true }).await?;
    let found = candidates(&tables);
    let found = futures_util::future::join_all(found.iter().map(|c| explore(st, actor, c))).await;
    let mut kept = Vec::new();
    let mut per_table: HashMap<String, usize> = HashMap::new();
    for f in found.into_iter().flatten() {
        let table = f["table"]["id"].as_str().unwrap_or_default().to_string();
        let n = per_table.entry(table).or_insert(0);
        if *n >= 2 {
            continue;
        }
        *n += 1;
        kept.push(f);
        if kept.len() == KEPT {
            break;
        }
    }
    Ok(kept)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn col(name: &str, ty: &str, semantic: Option<&str>) -> Value {
        json!({ "name": name, "label": name, "type": ty, "semantic": semantic, "visibility": "normal", "status": "active", "pk": false, "fk": null })
    }

    #[test]
    fn picks_amounts_then_scores_then_counts_by_the_most_telling_date() {
        let orders = json!({
            "id": "t1", "visibility": "normal", "status": "active", "row_count": 999,
            "columns": [col("updated", "timestamp(3)", Some("updated_at")), col("day", "date", None), col("created", "timestamp(3)", Some("created_at")),
                        col("rating", "integer", Some("rating")), col("total", "decimal(10,2)", Some("amount")), col("id", "bigint", None)],
        });
        let empty = json!({ "id": "t2", "visibility": "normal", "status": "active", "row_count": 0, "columns": [col("created", "date", Some("created_at"))] });
        let tables = [orders, empty];
        let found = candidates(&tables);
        let picked: Vec<(&str, Option<&str>, Option<&str>)> =
            found.iter().map(|c| (c.func, c.column.and_then(|col| s(col, "name")), s(c.date, "name"))).collect();
        assert_eq!(picked, [("sum", Some("total"), Some("created")), ("avg", Some("rating"), Some("created")), ("count", None, Some("created"))]);
        assert!((found[0].score - 3.3).abs() < 1e-9);
        let q = query_of(&found[1]);
        assert_eq!(q["aggregations"], json!([{ "fn": "avg", "column": { "field": "rating" } }, { "fn": "count" }]));
        assert!(serde_json::from_value::<QuestionQuery>(q).is_ok());
    }

    #[test]
    fn reads_numbers_as_javascript_does() {
        assert_eq!(num(Some(&json!(" 12.5 "))), Some(12.5));
        assert_eq!(num(Some(&json!(""))), None);
        assert_eq!(num(Some(&json!(3))), Some(3.0));
        assert_eq!(num(None), None);
    }
}
