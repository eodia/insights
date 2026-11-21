//! Règles de ligne → expression SQL rendue à Trino (`packages/compiler/src/rows.ts`, `sql.ts`),
//! et ce qu'elles lisent de `@eodia/contracts` (`substituteAttributes`, `kindOfTrinoType`).

use crate::jsnum::{js_number, js_to_string};
use crate::snapshot::{RowCondition, SnapRowPolicy};
use regex::Regex;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::OnceLock;

#[derive(Debug, Clone, PartialEq)]
pub struct CompileError(pub String);

pub fn ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

pub fn str_lit(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

/// The kind of a Trino type: `decimal(10,2)` → number, `timestamp(3) with time zone` → datetime.
pub fn kind_of_trino_type(t: &str) -> &'static str {
    let t = t.to_lowercase();
    let starts = |prefixes: &[&str]| prefixes.iter().any(|p| t.starts_with(p));
    if starts(&["tinyint", "smallint", "integer", "int", "bigint", "real", "double", "decimal"]) {
        "number"
    } else if starts(&["varchar", "char", "uuid", "ipaddress", "varbinary"]) {
        "text"
    } else if t == "date" {
        "date"
    } else if t.starts_with("timestamp") {
        "datetime"
    } else if t.starts_with("time") {
        "time"
    } else if t == "boolean" {
        "boolean"
    } else if t == "json" || starts(&["row", "array", "map"]) {
        "json"
    } else {
        "other"
    }
}

fn attribute_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\{\{\s*user\.([A-Za-z_][A-Za-z0-9_]*)\s*\}\}").unwrap())
}

/// A string or a number: what a row rule's value holds.
#[derive(Debug, Clone)]
pub enum Val {
    Str(String),
    Num(f64),
}

impl Val {
    fn text(&self) -> String {
        match self {
            Val::Str(s) => s.clone(),
            Val::Num(n) => js_to_string(*n),
        }
    }
}

/// `{{user.x}}` replaced by the reader's attribute; `None` when one is missing — it closes.
pub fn substitute_attributes(value: &Val, attributes: &HashMap<String, String>) -> Option<Val> {
    let Val::Str(s) = value else { return Some(value.clone()) };
    let mut missing = false;
    let out = attribute_re().replace_all(s, |c: &regex::Captures| match attributes.get(&c[1]) {
        Some(v) => v.clone(),
        None => {
            missing = true;
            String::new()
        }
    });
    if missing {
        None
    } else {
        Some(Val::Str(out.into_owned()))
    }
}

fn day_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\d{4}-\d{2}-\d{2}$").unwrap())
}

fn stamp_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\d{4}-\d{2}-\d{2}[ T]\d{2}:\d{2}(:\d{2}(\.\d{1,9})?)?$").unwrap())
}

fn ascii_digits(re: &Regex, s: &str) -> bool {
    // JS `\d` is ASCII only, the regex crate's is Unicode: check both.
    re.is_match(s) && s.is_ascii()
}

pub fn date_literal(day: &str) -> Result<String, CompileError> {
    if !ascii_digits(day_re(), day) {
        return Err(CompileError(format!("Date invalide : {day}")));
    }
    Ok(format!("DATE {}", str_lit(day)))
}

pub fn timestamp_literal(value: &str) -> Result<String, CompileError> {
    let v = if ascii_digits(day_re(), value) { format!("{value} 00:00:00") } else { value.replacen('T', " ", 1) };
    if !ascii_digits(stamp_re(), &v) {
        return Err(CompileError(format!("Horodatage invalide : {value}")));
    }
    Ok(format!("TIMESTAMP {}", str_lit(&v)))
}

pub fn number_literal(value: &Val) -> Result<String, CompileError> {
    let n = match value {
        Val::Num(n) => Some(*n),
        Val::Str(s) => js_number(&s.replacen(',', ".", 1)),
    };
    match n {
        Some(n) if n.is_finite() => Ok(js_to_string(n)),
        _ => Err(CompileError(format!("Nombre invalide : {}", value.text()))),
    }
}

/// A literal for any value, by what the column holds.
pub fn literal_for(kind: &str, value: &Val) -> Result<String, CompileError> {
    match kind {
        "number" => number_literal(value),
        "boolean" => {
            let v = value.text().to_lowercase();
            Ok(if v == "true" || v == "1" || v == "oui" { "TRUE".into() } else { "FALSE".into() })
        }
        "date" => date_literal(&value.text().chars().take(10).collect::<String>()),
        "datetime" => timestamp_literal(&value.text()),
        _ => Ok(str_lit(&value.text())),
    }
}

fn condition_sql(
    c: &RowCondition,
    column_type: &dyn Fn(&str) -> Option<String>,
    attributes: &HashMap<String, String>,
) -> Result<String, CompileError> {
    let Some(t) = column_type(&c.column) else {
        return Err(CompileError(format!("Règle de ligne : colonne inconnue {}", c.column)));
    };
    let kind = kind_of_trino_type(&t);
    let col = ident(&c.column);
    if c.op == "empty" {
        return Ok(format!("{col} IS NULL"));
    }
    if c.op == "not_empty" {
        return Ok(format!("{col} IS NOT NULL"));
    }
    let mut values = vec![];
    for raw in &c.values {
        let raw = match raw {
            Value::String(s) => Val::Str(s.clone()),
            Value::Number(n) => Val::Num(n.as_f64().unwrap_or(f64::NAN)),
            _ => return Err(CompileError("Valeur de règle illisible".into())),
        };
        // A missing attribute closes: never a row by default.
        let Some(v) = substitute_attributes(&raw, attributes) else { return Ok("FALSE".into()) };
        // An attribute may hold several values, separated by commas: `region = Bretagne,Normandie`.
        let pieces = match (&raw, &v) {
            (Val::Str(r), Val::Str(s)) if r.contains("{{") => s.split(',').map(|x| Val::Str(x.trim().to_string())).collect(),
            _ => vec![v],
        };
        for p in &pieces {
            values.push(literal_for(kind, p)?);
        }
    }
    if values.is_empty() {
        return Ok("FALSE".into());
    }
    let first = &values[0];
    Ok(match c.op.as_str() {
        "eq" | "in" => {
            if values.len() == 1 {
                format!("{col} = {first}")
            } else {
                format!("{col} IN ({})", values.join(", "))
            }
        }
        "ne" | "not_in" => {
            if values.len() == 1 {
                format!("{col} <> {first}")
            } else {
                format!("{col} NOT IN ({})", values.join(", "))
            }
        }
        "gt" => format!("{col} > {first}"),
        "gte" => format!("{col} >= {first}"),
        "lt" => format!("{col} < {first}"),
        "lte" => format!("{col} <= {first}"),
        "contains" => format!("strpos(lower(CAST({col} AS varchar)), lower({first})) > 0"),
        other => return Err(CompileError(format!("Opérateur inconnu : {other}"))),
    })
}

/// One rule as a condition; FALSE when it cites an attribute the reader lacks.
pub fn row_policy_sql(
    policy: &SnapRowPolicy,
    column_type: &dyn Fn(&str) -> Option<String>,
    attributes: &HashMap<String, String>,
) -> Result<String, CompileError> {
    let parts = policy
        .conditions
        .iter()
        .map(|c| condition_sql(c, column_type, attributes))
        .collect::<Result<Vec<_>, _>>()?;
    if parts.is_empty() {
        return Ok("TRUE".into());
    }
    Ok(format!("({})", parts.join(if policy.any { " OR " } else { " AND " })))
}

/// The rules of several groups: a person sees the rows any one of them lets through.
pub fn union_of_policies(expressions: &[String]) -> String {
    match expressions.len() {
        0 => "TRUE".into(),
        1 => expressions[0].clone(),
        _ => format!("({})", expressions.join(" OR ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn policy(any: bool, conditions: Value) -> SnapRowPolicy {
        let conditions = conditions
            .as_array()
            .unwrap()
            .iter()
            .map(|c| RowCondition {
                column: c["column"].as_str().unwrap().into(),
                op: c["op"].as_str().unwrap().into(),
                values: c["values"].as_array().cloned().unwrap_or_default(),
            })
            .collect();
        SnapRowPolicy { any, conditions }
    }

    fn types(name: &str) -> Option<String> {
        match name {
            "region" => Some("varchar".into()),
            "ca" => Some("decimal(12,2)".into()),
            "jour" => Some("date".into()),
            "actif" => Some("boolean".into()),
            _ => None,
        }
    }

    #[test]
    fn compiles_conditions() {
        let attrs = HashMap::from([("region".to_string(), "Bretagne, Normandie".to_string())]);
        let p = policy(false, json!([{ "column": "region", "op": "in", "values": ["{{user.region}}"] }, { "column": "ca", "op": "gte", "values": ["1 000,5".replace(' ', "")] }]));
        assert_eq!(row_policy_sql(&p, &types, &attrs).unwrap(), "(\"region\" IN ('Bretagne', 'Normandie') AND \"ca\" >= 1000.5)");
        let p = policy(true, json!([{ "column": "jour", "op": "lt", "values": ["2024-05-01T10:00"] }, { "column": "actif", "op": "eq", "values": ["oui"] }, { "column": "region", "op": "contains", "values": ["O'Neil"] }]));
        assert_eq!(
            row_policy_sql(&p, &types, &attrs).unwrap(),
            "(\"jour\" < DATE '2024-05-01' OR \"actif\" = TRUE OR strpos(lower(CAST(\"region\" AS varchar)), lower('O''Neil')) > 0)"
        );
    }

    #[test]
    fn closes_on_what_it_cannot_read() {
        let attrs = HashMap::new();
        let p = policy(false, json!([{ "column": "region", "op": "eq", "values": ["{{ user.region }}"] }]));
        assert_eq!(row_policy_sql(&p, &types, &attrs).unwrap(), "(FALSE)");
        let p = policy(false, json!([{ "column": "gone", "op": "eq", "values": ["x"] }]));
        assert!(row_policy_sql(&p, &types, &attrs).is_err());
        let p = policy(false, json!([{ "column": "ca", "op": "eq", "values": ["abc"] }]));
        assert!(row_policy_sql(&p, &types, &attrs).is_err());
        let p = policy(false, json!([{ "column": "region", "op": "empty", "values": [] }]));
        assert_eq!(row_policy_sql(&p, &types, &attrs).unwrap(), "(\"region\" IS NULL)");
        assert_eq!(union_of_policies(&[]), "TRUE");
        assert_eq!(union_of_policies(&["a".into(), "b".into()]), "(a OR b)");
    }

    #[test]
    fn reads_trino_types() {
        assert_eq!(kind_of_trino_type("decimal(10,2)"), "number");
        assert_eq!(kind_of_trino_type("timestamp(3) with time zone"), "datetime");
        assert_eq!(kind_of_trino_type("time(3)"), "time");
        assert_eq!(kind_of_trino_type("varchar(10)"), "text");
        assert_eq!(kind_of_trino_type("array(varchar)"), "json");
        // As in TypeScript, `^int` also takes `interval …` for a number.
        assert_eq!(kind_of_trino_type("interval day to second"), "number");
        assert_eq!(kind_of_trino_type("hyperloglog"), "other");
    }
}
