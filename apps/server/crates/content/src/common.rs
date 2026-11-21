//! Petits outils partagés : requêtes au catalogue une à une (comme le pool de Node), lecture
//! des lignes et des valeurs JSON à la manière de JavaScript.

use eodia_base::db::{self, Param, Row};
use eodia_base::{AppError, AppState};
use serde_json::{Map, Value};

pub async fn many(st: &AppState, sql: &str, params: &[Param]) -> Result<Vec<Row>, AppError> {
    let c = st.db().await?;
    db::many(&c, sql, params).await
}

pub async fn one(st: &AppState, sql: &str, params: &[Param]) -> Result<Option<Row>, AppError> {
    let c = st.db().await?;
    db::one(&c, sql, params).await
}

pub async fn exec(st: &AppState, sql: &str, params: &[Param]) -> Result<u64, AppError> {
    let c = st.db().await?;
    db::exec(&c, sql, params).await
}

/// A text column, `None` when null or absent.
pub fn text<'a>(r: &'a Map<String, Value>, k: &str) -> Option<&'a str> {
    r.get(k).and_then(Value::as_str)
}

/// A column as JSON, `null` when absent.
pub fn val(r: &Map<String, Value>, k: &str) -> Value {
    r.get(k).cloned().unwrap_or(Value::Null)
}

/// JavaScript's truthiness.
pub fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

/// `a ?? b`: the value when present and not null.
pub fn present(v: Option<&Value>) -> Option<&Value> {
    v.filter(|x| !x.is_null())
}

/// An array of a JSON value, empty when it is none.
pub fn arr(v: Option<&Value>) -> &[Value] {
    v.and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[])
}

/// The length JavaScript gives a string (UTF-16 code units).
pub fn js_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// `s.slice(0, n)` in UTF-16 code units (a surrogate pair is not cut).
pub fn js_slice(s: &str, n: usize) -> String {
    let mut units = 0;
    let mut out = String::new();
    for ch in s.chars() {
        units += ch.len_utf16();
        if units > n {
            break;
        }
        out.push(ch);
    }
    out
}

/// `s.trim()`: JavaScript's white space and line terminators.
pub fn js_trim(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
}

/// The keys of an object, as `Object.keys`.
pub fn keys(v: &Value) -> Vec<Value> {
    v.as_object().map(|m| m.keys().map(|k| Value::from(k.as_str())).collect()).unwrap_or_default()
}

/// `{ ...a }` without some keys.
pub fn without(v: &Value, drop: &[&str]) -> Map<String, Value> {
    let mut m = v.as_object().cloned().unwrap_or_default();
    for k in drop {
        m.shift_remove(*k);
    }
    m
}

/// A person by id from `summary_of`, as JSON (`null` when unknown).
pub fn person(users: &std::collections::HashMap<String, Row>, id: Option<&str>) -> Value {
    id.filter(|s| !s.is_empty()).and_then(|i| users.get(i)).map(|r| Value::Object(r.clone())).unwrap_or(Value::Null)
}
