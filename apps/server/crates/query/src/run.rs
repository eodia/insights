//! Les briques de `packages/core/src/query/run.ts` que le moteur ([`crate::engine`]) et le
//! compilateur partagent : instruction nettoyée, SQL natif, recherche dans une table, colonnes
//! d'un résultat SQL, valeurs normalisées, erreurs de Trino traduites, annulation.

use eodia_base::jsnum::{js_json, js_json_number, js_number};
use eodia_base::rows::{ident, kind_of_trino_type, str_lit};
use eodia_base::state::Shared;
use eodia_base::trino::{self, TrinoError};
use eodia_base::{Actor, AppError};
use regex::Regex;
use serde_json::{json, Value};
use std::sync::OnceLock;

/// `cleanStatement`: Trino refuses a trailing `;`.
pub fn clean_statement(sql: &str) -> String {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r";+\s*$").unwrap());
    re.replace(sql.trim(), "").trim().to_string()
}

/// `nativeSql`: through the source's `system.query` table function.
pub fn native_sql(catalog: &str, sql: &str) -> String {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r";+\s*$").unwrap());
    let inner = re.replace(sql.trim(), "");
    format!("SELECT * FROM TABLE({}.system.query(query => {}))", ident(catalog), str_lit(&inner))
}

/// `searched`: only the rows where one of the columns holds the text, whatever the case.
pub fn searched(sql: &str, text: &str, columns: &[String]) -> String {
    let literal = format!("'{}'", text.to_lowercase().replace('\'', "''"));
    let holds: Vec<String> = columns
        .iter()
        .map(|c| format!("strpos(lower(try(CAST(\"{}\" AS varchar))), {literal}) > 0", c.replace('"', "\"\"")))
        .collect();
    format!("SELECT * FROM (\n{sql}\n) AS \"__search\" WHERE {}", holds.join(" OR "))
}

/// `humanize` (`packages/compiler/src/builder.ts`).
pub fn humanize(name: &str) -> String {
    static CAMEL: OnceLock<Regex> = OnceLock::new();
    static SEP: OnceLock<Regex> = OnceLock::new();
    let camel = CAMEL.get_or_init(|| Regex::new(r"([a-z])([A-Z])").unwrap());
    let sep = SEP.get_or_init(|| Regex::new(r"[_\-.]+").unwrap());
    let spaced = camel.replace_all(name, "$1 $2");
    let spaced = sep.replace_all(&spaced, " ").trim().to_lowercase();
    let mut chars = spaced.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// `sqlColumns`: homonyms `name#2`, labels made readable then told apart (`Name (2)`).
pub fn sql_columns(columns: &[(String, String)]) -> Vec<Value> {
    let mut seen: std::collections::HashMap<&str, usize> = Default::default();
    let mut labels: std::collections::HashMap<String, usize> = Default::default();
    columns
        .iter()
        .map(|(name, ty)| {
            let n = seen.entry(name.as_str()).or_insert(0);
            *n += 1;
            let kind = kind_of_trino_type(ty);
            let label = humanize(name);
            let l = labels.entry(label.clone()).or_insert(0);
            *l += 1;
            json!({
                "name": if *n == 1 { name.clone() } else { format!("{name}#{n}") },
                "label": if *l == 1 { label } else { format!("{label} ({l})") },
                "role": "field",
                "type": if kind == "other" { "text" } else { kind },
            })
        })
        .collect()
}

/// `normalize`: numbers as numbers, instants as ISO text.
pub fn normalize(value: Value, kind: &str) -> Value {
    static STAMP: OnceLock<Regex> = OnceLock::new();
    static MILLIS: OnceLock<Regex> = OnceLock::new();
    match (kind, value) {
        (_, Value::Null) => Value::Null,
        ("number", Value::String(s)) => match js_number(&s).filter(|n| n.is_finite()) {
            Some(n) => js_json_number(n),
            None => Value::String(s),
        },
        ("number", Value::Bool(b)) => js_json_number(if b { 1.0 } else { 0.0 }),
        ("datetime", Value::String(s)) => {
            let stamp = STAMP.get_or_init(|| Regex::new(r"^(\d{4}-\d{2}-\d{2}) (\d{2}:\d{2}:\d{2}(?:\.\d+)?)(?: (.+))?$").unwrap());
            let millis = MILLIS.get_or_init(|| Regex::new(r"(\.\d{3})\d+$").unwrap());
            match stamp.captures(&s) {
                Some(c) => Value::String(format!("{}T{}", &c[1], millis.replace(&c[2], "$1"))),
                None => Value::String(s),
            }
        }
        (_, v) => js_json(v),
    }
}

pub(crate) fn map_error(err: TrinoError, timeout_ms: u64) -> AppError {
    static OWNER: OnceLock<Regex> = OnceLock::new();
    static DENIED: OnceLock<Regex> = OnceLock::new();
    static DENIED_PREFIX: OnceLock<Regex> = OnceLock::new();
    static UNAVAILABLE: OnceLock<Regex> = OnceLock::new();
    let timeout = || AppError::new("QUERY_TIMEOUT", format!("La requête a dépassé {} s.", (timeout_ms as f64 / 1000.0).round()));
    match err {
        TrinoError::Cancelled => AppError::new("QUERY_CANCELLED", "Requête annulée."),
        TrinoError::Timeout(_) => timeout(),
        TrinoError::Query { message, location } => {
            let owner = OWNER.get_or_init(|| {
                Regex::new(r"(?is)View owner does not have sufficient privileges.*?(?:catalog ([\w-]+)|selects from ([\w-]+)\.)").unwrap()
            });
            if let Some(c) = owner.captures(&message) {
                if let Some(read) = c.get(1).or_else(|| c.get(2)) {
                    let read = read.as_str();
                    return AppError::new(
                        "DATA_ACCESS_DENIED",
                        format!("Cette vue lit le catalogue « {read} » avec les droits de son propriétaire, inconnu ici : autorisez-le dans « Propriétaires de vues » de la source qui contient la vue (onglet Connexion) — et, si « {read} » n’est pas encore là, ajoutez-le comme catalogue technique de cette source."),
                    );
                }
            }
            if DENIED.get_or_init(|| Regex::new(r"(?i)Access Denied").unwrap()).is_match(&message) {
                let rest = DENIED_PREFIX.get_or_init(|| Regex::new(r"(?i)^Access Denied:\s*").unwrap()).replace(&message, "");
                return AppError::new("DATA_ACCESS_DENIED", format!("Accès aux données refusé : {rest}"));
            }
            let e = AppError::new("QUERY_FAILED", message);
            match location {
                Some((line, column)) => e.with_details(json!({ "location": { "line": line, "column": column } })),
                None => e,
            }
        }
        TrinoError::Connection(message) => {
            if message.contains("Délai dépassé") {
                timeout()
            } else if UNAVAILABLE.get_or_init(|| Regex::new(r"coordinateur Trino|ECONNREFUSED|joindre").unwrap()).is_match(&message) {
                AppError::new("ENGINE_UNAVAILABLE", message)
            } else {
                AppError::new("QUERY_FAILED", message)
            }
        }
    }
}

/// Removes the execution from the running ones however the request ends.
pub(crate) struct Registered<'a> {
    pub(crate) st: &'a Shared,
    pub(crate) key: Option<String>,
}

impl Drop for Registered<'_> {
    fn drop(&mut self) {
        if let Some(k) = &self.key {
            self.st.running.lock().unwrap().remove(k);
        }
    }
}

/// Trino restarted and lost its catalogs: Node recreates them, then runs the query again.
pub(crate) fn catalog_missing(message: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)Catalog '([^']+)' (?:not found|does not exist)").unwrap()).is_match(message)
}

/// `cancelExecution`: whether an execution of the caller's ran, now cancelled.
pub async fn cancel(st: &Shared, actor: &Actor, execution_id: &str) -> bool {
    let key = format!("{}:{execution_id}", actor.user_id);
    let (token, slot) = {
        let running = st.running.lock().unwrap();
        let Some(r) = running.get(&key) else { return false };
        (r.cancel.clone(), r.query_id.clone())
    };
    token.cancel();
    let id = slot.lock().unwrap().clone();
    if let Some(id) = id {
        trino::cancel_query(st, &id).await;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_sql_as_the_compiler() {
        assert_eq!(clean_statement("  select 1 ;; \n"), "select 1");
        assert_eq!(native_sql("pg", "select 'a';"), "SELECT * FROM TABLE(\"pg\".system.query(query => 'select ''a'''))");
        assert_eq!(
            searched("select 1", "O'Br", &["a\"b".into(), "c".into()]),
            "SELECT * FROM (\nselect 1\n) AS \"__search\" WHERE strpos(lower(try(CAST(\"a\"\"b\" AS varchar))), 'o''br') > 0 OR strpos(lower(try(CAST(\"c\" AS varchar))), 'o''br') > 0"
        );
    }

    #[test]
    fn names_columns_as_node() {
        assert_eq!(humanize("customerId"), "Customer id");
        assert_eq!(humanize("created_at"), "Created at");
        assert_eq!(humanize("__x"), "X");
        let cols = sql_columns(&[("name".into(), "varchar".into()), ("name".into(), "varchar".into()), ("total".into(), "decimal(10,2)".into()), ("x".into(), "unknown".into())]);
        assert_eq!(cols[1], json!({ "name": "name#2", "label": "Name (2)", "role": "field", "type": "text" }));
        assert_eq!(cols[2]["type"], "number");
        assert_eq!(cols[3]["type"], "text");
    }

    #[test]
    fn normalizes_values_as_node() {
        assert_eq!(normalize(json!("12.50"), "number"), json!(12.5));
        assert_eq!(normalize(json!("NaN"), "number"), json!("NaN"));
        assert_eq!(normalize(json!("2024-01-02 03:04:05.123456 UTC"), "datetime"), json!("2024-01-02T03:04:05.123"));
        assert_eq!(normalize(json!("2024-01-02 03:04:05"), "datetime"), json!("2024-01-02T03:04:05"));
        assert_eq!(normalize(json!(2.0), "number"), json!(2));
        assert_eq!(normalize(Value::Null, "number"), Value::Null);
    }
}
