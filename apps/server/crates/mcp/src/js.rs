//! Ce que les outils de `apps/mcp` doivent à JavaScript : `String(x)`, la vérité d'une valeur,
//! `Array.prototype.join`, `encodeURIComponent`, `slice` en unités UTF-16, `trim`.

use eodia_base::jsnum::js_to_string;
use serde_json::Value;

/// `String(x)` (et `${x}`) ; `None` est `undefined`.
pub fn s(v: Option<&Value>) -> String {
    match v {
        None => "undefined".into(),
        Some(Value::Null) => "null".into(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Number(n)) => js_to_string(n.as_f64().unwrap_or(0.0)),
        Some(Value::String(x)) => x.clone(),
        Some(Value::Array(a)) => join(a, ","),
        Some(Value::Object(_)) => "[object Object]".into(),
    }
}

/// `String(v)` d'une valeur présente.
pub fn sv(v: &Value) -> String {
    s(Some(v))
}

/// `array.join(sep)` : `null` et `undefined` y sont vides.
pub fn join(items: &[Value], sep: &str) -> String {
    items
        .iter()
        .map(|v| if v.is_null() { String::new() } else { sv(v) })
        .collect::<Vec<_>>()
        .join(sep)
}

/// `!!x`.
pub fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Some(Value::String(x)) => !x.is_empty(),
        Some(_) => true,
    }
}

/// `a ?? b`.
pub fn nullish<'a>(a: Option<&'a Value>, b: Option<&'a Value>) -> Option<&'a Value> {
    match a {
        None | Some(Value::Null) => b,
        some => some,
    }
}

/// The field of an object, `undefined` (`None`) when absent.
pub fn get<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    v.as_object().and_then(|o| o.get(key))
}

/// `x.length` of an array (0 for anything else).
pub fn len(v: Option<&Value>) -> usize {
    v.and_then(Value::as_array).map_or(0, Vec::len)
}

/// The items of an array (none for anything else).
pub fn items(v: Option<&Value>) -> &[Value] {
    v.and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

/// `a === b`, absent (`undefined`) and `null` kept apart.
pub fn strict_eq(a: Option<&Value>, b: Option<&Value>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(Value::Number(x)), Some(Value::Number(y))) => x.as_f64() == y.as_f64(),
        (Some(x), Some(y)) if x.is_array() || x.is_object() => std::ptr::eq(x, y),
        (Some(x), Some(y)) => x == y,
        _ => false,
    }
}

/// The length JavaScript gives a string: UTF-16 units.
pub fn utf16_len(x: &str) -> usize {
    x.encode_utf16().count()
}

/// `x.slice(0, n)`, in UTF-16 units.
pub fn slice16(x: &str, n: usize) -> String {
    let units: Vec<u16> = x.encode_utf16().take(n).collect();
    String::from_utf16_lossy(&units)
}

/// JavaScript's white space (`\s`, `trim`): Unicode spaces, line terminators and the BOM.
pub fn is_js_space(c: char) -> bool {
    c.is_whitespace() || c == '\u{feff}'
}

pub fn trim(x: &str) -> &str {
    x.trim_matches(is_js_space)
}

/// `encodeURIComponent`.
pub fn encode_uri_component(x: &str) -> String {
    let mut out = String::with_capacity(x.len());
    for b in x.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// `sql.replace(/^(\s|--[^\n]*\n|\/\*[\s\S]*?\*\/)+/, '')`: leading space and comments gone.
pub fn strip_leading_comments(sql: &str) -> &str {
    let mut rest = sql;
    loop {
        if let Some(c) = rest.chars().next().filter(|c| is_js_space(*c)) {
            rest = &rest[c.len_utf8()..];
        } else if rest.starts_with("--") && rest.contains('\n') {
            rest = &rest[rest.find('\n').unwrap() + 1..];
        } else if rest.starts_with("/*") && rest[2..].contains("*/") {
            rest = &rest[2 + rest[2..].find("*/").unwrap() + 2..];
        } else {
            return rest;
        }
    }
}

/// `/^(k1|k2|…)\b/i.test(statement)`.
pub fn starts_with_keyword(statement: &str, keywords: &[&str]) -> bool {
    keywords.iter().any(|k| {
        statement.len() >= k.len()
            && statement.is_char_boundary(k.len())
            && statement[..k.len()].eq_ignore_ascii_case(k)
            && !statement[k.len()..].bytes().next().is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_')
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn strings_as_javascript() {
        assert_eq!(s(None), "undefined");
        assert_eq!(sv(&json!(1.5)), "1.5");
        assert_eq!(sv(&json!([1, null, "a"])), "1,,a");
        assert_eq!(encode_uri_component("a b/é?"), "a%20b%2F%C3%A9%3F");
        assert_eq!(slice16("a😀b", 2), "a\u{fffd}");
    }

    #[test]
    fn leading_comments() {
        assert_eq!(strip_leading_comments("  -- x\n/* y\n */ select 1"), "select 1");
        assert_eq!(strip_leading_comments("-- only"), "-- only");
        assert!(starts_with_keyword("SELECT 1", &["select"]));
        assert!(!starts_with_keyword("selection", &["select"]));
        assert!(starts_with_keyword("with(", &["with"]));
    }
}
