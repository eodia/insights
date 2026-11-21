//! `apps/mcp/src/format.ts` : des tableaux markdown compacts, que l'assistant lit sans mal et
//! qui tiennent dans son contexte (50 lignes au plus).

use crate::js::{get, items, join, slice16, sv, truthy, utf16_len};
use serde_json::Value;
use unicode_normalization::char::is_combining_mark;
use unicode_normalization::UnicodeNormalization;

pub const MAX_ROWS: usize = 50;

/// A cell on one line: pipes escaped, line breaks flattened, long texts cut. `None` is
/// `undefined`.
pub fn cell(value: Option<&Value>) -> String {
    let text = match value {
        None | Some(Value::Null) => return "∅".into(),
        Some(v @ (Value::Array(_) | Value::Object(_))) => serde_json::to_string(v).unwrap_or_default(),
        Some(v) => sv(v),
    };
    let flat = text.replace("\r\n", " ").replace('\n', " ").replace('|', "\\|");
    if utf16_len(&flat) > 120 {
        format!("{}…", slice16(&flat, 117))
    } else {
        flat
    }
}

/// `cell` of a text.
pub fn cell_str(text: &str) -> String {
    cell(Some(&Value::String(text.into())))
}

pub fn table(headers: &[&str], rows: &[Vec<Option<Value>>], max: usize) -> String {
    if headers.is_empty() {
        return "_(aucune colonne)_".into();
    }
    let mut lines = vec![
        format!("| {} |", headers.iter().map(|h| cell_str(h)).collect::<Vec<_>>().join(" | ")),
        format!("| {} |", headers.iter().map(|_| "---").collect::<Vec<_>>().join(" | ")),
    ];
    for r in rows.iter().take(max) {
        let cells: Vec<String> = (0..headers.len()).map(|i| cell(r.get(i).and_then(Option::as_ref))).collect();
        lines.push(format!("| {} |", cells.join(" | ")));
    }
    lines.join("\n")
}

/// A query result: its rows, then what was left out and how long it took.
pub fn result_markdown(result: &Value, sql: bool) -> String {
    let columns = items(get(result, "columns"));
    let shown: Vec<(usize, &Value)> = columns.iter().enumerate().filter(|(_, c)| !truthy(get(c, "hidden"))).collect();
    let headers: Vec<String> = shown
        .iter()
        .map(|(_, c)| if truthy(get(c, "label")) { sv(&c["label"]) } else { get(c, "name").map(sv).unwrap_or_else(|| "undefined".into()) })
        .collect();
    let all = items(get(result, "rows"));
    let rows: Vec<Vec<Option<Value>>> = all
        .iter()
        .map(|r| shown.iter().map(|(i, _)| r.as_array().and_then(|a| a.get(*i)).cloned()).collect())
        .collect();
    let refs: Vec<&str> = headers.iter().map(String::as_str).collect();
    let mut parts = vec![if rows.is_empty() { "_Aucune ligne._".to_string() } else { table(&refs, &rows, MAX_ROWS) }];
    let mut notes = vec![format!("{} ligne(s)", all.len())];
    if all.len() > MAX_ROWS {
        notes.push(format!("{MAX_ROWS} affichées"));
    }
    if truthy(get(result, "truncated")) {
        notes.push("résultat tronqué par la limite de lignes".into());
    }
    notes.push(format!("{} ms", crate::js::s(get(result, "duration_ms"))));
    if truthy(get(result, "cached_at")) {
        notes.push(format!("depuis le cache ({})", sv(&result["cached_at"])));
    }
    parts.push(format!("_{}_", notes.join(" · ")));
    if sql && truthy(get(result, "sql")) {
        parts.push(format!("SQL Trino exécuté :\n```sql\n{}\n```", sv(&result["sql"])));
    }
    parts.join("\n\n")
}

/// Lower case, without accents: « Région » matches « region ».
pub fn fold(x: &str) -> String {
    x.nfd().filter(|c| !is_combining_mark(*c)).collect::<String>().to_lowercase()
}

/// `fold(String(x))`.
pub fn fold_value(v: Option<&Value>) -> String {
    fold(&crate::js::s(v))
}

/// `list.map(x => x.name).join(sep)`.
pub fn names(list: &[Value], key: &str, sep: &str) -> String {
    let picked: Vec<Value> = list.iter().map(|x| get(x, key).cloned().unwrap_or(Value::Null)).collect();
    join(&picked, sep)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn cells_and_tables() {
        assert_eq!(cell(None), "∅");
        assert_eq!(cell(Some(&json!({"a": 1}))), "{\"a\":1}");
        assert_eq!(cell(Some(&json!("a|b\r\nc"))), "a\\|b c");
        let long = "x".repeat(121);
        assert_eq!(cell(Some(&json!(long))), format!("{}…", "x".repeat(117)));
        assert_eq!(table(&[], &[], 5), "_(aucune colonne)_");
        assert_eq!(table(&["a", "b"], &[vec![Some(json!(1))]], 5), "| a | b |\n| --- | --- |\n| 1 | ∅ |");
        assert_eq!(fold("Région ÉTÉ"), "region ete");
    }

    #[test]
    fn result() {
        let r = json!({
            "columns": [{"name": "a", "label": "A"}, {"name": "b", "label": "", "hidden": true}, {"name": "c", "label": ""}],
            "rows": [[1, 2, null]], "duration_ms": 12, "truncated": true, "cached_at": "2026-01-01", "sql": "SELECT 1"
        });
        assert_eq!(
            result_markdown(&r, true),
            "| A | c |\n| --- | --- |\n| 1 | ∅ |\n\n_1 ligne(s) · résultat tronqué par la limite de lignes · 12 ms · depuis le cache (2026-01-01)_\n\nSQL Trino exécuté :\n```sql\nSELECT 1\n```"
        );
    }
}
