//! Les calendriers et les conditions d'alerte de `@eodia/contracts` (`delivery.ts`) : `nextRun`,
//! qui lit l'heure d'un fuseau comme `Intl.DateTimeFormat`, et `alertHolds`.

use chrono::{DateTime, Datelike, Duration, NaiveDate, TimeZone, Timelike, Utc};
use chrono_tz::Tz;
use eodia_base::jsnum::js_number;
use serde_json::Value;

/// `knownZone`: a zone the runtime knows, or Paris.
pub fn known_zone(zone: Option<&str>) -> Tz {
    zone.filter(|z| !z.is_empty()).and_then(|z| Tz::from_str_insensitive(z).ok()).unwrap_or(chrono_tz::Europe::Paris)
}

struct Wall {
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
}

fn wall_of(at_ms: i64, zone: Tz) -> Wall {
    let t = zone.timestamp_millis_opt(at_ms).single().unwrap_or_else(|| zone.timestamp_millis_opt(0).unwrap());
    Wall { year: t.year(), month: t.month(), day: t.day(), hour: t.hour(), minute: t.minute() }
}

fn utc_ms(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> i64 {
    NaiveDate::from_ymd_opt(year, month, day)
        .and_then(|d| d.and_hms_opt(hour, minute, 0))
        .map(|t| t.and_utc().timestamp_millis())
        .unwrap_or(0)
}

/// `instantOf`: the instant a clock in `zone` reads this date and time.
fn instant_of(year: i32, month: u32, day: u32, hour: u32, minute: u32, zone: Tz) -> i64 {
    let guess = utc_ms(year, month, day, hour, minute);
    let mut at = guess;
    for _ in 0..2 {
        let w = wall_of(at, zone);
        let seen = utc_ms(w.year, w.month, w.day, w.hour, w.minute);
        at -= seen - guess;
    }
    at
}

fn days_in(year: i32, month: u32) -> u32 {
    let next = if month == 12 { NaiveDate::from_ymd_opt(year + 1, 1, 1) } else { NaiveDate::from_ymd_opt(year, month + 1, 1) };
    next.map(|d| d.pred_opt().map(|p| p.day()).unwrap_or(31)).unwrap_or(31)
}

fn int(v: &Value, k: &str) -> Option<i64> {
    v.get(k).and_then(Value::as_f64).map(|n| n as i64)
}

/// `nextRun`: the first time after `after` the schedule says, to the minute.
pub fn next_run(schedule: &Value, after: DateTime<Utc>) -> DateTime<Utc> {
    let zone = known_zone(schedule.get("timezone").and_then(Value::as_str));
    let frequency = schedule.get("frequency").and_then(Value::as_str).unwrap_or("");
    let start = after.timestamp_millis().div_euclid(60_000) * 60_000 + 60_000;
    let at = |ms: i64| Utc.timestamp_millis_opt(ms).single().unwrap_or(after);
    let hour = int(schedule, "hour").unwrap_or(0) as u32;
    let minute = int(schedule, "minute").unwrap_or(0) as u32;
    if frequency == "quarter_hour" {
        let m = at(start).minute() as i64;
        return at(start + ((15 - m % 15) % 15) * 60_000);
    }
    if frequency == "hourly" {
        for i in 0..61 {
            let t = start + i * 60_000;
            if wall_of(t, zone).minute == minute {
                return at(t);
            }
        }
        return at(start);
    }
    let weekdays: Vec<i64> = schedule.get("weekdays").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_f64).map(|n| n as i64).collect()).unwrap_or_default();
    let has_weekdays = schedule.get("weekdays").and_then(Value::as_array).is_some_and(|a| !a.is_empty());
    let today = wall_of(start, zone);
    let Some(first) = NaiveDate::from_ymd_opt(today.year, today.month, today.day) else { return at(start + 86_400_000) };
    for offset in 0..400 {
        let d = first + Duration::days(offset);
        let (year, month, day) = (d.year(), d.month(), d.day());
        let weekday = d.weekday().number_from_monday() as i64;
        if frequency == "weekly" || (frequency == "daily" && has_weekdays) {
            let days = if has_weekdays { weekdays.clone() } else { vec![1] };
            if !days.contains(&weekday) {
                continue;
            }
        }
        if frequency == "monthly" {
            let dim = days_in(year, month);
            let wanted = match int(schedule, "day") {
                Some(-1) => dim,
                Some(n) => n.min(dim as i64) as u32,
                None => 1.min(dim),
            };
            if day != wanted {
                continue;
            }
        }
        let t = instant_of(year, month, day, hour, minute, zone);
        if t >= start {
            return at(t);
        }
    }
    at(start + 86_400_000)
}

fn to_number(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64().filter(|f| f.is_finite()),
        Value::String(s) if !s.trim().is_empty() => js_number(s).filter(|f| f.is_finite()),
        _ => None,
    }
}

fn compare(a: f64, op: &str, b: f64) -> bool {
    match op {
        "lt" => a < b,
        "lte" => a <= b,
        "gt" => a > b,
        "gte" => a >= b,
        "eq" => a == b,
        _ => a != b,
    }
}

/// What `alertHolds` reads of a result.
#[derive(Debug, Clone, PartialEq)]
pub struct Holds {
    pub holds: bool,
    pub value: Option<f64>,
    pub rows: usize,
}

/// `alertHolds`: whether a result says what the alert waits for — and the value it read.
pub fn alert_holds(condition: &Value, columns: &[Value], rows: &[Value]) -> Holds {
    let n = rows.len();
    let none = Holds { holds: false, value: None, rows: n };
    if condition.get("kind").and_then(Value::as_str) == Some("rows") {
        let some = condition.get("test").and_then(Value::as_str) == Some("some");
        return Holds { holds: if some { n > 0 } else { n == 0 }, value: Some(n as f64), rows: n };
    }
    let column = condition.get("column").and_then(Value::as_str).unwrap_or("");
    let Some(index) = columns.iter().position(|c| c.get("name").and_then(Value::as_str) == Some(column)) else { return none };
    if n == 0 {
        return none;
    }
    let cell = |r: &Value| r.get(index).and_then(to_number);
    let values: Vec<f64> = rows.iter().filter_map(cell).collect();
    if values.is_empty() {
        return none;
    }
    let value = match condition.get("read").and_then(Value::as_str).unwrap_or("") {
        "first" => cell(&rows[0]),
        "last" => cell(&rows[n - 1]),
        "sum" => Some(values.iter().fold(0.0, |s, v| s + v)),
        "min" => Some(values.iter().copied().fold(f64::INFINITY, f64::min)),
        _ => Some(values.iter().copied().fold(f64::NEG_INFINITY, f64::max)),
    };
    let Some(value) = value else { return none };
    let threshold = condition.get("value").and_then(Value::as_f64).unwrap_or(f64::NAN);
    Holds { holds: compare(value, condition.get("op").and_then(Value::as_str).unwrap_or(""), threshold), value: Some(value), rows: n }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn utc(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    #[test]
    fn schedules_as_contracts() {
        let daily = json!({ "frequency": "daily", "hour": 8, "minute": 30, "timezone": "Europe/Paris" });
        assert_eq!(next_run(&daily, utc("2024-03-30T10:00:00Z")), utc("2024-03-31T06:30:00Z"));
        assert_eq!(next_run(&daily, utc("2024-03-30T07:29:59Z")), utc("2024-03-30T07:30:00Z"));
        let weekly = json!({ "frequency": "weekly", "hour": 7, "minute": 0, "weekdays": [1, 4], "timezone": "nowhere" });
        assert_eq!(next_run(&weekly, utc("2024-05-01T12:00:00Z")), utc("2024-05-02T05:00:00Z"));
        let monthly = json!({ "frequency": "monthly", "hour": 0, "minute": 0, "day": -1, "timezone": "UTC" });
        assert_eq!(next_run(&monthly, utc("2024-02-10T00:00:00Z")), utc("2024-02-29T00:00:00Z"));
        let quarter = json!({ "frequency": "quarter_hour", "hour": 0, "minute": 0, "timezone": "UTC" });
        assert_eq!(next_run(&quarter, utc("2024-02-10T10:14:30Z")), utc("2024-02-10T10:15:00Z"));
        let hourly = json!({ "frequency": "hourly", "hour": 0, "minute": 10, "timezone": "Asia/Kolkata" });
        assert_eq!(next_run(&hourly, utc("2024-02-10T10:00:00Z")), utc("2024-02-10T10:40:00Z"));
        // A time skipped by the change to summer time: Node lands an hour later.
        let gap = json!({ "frequency": "daily", "hour": 2, "minute": 30, "timezone": "Europe/Paris" });
        assert_eq!(next_run(&gap, utc("2024-03-30T12:00:00Z")), utc("2024-03-31T01:30:00Z"));
        assert_eq!(next_run(&gap, utc("2024-10-26T12:00:00Z")), utc("2024-10-27T01:30:00Z"));
    }

    #[test]
    fn reads_conditions_as_contracts() {
        let cols = vec![json!({ "name": "n" })];
        let rows = vec![json!([3]), json!(["4"]), json!([null])];
        let t = |read: &str, op: &str, v: f64| alert_holds(&json!({ "kind": "threshold", "column": "n", "read": read, "op": op, "value": v }), &cols, &rows);
        assert_eq!(t("sum", "gte", 7.0), Holds { holds: true, value: Some(7.0), rows: 3 });
        assert_eq!(t("last", "gt", 0.0), Holds { holds: false, value: None, rows: 3 });
        assert_eq!(t("min", "lt", 4.0).value, Some(3.0));
        assert_eq!(alert_holds(&json!({ "kind": "rows", "test": "none" }), &cols, &[]), Holds { holds: true, value: Some(0.0), rows: 0 });
    }
}
