//! « Pourquoi ça bouge ? » (`packages/core/src/query/explain.ts`) — what explains the change of a
//! figure between two periods. For each column of categories of the query's table, the measure is
//! read per value over both periods; the columns whose values explain most come first, the AI —
//! when there is one — writes the conclusion. Every query runs in Trino under the person's identity.

use std::collections::HashSet;

use eodia_base::error::{internal, invalid};
use eodia_base::jsnum::{js_json_number, js_number};
use eodia_base::rows::kind_of_trino_type;
use eodia_base::{Actor, AppError, Shared};
use eodia_contracts::types::{BuilderQuery, QuestionQuery};
use eodia_query::compiler::analytics::{apply_constraints, constraints_of};
use eodia_query::compiler::dates::resolve_date_expression;
use eodia_query::engine::{self, Failure, RunInput};
use serde_json::{json, Map, Value};

use crate::copilot::{js_str, truthy};
use crate::intl::{fr_number, fr_percent};
use crate::providers::{provider_for, utf16_prefix};
use crate::summary::ask;

const CATEGORY_SEMANTICS: &[&str] = &["category", "status", "country", "region", "city"];
const MAX_DIMENSIONS: usize = 6;
const SHOWN: usize = 5;

const SYSTEM: &str = "Tu expliques à un lecteur de tableau de bord pourquoi un chiffre a bougé entre deux périodes, à partir d'une décomposition déjà calculée (par colonne, la variation de chaque valeur et sa part de l'écart total).
Règles : deux phrases au plus, concrètes ; cite le ou les deux facteurs principaux avec leurs chiffres arrondis (12,4 k, 18 %) ; ne cite que des chiffres fournis ; si rien ne se détache, dis que la variation est diffuse. Pas de préambule, pas de titre, pas de liste.";

/// `num`: a cell as a number, 0 when it is none.
fn num(v: Option<&Value>) -> f64 {
    let n = match v {
        None | Some(Value::Null) => 0.0,
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(Value::String(s)) if s.is_empty() => 0.0,
        Some(Value::String(s)) => js_number(s).unwrap_or(f64::NAN),
        Some(Value::Bool(b)) => f64::from(u8::from(*b)),
        Some(_) => f64::NAN,
    };
    if n.is_nan() {
        0.0
    } else {
        n
    }
}

fn day(v: Option<&Value>) -> String {
    let s = match v {
        None | Some(Value::Null) => String::new(),
        v => js_str(v),
    };
    utf16_prefix(&s, 10)
}

fn fmt(n: f64) -> String {
    fr_number(n, if n.abs() >= 100.0 { 0 } else { 2 })
}

fn pct(n: f64) -> String {
    fr_percent(n, 1)
}

struct Contributor {
    value: String,
    previous: f64,
    current: f64,
    change: f64,
    share: f64,
}

struct Dimension {
    name: String,
    label: String,
    score: f64,
    contributors: Vec<Contributor>,
    others: usize,
}

/// `explainChange`; `input` is the validated body.
pub async fn explain_change(st: &Shared, actor: &Actor, input: &Value, locale: &str) -> Result<Value, AppError> {
    let query = serde_json::from_value::<BuilderQuery>(input["query"].clone()).map_err(internal)?;
    // `z.array(z.record(z.string(), z.unknown()))`: read as the engine reads a run's (`applyConstraints`).
    let raw = input.get("constraints").and_then(Value::as_array).cloned().unwrap_or_default();
    let base = if raw.is_empty() {
        query
    } else {
        let constraints = constraints_of(&raw, true).map_err(|_| internal("TypeError"))?;
        apply_constraints(&query, &constraints)
    };
    let Value::Object(base) = serde_json::to_value(&base).map_err(internal)? else { return Err(internal("query")) };
    let Some(measure) = base.get("aggregations").and_then(Value::as_array).and_then(|a| a.first()).cloned() else {
        return Err(invalid("Cette carte ne calcule rien à expliquer : il lui faut une mesure (somme, nombre…).", None));
    };
    let today = engine::today();
    let p = resolve_date_expression(js_str(input.get("previous")).as_str(), &today, 1);
    let c = resolve_date_expression(js_str(input.get("current")).as_str(), &today, 1);
    let (Some((ps, pe)), Some((cs, ce))) = (
        p.and_then(|p| Some((p.start.filter(|s| !s.is_empty())?, p.end.filter(|s| !s.is_empty())?))),
        c.and_then(|c| Some((c.start.filter(|s| !s.is_empty())?, c.end.filter(|s| !s.is_empty())?))),
    ) else {
        return Err(invalid("Ces périodes ne se lisent pas.", None));
    };
    let time = &input["time"];
    let mut time_ref = Map::new();
    time_ref.insert("field".into(), time["field"].clone());
    if truthy(time.get("join")) {
        time_ref.insert("join".into(), time["join"].clone());
    }
    let span = json!({ "column": time_ref, "op": "date", "values": [format!("{ps}~{ce}")] });
    let in_prev = |d: &str| d >= ps.as_str() && d <= pe.as_str();
    let in_cur = |d: &str| d >= cs.as_str() && d <= ce.as_str();
    let shape = |extra: Vec<Value>| -> Option<QuestionQuery> {
        let mut q = base.clone();
        for k in ["sort", "limit", "fields"] {
            q.remove(k);
        }
        let mut filters = base.get("filters").and_then(Value::as_array).cloned().unwrap_or_default();
        filters.push(span.clone());
        q.insert("filters".into(), Value::Array(filters));
        q.insert("aggregations".into(), json!([measure]));
        let mut by = time_ref.clone();
        by.insert("unit".into(), time["unit"].clone());
        let mut breakouts = vec![Value::Object(by)];
        breakouts.extend(extra);
        q.insert("breakouts".into(), Value::Array(breakouts));
        q.insert("limit".into(), json!(5000));
        serde_json::from_value::<BuilderQuery>(Value::Object(q)).ok().map(QuestionQuery::Builder)
    };
    let run = |query: QuestionQuery| async move { engine::run_query(st, actor, &RunInput::new(query, "editor", true)).await };

    // The figure itself, over both periods.
    let total_query = shape(vec![]).ok_or_else(|| internal("query"))?;
    let total = run(total_query).await.map_err(|Failure::App(e)| e)?;
    let (mut before, mut after) = (0.0, 0.0);
    for r in total.get("rows").and_then(Value::as_array).into_iter().flatten() {
        let d = day(r.get(0));
        if in_prev(&d) {
            before += num(r.get(1));
        } else if in_cur(&d) {
            after += num(r.get(1));
        }
    }
    let change = after - before;
    let measure_column = total.get("columns").and_then(|c| c.get(1)).cloned().unwrap_or(Value::Null);

    // The columns that may explain it: the categories of its table, not those it is already cut to one value of.
    let pinned: HashSet<String> = base
        .get("filters")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|f| {
            f.get("column").is_some()
                && f.get("op").and_then(Value::as_str) == Some("is")
                && f.get("values").and_then(Value::as_array).is_some_and(|v| v.len() == 1)
                && !truthy(f.pointer("/column/join"))
        })
        .map(|f| js_str(f.pointer("/column/field")))
        .collect();
    let mut dims: Vec<Value> = vec![];
    if base.get("source").and_then(|s| s.get("kind")).and_then(Value::as_str) == Some("table") {
        let table = eodia_sources::metadata::get_table(st, actor, &js_str(base.get("source").and_then(|s| s.get("id"))), false).await?;
        for c in table.get("columns").and_then(Value::as_array).into_iter().flatten() {
            if dims.len() >= MAX_DIMENSIONS {
                break;
            }
            let name = js_str(c.get("name"));
            if c.get("visibility").and_then(Value::as_str) != Some("normal")
                || truthy(c.get("pk"))
                || truthy(c.get("fk"))
                || pinned.contains(&name)
                || Some(name.as_str()) == time["field"].as_str()
            {
                continue;
            }
            if kind_of_trino_type(&js_str(c.get("type"))) != "text" {
                continue;
            }
            let semantic = c.get("semantic").and_then(Value::as_str).unwrap_or("");
            if !truthy(c.get("has_values")) && !CATEGORY_SEMANTICS.contains(&semantic) {
                continue;
            }
            dims.push(c.clone());
        }
    }

    let runs = futures_util::future::join_all(dims.iter().map(|c| {
        let q = shape(vec![json!({ "field": c.get("name") })]);
        async move {
            match q {
                Some(q) => run(q).await,
                None => Err(Failure::App(internal("query"))),
            }
        }
    }))
    .await;
    let mut dimensions: Vec<Dimension> = vec![];
    for (c, r) in dims.iter().zip(runs) {
        let r = match r {
            Ok(r) => r,
            Err(Failure::App(_)) => continue,
        };
        let mut by: Vec<(String, f64, f64)> = vec![];
        for row in r.get("rows").and_then(Value::as_array).into_iter().flatten() {
            let d = day(row.get(0));
            let key = match row.get(1) {
                None | Some(Value::Null) => String::new(),
                v => js_str(v),
            };
            let i = match by.iter().position(|e| e.0 == key) {
                Some(i) => i,
                None => {
                    by.push((key, 0.0, 0.0));
                    by.len() - 1
                }
            };
            if in_prev(&d) {
                by[i].1 += num(row.get(2));
            } else if in_cur(&d) {
                by[i].2 += num(row.get(2));
            }
        }
        let mut contributors: Vec<Contributor> = by
            .into_iter()
            .map(|(value, prev, cur)| Contributor {
                value,
                previous: prev,
                current: cur,
                change: cur - prev,
                share: if change != 0.0 { (cur - prev) / change } else { 0.0 },
            })
            .collect();
        contributors.sort_by(|a, b| b.change.abs().partial_cmp(&a.change.abs()).unwrap_or(std::cmp::Ordering::Equal));
        // How well the column explains: the share of the change its first value carries, in its direction.
        let score = if change != 0.0 { contributors.first().map(|x| x.share).unwrap_or(0.0).max(0.0) } else { 0.0 };
        let others = contributors.len().saturating_sub(SHOWN);
        contributors.truncate(SHOWN);
        let name = js_str(c.get("name"));
        let label = if truthy(c.get("label")) { js_str(c.get("label")) } else { name.clone() };
        dimensions.push(Dimension { name, label, score, contributors, others });
    }
    dimensions.retain(|d| d.contributors.len() > 1);
    dimensions.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));

    let ratio = if before != 0.0 { Some(change / before.abs()) } else { None };
    let labels = input["labels"].clone();
    let measure_label = if truthy(measure_column.get("label")) { js_str(measure_column.get("label")) } else { js_str(measure_column.get("name")) };
    let label_prev = js_str(labels.get("previous"));
    let label_cur = js_str(labels.get("current"));

    let written = match provider_for(&st.cfg.ai) {
        None => None,
        Some(provider) => {
            let mut lines = vec![
                format!("Mesure : {measure_label}"),
                format!(
                    "{label_prev} : {} ; {label_cur} : {} ; écart : {}{}",
                    fmt(before),
                    fmt(after),
                    fmt(change),
                    ratio.map(|r| format!(" ({})", pct(r))).unwrap_or_default()
                ),
            ];
            for d in dimensions.iter().take(3) {
                let list = d
                    .contributors
                    .iter()
                    .map(|c| {
                        format!(
                            "« {} » {}{} ({} de l'écart)",
                            if c.value.is_empty() { "(vide)" } else { &c.value },
                            if c.change >= 0.0 { "+" } else { "" },
                            fmt(c.change),
                            pct(c.share)
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(" ; ");
                lines.push(format!("Par {} : {list}", d.label));
            }
            lines.push(crate::summary::write_in(locale).to_string());
            ask(st, actor, &provider, SYSTEM, lines.join("\n"), "explain").await.ok().filter(|t| !t.is_empty())
        }
    };
    let summary = written.clone().unwrap_or_else(|| {
        if change == 0.0 {
            return format!("{measure_label} ne bouge pas entre {label_prev} et {label_cur}.");
        }
        let way = if change < 0.0 { "baisse" } else { "hausse" };
        let head = format!(
            "{measure_label} : {way} de {}{} entre {label_prev} et {label_cur}.",
            fmt(change.abs()),
            ratio.map(|r| format!(" ({})", pct(r.abs()))).unwrap_or_default()
        );
        match dimensions.first().and_then(|d| d.contributors.first().map(|t| (d, t))) {
            None => head,
            Some((dim, top)) => format!(
                "{head} L’essentiel vient de {} « {} » ({}{}, {} de l’écart).",
                dim.label,
                if top.value.is_empty() { "(vide)" } else { &top.value },
                if top.change > 0.0 { "+" } else { "−" },
                fmt(top.change.abs()),
                pct(top.share.max(0.0))
            ),
        }
    });

    let n = js_json_number;
    let dimensions: Vec<Value> = dimensions
        .iter()
        .map(|d| {
            json!({
                "column": { "name": d.name, "label": d.label },
                "score": n(d.score),
                "contributors": d.contributors.iter().map(|c| json!({
                    "value": c.value,
                    "previous": n(c.previous),
                    "current": n(c.current),
                    "change": n(c.change),
                    "share": n(c.share),
                })).collect::<Vec<_>>(),
                "others": d.others,
            })
        })
        .collect();
    Ok(json!({
        "measure": measure_column,
        "labels": labels,
        "previous": n(before),
        "current": n(after),
        "change": n(change),
        "ratio": ratio.map(n),
        "dimensions": dimensions,
        "summary": summary,
        "ai": written.is_some(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cells_read_as_javascript_numbers() {
        assert_eq!(num(Some(&json!("12.5"))), 12.5);
        assert_eq!(num(Some(&json!("abc"))), 0.0);
        assert_eq!(num(Some(&json!(""))), 0.0);
        assert_eq!(num(None), 0.0);
        assert_eq!(day(Some(&json!("2026-05-01T00:00:00Z"))), "2026-05-01");
    }
}
