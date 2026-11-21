//! JavaScript's `Number(string)` and `String(number)`, for literals and results that must read
//! exactly as the Node API writes them.

/// `Number(s)`: whitespace trimmed, empty → 0, `0x`/`0o`/`0b`, `Infinity`; `None` for NaN.
pub fn js_number(s: &str) -> Option<f64> {
    let t = s.trim();
    if t.is_empty() {
        return Some(0.0);
    }
    for (prefix, radix) in [("0x", 16), ("0X", 16), ("0o", 8), ("0O", 8), ("0b", 2), ("0B", 2)] {
        if let Some(rest) = t.strip_prefix(prefix) {
            return u128::from_str_radix(rest, radix).ok().map(|n| n as f64);
        }
    }
    match t {
        "Infinity" | "+Infinity" => return Some(f64::INFINITY),
        "-Infinity" => return Some(f64::NEG_INFINITY),
        _ => {}
    }
    let body = t.strip_prefix(['+', '-']).unwrap_or(t);
    let (mantissa, exponent) = match body.find(['e', 'E']) {
        Some(i) => (&body[..i], Some(&body[i + 1..])),
        None => (body, None),
    };
    let digits_ok = {
        let (int, frac) = match mantissa.split_once('.') {
            Some((a, b)) => (a, Some(b)),
            None => (mantissa, None),
        };
        let all_digits = |x: &str| x.bytes().all(|b| b.is_ascii_digit());
        all_digits(int) && frac.is_none_or(all_digits) && (!int.is_empty() || frac.is_some_and(|f| !f.is_empty()))
    };
    let exp_ok = exponent.is_none_or(|e| {
        let e = e.strip_prefix(['+', '-']).unwrap_or(e);
        !e.is_empty() && e.bytes().all(|b| b.is_ascii_digit())
    });
    if !digits_ok || !exp_ok {
        return None;
    }
    t.parse::<f64>().ok()
}

/// `String(n)` for a finite or infinite number.
pub fn js_to_string(n: f64) -> String {
    if n.is_nan() {
        return "NaN".into();
    }
    if n.is_infinite() {
        return if n > 0.0 { "Infinity".into() } else { "-Infinity".into() };
    }
    if n == 0.0 {
        return "0".into();
    }
    let abs = n.abs();
    if (1e-6..1e21).contains(&abs) {
        return format!("{n}");
    }
    let s = format!("{n:e}");
    match s.split_once('e') {
        Some((m, e)) if !e.starts_with('-') => format!("{m}e+{e}"),
        _ => s,
    }
}

/// A number as `JSON.stringify` writes it: integers without `.0`.
pub fn js_json_number(n: f64) -> serde_json::Value {
    if n.fract() == 0.0 && n.abs() < 9_007_199_254_740_992.0 {
        serde_json::Value::from(n as i64)
    } else {
        serde_json::Number::from_f64(n).map(serde_json::Value::Number).unwrap_or(serde_json::Value::Null)
    }
}

/// Every float of a JSON value as JavaScript would write it again (`1.0` → `1`).
pub fn js_json(v: serde_json::Value) -> serde_json::Value {
    use serde_json::Value;
    match v {
        Value::Number(n) if n.is_f64() => js_json_number(n.as_f64().unwrap_or(0.0)),
        // Past 2^53 an integer is a double in JavaScript: Node rounds it, so do we.
        Value::Number(n) if n.as_f64().is_some_and(|f| f.abs() > 9_007_199_254_740_991.0) => js_json_number(n.as_f64().unwrap_or(0.0)),
        Value::Array(a) => Value::Array(a.into_iter().map(js_json).collect()),
        Value::Object(o) => Value::Object(o.into_iter().map(|(k, v)| (k, js_json(v))).collect()),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_like_javascript() {
        assert_eq!(js_number(" 12.5 "), Some(12.5));
        assert_eq!(js_number(""), Some(0.0));
        assert_eq!(js_number("0x1F"), Some(31.0));
        assert_eq!(js_number(".5"), Some(0.5));
        assert_eq!(js_number("5."), Some(5.0));
        assert_eq!(js_number("1e3"), Some(1000.0));
        assert_eq!(js_number("abc"), None);
        assert_eq!(js_number("inf"), None);
        assert_eq!(js_number("1_000"), None);
        assert_eq!(js_number("."), None);
    }

    #[test]
    fn writes_like_javascript() {
        assert_eq!(js_to_string(5.0), "5");
        assert_eq!(js_to_string(-0.0), "0");
        assert_eq!(js_to_string(12.25), "12.25");
        assert_eq!(js_to_string(1e21), "1e+21");
        assert_eq!(js_to_string(1.5e-7), "1.5e-7");
        assert_eq!(js_json(serde_json::json!([1.0, 2.5, {"a": 3.0}])).to_string(), "[1,2.5,{\"a\":3}]");
    }
}
