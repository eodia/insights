//! Ce que le compilateur et le moteur lisent de `@eodia/contracts` (`analytics.ts`,
//! `records.ts`) : noms des colonnes d'un résultat, filtres d'un tableau de bord, comparaison de
//! périodes, cartes des règles d'affichage, enregistrements derrière un point.

use super::dates::{add_days, add_months, is_day, period_expression, resolve_date_expression, DaySpan};
use eodia_base::jsnum::js_to_string;
use eodia_contracts::types::*;
use regex::Regex;
use serde_json::{json, Map, Number, Value};
use std::collections::HashMap;
use std::sync::OnceLock;

/// The name of a column of the query in its result: `champ`, or `jointure.champ`.
pub fn column_name(join: Option<&str>, field: &str) -> String {
    match join {
        None | Some("") => field.to_string(),
        Some(j) => format!("{j}.{field}"),
    }
}

pub fn ref_name(r: &ColumnRef) -> String {
    column_name(r.join.as_deref(), &r.field)
}

fn same_column(a_join: Option<&str>, a_field: &str, b: &ColumnRef) -> bool {
    a_field == b.field && a_join.unwrap_or("") == b.join.as_deref().unwrap_or("")
}

/// The columns with labels told apart: a repeated one gets its rank, `Name (2)`.
pub fn distinct_labels(columns: Vec<ResultColumn>) -> Vec<ResultColumn> {
    let mut seen: HashMap<String, usize> = HashMap::new();
    columns
        .into_iter()
        .map(|mut c| {
            let n = seen.entry(c.label.clone()).or_insert(0);
            *n += 1;
            if *n > 1 {
                c.label = format!("{} ({n})", c.label);
            }
            c
        })
        .collect()
}

pub const COLUMNLESS_FNS: [&str; 4] = ["count", "cum_count", "metric", "custom"];

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ResultNames {
    pub breakouts: Vec<String>,
    pub aggregations: Vec<String>,
}

/// The names of a grouped result, in order; a second use of one name is suffixed `#2`.
pub fn result_names(query: &BuilderQuery) -> ResultNames {
    let mut taken: HashMap<String, usize> = HashMap::new();
    let mut unique = |name: String| {
        let n = taken.entry(name.clone()).or_insert(0);
        *n += 1;
        if *n == 1 {
            name
        } else {
            format!("{name}#{n}")
        }
    };
    let breakouts = query.breakouts.iter().flatten().map(|b| unique(column_name(b.join.as_deref(), &b.field))).collect();
    let aggregations = query
        .aggregations
        .iter()
        .flatten()
        .map(|a| match &a.column {
            Some(c) if !COLUMNLESS_FNS.contains(&a.func.as_str()) => unique(format!("{}:{}", a.func, ref_name(c))),
            _ => unique(a.func.clone()),
        })
        .collect();
    ResultNames { breakouts, aggregations }
}

// ── Parameter values ────────────────────────────────────────────────────────

/// `parameterHasValue`: whether a filter's value says anything — an empty text or list filters
/// nothing. A value that is neither a text nor a list (`5`, `true`, `{}`) makes JavaScript
/// throw (`value.some is not a function`): [`ValueError`], a 500 as in Node.
pub fn has_value(value: Option<&ParameterValue>) -> Result<bool, ValueError> {
    Ok(match value {
        None | Some(ParameterValue::Undefined) | Some(ParameterValue::Other(Value::Null)) => false,
        Some(ParameterValue::Text(s)) => !s.trim().is_empty(),
        Some(ParameterValue::Texts(v)) => v.iter().any(|s| !s.is_empty()),
        Some(ParameterValue::Numbers(v)) => v.iter().any(|n| n.is_some()),
        Some(ParameterValue::Other(Value::Array(v))) => v.iter().any(|e| !e.is_null() && e.as_str() != Some("")),
        Some(ParameterValue::Other(_)) => return Err(ValueError),
    })
}

/// [`has_value`] where the value is known to be one JavaScript reads (a text or a list).
pub fn parameter_has_value(value: Option<&ParameterValue>) -> bool {
    has_value(value).unwrap_or(false)
}

/// JavaScript threw on a filter value (`TypeError`): Node answers 500.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ValueError;

pub fn num_text(n: &Number) -> String {
    js_to_string(n.as_f64().unwrap_or(f64::NAN))
}

/// `String(v)` of any JSON value: a list joined by commas (`null` written as nothing), an
/// object `[object Object]`.
pub fn js_string(v: &Value) -> String {
    match v {
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => num_text(n),
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(|e| if e.is_null() { String::new() } else { js_string(e) }).collect::<Vec<_>>().join(","),
        Value::Object(_) => "[object Object]".into(),
    }
}

/// `String(value)`: a list joined by commas, `null` written as nothing.
pub fn param_string(value: &ParameterValue) -> String {
    match value {
        ParameterValue::Text(s) => s.clone(),
        ParameterValue::Texts(v) => v.join(","),
        ParameterValue::Numbers(v) => v.iter().map(|n| n.as_ref().map(num_text).unwrap_or_default()).collect::<Vec<_>>().join(","),
        ParameterValue::Other(v) => js_string(v),
        ParameterValue::Undefined => "undefined".into(),
    }
}

/// `String(Array.isArray(v) ? v[0] : v)`.
pub fn param_first_string(value: &ParameterValue) -> String {
    match value {
        ParameterValue::Text(s) => s.clone(),
        ParameterValue::Texts(v) => v.first().cloned().unwrap_or_else(|| "undefined".into()),
        ParameterValue::Numbers(v) => match v.first() {
            None => "undefined".into(),
            Some(None) => "null".into(),
            Some(Some(n)) => num_text(n),
        },
        ParameterValue::Other(Value::Array(v)) => v.first().map(js_string).unwrap_or_else(|| "undefined".into()),
        ParameterValue::Other(v) => js_string(v),
        ParameterValue::Undefined => "undefined".into(),
    }
}

/// `(Array.isArray(v) ? v : [v]).map(String)`.
pub fn param_strings(value: &ParameterValue) -> Vec<String> {
    match value {
        ParameterValue::Text(s) => vec![s.clone()],
        ParameterValue::Texts(v) => v.clone(),
        ParameterValue::Numbers(v) => v.iter().map(|n| n.as_ref().map(num_text).unwrap_or_else(|| "null".into())).collect(),
        ParameterValue::Other(Value::Array(v)) => v.iter().map(js_string).collect(),
        ParameterValue::Other(v) => vec![js_string(v)],
        ParameterValue::Undefined => vec!["undefined".into()],
    }
}

/// The `i`-th of `Array.isArray(v) ? v : [v]`, as JSON (`None`: `undefined`).
pub fn param_at(value: &ParameterValue, i: usize) -> Option<Value> {
    match value {
        ParameterValue::Text(s) => (i == 0).then(|| Value::String(s.clone())),
        ParameterValue::Texts(v) => v.get(i).map(|s| Value::String(s.clone())),
        ParameterValue::Numbers(v) => v.get(i).map(|n| n.clone().map(Value::Number).unwrap_or(Value::Null)),
        ParameterValue::Other(Value::Array(v)) => v.get(i).cloned(),
        ParameterValue::Other(v) => (i == 0).then(|| v.clone()),
        ParameterValue::Undefined => None,
    }
}

/// A parameter value as the JSON of a request carries it (`null`: no value).
pub fn param_of(value: &Value) -> Option<ParameterValue> {
    if value.is_null() {
        return None;
    }
    Some(serde_json::from_value(value.clone()).unwrap_or_else(|_| ParameterValue::Other(value.clone())))
}

/// A record of values as the JSON of a request carries it: `null` dropped.
pub fn params_of(values: Option<&Value>) -> HashMap<String, ParameterValue> {
    values
        .and_then(Value::as_object)
        .map(|o| o.iter().filter_map(|(k, v)| param_of(v).map(|p| (k.clone(), p))).collect())
        .unwrap_or_default()
}

/// A constraint as a request or a saved card carries it (`array(any)`), read as JavaScript
/// does: what is not an object, or has no object as target, throws (500); a target that is
/// neither a column nor a variable filters nothing. `builder`: the constraints apply to a
/// question built with the builder (a column then matters only for a known type).
pub fn constraint_of(c: &Value, builder: bool) -> Result<Option<Constraint>, ValueError> {
    let Some(o) = c.as_object() else { return Err(ValueError) };
    let target = match o.get("target") {
        Some(Value::Object(t)) => Some(t),
        Some(Value::Array(_)) => None,
        _ => return Err(ValueError),
    };
    let kind = o.get("type").and_then(Value::as_str).unwrap_or("").to_string();
    let operator = o.get("operator").and_then(Value::as_str).map(String::from);
    let value = match o.get("value") {
        None => ParameterValue::Undefined,
        Some(v) => serde_json::from_value(v.clone()).unwrap_or_else(|_| ParameterValue::Other(v.clone())),
    };
    let Some(target) = target else { return Ok(None) };
    let target = if let Some(column) = target.get("column") {
        let known = ["date", "category", "text", "number", "temporal_unit"].contains(&kind.as_str());
        if column.is_null() {
            // `column.join` (a SQL question) or `column.field` (a builder one) of `null`.
            if !builder || known {
                return Err(ValueError);
            }
            return Ok(None);
        }
        let column = serde_json::from_value::<ColumnRef>(column.clone()).unwrap_or_else(|_| {
            let field = column.get("field").map(js_string).unwrap_or_else(|| "undefined".into());
            let join = column.get("join").and_then(Value::as_str).map(String::from);
            serde_json::from_value(json!({ "field": field, "join": join })).expect("column")
        });
        ParameterTarget::Column { column }
    } else {
        match target.get("variable").and_then(Value::as_str) {
            Some(v) => ParameterTarget::Variable { variable: v.to_string() },
            None => return Ok(None),
        }
    };
    Ok(Some(Constraint { target, kind, operator, value }))
}

/// [`constraint_of`] for each.
pub fn constraints_of(list: &[Value], builder: bool) -> Result<Vec<Constraint>, ValueError> {
    let mut out = vec![];
    for c in list {
        if let Some(c) = constraint_of(c, builder)? {
            out.push(c);
        }
    }
    Ok(out)
}

// ── Dashboard filters ───────────────────────────────────────────────────────

/// The filters a card applies: each filter tied to it that has a value.
pub fn card_constraints(
    mappings: &[CardMapping],
    parameters: &[DashboardParameter],
    values: &HashMap<String, ParameterValue>,
) -> Result<Vec<Constraint>, ValueError> {
    let mut out = vec![];
    for mapping in mappings {
        let Some(parameter) = parameters.iter().find(|p| p.id == mapping.parameter) else { continue };
        let value = values.get(&parameter.id);
        if !has_value(value)? {
            continue;
        }
        out.push(Constraint {
            target: mapping.target.clone(),
            kind: parameter.kind.clone(),
            operator: parameter.operator.clone(),
            value: value.cloned().expect("value"),
        });
    }
    Ok(out)
}

/// A bound of a number filter, as the builder's filter carries it.
fn filter_value(v: Value) -> Option<FilterValue> {
    match v {
        Value::Null => None,
        Value::String(s) => Some(FilterValue::Text(s)),
        Value::Number(n) => Some(FilterValue::Number(n)),
        Value::Bool(b) => Some(FilterValue::Bool(b)),
        other => Some(FilterValue::Text(js_string(&other))),
    }
}

fn bounds(v: &ParameterValue) -> (Option<FilterValue>, Option<FilterValue>) {
    let at = |i: usize| param_at(v, i).and_then(filter_value);
    (at(0), at(1))
}

/// The dashboard filters of a card, as filters of its builder query — and, for a period
/// filter, as the unit of its grouping.
pub fn apply_constraints(query: &BuilderQuery, constraints: &[Constraint]) -> BuilderQuery {
    let mut filters = query.filters.clone().unwrap_or_default();
    let mut breakouts = query.breakouts.clone().unwrap_or_default();
    let push = |filters: &mut Vec<Filter>, column: &ColumnRef, op: &str, values: Vec<FilterValue>| {
        filters.push(Filter::Column { column: column.clone(), op: op.into(), values });
    };
    for c in constraints {
        let ParameterTarget::Column { column } = &c.target else { continue };
        let v = &c.value;
        match c.kind.as_str() {
            "date" => push(&mut filters, column, "date", vec![FilterValue::Text(param_string(v))]),
            "category" => push(&mut filters, column, "is", param_strings(v).into_iter().map(FilterValue::Text).collect()),
            "text" => push(&mut filters, column, "contains", vec![FilterValue::Text(param_first_string(v))]),
            "number" => {
                let (lo, hi) = bounds(v);
                let empty = || FilterValue::Text(String::new());
                match (c.operator.as_deref(), lo) {
                    (Some("between"), lo) => push(&mut filters, column, "between", vec![lo.unwrap_or_else(empty), hi.unwrap_or_else(empty)]),
                    (Some("gte"), Some(lo)) => push(&mut filters, column, "gte", vec![lo]),
                    (Some("lte"), Some(lo)) => push(&mut filters, column, "lte", vec![lo]),
                    (Some("gte" | "lte"), None) => {}
                    (_, Some(lo)) => push(&mut filters, column, "eq", vec![lo]),
                    (_, None) => {}
                }
            }
            "temporal_unit" => {
                let unit = param_first_string(v);
                for b in breakouts.iter_mut() {
                    if same_column(b.join.as_deref(), &b.field, column) && b.unit.is_some() {
                        b.unit = Some(unit.clone());
                    }
                }
            }
            _ => {}
        }
    }
    filters.retain(|f| match f {
        Filter::Sql { .. } => true,
        Filter::Column { op, values, .. } => !values.is_empty() || ["empty", "not_empty", "true", "false"].contains(&op.as_str()),
    });
    BuilderQuery { filters: Some(filters), breakouts: Some(breakouts), ..query.clone() }
}

// ── Comparing periods ───────────────────────────────────────────────────────

/// How far back the comparison goes: whole months, or days.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeriodShift {
    Months(i64),
    Days(i64),
}

pub fn compare_label(mode: &str) -> &'static str {
    if mode == "previous_year" {
        "N-1"
    } else {
        "période précédente"
    }
}

fn is_last_of_month(day: &str) -> bool {
    add_days(&add_months(day, 1), -1).ok().as_deref() == Some(day)
}

fn shift_months(day: &str, months: i64) -> String {
    let first = add_months(day, months);
    let last = add_days(&add_months(&first, 1), -1).unwrap_or_default();
    if is_last_of_month(day) {
        return last;
    }
    let wanted = format!("{}{}", first.chars().take(8).collect::<String>(), day.chars().skip(8).take(2).collect::<String>());
    if wanted > last {
        last
    } else {
        wanted
    }
}

fn shift_day(day: &str, by: PeriodShift, sign: i64) -> String {
    match by {
        PeriodShift::Months(m) => shift_months(day, sign * m),
        PeriodShift::Days(d) => add_days(day, sign * d).unwrap_or_default(),
    }
}

fn shifted_expression(expression: &str, by: PeriodShift, today: &str) -> Option<String> {
    let span = resolve_date_expression(expression, today, 1)?;
    let from = span.start.map(|s| shift_day(&s, by, -1)).unwrap_or_default();
    let to = span.end.map(|s| shift_day(&s, by, -1)).unwrap_or_default();
    Some(format!("{from}~{to}"))
}

fn first_span(query: &BuilderQuery, constraints: &[Constraint], today: &str) -> Option<DaySpan> {
    for f in query.filters.iter().flatten() {
        if let Filter::Column { op, values, .. } = f {
            if let (true, Some(FilterValue::Text(s))) = (op == "date", values.first()) {
                if let Some(span) = resolve_date_expression(s, today, 1) {
                    return Some(span);
                }
            }
        }
    }
    for c in constraints {
        if let (true, ParameterValue::Text(s)) = (c.kind == "date", &c.value) {
            if let Some(span) = resolve_date_expression(s, today, 1) {
                return Some(span);
            }
        }
    }
    None
}

fn days_between(start: &str, end: &str) -> i64 {
    match (super::dates::to_days(start), super::dates::to_days(end)) {
        (Some(a), Some(b)) => b - a,
        _ => 0,
    }
}

/// The query of the period compared to; `None` when there is nothing to move.
pub fn compared_query(
    query: &BuilderQuery,
    constraints: &[Constraint],
    mode: &str,
    today: &str,
) -> Option<(BuilderQuery, Vec<Constraint>, PeriodShift)> {
    let shift = if mode == "previous_year" {
        PeriodShift::Months(12)
    } else {
        let span = first_span(query, constraints, today)?;
        let (Some(start), Some(end)) = (span.start, span.end) else { return None };
        if start.ends_with("-01") && is_last_of_month(&end) {
            let n = |s: &str, a: usize, b: usize| s.get(a..b).and_then(|x| x.parse::<i64>().ok()).unwrap_or(0);
            PeriodShift::Months((n(&end, 0, 4) - n(&start, 0, 4)) * 12 + n(&end, 5, 7) - n(&start, 5, 7) + 1)
        } else {
            PeriodShift::Days(days_between(&start, &end) + 1)
        }
    };
    let filters = query.filters.as_ref().map(|fs| {
        fs.iter()
            .map(|f| match f {
                Filter::Column { column, op, values } if op == "date" => match values.first() {
                    Some(FilterValue::Text(s)) => match shifted_expression(s, shift, today) {
                        Some(moved) => {
                            let mut values = values.clone();
                            values[0] = FilterValue::Text(moved);
                            values.truncate(1);
                            Filter::Column { column: column.clone(), op: op.clone(), values }
                        }
                        None => f.clone(),
                    },
                    _ => f.clone(),
                },
                _ => f.clone(),
            })
            .collect()
    });
    let moved = constraints
        .iter()
        .map(|c| match (&c.kind[..], &c.value) {
            ("date", ParameterValue::Text(s)) => match shifted_expression(s, shift, today) {
                Some(value) => Constraint { value: ParameterValue::Text(value), ..c.clone() },
                None => c.clone(),
            },
            _ => c.clone(),
        })
        .collect();
    Some((BuilderQuery { filters: Some(filters.unwrap_or_default()), ..query.clone() }, moved, shift))
}

fn shift_value(value: &Value, by: PeriodShift) -> Value {
    let Value::String(s) = value else { return value.clone() };
    let day: String = s.chars().take(10).collect();
    if !is_day(&day) {
        return value.clone();
    }
    Value::String(format!("{}{}", shift_day(&day, by, 1), &s[day.len()..]))
}

/// The result with the period compared to beside it: each measure gains its past value.
pub fn merge_compared(current: Map<String, Value>, previous: &Map<String, Value>, shift: PeriodShift, label: &str) -> Map<String, Value> {
    let empty = vec![];
    let cols = current.get("columns").and_then(Value::as_array).unwrap_or(&empty).clone();
    let role = |c: &Value| c.get("role").and_then(Value::as_str).unwrap_or("").to_string();
    let Some(time) = cols.iter().position(|c| {
        role(c) == "dimension"
            && c.get("unit").and_then(Value::as_str).is_some_and(|u| ["day", "week", "month", "quarter", "year"].contains(&u))
    }) else {
        return current;
    };
    let name_of = |c: &Value| c.get("name").and_then(Value::as_str).unwrap_or("").to_string();
    let dims: Vec<String> = cols.iter().filter(|c| role(c) == "dimension").map(name_of).collect();
    let metrics: Vec<&Value> = cols.iter().filter(|c| role(c) == "metric").collect();
    if metrics.is_empty() {
        return current;
    }
    let time_name = name_of(&cols[time]);
    let prev_cols = previous.get("columns").and_then(Value::as_array).unwrap_or(&empty);
    let at = |cs: &[Value], name: &str| cs.iter().position(|c| name_of(c) == name);
    let cell = |row: &Value, i: Option<usize>| -> Value {
        // `row[-1]` is `undefined`, which JSON writes as `null` in an array.
        i.and_then(|i| row.get(i)).cloned().unwrap_or(Value::Null)
    };
    let key_of = |row: &Value, cs: &[Value], moved: bool| -> String {
        let key: Vec<Value> = dims
            .iter()
            .map(|d| {
                let v = cell(row, at(cs, d));
                if moved && *d == time_name {
                    shift_value(&v, shift)
                } else {
                    v
                }
            })
            .collect();
        serde_json::to_string(&key).unwrap_or_default()
    };
    let mut past: HashMap<String, &Value> = HashMap::new();
    for r in previous.get("rows").and_then(Value::as_array).unwrap_or(&empty) {
        past.insert(key_of(r, prev_cols, true), r);
    }
    let mut columns = cols.clone();
    for c in &metrics {
        let mut m = c.as_object().cloned().unwrap_or_default();
        let name = name_of(c);
        let lab = c.get("label").and_then(Value::as_str).unwrap_or("");
        m.insert("name".into(), json!(format!("{name}__compared")));
        m.insert("label".into(), json!(format!("{lab} · {label}")));
        m.insert("compared".into(), json!({ "of": name }));
        columns.push(Value::Object(m));
    }
    let rows: Vec<Value> = current
        .get("rows")
        .and_then(Value::as_array)
        .unwrap_or(&empty)
        .iter()
        .map(|r| {
            let p = past.get(&key_of(r, &cols, false));
            let mut out = r.as_array().cloned().unwrap_or_default();
            for c in &metrics {
                out.push(match p {
                    Some(p) => cell(p, at(prev_cols, &name_of(c))),
                    None => Value::Null,
                });
            }
            Value::Array(out)
        })
        .collect();
    let mut out = current;
    out.insert("columns".into(), Value::Array(columns));
    out.insert("rows".into(), Value::Array(rows));
    out
}

// ── Display conditions ──────────────────────────────────────────────────────

/// The card or tab a query rule's id belongs to, and the rule's rank.
pub fn parse_condition_card_id(id: &str) -> Option<(String, usize)> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let c = RE.get_or_init(|| Regex::new(r"^(.+)~if([0-9]+)$").unwrap()).captures(id)?;
    if c[1].contains('\n') {
        return None;
    }
    Some((c[1].to_string(), c[2].parse::<f64>().ok()? as usize))
}

/// A query rule as a card: what the kernel runs, its filters tied by the rule's own mappings.
pub fn condition_card(owner: &str, index: usize, sql: &str, variables: Option<&Vec<SqlVariable>>, mappings: Option<&Vec<CardMapping>>) -> Card {
    let mut card = Map::new();
    card.insert("id".into(), json!(format!("{owner}~if{index}")));
    card.insert("tab".into(), Value::Null);
    for (k, v) in [("x", 0), ("y", 0), ("w", 1), ("h", 1)] {
        card.insert(k.into(), json!(v));
    }
    card.insert("kind".into(), json!("question"));
    card.insert("query".into(), json!({ "kind": "sql", "sql": sql, "variables": variables.cloned().unwrap_or_default() }));
    card.insert("visualization".into(), json!({ "type": "table" }));
    if let Some(m) = mappings.filter(|m| !m.is_empty()) {
        card.insert("mappings".into(), serde_json::to_value(m).unwrap_or_default());
    }
    card
}

// ── Records behind a point ──────────────────────────────────────────────────

/// A value of a point: a grouping of the question, by its name in the result, and its value.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordPick {
    pub name: String,
    pub value: Option<FilterValue>,
    pub width: Option<f64>,
}

fn pick_filters(column: ColumnRef, unit: Option<&str>, bin: Option<&Bin>, pick: &RecordPick) -> Option<Vec<Filter>> {
    let f = |op: &str, values: Vec<FilterValue>| Filter::Column { column: column.clone(), op: op.into(), values };
    let Some(v) = &pick.value else { return Some(vec![f("empty", vec![])]) };
    if let Some(unit) = unit {
        let period = match v {
            FilterValue::Text(s) => period_expression(s, unit, 1),
            _ => None,
        };
        return period.map(|p| vec![f("date", vec![FilterValue::Text(p)])]);
    }
    if let Some(bin) = bin {
        let width = match bin {
            Bin::Width(n) => n.as_f64(),
            Bin::Auto(_) => pick.width,
        };
        let (FilterValue::Number(n), Some(width)) = (v, width) else { return None };
        if width.is_nan() || width <= 0.0 {
            return None;
        }
        let Value::Number(upper) = eodia_base::jsnum::js_json_number(n.as_f64().unwrap_or(0.0) + width) else { return None };
        return Some(vec![f("gte", vec![v.clone()]), f("lt", vec![FilterValue::Number(upper)])]);
    }
    if let FilterValue::Bool(b) = v {
        return Some(vec![f(if *b { "true" } else { "false" }, vec![])]);
    }
    Some(vec![f("is", vec![v.clone()])])
}

fn ref_of(name: &str) -> ColumnRef {
    match name.find('.') {
        Some(dot) if dot > 0 => ColumnRef { join: Some(name[..dot].into()), field: name[dot + 1..].into(), extra: Map::new() },
        _ => ColumnRef { join: None, field: name.into(), extra: Map::new() },
    }
}

/// The query reading the rows behind a point, or `None` when they cannot be read.
pub fn records_query(query: &BuilderQuery, picks: &[RecordPick], metric_filters: &[Filter]) -> Option<BuilderQuery> {
    let breakouts = query.breakouts.clone().unwrap_or_default();
    let grouped = !breakouts.is_empty() || query.aggregations.as_ref().is_some_and(|a| !a.is_empty());
    let names = result_names(query).breakouts;
    let mut filters = query.filters.clone().unwrap_or_default();
    for pick in picks {
        let found = if grouped {
            let b = names.iter().position(|n| *n == pick.name).and_then(|i| breakouts.get(i))?;
            pick_filters(
                ColumnRef { join: b.join.clone(), field: b.field.clone(), extra: Map::new() },
                b.unit.as_deref(),
                b.bin.as_ref(),
                pick,
            )
        } else {
            let fields = query.fields.clone().unwrap_or_default();
            let field = if fields.is_empty() { Some(ref_of(&pick.name)) } else { fields.into_iter().find(|f| ref_name(f) == pick.name) };
            field.and_then(|field| pick_filters(field, None, None, pick))
        }?;
        filters.extend(found);
    }
    filters.extend(metric_filters.iter().cloned());
    let sort: Vec<OrderBy> = query.sort.iter().flatten().filter(|s| matches!(s.target, SortTarget::Column { .. })).cloned().collect();
    Some(BuilderQuery {
        source: query.source.clone(),
        expressions: query.expressions.clone().filter(|e| !e.is_empty()),
        joins: query.joins.clone().filter(|j| !j.is_empty()),
        filters: (!filters.is_empty()).then_some(filters),
        aggregations: None,
        breakouts: None,
        fields: if grouped { None } else { query.fields.clone().filter(|f| !f.is_empty()) },
        sort: (!sort.is_empty()).then_some(sort),
        limit: None,
        extra: Map::new(),
    })
}

/// The saved metric a question measures alone, whose filters its rows keep.
pub fn sole_metric(query: &BuilderQuery) -> Option<String> {
    match query.aggregations.as_deref() {
        Some([only]) if only.func == "metric" => only.metric.clone(),
        _ => None,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    //! `packages/compiler/test/records.test.ts` (sans la compilation, reprise dans `builder.rs`).
    use super::*;

    pub fn q(v: Value) -> BuilderQuery {
        serde_json::from_value(v).unwrap()
    }
    fn filters(v: Value) -> Vec<Filter> {
        serde_json::from_value(v).unwrap()
    }
    fn pick(name: &str, value: Value) -> RecordPick {
        RecordPick { name: name.into(), value: serde_json::from_value(value).unwrap(), width: None }
    }

    pub fn by_month() -> Value {
        json!({
            "source": { "kind": "table", "id": "t-orders" },
            "joins": [{ "alias": "client", "source": { "kind": "table", "id": "t-clients" }, "kind": "left", "left": { "field": "client_id" }, "right": "id" }],
            "filters": [{ "column": { "field": "statut" }, "op": "is_not", "values": ["annulée"] }],
            "aggregations": [{ "fn": "sum", "column": { "field": "montant_total" } }],
            "breakouts": [{ "field": "passee_le", "unit": "month" }, { "join": "client", "field": "ville" }],
            "sort": [{ "target": { "kind": "aggregation", "index": 0 }, "desc": true }],
            "limit": 10
        })
    }

    fn with(base: Value, key: &str, v: Value) -> BuilderQuery {
        let mut b = base;
        b[key] = v;
        q(b)
    }

    #[test]
    fn reads_the_rows_of_a_point() {
        let base = q(by_month());
        let r = records_query(&base, &[pick("passee_le", json!("2026-03-01")), pick("client.ville", json!("Rennes"))], &[]).unwrap();
        assert!(r.aggregations.is_none() && r.breakouts.is_none() && r.limit.is_none() && r.sort.is_none());
        assert_eq!(r.joins, base.joins);
        assert_eq!(
            r.filters.unwrap(),
            filters(json!([
                { "column": { "field": "statut" }, "op": "is_not", "values": ["annulée"] },
                { "column": { "field": "passee_le" }, "op": "date", "values": ["2026-03"] },
                { "column": { "join": "client", "field": "ville" }, "op": "is", "values": ["Rennes"] }
            ]))
        );
    }

    #[test]
    fn reads_a_week_a_quarter_an_empty_value_a_boolean_and_a_bin() {
        let one = |breakouts: Value, value: Value, width: Option<f64>| {
            let name = breakouts[0]["field"].as_str().unwrap().to_string();
            let mut p = pick(&name, value);
            p.width = width;
            records_query(&with(by_month(), "breakouts", breakouts), &[p], &[]).map(|r| r.filters.unwrap()[1..].to_vec())
        };
        assert_eq!(
            one(json!([{ "field": "passee_le", "unit": "week" }]), json!("2026-03-02"), None).unwrap(),
            filters(json!([{ "column": { "field": "passee_le" }, "op": "date", "values": ["2026-03-02~2026-03-08"] }]))
        );
        assert_eq!(
            one(json!([{ "field": "passee_le", "unit": "quarter" }]), json!("2026-04-01"), None).unwrap(),
            filters(json!([{ "column": { "field": "passee_le" }, "op": "date", "values": ["2026-Q2"] }]))
        );
        assert_eq!(
            one(json!([{ "field": "statut" }]), Value::Null, None).unwrap(),
            filters(json!([{ "column": { "field": "statut" }, "op": "empty", "values": [] }]))
        );
        assert_eq!(
            one(json!([{ "field": "payee" }]), json!(true), None).unwrap(),
            filters(json!([{ "column": { "field": "payee" }, "op": "true", "values": [] }]))
        );
        assert_eq!(
            one(json!([{ "field": "montant_total", "bin": 50 }]), json!(100), None).unwrap(),
            filters(json!([
                { "column": { "field": "montant_total" }, "op": "gte", "values": [100] },
                { "column": { "field": "montant_total" }, "op": "lt", "values": [150] }
            ]))
        );
        assert_eq!(
            one(json!([{ "field": "montant_total", "bin": "auto" }]), json!(20), Some(10.0)).unwrap()[1],
            filters(json!([{ "column": { "field": "montant_total" }, "op": "lt", "values": [30] }]))[0]
        );
    }

    #[test]
    fn tells_apart_two_groupings_of_one_column() {
        let r = records_query(
            &with(by_month(), "breakouts", json!([{ "field": "passee_le", "unit": "year" }, { "field": "passee_le", "unit": "month" }])),
            &[pick("passee_le#2", json!("2026-03-01"))],
            &[],
        )
        .unwrap();
        assert_eq!(
            r.filters.unwrap().last().unwrap(),
            &filters(json!([{ "column": { "field": "passee_le" }, "op": "date", "values": ["2026-03"] }]))[0]
        );
    }

    #[test]
    fn refuses_what_is_not_a_grouping_a_rank_and_a_bin_without_width() {
        assert!(records_query(&q(by_month()), &[pick("montant_total", json!(3))], &[]).is_none());
        assert!(records_query(&with(by_month(), "breakouts", json!([{ "field": "passee_le", "unit": "day_of_week" }])), &[pick("passee_le", json!(2))], &[]).is_none());
        assert!(records_query(&with(by_month(), "breakouts", json!([{ "field": "passee_le", "unit": "hour" }])), &[pick("passee_le", json!("2026-03-01 10:00:00"))], &[])
            .is_none());
        assert!(records_query(&with(by_month(), "breakouts", json!([{ "field": "montant_total", "bin": "auto" }])), &[pick("montant_total", json!(20))], &[]).is_none());
    }

    #[test]
    fn keeps_the_columns_and_the_column_sorts_of_a_list_of_rows() {
        let list = q(json!({
            "source": { "kind": "table", "id": "t-orders" },
            "fields": [{ "field": "id" }, { "field": "statut" }],
            "sort": [{ "target": { "kind": "column", "column": { "field": "id" } } }]
        }));
        let r = records_query(&list, &[pick("statut", json!("payée"))], &[]).unwrap();
        assert_eq!(r.fields, list.fields);
        assert_eq!(r.sort, list.sort);
        assert_eq!(r.filters.unwrap(), filters(json!([{ "column": { "field": "statut" }, "op": "is", "values": ["payée"] }])));
        assert!(records_query(&list, &[pick("ville", json!("Brest"))], &[]).is_none());
    }

    #[test]
    fn adds_the_filters_of_the_one_metric_a_question_measures() {
        let metric = filters(json!([{ "column": { "field": "statut" }, "op": "is", "values": ["livrée"] }]));
        let r = records_query(&with(by_month(), "aggregations", json!([{ "fn": "metric", "metric": "ca" }])), &[pick("passee_le", json!("2026-03-01"))], &metric).unwrap();
        assert_eq!(r.filters.unwrap().last().unwrap(), &metric[0]);
    }

    #[test]
    fn ties_dashboard_filters_to_a_card() {
        let mappings: Vec<CardMapping> = serde_json::from_value(json!([
            { "parameter": "p1", "target": { "column": { "field": "statut" } } },
            { "parameter": "p2", "target": { "variable": "v" } },
            { "parameter": "gone", "target": { "variable": "w" } }
        ]))
        .unwrap();
        let parameters: Vec<DashboardParameter> = serde_json::from_value(json!([
            { "id": "p1", "label": "Statut", "type": "category" },
            { "id": "p2", "label": "N", "type": "number", "operator": "gte" }
        ]))
        .unwrap();
        let values = params_of(Some(&json!({ "p1": ["payée"], "p2": [3, null] })));
        let c = card_constraints(&mappings, &parameters, &values).unwrap();
        assert_eq!(
            serde_json::to_value(&c).unwrap(),
            json!([
                { "target": { "column": { "field": "statut" } }, "type": "category", "value": ["payée"] },
                { "target": { "variable": "v" }, "type": "number", "operator": "gte", "value": [3, null] }
            ])
        );
        let empty = params_of(Some(&json!({ "p1": [""], "p2": [null, null] })));
        assert!(card_constraints(&mappings, &parameters, &empty).unwrap().is_empty());
        assert_eq!(card_constraints(&mappings, &parameters, &params_of(Some(&json!({ "p1": 5 })))), Err(ValueError));
        let odd = params_of(Some(&json!({ "p1": [1, true, null], "inconnu": { "a": 1 } })));
        assert_eq!(param_strings(&card_constraints(&mappings, &parameters, &odd).unwrap()[0].value), ["1", "true", "null"]);
    }

    #[test]
    fn compares_with_the_period_before() {
        let base = q(json!({
            "source": { "kind": "table", "id": "t" },
            "filters": [{ "column": { "field": "d" }, "op": "date", "values": ["thisquarter"] }],
            "breakouts": [{ "field": "d", "unit": "month" }]
        }));
        let (moved, _, shift) = compared_query(&base, &[], "previous_period", "2026-10-04").unwrap();
        assert_eq!(shift, PeriodShift::Months(3));
        assert_eq!(serde_json::to_value(&moved.filters.unwrap()[0]).unwrap()["values"], json!(["2026-07-01~2026-09-30"]));
        let (moved, _, shift) = compared_query(&base, &[], "previous_year", "2026-10-04").unwrap();
        assert_eq!(shift, PeriodShift::Months(12));
        assert_eq!(serde_json::to_value(&moved.filters.unwrap()[0]).unwrap()["values"], json!(["2025-10-01~2025-12-31"]));
        let week = with(serde_json::to_value(&base).unwrap(), "filters", json!([{ "column": { "field": "d" }, "op": "date", "values": ["past7days"] }]));
        let (moved, _, shift) = compared_query(&week, &[], "previous_period", "2026-10-04").unwrap();
        assert_eq!(shift, PeriodShift::Days(7));
        assert_eq!(serde_json::to_value(&moved.filters.unwrap()[0]).unwrap()["values"], json!(["2026-09-21~2026-09-27"]));
        let open = with(serde_json::to_value(&base).unwrap(), "filters", json!([]));
        assert!(compared_query(&open, &[], "previous_period", "2026-10-04").is_none());
        assert_eq!(shift_months("2026-03-31", -1), "2026-02-28");
        assert_eq!(shift_months("2026-03-15", -1), "2026-02-15");
        assert_eq!(shift_months("2026-01-30", 1), "2026-02-28");
    }

    #[test]
    fn merges_the_period_compared_to() {
        let current = json!({
            "columns": [
                { "name": "d", "label": "D", "role": "dimension", "type": "date", "unit": "month" },
                { "name": "count", "label": "Nombre", "role": "metric", "type": "number" }
            ],
            "rows": [["2026-02-01", 3], ["2026-03-01", 4]],
            "truncated": false
        });
        let previous = json!({ "columns": current["columns"], "rows": [["2025-02-01", 1]] });
        let out = merge_compared(current.as_object().unwrap().clone(), previous.as_object().unwrap(), PeriodShift::Months(12), "N-1");
        assert_eq!(out["rows"], json!([["2026-02-01", 3, 1], ["2026-03-01", 4, null]]));
        assert_eq!(
            out["columns"][2],
            json!({ "name": "count__compared", "label": "Nombre · N-1", "role": "metric", "type": "number", "compared": { "of": "count" } })
        );
    }

    #[test]
    fn reads_condition_card_ids() {
        assert_eq!(parse_condition_card_id("c1~if2"), Some(("c1".into(), 2)));
        assert_eq!(parse_condition_card_id("a~if1~if3"), Some(("a~if1".into(), 3)));
        assert_eq!(parse_condition_card_id("c1"), None);
        let card = condition_card("c1", 0, "select 1", None, None);
        assert_eq!(
            Value::Object(card),
            json!({ "id": "c1~if0", "tab": null, "x": 0, "y": 0, "w": 1, "h": 1, "kind": "question", "query": { "kind": "sql", "sql": "select 1", "variables": [] }, "visualization": { "type": "table" } })
        );
    }
}
