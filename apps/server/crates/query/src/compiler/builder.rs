//! Le compilateur du builder (`packages/compiler/src/builder.ts`) : une question construite à
//! la souris devient une requête Trino SQL. Il ne cite que les colonnes que le contexte lui
//! fournit — celles que la personne peut voir.

use super::analytics::{column_name, distinct_labels, ref_name, result_names, ResultNames};
use super::dates::{add_days, resolve_date_expression};
use super::expression::{cites_a_join, custom_measure, joined_column, Scope};
use super::Error;
use crate::run::humanize;
use eodia_base::jsnum::{js_json_number, js_number, js_to_string};
use eodia_base::rows::{date_literal, ident, kind_of_trino_type, literal_for, number_literal, str_lit, timestamp_literal, Val};
use eodia_contracts::types::*;
use serde_json::{json, Map, Value};
use std::collections::HashMap;

/// A column a query may cite, as the reader sees it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ColumnInfo {
    pub name: String,
    /// Trino type; `unknown` for a computed column.
    pub data_type: String,
    pub label: Option<String>,
    pub id: Option<String>,
    pub semantic: Option<String>,
    pub format: Option<Map<String, Value>>,
    pub fingerprint: Option<Value>,
}

impl ColumnInfo {
    pub fn new(name: &str, data_type: &str) -> Self {
        ColumnInfo { name: name.into(), data_type: data_type.into(), ..Default::default() }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct TableInfo {
    pub id: String,
    pub catalog: String,
    pub schema: String,
    pub name: String,
    pub label: Option<String>,
    pub columns: Vec<ColumnInfo>,
}

/// A saved question, already compiled: usable as a source.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CompiledSource {
    pub sql: String,
    pub label: Option<String>,
    pub columns: Vec<ColumnInfo>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MetricInfo {
    pub id: String,
    pub name: String,
    pub source: SourceRef,
    pub aggregation: Aggregation,
    pub filters: Vec<Filter>,
}

/// What a compilation may cite, loaded beforehand.
#[derive(Debug, Clone, Default)]
pub struct CompileContext {
    pub tables: HashMap<String, TableInfo>,
    pub questions: HashMap<String, CompiledSource>,
    pub metrics: HashMap<String, MetricInfo>,
    /// `YYYY-MM-DD`, the day relative dates are read from.
    pub today: String,
    pub week_start: u8,
    /// Custom SQL expressions and hand-written conditions are allowed (query level `sql`).
    pub allow_sql: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Compiled {
    pub sql: String,
    pub columns: Vec<ResultColumn>,
}

#[derive(Debug, Clone)]
struct Relation {
    from: String,
    label: String,
    table: Option<String>,
    columns: Vec<ColumnInfo>,
}

#[derive(Debug, Clone)]
struct Resolved {
    expr: String,
    info: ColumnInfo,
    kind: &'static str,
    table: Option<String>,
    join: Option<String>,
}

const BASE: &str = "s";

fn unit_label(unit: &str) -> &'static str {
    match unit {
        "minute" => "minute",
        "hour" => "heure",
        "day" => "jour",
        "week" => "semaine",
        "month" => "mois",
        "quarter" => "trimestre",
        "year" => "année",
        "hour_of_day" => "heure de la journée",
        "day_of_week" => "jour de la semaine",
        "day_of_month" => "jour du mois",
        "week_of_year" => "semaine de l'année",
        "month_of_year" => "mois de l'année",
        "quarter_of_year" => "trimestre de l'année",
        _ => "undefined",
    }
}

fn agg_label(func: &str, col: &str) -> String {
    match func {
        "count" => "Nombre de lignes".into(),
        "distinct" => format!("Valeurs distinctes de {col}"),
        "sum" => format!("Somme de {col}"),
        "avg" => format!("Moyenne de {col}"),
        "median" => format!("Médiane de {col}"),
        "min" => format!("Minimum de {col}"),
        "max" => format!("Maximum de {col}"),
        "stddev" => format!("Écart type de {col}"),
        "cum_count" => "Nombre cumulé de lignes".into(),
        "cum_sum" => format!("Somme cumulée de {col}"),
        "custom" => "Mesure personnalisée".into(),
        _ => col.to_string(),
    }
}

pub fn qualified(parts: &[&str]) -> String {
    parts.iter().map(|p| ident(p)).collect::<Vec<_>>().join(".")
}

fn relation_of(r: &SourceRef, ctx: &CompileContext) -> Result<Relation, Error> {
    match r {
        SourceRef::Table { id } => {
            let t = ctx.tables.get(id).ok_or_else(|| Error::compile("Table introuvable ou inaccessible."))?;
            Ok(Relation {
                from: qualified(&[&t.catalog, &t.schema, &t.name]),
                label: t.label.clone().unwrap_or_else(|| humanize(&t.name)),
                table: Some(t.id.clone()),
                columns: t.columns.clone(),
            })
        }
        SourceRef::Question { id } => {
            let q = ctx.questions.get(id).ok_or_else(|| Error::compile("Question source introuvable ou inaccessible."))?;
            Ok(Relation { from: format!("(\n{}\n)", q.sql), label: q.label.clone().unwrap_or_else(|| "Question".into()), table: None, columns: q.columns.clone() })
        }
    }
}

fn pow10(e: f64) -> f64 {
    format!("1e{e}").parse().unwrap_or_else(|_| 10f64.powf(e))
}

fn nice_bin_width(min: f64, max: f64) -> f64 {
    let span = max - min;
    if span.is_nan() || span <= 0.0 {
        return 1.0;
    }
    let raw = span / 10.0;
    let magnitude = pow10(raw.log10().floor());
    let step = [1.0, 2.0, 2.5, 5.0, 10.0].into_iter().find(|s| s * magnitude >= raw).unwrap_or(10.0);
    step * magnitude
}

/// `Number(v)` of a JSON value: `undefined` is NaN, `null` is 0.
fn js_number_of(v: Option<&Value>) -> f64 {
    match v {
        None => f64::NAN,
        Some(Value::Null) => 0.0,
        Some(Value::Bool(b)) => *b as u8 as f64,
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Value::String(s)) => js_number(s).unwrap_or(f64::NAN),
        Some(Value::Array(a)) => match a.as_slice() {
            [] => 0.0,
            [one] if !one.is_array() && !one.is_object() => match one {
                Value::Null => 0.0,
                Value::String(s) => js_number(s).unwrap_or(f64::NAN),
                Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
                _ => f64::NAN,
            },
            _ => f64::NAN,
        },
        Some(Value::Object(_)) => f64::NAN,
    }
}

/// `value.toLowerCase()` escaped for a `LIKE … ESCAPE '\'`.
pub fn like_pattern(value: &str, mode: &str) -> String {
    let mut escaped = String::new();
    for c in value.to_lowercase().chars() {
        if matches!(c, '\\' | '%' | '_') {
            escaped.push('\\');
        }
        escaped.push(c);
    }
    let pattern = match mode {
        "contains" => format!("%{escaped}%"),
        "starts" => format!("{escaped}%"),
        _ => format!("%{escaped}"),
    };
    format!("{} ESCAPE '\\'", str_lit(&pattern))
}

/// `String(v)` of a filter value.
pub fn filter_text(v: &FilterValue) -> String {
    match v {
        FilterValue::Text(s) => s.clone(),
        FilterValue::Number(n) => js_to_string(n.as_f64().unwrap_or(f64::NAN)),
        FilterValue::Bool(b) => b.to_string(),
    }
}

fn val_of(v: &FilterValue) -> Val {
    match v {
        FilterValue::Number(n) => Val::Num(n.as_f64().unwrap_or(f64::NAN)),
        other => Val::Str(filter_text(other)),
    }
}

/// `literalFor`: `NULL` for a missing value.
fn lit(kind: &str, v: Option<&FilterValue>) -> Result<String, Error> {
    match v {
        None => Ok("NULL".into()),
        Some(v) => Ok(literal_for(kind, &val_of(v))?),
    }
}

/// JavaScript truthiness of a filter value.
fn truthy(v: Option<&FilterValue>) -> bool {
    match v {
        None => false,
        Some(FilterValue::Text(s)) => !s.is_empty(),
        Some(FilterValue::Number(n)) => n.as_f64().is_some_and(|x| x != 0.0),
        Some(FilterValue::Bool(b)) => *b,
    }
}

/// `s.slice(0, 10)`, counted in UTF-16 units (a pair cut in two is dropped).
pub fn slice10(s: &str) -> String {
    let mut out = String::new();
    let mut units = 0;
    for c in s.chars() {
        units += c.len_utf16();
        if units > 10 {
            break;
        }
        out.push(c);
    }
    out
}

struct Compilation<'a> {
    query: &'a BuilderQuery,
    ctx: &'a CompileContext,
    base: Relation,
    joins: Vec<(String, Relation)>,
    /// The calculated columns that read a join: their qualified expression.
    joined: Vec<(ColumnInfo, String)>,
    depth: usize,
}

impl<'a> Compilation<'a> {
    fn new(query: &'a BuilderQuery, ctx: &'a CompileContext) -> Result<Self, Error> {
        let mut base = relation_of(&query.source, ctx)?;
        let expressions = query.expressions.clone().unwrap_or_default();
        if !expressions.is_empty() && !ctx.allow_sql {
            return Err(Error::compile("Les colonnes personnalisées demandent le droit SQL."));
        }
        let mut joins: Vec<(String, Relation)> = vec![];
        for join in query.joins.iter().flatten() {
            if join.alias == BASE || joins.iter().any(|(a, _)| *a == join.alias) {
                return Err(Error::compile(format!("Alias de jointure en double : {}", join.alias)));
            }
            joins.push((join.alias.clone(), relation_of(&join.source, ctx)?));
        }
        // Those that read a join are computed on the joined rows; the others, on the source's.
        let aliases: Vec<&str> = joins.iter().map(|(a, _)| a.as_str()).collect();
        let (late, early): (Vec<_>, Vec<_>) = expressions.iter().partition(|e| cites_a_join(&e.expression, &aliases));
        if !early.is_empty() {
            let extra: Vec<String> = early.iter().map(|e| format!("({}) AS {}", e.expression, ident(&e.name))).collect();
            base.from = format!("(SELECT {}.*, {} FROM {} AS {})", ident(BASE), extra.join(", "), base.from, ident(BASE));
            for e in &early {
                base.columns.push(ColumnInfo { name: e.name.clone(), data_type: "unknown".into(), label: Some(e.name.clone()), ..Default::default() });
            }
        }
        let mut joined = vec![];
        for e in late {
            let scope = Scope {
                base: (BASE, base.columns.iter().map(|c| c.name.as_str()).collect()),
                joins: joins.iter().map(|(alias, r)| (alias.as_str(), r.columns.iter().map(|c| c.name.as_str()).collect())).collect(),
            };
            let sql = joined_column(&e.expression, &scope)?;
            joined.push((ColumnInfo { name: e.name.clone(), data_type: "unknown".into(), label: Some(e.name.clone()), ..Default::default() }, sql));
        }
        Ok(Compilation { query, ctx, base, joins, joined, depth: 0 })
    }

    fn join(&self, alias: &str) -> Option<&Relation> {
        self.joins.iter().find(|(a, _)| a == alias).map(|(_, r)| r)
    }

    fn resolve(&self, r: &ColumnRef) -> Result<Resolved, Error> {
        let join = r.join.as_deref().filter(|j| !j.is_empty());
        if join.is_none() {
            if let Some((info, sql)) = self.joined.iter().find(|(c, _)| c.name == r.field) {
                return Ok(Resolved { expr: sql.clone(), info: info.clone(), kind: "text", table: None, join: None });
            }
        }
        let rel = match join {
            Some(j) => self.join(j).ok_or_else(|| Error::compile(format!("Jointure inconnue : {j}")))?,
            None => &self.base,
        };
        let info = rel
            .columns
            .iter()
            .find(|c| c.name == r.field)
            .ok_or_else(|| Error::compile(format!("Colonne inconnue ou inaccessible : {}", ref_name(r))))?;
        let kind = if info.data_type == "unknown" { "text" } else { kind_of_trino_type(&info.data_type) };
        Ok(Resolved {
            expr: format!("{}.{}", ident(r.join.as_deref().unwrap_or(BASE)), ident(&r.field)),
            info: info.clone(),
            kind,
            table: rel.table.clone().filter(|t| !t.is_empty()),
            join: join.map(String::from),
        })
    }

    fn column_label(&self, r: &Resolved) -> String {
        let own = r.info.label.clone().unwrap_or_else(|| humanize(&r.info.name));
        let Some(join) = &r.join else { return own };
        let Some(rel) = self.join(join) else { return format!("{join} → {own}") };
        let twin = self.joins.iter().any(|(alias, other)| alias != join && other.label == rel.label);
        if twin {
            format!("{} ({join}) → {own}", rel.label)
        } else {
            format!("{} → {own}", rel.label)
        }
    }

    fn sql_from(&self) -> Result<String, Error> {
        let mut parts = vec![format!("{} AS {}", self.base.from, ident(BASE))];
        for join in self.query.joins.iter().flatten() {
            let rel = self.join(&join.alias).expect("join");
            let left = self.resolve(&join.left)?;
            if !rel.columns.iter().any(|c| c.name == join.right) {
                return Err(Error::compile(format!("Colonne de jointure inconnue : {}.{}", join.alias, join.right)));
            }
            let kind = match join.kind.as_str() {
                "left" => "LEFT",
                "inner" => "INNER",
                "right" => "RIGHT",
                "full" => "FULL",
                _ => "undefined",
            };
            parts.push(format!("{kind} JOIN {} AS {} ON {} = {}.{}", rel.from, ident(&join.alias), left.expr, ident(&join.alias), ident(&join.right)));
        }
        Ok(parts.join("\n"))
    }

    /// A day span as a condition on a date or timestamp expression.
    fn span(&self, r: &Resolved, start: Option<&str>, end: Option<&str>) -> Result<String, Error> {
        let start = start.filter(|s| !s.is_empty());
        let end = end.filter(|s| !s.is_empty());
        let mut out = vec![];
        if r.kind == "date" {
            if let Some(s) = start {
                out.push(format!("{} >= {}", r.expr, date_literal(s)?));
            }
            if let Some(e) = end {
                out.push(format!("{} <= {}", r.expr, date_literal(e)?));
            }
        } else {
            if let Some(s) = start {
                out.push(format!("{} >= {}", r.expr, timestamp_literal(s)?));
            }
            if let Some(e) = end {
                out.push(format!("{} < {}", r.expr, timestamp_literal(&add_days(e, 1)?)?));
            }
        }
        Ok(if out.is_empty() { "TRUE".into() } else { out.join(" AND ") })
    }

    fn condition(&self, filter: &Filter) -> Result<String, Error> {
        let (column, op, values) = match filter {
            Filter::Sql { sql } => {
                if !self.ctx.allow_sql {
                    return Err(Error::compile("Les conditions SQL demandent le droit SQL."));
                }
                return Ok(format!("({sql})"));
            }
            Filter::Column { column, op, values } => (column, op.as_str(), values),
        };
        let r = self.resolve(column)?;
        let first = values.first();
        let textual = r.kind == "text";
        let x = &r.expr;
        let all = |sep: &str| -> Result<String, Error> { Ok(values.iter().map(|v| lit(r.kind, Some(v))).collect::<Result<Vec<_>, _>>()?.join(sep)) };
        let strs = || values.iter().map(|v| str_lit(&filter_text(v))).collect::<Vec<_>>().join(", ");
        Ok(match op {
            "is" | "eq" => match values.len() {
                0 => "TRUE".into(),
                1 => format!("{x} = {}", lit(r.kind, first)?),
                _ => format!("{x} IN ({})", all(", ")?),
            },
            "is_not" | "ne" => match values.len() {
                0 => "TRUE".into(),
                1 => format!("({x} <> {} OR {x} IS NULL)", lit(r.kind, first)?),
                _ => format!("({x} NOT IN ({}) OR {x} IS NULL)", all(", ")?),
            },
            "contains" | "not_contains" | "starts_with" | "ends_with" => {
                let Some(first) = first.map(filter_text).filter(|s| !s.is_empty()) else { return Ok("TRUE".into()) };
                let mode = match op {
                    "starts_with" => "starts",
                    "ends_with" => "ends",
                    _ => "contains",
                };
                let test = format!("lower(CAST({x} AS varchar)) LIKE {}", like_pattern(&first, mode));
                if op == "not_contains" {
                    format!("(NOT ({test}) OR {x} IS NULL)")
                } else {
                    test
                }
            }
            "gt" => format!("{x} > {}", lit(r.kind, first)?),
            "gte" => format!("{x} >= {}", lit(r.kind, first)?),
            "lt" => format!("{x} < {}", lit(r.kind, first)?),
            "lte" => format!("{x} <= {}", lit(r.kind, first)?),
            "between" => {
                let (lo, hi) = (values.first(), values.get(1));
                if r.kind == "date" || r.kind == "datetime" {
                    let cut = |v: Option<&FilterValue>| truthy(v).then(|| slice10(&filter_text(v.unwrap())));
                    return self.span(&r, cut(lo).as_deref(), cut(hi).as_deref());
                }
                let given = |v: Option<&FilterValue>| !matches!(v, None | Some(FilterValue::Text(_))) || matches!(v, Some(FilterValue::Text(s)) if !s.is_empty());
                let mut out = vec![];
                if given(lo) {
                    out.push(format!("{x} >= {}", lit(r.kind, lo)?));
                }
                if given(hi) {
                    out.push(format!("{x} <= {}", lit(r.kind, hi)?));
                }
                if out.is_empty() {
                    "TRUE".into()
                } else {
                    out.join(" AND ")
                }
            }
            "date" => {
                let text = first.map(filter_text).unwrap_or_default();
                let Some(span) = resolve_date_expression(&text, &self.ctx.today, self.ctx.week_start) else {
                    let shown = first.map(filter_text).unwrap_or_else(|| "undefined".into());
                    return Err(Error::compile(format!("Expression de date illisible : {shown}")));
                };
                return self.span(&r, span.start.as_deref(), span.end.as_deref());
            }
            "before" => {
                let day = slice10(&first.map(filter_text).unwrap_or_default());
                if r.kind == "date" {
                    format!("{x} < {}", date_literal(&day)?)
                } else {
                    format!("{x} < {}", timestamp_literal(&day)?)
                }
            }
            "after" => {
                let day = slice10(&first.map(filter_text).unwrap_or_default());
                if r.kind == "date" {
                    format!("{x} > {}", date_literal(&day)?)
                } else {
                    format!("{x} >= {}", timestamp_literal(&add_days(&day, 1)?)?)
                }
            }
            "true" => format!("{x} = TRUE"),
            "false" => format!("{x} = FALSE"),
            "has_any" => format!("arrays_overlap({x}, ARRAY[{}])", strs()),
            "has_all" => format!("cardinality(array_except(ARRAY[{}], {x})) = 0", strs()),
            "has_none" => format!("NOT arrays_overlap({x}, ARRAY[{}])", strs()),
            "empty" if textual => format!("({x} IS NULL OR {x} = '')"),
            "empty" => format!("{x} IS NULL"),
            "not_empty" if textual => format!("({x} IS NOT NULL AND {x} <> '')"),
            "not_empty" => format!("{x} IS NOT NULL"),
            // The switch of TypeScript falls through: `undefined`, written in the SQL.
            _ => "undefined".into(),
        })
    }

    fn breakout_expr(&self, r: &Resolved, unit: Option<&str>, bin: Option<&Bin>) -> Result<(String, &'static str, Option<f64>), Error> {
        let x = &r.expr;
        if let (Some(unit), true) = (unit, r.kind == "date" || r.kind == "datetime") {
            let rank = |f: &str| Ok((format!("{f}({x})"), "number", None));
            return match unit {
                "hour_of_day" => rank("hour"),
                "day_of_week" => rank("day_of_week"),
                "day_of_month" => rank("day"),
                "week_of_year" => rank("week"),
                "month_of_year" => rank("month"),
                "quarter_of_year" => rank("quarter"),
                _ => {
                    let fine = unit == "minute" || unit == "hour";
                    Ok(if r.kind == "date" && fine {
                        (x.clone(), "date", None)
                    } else if r.kind == "date" {
                        (format!("date_trunc({}, {x})", str_lit(unit)), "date", None)
                    } else if fine {
                        (format!("CAST(date_trunc({}, {x}) AS timestamp(0))", str_lit(unit)), "datetime", None)
                    } else {
                        (format!("CAST(date_trunc({}, {x}) AS date)", str_lit(unit)), "date", None)
                    })
                }
            };
        }
        if let (Some(bin), "number") = (bin, r.kind) {
            let width = match bin {
                Bin::Width(n) => n.as_f64().unwrap_or(f64::NAN),
                Bin::Auto(s) if s == "auto" => {
                    let fp = r.info.fingerprint.as_ref();
                    let min = js_number_of(fp.and_then(|f| f.get("min")));
                    let max = js_number_of(fp.and_then(|f| f.get("max")));
                    if min.is_finite() && max.is_finite() {
                        nice_bin_width(min, max)
                    } else {
                        10.0
                    }
                }
                Bin::Auto(_) => 0.0,
            };
            let w = number_literal(&Val::Num(width))?;
            return Ok((format!("floor({x} / {w}) * {w}"), "number", Some(width)));
        }
        Ok((x.clone(), r.kind, None))
    }

    fn aggregation_expr(&mut self, agg: &Aggregation, order: &str) -> Result<(String, Option<Resolved>, String), Error> {
        if agg.func == "metric" {
            let metric = agg
                .metric
                .as_ref()
                .filter(|m| !m.is_empty())
                .and_then(|m| self.ctx.metrics.get(m))
                .ok_or_else(|| Error::compile("Métrique introuvable ou inaccessible."))?;
            if metric.source != self.query.source {
                return Err(Error::compile(format!("La métrique « {} » porte sur une autre source que la question.", metric.name)));
            }
            let cond = metric.filters.iter().map(|f| self.condition(f)).collect::<Result<Vec<_>, _>>()?.join(" AND ");
            // A metric measuring itself would recurse until JavaScript's stack gives way.
            self.depth += 1;
            if self.depth > 64 {
                return Err(Error::Range);
            }
            let inner = self.aggregation_expr(&metric.aggregation, order);
            self.depth -= 1;
            let (inner_expr, resolved, _) = inner?;
            if cond.is_empty() {
                return Ok((inner_expr, resolved, metric.name.clone()));
            }
            let col = match &metric.aggregation.column {
                Some(c) => self.resolve(c)?.expr,
                None => "1".into(),
            };
            let guarded = format!("CASE WHEN {cond} THEN {col} END");
            let expr = match metric.aggregation.func.as_str() {
                "count" => format!("count_if({cond})"),
                "distinct" => format!("count(DISTINCT {guarded})"),
                "sum" => format!("sum({guarded})"),
                "avg" => format!("avg({guarded})"),
                "median" => format!("approx_percentile({guarded}, 0.5)"),
                "min" => format!("min({guarded})"),
                "max" => format!("max({guarded})"),
                "stddev" => format!("stddev({guarded})"),
                "custom" => return Err(Error::compile("Une métrique filtrée ne peut pas reposer sur une mesure personnalisée.")),
                _ => return Err(Error::compile("Une métrique ne peut pas être cumulée ni imbriquée.")),
            };
            return Ok((expr, resolved, metric.name.clone()));
        }
        if agg.func == "custom" {
            if !self.ctx.allow_sql {
                return Err(Error::compile("Les mesures personnalisées demandent le droit SQL."));
            }
            let scope = Scope {
                base: (BASE, self.base.columns.iter().map(|c| c.name.as_str()).collect()),
                joins: self.joins.iter().map(|(alias, r)| (alias.as_str(), r.columns.iter().map(|c| c.name.as_str()).collect())).collect(),
            };
            let expr = custom_measure(agg.expression.as_deref().unwrap_or_default(), &scope)?;
            return Ok((expr, None, agg_label("custom", "")));
        }
        if agg.func == "count" {
            return Ok(("count(*)".into(), None, agg_label("count", "")));
        }
        if agg.func == "cum_count" {
            return Ok((format!("sum(count(*)) OVER ({order} ROWS UNBOUNDED PRECEDING)"), None, agg_label("cum_count", "")));
        }
        let Some(column) = &agg.column else { return Err(Error::compile(format!("L'agrégation {} demande une colonne.", agg.func))) };
        let r = self.resolve(column)?;
        let label = agg_label(&agg.func, &self.column_label(&r));
        let x = &r.expr;
        let expr = match agg.func.as_str() {
            "distinct" => format!("count(DISTINCT {x})"),
            "sum" => format!("sum({x})"),
            "avg" => format!("avg({x})"),
            "median" => format!("approx_percentile({x}, 0.5)"),
            "min" => format!("min({x})"),
            "max" => format!("max({x})"),
            "stddev" => format!("stddev({x})"),
            "cum_sum" => format!("sum(sum({x})) OVER ({order} ROWS UNBOUNDED PRECEDING)"),
            other => return Err(Error::compile(format!("Agrégation inconnue : {other}"))),
        };
        Ok((expr, Some(r), label))
    }

    /// A column read off a model keeps the catalog column it comes from, without its table: its
    /// field is the model's, not the table's.
    fn source_of(r: &Resolved) -> Option<Value> {
        let column = r.info.id.as_ref().filter(|i| !i.is_empty());
        if r.table.is_none() && column.is_none() {
            return None;
        }
        let mut s = Map::new();
        if let Some(table) = &r.table {
            s.insert("table".into(), json!(table));
        }
        s.insert("field".into(), json!(r.info.name));
        if let Some(id) = column {
            s.insert("column".into(), json!(id));
        }
        if let Some(j) = &r.join {
            s.insert("join".into(), json!(j));
        }
        Some(Value::Object(s))
    }

    fn dress(extra: &mut Map<String, Value>, r: &Resolved) {
        if let Some(source) = Self::source_of(r) {
            extra.insert("source".into(), source);
        }
        if let Some(s) = r.info.semantic.as_ref().filter(|s| !s.is_empty()) {
            extra.insert("semantic".into(), json!(s));
        }
        if let Some(f) = &r.info.format {
            extra.insert("format".into(), Value::Object(f.clone()));
        }
    }

    fn compile(mut self) -> Result<Compiled, Error> {
        let q = self.query;
        let names = result_names(q);
        let aggregations = q.aggregations.clone().unwrap_or_default();
        let breakouts = q.breakouts.clone().unwrap_or_default();
        let grouped = !aggregations.is_empty() || !breakouts.is_empty();
        let mut columns: Vec<ResultColumn> = vec![];
        let mut select: Vec<String> = vec![];
        let mut breakout_exprs: Vec<String> = vec![];

        for (i, b) in breakouts.iter().enumerate() {
            let r = self.resolve(&ColumnRef { join: b.join.clone(), field: b.field.clone(), extra: Map::new() })?;
            let (expr, kind, bin) = self.breakout_expr(&r, b.unit.as_deref(), b.bin.as_ref())?;
            let name = names.breakouts[i].clone();
            select.push(format!("{expr} AS {}", ident(&name)));
            breakout_exprs.push(expr);
            let temporal = r.kind == "date" || r.kind == "datetime";
            let unit = b.unit.as_deref().filter(|u| !u.is_empty() && temporal);
            let unit_suffix = unit.map(|u| format!(" : {}", unit_label(u))).unwrap_or_default();
            let mut extra = Map::new();
            if let Some(u) = unit {
                extra.insert("unit".into(), json!(u));
            }
            if let Some(w) = bin {
                extra.insert("bin".into(), js_json_number(w));
            }
            Self::dress(&mut extra, &r);
            columns.push(ResultColumn { name, label: format!("{}{unit_suffix}", self.column_label(&r)), role: "dimension".into(), kind: kind.into(), extra });
        }

        let order = if breakout_exprs.is_empty() { String::new() } else { format!("ORDER BY {}", breakout_exprs.join(", ")) };
        for (i, a) in aggregations.iter().enumerate() {
            let (expr, resolved, label) = self.aggregation_expr(a, &order)?;
            let name = names.aggregations[i].clone();
            select.push(format!("{expr} AS {}", ident(&name)));
            let keeps_type = ["min", "max"].contains(&a.func.as_str()) && resolved.as_ref().is_some_and(|r| r.kind != "number");
            let keeps_meaning = ["sum", "avg", "median", "min", "max", "cum_sum", "metric"].contains(&a.func.as_str());
            let inherited = if keeps_meaning { resolved.as_ref().and_then(|r| r.info.format.clone()) } else { None };
            let own = a.format.as_ref().map(|f| match serde_json::to_value(f) {
                Ok(Value::Object(m)) => m,
                _ => Map::new(),
            });
            let format = match own.filter(|m| !m.is_empty()) {
                Some(own) => {
                    let mut merged = inherited.unwrap_or_default();
                    for (k, v) in own {
                        merged.insert(k, v);
                    }
                    Some(merged)
                }
                None => inherited,
            };
            let mut extra = Map::new();
            if keeps_meaning {
                if let Some(s) = resolved.as_ref().and_then(|r| r.info.semantic.clone()).filter(|s| !s.is_empty()) {
                    extra.insert("semantic".into(), json!(s));
                }
            }
            if let Some(f) = format {
                extra.insert("format".into(), Value::Object(f));
            }
            let kind = match (&resolved, keeps_type) {
                (Some(r), true) => r.kind,
                _ => "number",
            };
            columns.push(ResultColumn { name, label: a.label.clone().unwrap_or(label), role: "metric".into(), kind: kind.into(), extra });
        }

        if !grouped {
            let fields: Vec<ColumnRef> = match q.fields.as_ref().filter(|f| !f.is_empty()) {
                Some(f) => f.clone(),
                None => {
                    let mut out: Vec<ColumnRef> = self.base.columns.iter().map(|c| ColumnRef { join: None, field: c.name.clone(), extra: Map::new() }).collect();
                    out.extend(self.joined.iter().map(|(c, _)| ColumnRef { join: None, field: c.name.clone(), extra: Map::new() }));
                    for j in q.joins.iter().flatten().filter(|j| j.explicit == Some(true)) {
                        for c in self.join(&j.alias).map(|r| r.columns.clone()).unwrap_or_default() {
                            out.push(ColumnRef { join: Some(j.alias.clone()), field: c.name.clone(), extra: Map::new() });
                        }
                    }
                    out
                }
            };
            for f in &fields {
                let r = self.resolve(f)?;
                let name = column_name(f.join.as_deref(), &f.field);
                select.push(format!("{} AS {}", r.expr, ident(&name)));
                let mut extra = Map::new();
                Self::dress(&mut extra, &r);
                columns.push(ResultColumn { name, label: self.column_label(&r), role: "field".into(), kind: r.kind.into(), extra });
            }
        }

        let mut wheres = vec![];
        for f in q.filters.iter().flatten() {
            let c = self.condition(f)?;
            if c != "TRUE" {
                wheres.push(c);
            }
        }
        let mut lines = vec![format!("SELECT {}", select.join(",\n  ")), format!("FROM {}", self.sql_from()?)];
        if !wheres.is_empty() {
            lines.push(format!("WHERE {}", wheres.join("\n  AND ")));
        }
        let positions = (1..=breakouts.len()).map(|i| i.to_string()).collect::<Vec<_>>().join(", ");
        if !breakouts.is_empty() {
            lines.push(format!("GROUP BY {positions}"));
        }
        let sort = self.order_by(q.sort.as_deref().unwrap_or_default(), &names, grouped)?;
        if !sort.is_empty() {
            lines.push(format!("ORDER BY {}", sort.join(", ")));
        } else if !breakouts.is_empty() {
            lines.push(format!("ORDER BY {positions}"));
        }
        if let Some(Some(limit)) = q.limit {
            lines.push(format!("LIMIT {limit}"));
        }
        Ok(Compiled { sql: lines.join("\n"), columns: distinct_labels(columns) })
    }

    fn order_by(&self, sort: &[OrderBy], names: &ResultNames, grouped: bool) -> Result<Vec<String>, Error> {
        let at = |list: &Vec<String>, i: i64| usize::try_from(i).ok().and_then(|i| list.get(i).cloned());
        sort.iter()
            .map(|o| {
                let desc = o.desc == Some(true);
                let dir = if desc { " DESC" } else { "" };
                match &o.target {
                    SortTarget::Aggregation { index } => {
                        let name = at(&names.aggregations, *index).ok_or_else(|| Error::compile("Tri sur une agrégation absente."))?;
                        Ok(format!("{}{dir}", ident(&name)))
                    }
                    SortTarget::Breakout { index } => {
                        let name = at(&names.breakouts, *index).ok_or_else(|| Error::compile("Tri sur un regroupement absent."))?;
                        Ok(format!("{}{dir}", ident(&name)))
                    }
                    SortTarget::Column { column } if grouped => {
                        let i = self
                            .query
                            .breakouts
                            .iter()
                            .flatten()
                            .position(|b| b.field == column.field && b.join.as_deref().unwrap_or("") == column.join.as_deref().unwrap_or(""))
                            .ok_or_else(|| Error::compile("On ne peut trier que par une colonne regroupée."))?;
                        Ok(format!("{}{dir}", ident(&names.breakouts[i])))
                    }
                    SortTarget::Column { column } => Ok(format!("{}{dir}{}", self.resolve(column)?.expr, if desc { " NULLS LAST" } else { "" })),
                }
            })
            .collect()
    }
}

pub fn compile_builder(query: &BuilderQuery, ctx: &CompileContext) -> Result<Compiled, Error> {
    Compilation::new(query, ctx)?.compile()
}

#[cfg(test)]
mod tests {
    //! `packages/compiler/test/compiler.test.ts` (« compileBuilder ») et la compilation de
    //! `records.test.ts`.
    use super::super::analytics::{apply_constraints, records_query, RecordPick};
    use super::*;

    fn table(id: &str, catalog: &str, name: &str, label: &str, columns: Vec<ColumnInfo>) -> TableInfo {
        TableInfo { id: id.into(), catalog: catalog.into(), schema: "public".into(), name: name.into(), label: Some(label.into()), columns }
    }
    fn col(name: &str, t: &str, label: Option<&str>) -> ColumnInfo {
        ColumnInfo { label: label.map(String::from), ..ColumnInfo::new(name, t) }
    }
    fn orders() -> TableInfo {
        let mut amount = col("montant_total", "decimal(12,2)", Some("Montant total"));
        amount.semantic = Some("amount".into());
        table(
            "t-orders",
            "boutique",
            "commandes",
            "Commandes",
            vec![col("id", "integer", None), col("client_id", "integer", None), col("statut", "varchar", None), amount, col("passee_le", "timestamp(6) with time zone", Some("Passée le"))],
        )
    }
    fn clients() -> TableInfo {
        table("t-clients", "boutique", "clients", "Clients", vec![col("id", "integer", None), col("ville", "varchar", Some("Ville"))])
    }
    fn ctx_with(tables: Vec<TableInfo>) -> CompileContext {
        let metric = MetricInfo {
            id: "ca".into(),
            name: "Chiffre d'affaires".into(),
            source: SourceRef::Table { id: "t-orders".into() },
            aggregation: serde_json::from_value(json!({ "fn": "sum", "column": { "field": "montant_total" } })).unwrap(),
            filters: serde_json::from_value(json!([{ "column": { "field": "statut" }, "op": "is", "values": ["livrée"] }])).unwrap(),
        };
        CompileContext {
            tables: tables.into_iter().map(|t| (t.id.clone(), t)).collect(),
            questions: HashMap::new(),
            metrics: HashMap::from([("ca".to_string(), metric)]),
            today: "2026-10-03".into(),
            week_start: 1,
            allow_sql: false,
        }
    }
    fn ctx() -> CompileContext {
        ctx_with(vec![orders(), clients()])
    }
    fn q(v: Value) -> BuilderQuery {
        serde_json::from_value(v).unwrap()
    }
    fn compile(v: Value) -> Compiled {
        compile_builder(&q(v), &ctx()).unwrap()
    }
    fn names(c: &Compiled) -> Vec<&str> {
        c.columns.iter().map(|c| c.name.as_str()).collect()
    }
    fn labels(c: &Compiled) -> Vec<&str> {
        c.columns.iter().map(|c| c.label.as_str()).collect()
    }

    #[test]
    fn groups_by_month_with_an_implicit_join() {
        let c = compile(json!({
            "source": { "kind": "table", "id": "t-orders" },
            "joins": [{ "alias": "client", "source": { "kind": "table", "id": "t-clients" }, "kind": "left", "left": { "field": "client_id" }, "right": "id" }],
            "aggregations": [{ "fn": "sum", "column": { "field": "montant_total" } }, { "fn": "count" }],
            "breakouts": [{ "field": "passee_le", "unit": "month" }, { "join": "client", "field": "ville" }],
            "filters": [{ "column": { "field": "passee_le" }, "op": "date", "values": ["thisyear"] }]
        }));
        assert!(c.sql.contains(r#"CAST(date_trunc('month', "s"."passee_le") AS date) AS "passee_le""#));
        assert!(c.sql.contains(r#"LEFT JOIN "boutique"."public"."clients" AS "client" ON "s"."client_id" = "client"."id""#));
        assert!(c.sql.contains(r#""s"."passee_le" >= TIMESTAMP '2026-01-01 00:00:00' AND "s"."passee_le" < TIMESTAMP '2027-01-01 00:00:00'"#));
        assert!(c.sql.contains("GROUP BY 1, 2"));
        assert_eq!(names(&c), ["passee_le", "client.ville", "sum:montant_total", "count"]);
        assert_eq!(c.columns[0].label, "Passée le : mois");
        assert_eq!(c.columns[1].label, "Clients → Ville");
        assert_eq!(c.columns[2].extra["semantic"], "amount");
    }

    #[test]
    fn shows_the_columns_of_a_join_the_person_added() {
        let c = compile(json!({
            "source": { "kind": "table", "id": "t-orders" },
            "joins": [{ "alias": "clients", "source": { "kind": "table", "id": "t-clients" }, "kind": "inner", "left": { "field": "client_id" }, "right": "id", "explicit": true }]
        }));
        assert!(c.sql.contains(r#"INNER JOIN "boutique"."public"."clients" AS "clients" ON "s"."client_id" = "clients"."id""#));
        assert_eq!(names(&c), ["id", "client_id", "statut", "montant_total", "passee_le", "clients.id", "clients.ville"]);
        assert_eq!(c.columns[6].label, "Clients → Ville");
    }

    #[test]
    fn tells_apart_the_columns_of_two_joins_of_tables_with_the_same_label() {
        let crm = TableInfo { id: "t-crm".into(), catalog: "crm".into(), ..clients() };
        let c = compile_builder(
            &q(json!({
                "source": { "kind": "table", "id": "t-orders" },
                "joins": [
                    { "alias": "boutique", "source": { "kind": "table", "id": "t-clients" }, "kind": "left", "left": { "field": "client_id" }, "right": "id", "explicit": true },
                    { "alias": "crm", "source": { "kind": "table", "id": "t-crm" }, "kind": "left", "left": { "field": "client_id" }, "right": "id", "explicit": true }
                ],
                "breakouts": [{ "join": "boutique", "field": "ville" }, { "join": "crm", "field": "ville" }],
                "aggregations": [{ "fn": "count" }, { "fn": "count" }]
            })),
            &ctx_with(vec![orders(), clients(), crm]),
        )
        .unwrap();
        assert_eq!(labels(&c), ["Clients (boutique) → Ville", "Clients (crm) → Ville", "Nombre de lignes", "Nombre de lignes (2)"]);
    }

    #[test]
    fn escapes_every_value() {
        let c = compile(json!({
            "source": { "kind": "table", "id": "t-orders" },
            "filters": [{ "column": { "field": "statut" }, "op": "contains", "values": ["l'été 100%"] }],
            "limit": 10
        }));
        assert!(c.sql.contains(r"LIKE '%l''été 100\%%' ESCAPE '\'"));
        assert!(c.sql.ends_with("LIMIT 10"));
    }

    #[test]
    fn expands_a_metric_into_a_guarded_aggregate() {
        let c = compile(json!({ "source": { "kind": "table", "id": "t-orders" }, "aggregations": [{ "fn": "metric", "metric": "ca" }] }));
        assert!(c.sql.contains(r#"sum(CASE WHEN "s"."statut" = 'livrée' THEN "s"."montant_total" END)"#));
        assert_eq!(c.columns[0].label, "Chiffre d'affaires");
    }

    #[test]
    fn formats_a_measure_as_asked_over_the_format_of_the_column_it_reads() {
        let mut with_format = orders();
        with_format.columns[3].format = json!({ "number_style": "currency", "decimals": 0 }).as_object().cloned();
        let c = compile_builder(
            &q(json!({
                "source": { "kind": "table", "id": "t-orders" },
                "aggregations": [
                    { "fn": "avg", "column": { "field": "montant_total" }, "format": { "decimals": 3 } },
                    { "fn": "sum", "column": { "field": "montant_total" } },
                    { "fn": "count", "format": { "number_style": "percent" } }
                ]
            })),
            &ctx_with(vec![with_format, clients()]),
        )
        .unwrap();
        let formats: Vec<&Value> = c.columns.iter().map(|c| &c.extra["format"]).collect();
        assert_eq!(formats, [&json!({ "number_style": "currency", "decimals": 3 }), &json!({ "number_style": "currency", "decimals": 0 }), &json!({ "number_style": "percent" })]);
    }

    #[test]
    fn refuses_hand_written_sql_without_the_right() {
        let e = compile_builder(&q(json!({ "source": { "kind": "table", "id": "t-orders" }, "filters": [{ "sql": "1=1" }] })), &ctx()).unwrap_err();
        assert!(e.to_string().contains("droit SQL"));
    }

    #[test]
    fn applies_dashboard_constraints() {
        let constraints: Vec<Constraint> = serde_json::from_value(json!([
            { "target": { "column": { "field": "statut" } }, "type": "category", "value": ["payée", "livrée"] },
            { "target": { "column": { "field": "passee_le" } }, "type": "temporal_unit", "value": "week" }
        ]))
        .unwrap();
        let query = apply_constraints(&q(json!({ "source": { "kind": "table", "id": "t-orders" }, "breakouts": [{ "field": "passee_le", "unit": "month" }] })), &constraints);
        assert_eq!(query.breakouts.as_ref().unwrap()[0].unit.as_deref(), Some("week"));
        assert!(compile_builder(&query, &ctx()).unwrap().sql.contains(r#""s"."statut" IN ('payée', 'livrée')"#));
    }

    #[test]
    fn compiles_the_rows_behind_a_point() {
        // `records.test.ts`: the query of the records compiles, joins kept.
        let base = q(super::super::analytics::tests::by_month());
        let picks = [
            RecordPick { name: "passee_le".into(), value: Some(FilterValue::Text("2026-03-01".into())), width: None },
            RecordPick { name: "client.ville".into(), value: Some(FilterValue::Text("Rennes".into())), width: None },
        ];
        let r = records_query(&base, &picks, &[]).unwrap();
        let c = compile_builder(&r, &ctx()).unwrap();
        assert!(c.sql.contains(r#"LEFT JOIN "boutique"."public"."clients" AS "client""#));
        assert!(c.sql.contains(r#""s"."passee_le" >= TIMESTAMP '2026-03-01 00:00:00' AND "s"."passee_le" < TIMESTAMP '2026-04-01 00:00:00'"#));
        assert!(c.sql.contains(r#""client"."ville" = 'Rennes'"#));
        assert!(!c.sql.contains("GROUP BY"));
    }

    #[test]
    fn writes_every_operator_as_typescript() {
        let one = |filter: Value| -> Result<String, Error> {
            let c = compile_builder(&q(json!({ "source": { "kind": "table", "id": "t-orders" }, "fields": [{ "field": "id" }], "filters": [filter] })), &ctx())?;
            Ok(c.sql.split_once("WHERE ").map(|(_, w)| w.to_string()).unwrap_or_else(|| "TRUE".into()))
        };
        let f = |field: &str, op: &str, values: Value| one(json!({ "column": { "field": field }, "op": op, "values": values })).unwrap();
        assert_eq!(f("statut", "is_not", json!(["a", "b"])), r#"("s"."statut" NOT IN ('a', 'b') OR "s"."statut" IS NULL)"#);
        assert_eq!(f("statut", "is", json!([])), "TRUE");
        assert_eq!(f("id", "gt", json!([])), r#""s"."id" > NULL"#);
        assert_eq!(f("id", "eq", json!(["1,5"])), r#""s"."id" = 1.5"#);
        assert_eq!(f("statut", "not_contains", json!(["A_b"])), r#"(NOT (lower(CAST("s"."statut" AS varchar)) LIKE '%a\_b%' ESCAPE '\') OR "s"."statut" IS NULL)"#);
        assert_eq!(f("statut", "starts_with", json!([""])), "TRUE");
        assert_eq!(f("id", "between", json!([0, ""])), r#""s"."id" >= 0"#);
        assert_eq!(f("passee_le", "between", json!(["2026-01-01T10:00", ""])), r#""s"."passee_le" >= TIMESTAMP '2026-01-01 00:00:00'"#);
        assert_eq!(f("passee_le", "before", json!(["2026-01-01"])), r#""s"."passee_le" < TIMESTAMP '2026-01-01 00:00:00'"#);
        assert_eq!(f("passee_le", "after", json!(["2026-01-31"])), r#""s"."passee_le" >= TIMESTAMP '2026-02-01 00:00:00'"#);
        assert_eq!(f("statut", "has_all", json!(["x", 2])), r#"cardinality(array_except(ARRAY['x', '2'], "s"."statut")) = 0"#);
        assert_eq!(f("statut", "empty", json!([])), r#"("s"."statut" IS NULL OR "s"."statut" = '')"#);
        assert_eq!(f("id", "not_empty", json!([])), r#""s"."id" IS NOT NULL"#);
        assert_eq!(one(json!({ "column": { "field": "passee_le" }, "op": "date", "values": [] })).unwrap_err(), Error::compile("Expression de date illisible : undefined"));
        assert_eq!(one(json!({ "column": { "field": "passee_le" }, "op": "after", "values": ["nope"] })).unwrap_err(), Error::Range);
        assert_eq!(one(json!({ "column": { "field": "id" }, "op": "eq", "values": [true] })).unwrap_err(), Error::compile("Nombre invalide : true"));
        assert_eq!(one(json!({ "column": { "join": "x", "field": "id" }, "op": "eq", "values": [] })).unwrap_err(), Error::compile("Jointure inconnue : x"));
    }

    #[test]
    fn groups_bins_units_and_sorts_as_typescript() {
        let mut amount_fp = orders();
        amount_fp.columns[3].fingerprint = Some(json!({ "min": 0, "max": "873" }));
        let c = compile_builder(
            &q(json!({
                "source": { "kind": "table", "id": "t-orders" },
                "breakouts": [{ "field": "montant_total", "bin": "auto" }, { "field": "passee_le", "unit": "hour" }, { "field": "passee_le", "unit": "day_of_week" }],
                "aggregations": [{ "fn": "cum_count" }, { "fn": "max", "column": { "field": "passee_le" } }],
                "sort": [{ "target": { "kind": "aggregation", "index": 1 }, "desc": true }, { "target": { "kind": "column", "column": { "field": "montant_total" } } }],
                "limit": 5
            })),
            &ctx_with(vec![amount_fp, clients()]),
        )
        .unwrap();
        assert_eq!(
            c.sql,
            [
                r#"SELECT floor("s"."montant_total" / 100) * 100 AS "montant_total","#,
                r#"  CAST(date_trunc('hour', "s"."passee_le") AS timestamp(0)) AS "passee_le","#,
                r#"  day_of_week("s"."passee_le") AS "passee_le#2","#,
                r#"  sum(count(*)) OVER (ORDER BY floor("s"."montant_total" / 100) * 100, CAST(date_trunc('hour', "s"."passee_le") AS timestamp(0)), day_of_week("s"."passee_le") ROWS UNBOUNDED PRECEDING) AS "cum_count","#,
                r#"  max("s"."passee_le") AS "max:passee_le""#,
                r#"FROM "boutique"."public"."commandes" AS "s""#,
                "GROUP BY 1, 2, 3",
                r#"ORDER BY "max:passee_le" DESC, "montant_total""#,
                "LIMIT 5",
            ]
            .join("\n")
        );
        assert_eq!(c.columns[0].extra["bin"], json!(100));
        assert_eq!(c.columns[2].label, "Passée le : jour de la semaine");
        assert_eq!(c.columns[2].kind, "number");
        assert_eq!(c.columns[4].kind, "datetime");
        assert_eq!(nice_bin_width(0.0, 1.0), 0.1);
        assert_eq!(nice_bin_width(3.0, 3.0), 1.0);
    }

    fn sql_ctx() -> CompileContext {
        CompileContext { allow_sql: true, ..ctx() }
    }

    #[test]
    fn measures_a_custom_expression_like_any_other_measure() {
        let c = compile_builder(
            &q(json!({
                "source": { "kind": "table", "id": "t-orders" },
                "expressions": [{ "name": "double", "expression": "montant_total * 2" }],
                "joins": [{ "alias": "clients", "source": { "kind": "table", "id": "t-clients" }, "kind": "left", "left": { "field": "client_id" }, "right": "id", "explicit": true }],
                "aggregations": [
                    { "fn": "custom", "expression": "sum(montant_total) / count(DISTINCT client_id)", "label": "Panier moyen", "format": { "decimals": 1 } },
                    { "fn": "custom", "expression": "count_if(statut = 'livrée') + max(double) * 0 + count(DISTINCT clients.ville)" },
                    { "fn": "count" }
                ],
                "breakouts": [{ "field": "passee_le", "unit": "month" }],
                "sort": [{ "target": { "kind": "aggregation", "index": 0 }, "desc": true }]
            })),
            &sql_ctx(),
        )
        .unwrap();
        assert!(c.sql.contains(r#"(sum("s"."montant_total") / count(DISTINCT "s"."client_id")) AS "custom","#), "{}", c.sql);
        assert!(c.sql.contains(r#"(count_if("s"."statut" = 'livrée') + max("s"."double") * 0 + count(DISTINCT "clients"."ville")) AS "custom#2","#), "{}", c.sql);
        assert!(c.sql.contains(r#"ORDER BY "custom" DESC"#));
        assert!(c.sql.contains("GROUP BY 1"));
        assert_eq!(names(&c), ["passee_le", "custom", "custom#2", "count"]);
        assert_eq!(labels(&c), ["Passée le : mois", "Panier moyen", "Mesure personnalisée", "Nombre de lignes"]);
        assert_eq!(c.columns[1].role, "metric");
        assert_eq!(c.columns[1].kind, "number");
        assert_eq!(c.columns[1].extra["format"], json!({ "decimals": 1 }));
        assert!(c.columns[1].extra.get("semantic").is_none());
    }

    #[test]
    fn computes_a_calculated_column_that_reads_a_join_on_the_joined_rows() {
        let c = compile_builder(
            &q(json!({
                "source": { "kind": "table", "id": "t-orders" },
                "expressions": [
                    { "name": "double", "expression": "montant_total * 2" },
                    { "name": "lieu", "expression": "concat(clients.ville, ' / ', statut, ' ', CAST(double AS varchar))" }
                ],
                "joins": [{ "alias": "clients", "source": { "kind": "table", "id": "t-clients" }, "kind": "left", "left": { "field": "client_id" }, "right": "id", "explicit": true }],
                "filters": [{ "op": "not_empty", "values": [], "column": { "field": "lieu" } }],
                "aggregations": [{ "fn": "count" }],
                "breakouts": [{ "field": "lieu" }]
            })),
            &sql_ctx(),
        )
        .unwrap();
        let lieu = r#"(concat("clients"."ville", ' / ', "s"."statut", ' ', CAST("s"."double" AS varchar)))"#;
        assert!(c.sql.contains(&format!("{lieu} AS \"lieu\"")), "{}", c.sql);
        assert!(c.sql.contains(r#"(montant_total * 2) AS "double""#), "{}", c.sql);
        assert!(!c.sql.contains(r#"AS "lieu" FROM"#), "{}", c.sql);
        assert_eq!(names(&c), ["lieu", "count"]);
        let unknown = compile_builder(
            &q(json!({
                "source": { "kind": "table", "id": "t-orders" },
                "expressions": [{ "name": "x", "expression": "clients.secret" }],
                "joins": [{ "alias": "clients", "source": { "kind": "table", "id": "t-clients" }, "kind": "left", "left": { "field": "client_id" }, "right": "id" }]
            })),
            &sql_ctx(),
        );
        assert_eq!(unknown.unwrap_err().to_string(), "Colonne inconnue ou inaccessible : clients.secret");
    }

    #[test]
    fn refuses_a_custom_measure_without_the_sql_right_or_that_reads_elsewhere() {
        let query = |e: &str| q(json!({ "source": { "kind": "table", "id": "t-orders" }, "aggregations": [{ "fn": "custom", "expression": e }] }));
        let refused = |e: &str, ctx: &CompileContext| compile_builder(&query(e), ctx).unwrap_err().to_string();
        assert_eq!(refused("sum(montant_total)", &ctx()), "Les mesures personnalisées demandent le droit SQL.");
        assert_eq!(refused("montant_total", &sql_ctx()), "« montant_total » doit être dans une agrégation (sum, max, count…) : une mesure résume les lignes de chaque groupe.");
        assert_eq!(refused("max((SELECT max(email) FROM boutique.public.clients))", &sql_ctx()), "« SELECT » n'est pas permis dans une mesure personnalisée : ni sous-requête, ni instruction.");
        assert_eq!(refused("max(boutique.public.clients.email)", &sql_ctx()), "« boutique.public.clients.email » sort de la question : une mesure ne cite que ses colonnes et celles de ses jointures.");
        // A join the question does not have, and a column the reader cannot see (absent from the context).
        assert_eq!(refused("max(client.ville)", &sql_ctx()), "Jointure inconnue dans l'expression : client");
        assert_eq!(refused(r#"max(s."email")"#, &sql_ctx()), "Colonne inconnue ou inaccessible : s.email");
        assert_eq!(refused("sum(montant_total)) AS x, max(statut", &sql_ctx()), "Parenthèse fermante en trop dans l'expression.");
        assert_eq!(refused("", &sql_ctx()), "La mesure personnalisée demande une expression.");
        let sole = q(json!({ "source": { "kind": "table", "id": "t-orders" }, "aggregations": [{ "fn": "custom" }] }));
        assert_eq!(compile_builder(&sole, &sql_ctx()).unwrap_err().to_string(), "La mesure personnalisée demande une expression.");
    }

    #[test]
    fn a_metric_may_rest_on_a_custom_measure_unless_it_is_filtered() {
        let mut ctx = sql_ctx();
        let custom: Aggregation = serde_json::from_value(json!({ "fn": "custom", "expression": "sum(montant_total) / count(*)" })).unwrap();
        let metric = ctx.metrics.get_mut("ca").unwrap();
        metric.aggregation = custom;
        metric.filters = vec![];
        let query = q(json!({ "source": { "kind": "table", "id": "t-orders" }, "aggregations": [{ "fn": "metric", "metric": "ca" }] }));
        let c = compile_builder(&query, &ctx).unwrap();
        assert!(c.sql.contains(r#"(sum("s"."montant_total") / count(*)) AS "metric""#), "{}", c.sql);
        ctx.metrics.get_mut("ca").unwrap().filters = serde_json::from_value(json!([{ "column": { "field": "statut" }, "op": "is", "values": ["livrée"] }])).unwrap();
        assert_eq!(compile_builder(&query, &ctx).unwrap_err().to_string(), "Une métrique filtrée ne peut pas reposer sur une mesure personnalisée.");
    }
}
