//! Questions SQL (`packages/compiler/src/variables.ts`) : variables `{{nom}}`, sections
//! optionnelles `[[ … ]]`, snippets `{{snippet: nom}}`. Une variable devient toujours un littéral
//! échappé (ou, pour une variable `filter`, une condition entière) : la valeur saisie ne peut
//! jamais changer la forme de la requête.

use super::analytics::{has_value, js_string, num_text, param_at, param_string, param_strings, parameter_has_value};
use super::builder::like_pattern;
use super::dates::{add_days, resolve_date_expression};
use super::Error;
use eodia_base::rows::{date_literal, number_literal, str_lit, timestamp_literal, Val};
use eodia_contracts::types::{Constraint, ParameterTarget, ParameterValue, SqlVariable};
use regex::{Captures, Regex};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::OnceLock;

fn variable_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\{\{\s*([A-Za-z_][A-Za-z0-9_]*)\s*\}\}").unwrap())
}

fn optional_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?s)\[\[(.*?)\]\]").unwrap())
}

fn snippet_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\{\{\s*snippet:\s*([^}]+?)\s*\}\}").unwrap())
}

/// `str.replace(re, fn)` where `fn` may throw.
fn try_replace(re: &Regex, text: &str, mut f: impl FnMut(&Captures) -> Result<String, Error>) -> Result<String, Error> {
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for c in re.captures_iter(text) {
        let m = c.get(0).expect("match");
        out.push_str(&text[last..m.start()]);
        out.push_str(&f(&c)?);
        last = m.end();
    }
    out.push_str(&text[last..]);
    Ok(out)
}

/// Replaces `{{snippet: nom}}` by the snippet's text (one level: a snippet cites no snippet).
pub fn expand_snippets(sql: &str, snippet: impl Fn(&str) -> Option<String>) -> Result<String, Error> {
    try_replace(snippet_re(), sql, |c| {
        let name = c[1].trim();
        let text = snippet(name).ok_or_else(|| Error::compile(format!("Snippet introuvable : {name}")))?;
        Ok(snippet_re().replace_all(&text, "").into_owned())
    })
}

pub fn snippet_names(sql: &str) -> Vec<String> {
    snippet_re().captures_iter(sql).map(|c| c[1].trim().to_string()).collect()
}

/// `String(Array.isArray(value) ? value[0] ?? '' : value)`.
fn first(value: &ParameterValue) -> String {
    match value {
        ParameterValue::Text(s) => s.clone(),
        ParameterValue::Texts(v) => v.first().cloned().unwrap_or_default(),
        ParameterValue::Numbers(v) => v.first().cloned().flatten().map(|n| num_text(&n)).unwrap_or_default(),
        ParameterValue::Other(Value::Array(v)) => v.first().filter(|e| !e.is_null()).map(js_string).unwrap_or_default(),
        other => param_string(other),
    }
}

/// `(Array.isArray(value) ? value : [value]).map((v) => str(String(v)))`.
fn quoted(value: &ParameterValue) -> Vec<String> {
    param_strings(value).iter().map(|s| str_lit(s)).collect()
}

fn is_list(value: &ParameterValue) -> bool {
    matches!(value, ParameterValue::Texts(_) | ParameterValue::Numbers(_) | ParameterValue::Other(Value::Array(_)))
}

fn literal(variable: &SqlVariable, value: &ParameterValue, today: &str, week_start: u8) -> Result<String, Error> {
    match variable.kind.as_str() {
        "number" => Ok(number_literal(&Val::Str(first(value)))?),
        "date" => {
            let span = resolve_date_expression(&first(value), today, week_start);
            let Some(start) = span.and_then(|s| s.start) else {
                return Err(Error::compile(format!("Date illisible pour {{{{{}}}}}", variable.name)));
            };
            Ok(date_literal(&start)?)
        }
        _ if !is_list(value) => Ok(str_lit(&param_string(value))),
        _ => {
            let all = quoted(value);
            if all.is_empty() {
                return Err(Error::compile(format!("Aucune valeur pour {{{{{}}}}}", variable.name)));
            }
            Ok(all.join(", "))
        }
    }
}

/// One bound of a number filter: `None` for `null`, `undefined` or `''`.
fn bound(value: &ParameterValue, i: usize) -> Option<Val> {
    match param_at(value, i)? {
        Value::Null => None,
        Value::String(s) if s.is_empty() => None,
        Value::String(s) => Some(Val::Str(s)),
        Value::Number(n) => Some(Val::Num(n.as_f64().unwrap_or(f64::NAN))),
        other => Some(Val::Str(js_string(&other))),
    }
}

/// `{{nom}}` of a `filter` variable: a whole condition on its column, TRUE without value.
fn filter_condition(variable: &SqlVariable, value: Option<&ParameterValue>, today: &str, week_start: u8, constraint: Option<&Constraint>) -> Result<String, Error> {
    static COLUMN: OnceLock<Regex> = OnceLock::new();
    let name = &variable.name;
    let Some(col) = variable.column.as_deref().filter(|c| !c.is_empty()) else {
        return Err(Error::compile(format!("La variable {{{{{name}}}}} n'a pas de colonne.")));
    };
    if !COLUMN.get_or_init(|| Regex::new(r#"^[A-Za-z0-9_."\s]+$"#).unwrap()).is_match(col) {
        return Err(Error::compile(format!("Colonne invalide pour {{{{{name}}}}} : {col}")));
    }
    let Some(value) = value.filter(|v| parameter_has_value(Some(v))) else { return Ok("TRUE".into()) };
    let kind = variable.column_kind.as_deref().unwrap_or("text");
    if kind == "date" || kind == "datetime" {
        let span = resolve_date_expression(&first(value), today, week_start).ok_or_else(|| Error::compile(format!("Date illisible pour {{{{{name}}}}}")))?;
        let mut out = vec![];
        let (start, end) = (span.start.filter(|s| !s.is_empty()), span.end.filter(|s| !s.is_empty()));
        if kind == "date" {
            if let Some(s) = start {
                out.push(format!("{col} >= {}", date_literal(&s)?));
            }
            if let Some(e) = end {
                out.push(format!("{col} <= {}", date_literal(&e)?));
            }
        } else {
            if let Some(s) = start {
                out.push(format!("{col} >= {}", timestamp_literal(&s)?));
            }
            if let Some(e) = end {
                out.push(format!("{col} < {}", timestamp_literal(&add_days(&e, 1)?)?));
            }
        }
        return Ok(if out.is_empty() { "TRUE".into() } else { format!("({})", out.join(" AND ")) });
    }
    if kind == "number" {
        let op = constraint.and_then(|c| c.operator.as_deref()).unwrap_or("eq");
        let (lo, hi) = (bound(value, 0), bound(value, 1));
        if op == "between" {
            let mut out = vec![];
            if let Some(lo) = lo {
                out.push(format!("{col} >= {}", number_literal(&lo)?));
            }
            if let Some(hi) = hi {
                out.push(format!("{col} <= {}", number_literal(&hi)?));
            }
            return Ok(if out.is_empty() { "TRUE".into() } else { format!("({})", out.join(" AND ")) });
        }
        let Some(lo) = lo else { return Ok("TRUE".into()) };
        let sign = match op {
            "gte" => ">=",
            "lte" => "<=",
            _ => "=",
        };
        return Ok(format!("{col} {sign} {}", number_literal(&lo)?));
    }
    if constraint.is_some_and(|c| c.kind == "text") {
        return Ok(format!("lower(CAST({col} AS varchar)) LIKE {}", like_pattern(&first(value), "contains")));
    }
    Ok(format!("{col} IN ({})", quoted(value).join(", ")))
}

/// The SQL actually run: optional sections whose variables have no value are dropped, the
/// others lose their brackets; each variable becomes a literal.
pub fn render_sql(
    sql: &str,
    variables: &[SqlVariable],
    values: &HashMap<String, ParameterValue>,
    today: &str,
    week_start: u8,
    constraints: &[Constraint],
) -> Result<String, Error> {
    let by_name = |name: &str| variables.iter().find(|v| v.name == name);
    let from_constraint = |name: &str| {
        constraints.iter().rev().find(|c| matches!(&c.target, ParameterTarget::Variable { variable } if variable == name))
    };
    let value_of = |name: &str| -> Result<Option<ParameterValue>, Error> {
        if let Some(c) = from_constraint(name) {
            if has_value(Some(&c.value))? {
                return Ok(Some(c.value.clone()));
            }
        }
        if let Some(v) = values.get(name) {
            if has_value(Some(v))? {
                return Ok(Some(v.clone()));
            }
        }
        match by_name(name).and_then(|v| v.default.clone().flatten()) {
            Some(d) if has_value(Some(&d))? => Ok(Some(d)),
            _ => Ok(None),
        }
    };

    // Optional sections first: kept only when every variable they cite has a value.
    let with_sections = try_replace(optional_re(), sql, |c| {
        let inner = &c[1];
        let mut complete = true;
        for m in variable_re().captures_iter(inner) {
            if !(by_name(&m[1]).is_some_and(|v| v.kind == "filter") || value_of(&m[1])?.is_some()) {
                complete = false;
                break;
            }
        }
        Ok(if complete { inner.to_string() } else { String::new() })
    })?;

    try_replace(variable_re(), &with_sections, |c| {
        let name = &c[1];
        let fallback;
        let variable = match by_name(name) {
            Some(v) => v,
            None => {
                fallback = SqlVariable {
                    name: name.into(),
                    label: name.into(),
                    kind: "text".into(),
                    required: None,
                    default: None,
                    column: None,
                    column_kind: None,
                    extra: Default::default(),
                };
                &fallback
            }
        };
        let value = value_of(name)?;
        if variable.kind == "filter" {
            return filter_condition(variable, value.as_ref(), today, week_start, from_constraint(name));
        }
        let Some(value) = value else { return Err(Error::compile(format!("La variable {{{{{name}}}}} demande une valeur."))) };
        literal(variable, &value, today, week_start)
    })
}

/// Native SQL, through the source's `system.query` table function.
pub use crate::run::native_sql;
/// Trino refuses a trailing `;`.
pub use crate::run::clean_statement;

/// Whether a statement only reads: the engine is read-only for people anyway (OPA).
pub fn is_read_statement(sql: &str) -> bool {
    static LINE: OnceLock<Regex> = OnceLock::new();
    static BLOCK: OnceLock<Regex> = OnceLock::new();
    static READ: OnceLock<Regex> = OnceLock::new();
    let s = LINE.get_or_init(|| Regex::new(r"--[^\n]*").unwrap()).replace_all(sql, "");
    let s = BLOCK.get_or_init(|| Regex::new(r"(?s)/\*.*?\*/").unwrap()).replace_all(&s, "");
    let s = s.trim().to_lowercase();
    READ.get_or_init(|| Regex::new(r"^(select|with|show|describe|explain|values|table)\b").unwrap()).is_match(&s)
}

#[cfg(test)]
mod tests {
    //! `packages/compiler/test/compiler.test.ts`, « renderSql ».
    use super::*;
    use serde_json::{json, Value};

    fn vars(v: Value) -> Vec<SqlVariable> {
        serde_json::from_value(v).unwrap()
    }
    fn values(v: Value) -> HashMap<String, ParameterValue> {
        super::super::analytics::params_of(Some(&v))
    }
    fn render(sql: &str, v: Value, vals: Value) -> Result<String, Error> {
        render_sql(sql, &vars(v), &values(vals), "2026-10-03", 1, &[])
    }

    #[test]
    fn drops_optional_sections_without_value_and_quotes_the_others() {
        let sql = "SELECT * FROM t WHERE 1=1 [[AND statut = {{statut}}]] [[AND n > {{n}}]]";
        let out = render(sql, json!([{ "name": "statut", "label": "Statut", "type": "text" }, { "name": "n", "label": "N", "type": "number" }]), json!({ "statut": "a'b" }));
        assert_eq!(out.unwrap(), "SELECT * FROM t WHERE 1=1 AND statut = 'a''b' ");
    }

    #[test]
    fn turns_a_filter_variable_into_a_condition() {
        let sql = "SELECT * FROM t WHERE {{periode}}";
        let v = json!([{ "name": "periode", "label": "Période", "type": "filter", "column": "passee_le", "column_kind": "date" }]);
        assert_eq!(render(sql, v.clone(), json!({})).unwrap(), "SELECT * FROM t WHERE TRUE");
        assert_eq!(
            render(sql, v, json!({ "periode": "2026-03" })).unwrap(),
            "SELECT * FROM t WHERE (passee_le >= DATE '2026-03-01' AND passee_le <= DATE '2026-03-31')"
        );
    }

    #[test]
    fn refuses_a_non_number() {
        assert!(render("SELECT {{n}}", json!([{ "name": "n", "label": "N", "type": "number" }]), json!({ "n": "1; DROP" })).is_err());
    }

    #[test]
    fn wraps_native_sql() {
        assert_eq!(native_sql("boutique", "select 'x';"), r#"SELECT * FROM TABLE("boutique".system.query(query => 'select ''x'''))"#);
    }

    #[test]
    fn reads_defaults_constraints_and_lists_as_typescript() {
        let v = json!([
            { "name": "villes", "label": "V", "type": "text", "default": ["Brest", "Rennes"] },
            { "name": "jour", "label": "J", "type": "date", "default": "lastmonth" },
            { "name": "n", "label": "N", "type": "filter", "column": "\"montant\"", "column_kind": "number" },
            { "name": "q", "label": "Q", "type": "filter", "column": "nom" }
        ]);
        let constraints: Vec<Constraint> = serde_json::from_value(json!([
            { "target": { "variable": "n" }, "type": "number", "operator": "between", "value": [10, null] },
            { "target": { "variable": "q" }, "type": "text", "value": "a_b" }
        ]))
        .unwrap();
        let out = render_sql("{{villes}} {{jour}} {{ n }} {{q}} {{autre}}", &vars(v.clone()), &values(json!({ "autre": ["x", "y"] })), "2026-10-03", 1, &constraints).unwrap();
        assert_eq!(out, r#"'Brest', 'Rennes' DATE '2026-09-01' ("montant" >= 10) lower(CAST(nom AS varchar)) LIKE '%a\_b%' ESCAPE '\' 'x', 'y'"#);
        assert_eq!(render("{{q}}", v.clone(), json!({ "q": ["a", "b"] })).unwrap(), "nom IN ('a', 'b')");
        assert_eq!(render("{{x}}", json!([]), json!({})).unwrap_err(), Error::compile("La variable {{x}} demande une valeur."));
        assert_eq!(render("{{x}}", json!([{ "name": "x", "label": "X", "type": "filter" }]), json!({})).unwrap_err(), Error::compile("La variable {{x}} n'a pas de colonne."));
        assert_eq!(
            render("{{x}}", json!([{ "name": "x", "label": "X", "type": "filter", "column": "a;b" }]), json!({})).unwrap_err(),
            Error::compile("Colonne invalide pour {{x}} : a;b")
        );
        assert_eq!(render("{{d}}", json!([{ "name": "d", "label": "D", "type": "date" }]), json!({ "d": "~2026-01-01" })).unwrap_err(), Error::compile("Date illisible pour {{d}}"));
        assert_eq!(render("{{n}}", json!([{ "name": "n", "label": "N", "type": "number" }]), json!({ "n": [3, null] })).unwrap(), "3");
        assert_eq!(render("[[a {{x}}]]b", json!([{ "name": "x", "label": "X", "type": "text" }]), json!({ "x": "  " })).unwrap(), "b");
    }

    #[test]
    fn expands_snippets_and_reads_statements() {
        let lookup = |n: &str| (n == "actifs").then(|| "actif = TRUE {{snippet: autre}}".to_string());
        assert_eq!(expand_snippets("SELECT 1 WHERE {{ snippet: actifs }}", lookup).unwrap(), "SELECT 1 WHERE actif = TRUE ");
        assert_eq!(expand_snippets("{{snippet:x}}", lookup).unwrap_err(), Error::compile("Snippet introuvable : x"));
        assert_eq!(snippet_names("{{snippet: a }} {{snippet:b}}"), ["a", "b"]);
        assert!(is_read_statement("-- hello\n/* x */ WITH a AS (SELECT 1) SELECT * FROM a"));
        assert!(!is_read_statement("delete from t"));
    }
}
