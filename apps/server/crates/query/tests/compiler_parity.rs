//! Parité du compilateur avec `@eodia/compiler` : `compiler_cases.json` (rempli par
//! `tools/compiler-cases.mts`, voir ce fichier) donne, pour des milliers de requêtes écrites à la
//! main et pour chaque question et carte du catalogue, ce que Node compile. Rust doit écrire
//! exactement le même SQL, les mêmes colonnes, ou la même erreur.

use std::collections::HashMap;

use eodia_contracts::types::{BuilderQuery, CardMapping, Constraint, DashboardParameter, SqlVariable};
use eodia_query::compiler::analytics::{apply_constraints, card_constraints, params_of};
use eodia_query::compiler::{
    compile_builder, expand_snippets, render_sql, ColumnInfo, CompileContext, CompiledSource, Error, MetricInfo, TableInfo,
};
use eodia_query::run::{clean_statement, native_sql};
use serde_json::{json, Map, Value};

fn text(v: &Value) -> Option<String> {
    v.as_str().map(str::to_string)
}

fn column(c: &Value) -> ColumnInfo {
    ColumnInfo {
        name: text(&c["name"]).unwrap(),
        data_type: text(&c["type"]).unwrap(),
        label: text(&c["label"]),
        id: text(&c["id"]),
        semantic: text(&c["semantic"]),
        format: c["format"].as_object().cloned(),
        fingerprint: c.get("fingerprint").filter(|f| !f.is_null()).cloned(),
    }
}

fn columns(v: &Value) -> Vec<ColumnInfo> {
    v.as_array().map(|a| a.iter().map(column).collect()).unwrap_or_default()
}

fn context(v: &Value) -> CompileContext {
    let tables = v["tables"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| {
            let info = TableInfo {
                id: text(&t["id"]).unwrap(),
                catalog: text(&t["catalog"]).unwrap(),
                schema: text(&t["schema"]).unwrap(),
                name: text(&t["name"]).unwrap(),
                label: text(&t["label"]),
                columns: columns(&t["columns"]),
            };
            (info.id.clone(), info)
        })
        .collect();
    let questions = v["questions"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(id, q)| {
            let source = CompiledSource { sql: text(&q["sql"]).unwrap(), label: text(&q["label"]), columns: columns(&q["columns"]) };
            (id.clone(), source)
        })
        .collect();
    let metrics = v["metrics"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            let info = MetricInfo {
                id: text(&m["id"]).unwrap(),
                name: text(&m["name"]).unwrap(),
                source: serde_json::from_value(m["source"].clone()).unwrap(),
                aggregation: serde_json::from_value(m["aggregation"].clone()).unwrap(),
                filters: serde_json::from_value(m["filters"].clone()).unwrap(),
            };
            (info.id.clone(), info)
        })
        .collect();
    CompileContext {
        tables,
        questions,
        metrics,
        today: text(&v["today"]).unwrap(),
        week_start: v["weekStart"].as_u64().unwrap_or(1) as u8,
        allow_sql: v["allowSql"].as_bool().unwrap(),
    }
}

fn outcome(result: Result<Value, Error>) -> Value {
    match result {
        Ok(v) => json!({ "ok": v }),
        Err(Error::Compile(m)) => json!({ "error": m }),
        Err(Error::Range) => json!({ "throws": "RangeError" }),
        Err(Error::Type) => json!({ "throws": "TypeError" }),
    }
}

fn constraints_of(case: &Value) -> Result<Vec<Constraint>, String> {
    match case.get("constraints") {
        None => Ok(vec![]),
        Some(v) => serde_json::from_value(v.clone()).map_err(|e| format!("contraintes illisibles : {e}")),
    }
}

/// When the case is a dashboard card, the constraints Rust derives from it must be Node's.
fn check_card(case: &Value, constraints: &[Constraint]) -> Result<(), String> {
    let Some(card) = case.get("card") else { return Ok(()) };
    let mappings: Vec<CardMapping> = serde_json::from_value(card["mappings"].clone()).map_err(|e| e.to_string())?;
    let parameters: Vec<DashboardParameter> = serde_json::from_value(card["parameters"].clone()).map_err(|e| e.to_string())?;
    let derived = card_constraints(&mappings, &parameters, &params_of(Some(&card["values"]))).map_err(|_| "TypeError".to_string())?;
    let (a, b) = (serde_json::to_value(&derived).unwrap(), serde_json::to_value(constraints).unwrap());
    if a == b {
        Ok(())
    } else {
        Err(format!("contraintes de carte : Rust {a} ≠ Node {b}"))
    }
}

fn builder(case: &Value, ctx: &CompileContext) -> Result<Value, String> {
    let query: BuilderQuery = serde_json::from_value(case["query"].clone()).map_err(|e| format!("requête illisible : {e}"))?;
    let constraints = constraints_of(case)?;
    check_card(case, &constraints)?;
    let query = if constraints.is_empty() { query } else { apply_constraints(&query, &constraints) };
    Ok(outcome(compile_builder(&query, ctx).map(|c| json!({ "sql": c.sql, "columns": c.columns }))))
}

fn sql(case: &Value) -> Result<Value, String> {
    let variables: Vec<SqlVariable> =
        serde_json::from_value(case["variables"].clone()).map_err(|e| format!("variables illisibles : {e}"))?;
    let constraints = constraints_of(case)?;
    check_card(case, &constraints)?;
    let snippets: Map<String, Value> = case.get("snippets").and_then(Value::as_object).cloned().unwrap_or_default();
    let values = params_of(Some(&case["values"]));
    let today = text(&case["today"]).unwrap();
    let rendered = expand_snippets(case["sql"].as_str().unwrap(), |n| snippets.get(n).and_then(text))
        .and_then(|s| render_sql(&s, &variables, &values, &today, 1, &constraints))
        .map(|s| clean_statement(&s))
        .map(|s| match case.get("native").and_then(Value::as_str) {
            Some(catalog) => native_sql(catalog, &s),
            None => s,
        });
    Ok(outcome(rendered.map(|s| json!({ "sql": s }))))
}

#[test]
fn compiles_like_node() {
    let file: Value = serde_json::from_str(include_str!("compiler_cases.json")).unwrap();
    let contexts: Vec<CompileContext> = file["contexts"].as_array().unwrap().iter().map(context).collect();
    let cases = file["cases"].as_array().unwrap();
    let mut failures = vec![];
    let mut catalog = (0, 0);
    let mut kinds: HashMap<&str, usize> = HashMap::new();
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let got = match case["kind"].as_str().unwrap() {
            "builder" => builder(case, &contexts[case["ctx"].as_u64().unwrap() as usize]),
            _ => sql(case),
        };
        let pass = matches!(&got, Ok(v) if *v == case["expected"]);
        if name.starts_with("catalog ") {
            catalog.1 += 1;
            if pass {
                catalog.0 += 1;
            }
        }
        *kinds.entry(case["expected"].as_object().unwrap().keys().next().unwrap()).or_default() += 1;
        if !pass {
            failures.push(format!(
                "{name}\n  Node : {}\n  Rust : {}",
                case["expected"],
                match got {
                    Ok(v) => v.to_string(),
                    Err(e) => e,
                }
            ));
        }
    }
    println!(
        "{}/{} cas identiques ; catalogue {}/{} ; {kinds:?}",
        cases.len() - failures.len(),
        cases.len(),
        catalog.0,
        catalog.1
    );
    assert!(failures.is_empty(), "{} différences :\n{}", failures.len(), failures.iter().take(40).cloned().collect::<Vec<_>>().join("\n"));
}
