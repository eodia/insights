//! Petits équivalents JavaScript dont les modules ont besoin : `String(v)`, `localeCompare`,
//! le texte d'une erreur Trino comme `err.message`.

use eodia_base::db::{self, Param, Row};
use eodia_base::jsnum::js_to_string;
use eodia_base::trino::{self, Statement, TrinoError, TrinoResult};
use eodia_base::{AppError, AppState, Shared};
use serde_json::Value;
use std::cmp::Ordering;
use unicode_normalization::UnicodeNormalization;

/// `String(v ?? '')`: `undefined` and `null` read as empty.
pub fn js_str(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.as_f64().map(js_to_string).unwrap_or_else(|| n.to_string()),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Array(a)) => a.iter().map(|x| if x.is_null() { String::new() } else { js_str(Some(x)) }).collect::<Vec<_>>().join(","),
        Some(Value::Object(_)) => "[object Object]".into(),
    }
}

/// `String(v)` (`null` → `"null"`), for values read from Trino rows.
pub fn js_string(v: &Value) -> String {
    match v {
        Value::Null => "null".into(),
        other => js_str(Some(other)),
    }
}

/// `Number(v)`: what JavaScript makes of a value Trino returned.
pub fn js_num(v: &Value) -> f64 {
    match v {
        Value::Null => 0.0,
        Value::Bool(b) => f64::from(u8::from(*b)),
        Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        Value::String(s) => eodia_base::jsnum::js_number(s).unwrap_or(f64::NAN),
        _ => f64::NAN,
    }
}

/// A number as JSON the way `JSON.stringify` writes it (`NaN` → `null`, `3.0` → `3`).
pub fn num_json(n: f64) -> Value {
    eodia_base::jsnum::js_json_number(n)
}

/// `s.normalize('NFD').replace(/[\u0300-\u036f]/g, '')`.
pub fn strip_accents(s: &str) -> String {
    s.nfd().filter(|c| !('\u{0300}'..='\u{036f}').contains(c)).collect()
}

/// An approximation of `a.localeCompare(b)` (ICU root collation): accents and case are secondary.
pub fn locale_compare(a: &str, b: &str) -> Ordering {
    let key = |s: &str| -> Vec<char> { strip_accents(s).to_lowercase().chars().filter(|c| c.is_alphanumeric() || c.is_whitespace()).collect() };
    let (ka, kb) = (key(a), key(b));
    ka.cmp(&kb)
        .then_with(|| strip_accents(a).to_lowercase().cmp(&strip_accents(b).to_lowercase()))
        .then_with(|| {
            // Lower case first, as ICU.
            let la: Vec<bool> = a.chars().map(|c| c.is_uppercase()).collect();
            let lb: Vec<bool> = b.chars().map(|c| c.is_uppercase()).collect();
            la.cmp(&lb)
        })
        .then_with(|| a.cmp(b))
}

/// `err.message` of a Trino failure, as `trino.ts` words it.
pub fn trino_message(err: &TrinoError, timeout_ms: u64) -> String {
    match err {
        TrinoError::Query { message, .. } => message.clone(),
        TrinoError::Cancelled => "Requête annulée.".into(),
        TrinoError::Timeout(_) => format!("Délai dépassé ({timeout_ms} ms) en attendant le coordinateur Trino."),
        TrinoError::Connection(m) => m.clone(),
    }
}

/// A Trino failure that escapes a route: Node's `onError` answers 500.
pub fn trino_internal(err: &TrinoError, timeout_ms: u64) -> AppError {
    eodia_base::error::internal(trino_message(err, timeout_ms))
}

/// The value as an object, or an empty one.
pub fn obj(v: Option<&Value>) -> serde_json::Map<String, Value> {
    v.and_then(Value::as_object).cloned().unwrap_or_default()
}

pub fn s(v: Option<&Value>) -> &str {
    v.and_then(Value::as_str).unwrap_or_default()
}

// ── Catalogue et Trino, comme `core.db` et `core.engine.run` ─────────────────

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
pub fn text<'a>(r: &'a Row, k: &str) -> Option<&'a str> {
    r.get(k).and_then(Value::as_str)
}

/// A text column, empty when null or absent.
pub fn txt(r: &Row, k: &str) -> String {
    text(r, k).unwrap_or_default().to_string()
}

/// A column as JSON, `null` when absent.
pub fn val(r: &Row, k: &str) -> Value {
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

/// The strings of a JSON array (`?? []`).
pub fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array).map(|a| a.iter().map(|x| js_str(Some(x))).collect()).unwrap_or_default()
}

/// `s.trim()`: JavaScript's white space and line terminators.
pub fn js_trim(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
}

/// A `bytea` as node-pg gives it (`{ type: 'Buffer', data: [...] }`), as bytes.
pub fn buffer(v: Option<&Value>) -> Option<Vec<u8>> {
    let data = v?.get("data")?.as_array()?;
    Some(data.iter().map(|b| b.as_u64().unwrap_or(0) as u8).collect())
}

/// `core.engine.run(sql, { timeoutMs })`: a statement of the service itself, without credentials.
pub async fn run_service(st: &Shared, sql: &str, timeout_ms: u64) -> Result<TrinoResult, TrinoError> {
    let user = st.cfg.trino_service_user.clone();
    let mut s = Statement::new(sql, &user);
    s.timeout_ms = timeout_ms;
    s.extra_credential = Some(vec![]);
    trino::run_statement(st.clone(), s).await
}

/// `core.engine.run(sql, { user, timeoutMs })`: under a person's identity (their credentials too).
pub async fn run_as(st: &Shared, sql: &str, user: &str, timeout_ms: u64) -> Result<TrinoResult, TrinoError> {
    if user == st.cfg.trino_service_user {
        return run_service(st, sql, timeout_ms).await;
    }
    let mut s = Statement::new(sql, user);
    s.timeout_ms = timeout_ms;
    trino::run_statement(st.clone(), s).await
}

/// `notHere(core, actor, 'datasource', id, what)`: a source of another space the person also
/// belongs to says which; otherwise it is simply not found.
pub async fn not_here(st: &AppState, actor: &eodia_base::Actor, id: &str, what: &str) -> AppError {
    let row = one(st, "SELECT x.workspace_id, w.name FROM datasource x JOIN workspace w ON w.id = x.workspace_id WHERE x.id = $1", &eodia_base::params![id])
        .await
        .ok()
        .flatten();
    if let Some(r) = row {
        let ws = txt(&r, "workspace_id");
        let name = txt(&r, "name");
        if ws != actor.workspace_id && actor.via == eodia_base::Via::Session {
            if let Ok(snap) = st.snapshot().await {
                if eodia_base::decide::user_of(&snap, &eodia_base::decide::principal(&actor.user_id, &ws)).is_some() {
                    return AppError::new("OTHER_WORKSPACE", format!("Cet élément est dans l’espace « {name} »."))
                        .with_details(serde_json::json!({ "workspace": { "id": ws, "name": name } }));
                }
            }
        }
    }
    eodia_base::error::not_found(Some(what))
}

/// `humanize` (`@eodia/compiler`): `order_items` → « Order items ».
pub fn humanize(name: &str) -> String {
    static CAMEL: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new("([a-z])([A-Z])").unwrap());
    static SEP: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"[_\-.]+").unwrap());
    let s = CAMEL.replace_all(name, "$1 $2");
    let s = SEP.replace_all(&s, " ");
    let s = js_trim(&s).to_lowercase();
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn humanizes_as_the_compiler() {
        assert_eq!(humanize("order_items"), "Order items");
        assert_eq!(humanize("createdAt"), "Created at");
        assert_eq!(humanize("__id"), "Id");
        assert_eq!(humanize("a.b-c"), "A b c");
    }

    #[test]
    fn strings_as_javascript() {
        assert_eq!(js_str(Some(&json!(5432))), "5432");
        assert_eq!(js_str(Some(&json!(1.5))), "1.5");
        assert_eq!(js_str(None), "");
        assert_eq!(js_string(&Value::Null), "null");
        assert_eq!(strip_accents("Électricité"), "Electricite");
    }

    #[test]
    fn compares_as_locale_compare() {
        let mut v = vec!["b", "A", "a", "é", "e", "Z"];
        v.sort_by(|a, b| locale_compare(a, b));
        assert_eq!(v, vec!["a", "A", "b", "e", "é", "Z"]);
    }
}
