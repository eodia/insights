//! The grid of a dashboard (`contracts/analytics.ts`: `flowLayout`, `cardSize`, `placedAfter`),
//! with JavaScript's arithmetic: a missing size is `NaN` and stays so, a `null` one counts 0.

use eodia_base::jsnum::{js_json_number, js_number};
use eodia_contracts::constants::DASHBOARD_COLUMNS;
use serde_json::{Map, Value};

const COLUMNS: f64 = DASHBOARD_COLUMNS as f64;

/// `Number(v)` — `undefined` when absent.
pub fn num(v: Option<&Value>) -> f64 {
    match v {
        None => f64::NAN,
        Some(Value::Null) => 0.0,
        Some(Value::Bool(b)) => f64::from(u8::from(*b)),
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Value::String(s)) => js_number(s).unwrap_or(f64::NAN),
        Some(_) => f64::NAN,
    }
}

/// `Math.max(a, b)`: `NaN` wins.
pub fn js_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.max(b)
    }
}

/// `Math.min(a, b)`: `NaN` wins.
pub fn js_min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.min(b)
    }
}

/// The size a card starts at, by what it shows: `(w, h)`.
pub fn card_size(kind: &str, viz: Option<&str>) -> (f64, f64) {
    match kind {
        "heading" => (COLUMNS, 2.0),
        "text" => (12.0, 4.0),
        "embed" => (12.0, 8.0),
        "filter" => (5.0, 8.0),
        "buttons" => (12.0, 2.0),
        "link" => (6.0, 2.0),
        "variable" => (6.0, 3.0),
        "image" => (6.0, 5.0),
        "separator" => (COLUMNS, 1.0),
        "summary" => (12.0, 6.0),
        "block" => (12.0, 7.0),
        "group" => (COLUMNS, 10.0),
        _ => match viz {
            Some("scalar" | "trend" | "progress") => (6.0, 4.0),
            Some("gauge") => (8.0, 6.0),
            Some("table" | "pivot") => (12.0, 8.0),
            _ => (12.0, 7.0),
        },
    }
}

/// Places cards one after the other, left to right then row after row.
pub fn flow_layout(items: Vec<Map<String, Value>>, start_y: f64) -> Vec<Map<String, Value>> {
    let mut x = 0.0;
    let mut y = start_y;
    let mut row_height = 0.0;
    items
        .into_iter()
        .map(|mut item| {
            let w = js_min(js_max(1.0, num(item.get("w"))), COLUMNS);
            if x + w > COLUMNS {
                x = 0.0;
                y += row_height;
                row_height = 0.0;
            }
            let h = num(item.get("h"));
            item.insert("w".into(), js_json_number(w));
            item.insert("x".into(), js_json_number(x));
            item.insert("y".into(), js_json_number(y));
            x += w;
            row_height = js_max(row_height, h);
            item
        })
        .collect()
}

/// Where new cards go: under the cards of their tab, side by side while the row has room.
pub fn placed_after(cards: &[Value], tab: Option<&str>, items: Vec<Map<String, Value>>) -> Vec<Map<String, Value>> {
    let bottom = cards
        .iter()
        .filter(|c| match (c.get("tab"), tab) {
            (Some(Value::Null), None) => true,
            (Some(Value::String(s)), Some(t)) => s == t,
            _ => false,
        })
        .fold(0.0, |max, c| js_max(max, num(c.get("y")) + num(c.get("h"))));
    flow_layout(items, bottom)
}

/// A new card's id: `c` + the time in base 36 + three random base-36 characters.
pub fn new_card_id() -> String {
    const DIGITS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    let mut time = vec![];
    while ms > 0 {
        time.push(DIGITS[(ms % 36) as usize]);
        ms /= 36;
    }
    time.reverse();
    let mut rnd = [0u8; 3];
    let _ = getrandom::getrandom(&mut rnd);
    let tail: String = rnd.iter().map(|b| DIGITS[(*b as usize) % 36] as char).collect();
    format!("c{}{}", String::from_utf8(time).unwrap_or_default(), tail)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn m(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn cards_go_under_their_tab_and_wrap() {
        let cards = vec![json!({"tab": "a", "y": 0, "h": 4}), json!({"tab": "a", "y": 4, "h": 7}), json!({"tab": "b", "y": 0, "h": 40}), json!({"y": 0, "h": 90})];
        let placed = placed_after(&cards, Some("a"), vec![m(json!({"id": "1", "w": 20, "h": 3})), m(json!({"id": "2", "w": 6, "h": 2}))]);
        assert_eq!(Value::Object(placed[0].clone()), json!({"id": "1", "w": 20, "h": 3, "x": 0, "y": 11}));
        assert_eq!(Value::Object(placed[1].clone()), json!({"id": "2", "w": 6, "h": 2, "x": 0, "y": 14}));
        // No card has tab null: the root starts at 0 (a missing tab is not null).
        let root = placed_after(&cards, None, vec![m(json!({"w": 40, "h": 1}))]);
        assert_eq!(Value::Object(root[0].clone()), json!({"w": 24, "h": 1, "x": 0, "y": 0}));
        // A card without y poisons the bottom, as in JavaScript.
        let lost = placed_after(&[json!({"tab": null, "h": 2})], None, vec![m(json!({"w": 6, "h": 1}))]);
        assert_eq!(lost[0]["y"], Value::Null);
    }

    #[test]
    fn sizes_and_ids() {
        assert_eq!(card_size("question", Some("gauge")), (8.0, 6.0));
        assert_eq!(card_size("heading", None), (24.0, 2.0));
        assert_eq!(card_size("question", None), (12.0, 7.0));
        let id = new_card_id();
        assert!(id.starts_with('c') && id.len() >= 10 && id.chars().all(|c| c.is_ascii_alphanumeric()));
    }
}
