//! Les dates relatives de `@eodia/contracts` (`analytics.ts`) : `addDays`, `startOfPeriod`,
//! `resolveDateExpression`, `periodExpression`. Les jours se calculent comme `Date` en UTC — un
//! `2026-02-30` déborde sur mars, un `2026-13-01` est une date invalide (`RangeError`).

use super::Error;
use regex::Regex;
use std::sync::OnceLock;

/// A span of days, bounds included; `None` for an open bound.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DaySpan {
    pub start: Option<String>,
    pub end: Option<String>,
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    // `m` may run past 1..12: `Date.UTC` carries it into the year.
    let y = y + (m - 1).div_euclid(12);
    let m = (m - 1).rem_euclid(12) + 1;
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn digits(s: &str) -> Option<i64> {
    (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse().ok()).flatten()
}

/// `new Date(`${day}T00:00:00Z`)` as days since 1970: `YYYY`, `YYYY-MM` or `YYYY-MM-DD`, the
/// month 1–12 and the day 1–31 (past the month's end it carries over, as V8 does).
pub fn to_days(day: &str) -> Option<i64> {
    let parts: Vec<&str> = day.split('-').collect();
    let lens: Vec<usize> = parts.iter().map(|p| p.len()).collect();
    let (y, m, d) = match lens.as_slice() {
        [4] => (digits(parts[0])?, 1, 1),
        [4, 2] => (digits(parts[0])?, digits(parts[1])?, 1),
        [4, 2, 2] => (digits(parts[0])?, digits(parts[1])?, digits(parts[2])?),
        _ => return None,
    };
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some(days_from_civil(y, m, 1) + d - 1)
}

/// `date.toISOString().slice(0, 10)`.
pub fn day_of(days: i64) -> String {
    let (y, m, d) = civil_from_days(days);
    let year = if (0..=9999).contains(&y) { format!("{y:04}") } else { format!("{}{:06}", if y < 0 { '-' } else { '+' }, y.abs()) };
    format!("{year}-{m:02}-{d:02}").chars().take(10).collect()
}

/// `addDays`: an invalid day throws as `toISOString` does.
pub fn add_days(day: &str, n: i64) -> Result<String, Error> {
    to_days(day).map(|d| day_of(d + n)).ok_or(Error::Range)
}

/// For days already read as valid (`today`, the bounds of a span).
fn plus(day: &str, n: i64) -> String {
    add_days(day, n).unwrap_or_default()
}

pub fn add_months(day: &str, months: i64) -> String {
    let Some(z) = to_days(day) else { return String::new() };
    let (y, m, _) = civil_from_days(z);
    day_of(days_from_civil(y, m + months, 1))
}

/// 0 for Sunday, as `getUTCDay`.
fn weekday(z: i64) -> i64 {
    (z + 4).rem_euclid(7)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Period {
    Day,
    Week,
    Month,
    Quarter,
    Year,
}

impl Period {
    pub fn parse(s: &str) -> Option<Period> {
        Some(match s {
            "day" => Period::Day,
            "week" => Period::Week,
            "month" => Period::Month,
            "quarter" => Period::Quarter,
            "year" => Period::Year,
            _ => return None,
        })
    }
}

/// The first day of the period `day` falls in.
pub fn start_of_period(day: &str, period: Period, week_start: u8) -> String {
    let Some(z) = to_days(day) else { return String::new() };
    let (y, m, _) = civil_from_days(z);
    match period {
        Period::Day => day.to_string(),
        Period::Week => plus(day, -((weekday(z) - week_start as i64 + 7) % 7)),
        Period::Month => day_of(days_from_civil(y, m, 1)),
        Period::Quarter => day_of(days_from_civil(y, m - (m - 1) % 3, 1)),
        Period::Year => day_of(days_from_civil(y, 1, 1)),
    }
}

fn shift(start: &str, period: Period, n: i64) -> String {
    match period {
        Period::Day => plus(start, n),
        Period::Week => plus(start, 7 * n),
        Period::Month => add_months(start, n),
        Period::Quarter => add_months(start, 3 * n),
        Period::Year => add_months(start, 12 * n),
    }
}

fn re(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).unwrap())
}

/// `/^\d{4}-\d{2}-\d{2}$/`.
pub fn is_day(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10 && b.iter().enumerate().all(|(i, c)| if i == 4 || i == 7 { *c == b'-' } else { c.is_ascii_digit() })
}

fn span(start: impl Into<Option<String>>, end: impl Into<Option<String>>) -> Option<DaySpan> {
    Some(DaySpan { start: start.into(), end: end.into() })
}

/// The days a date expression covers, seen from `today` — `None` when it reads as none.
pub fn resolve_date_expression(expression: &str, today: &str, week_start: u8) -> Option<DaySpan> {
    static RELATIVE: OnceLock<Regex> = OnceLock::new();
    static THIS: OnceLock<Regex> = OnceLock::new();
    static AGO: OnceLock<Regex> = OnceLock::new();
    static SIDE: OnceLock<Regex> = OnceLock::new();
    static MONTH: OnceLock<Regex> = OnceLock::new();
    static QUARTER: OnceLock<Regex> = OnceLock::new();
    static YEAR: OnceLock<Regex> = OnceLock::new();
    let text = expression.trim().to_lowercase();
    match text.as_str() {
        "today" => return span(today.to_string(), today.to_string()),
        "yesterday" => return span(plus(today, -1), plus(today, -1)),
        "tomorrow" => return span(plus(today, 1), plus(today, 1)),
        _ => {}
    }
    if let Some(c) = re(&THIS, r"^this(day|week|month|quarter|year)$").captures(&text) {
        let period = Period::parse(&c[1])?;
        let start = start_of_period(today, period, week_start);
        let end = plus(&shift(&start, period, 1), -1);
        return span(start, end);
    }
    if let Some(c) = re(&RELATIVE, r"^(past|last|next)([0-9]{0,4})(day|week|month|quarter|year)s?$").captures(&text) {
        let n = if c[2].is_empty() { 1 } else { c[2].parse::<i64>().ok()? };
        if n < 1 {
            return None;
        }
        let period = Period::parse(&c[3])?;
        let start = start_of_period(today, period, week_start);
        return match &c[1] {
            "past" => span(shift(&start, period, -(n - 1)), plus(&shift(&start, period, 1), -1)),
            "last" => span(shift(&start, period, -n), plus(&start, -1)),
            _ => span(shift(&start, period, 1), plus(&shift(&start, period, n + 1), -1)),
        };
    }
    if let Some(c) = re(&AGO, r"^([0-9]{1,4})(day|week|month|quarter|year)s?ago$").captures(&text) {
        let period = Period::parse(&c[2])?;
        let n: i64 = c[1].parse().ok()?;
        let start = shift(&start_of_period(today, period, week_start), period, -n);
        let end = plus(&shift(&start, period, 1), -1);
        return span(start, end);
    }
    if let Some(c) = re(&SIDE, r"^(before|after):(.+)$").captures(&text) {
        let of = resolve_date_expression(&c[2], today, week_start);
        return if &c[1] == "before" {
            of.and_then(|s| s.start).map(|s| DaySpan { start: None, end: Some(plus(&s, -1)) })
        } else {
            of.and_then(|s| s.end).map(|e| DaySpan { start: Some(plus(&e, 1)), end: None })
        };
    }
    if text.contains('~') {
        let mut sides = text.split('~');
        let from = sides.next().unwrap_or("");
        let to = sides.next().unwrap_or("");
        // An unreadable side is not an open one: `2026-13-45~` reads as nothing.
        let start = if from.is_empty() { Some(None) } else { resolve_date_expression(from, today, week_start).map(|s| s.start) };
        let end = if to.is_empty() { Some(None) } else { resolve_date_expression(to, today, week_start).map(|s| s.end) };
        let (Some(start), Some(end)) = (start, end) else { return None };
        if start.is_none() && end.is_none() {
            return None;
        }
        return Some(DaySpan { start, end });
    }
    if is_day(&text) {
        return to_days(&text).map(|_| DaySpan { start: Some(text.clone()), end: Some(text.clone()) });
    }
    if let Some(c) = re(&MONTH, r"^([0-9]{4})-([0-9]{2})$").captures(&text) {
        let start = format!("{}-{}-01", &c[1], &c[2]);
        let m: i64 = c[2].parse().ok()?;
        if !(1..=12).contains(&m) {
            return None;
        }
        let end = plus(&add_months(&start, 1), -1);
        return span(start, end);
    }
    if let Some(c) = re(&QUARTER, r"^([0-9]{4})-q([1-4])$").captures(&text) {
        let q: i64 = c[2].parse().ok()?;
        let start = format!("{}-{:02}-01", &c[1], (q - 1) * 3 + 1);
        let end = plus(&add_months(&start, 3), -1);
        return span(start, end);
    }
    if let Some(c) = re(&YEAR, r"^([0-9]{4})$").captures(&text) {
        return span(format!("{}-01-01", &c[1]), format!("{}-12-31", &c[1]));
    }
    None
}

/// The date expression naming the period a grouped value stands for; `None` for a rank or a
/// period finer than a day.
pub fn period_expression(value: &str, unit: &str, week_start: u8) -> Option<String> {
    let day: String = value.chars().take(10).collect();
    if !is_day(&day) {
        return None;
    }
    Some(match unit {
        "day" => day,
        "week" => format!("{day}~{}", plus(&start_of_period(&day, Period::Week, week_start), 6)),
        "month" => day[..7].to_string(),
        "quarter" => format!("{}-Q{}", &day[..4], (day[5..7].parse::<i64>().unwrap_or(0) - 1).div_euclid(3) + 1),
        "year" => day[..4].to_string(),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(start: Option<&str>, end: Option<&str>) -> Option<DaySpan> {
        Some(DaySpan { start: start.map(String::from), end: end.map(String::from) })
    }

    #[test]
    fn computes_days_as_javascript_dates() {
        assert_eq!(add_days("2026-02-28", 1).unwrap(), "2026-03-01");
        assert_eq!(add_days("2024-02-28", 1).unwrap(), "2024-02-29");
        assert_eq!(add_days("2026-02-30", 0).unwrap(), "2026-03-02");
        assert_eq!(add_days("2026-01-01", -1).unwrap(), "2025-12-31");
        assert_eq!(add_days("2026-03", 0).unwrap(), "2026-03-01");
        assert_eq!(add_days("0000-01-01", -366).unwrap(), "-000002-12");
        assert_eq!(add_days("2026-13-01", 0), Err(Error::Range));
        assert_eq!(add_days("2026-02-32", 0), Err(Error::Range));
        assert_eq!(add_days("nope", 0), Err(Error::Range));
        assert_eq!(add_months("2026-01-31", 1), "2026-02-01");
        assert_eq!(add_months("2026-01-15", -13), "2024-12-01");
        assert_eq!(start_of_period("2026-10-04", Period::Week, 1), "2026-09-28");
        assert_eq!(start_of_period("2026-10-04", Period::Week, 0), "2026-10-04");
        assert_eq!(start_of_period("2026-11-15", Period::Quarter, 1), "2026-10-01");
    }

    // `packages/compiler/test/compiler.test.ts`, « resolveDateExpression ».
    const TODAY: &str = "2026-10-04";
    fn span_of(e: &str) -> Option<DaySpan> {
        resolve_date_expression(e, TODAY, 1)
    }

    #[test]
    fn reads_the_current_the_past_and_the_next_periods() {
        assert_eq!(span_of("thismonth"), s(Some("2026-10-01"), Some("2026-10-31")));
        assert_eq!(span_of("lastmonth"), s(Some("2026-09-01"), Some("2026-09-30")));
        assert_eq!(span_of("past3months"), s(Some("2026-08-01"), Some("2026-10-31")));
        assert_eq!(span_of("last3months"), s(Some("2026-07-01"), Some("2026-09-30")));
        assert_eq!(span_of("next2weeks"), s(Some("2026-10-05"), Some("2026-10-18")));
    }

    #[test]
    fn reads_one_period_some_periods_ago() {
        assert_eq!(span_of("2monthsago"), s(Some("2026-08-01"), Some("2026-08-31")));
        assert_eq!(span_of("1yearago"), s(Some("2025-01-01"), Some("2025-12-31")));
        assert_eq!(span_of("3daysago"), s(Some("2026-10-01"), Some("2026-10-01")));
    }

    #[test]
    fn reads_before_and_after_a_period() {
        assert_eq!(span_of("before:lastmonth"), s(None, Some("2026-08-31")));
        assert_eq!(span_of("after:lastmonth"), s(Some("2026-10-01"), None));
        assert_eq!(span_of("before:2026-03-15"), s(None, Some("2026-03-14")));
        assert_eq!(span_of("before:2monthsago"), s(None, Some("2026-07-31")));
        assert_eq!(span_of("before:nonsense"), None);
    }

    #[test]
    fn reads_spans_whose_sides_are_relative() {
        assert_eq!(span_of("thisyear~today"), s(Some("2026-01-01"), Some("2026-10-04")));
        assert_eq!(span_of("lastmonth~"), s(Some("2026-09-01"), None));
        assert_eq!(span_of("~lastyear"), s(None, Some("2025-12-31")));
    }

    #[test]
    fn reads_days_months_quarters_years() {
        assert_eq!(span_of("2026-03"), s(Some("2026-03-01"), Some("2026-03-31")));
        assert_eq!(span_of("2026-Q2"), s(Some("2026-04-01"), Some("2026-06-30")));
        assert_eq!(span_of("2025"), s(Some("2025-01-01"), Some("2025-12-31")));
        assert_eq!(span_of("2026-02-30"), s(Some("2026-02-30"), Some("2026-02-30")));
        assert_eq!(span_of("2026-13-45~"), None);
        assert_eq!(span_of("2026-13"), None);
        assert_eq!(span_of("past0days"), None);
        assert_eq!(span_of("~"), None);
        assert_eq!(span_of("a~b~c"), None);
        assert_eq!(span_of("2026-01-01~2026-01-31~x"), s(Some("2026-01-01"), Some("2026-01-31")));
    }

    #[test]
    fn names_the_period_of_a_grouped_value() {
        assert_eq!(period_expression("2026-03-02", "week", 1).as_deref(), Some("2026-03-02~2026-03-08"));
        assert_eq!(period_expression("2026-04-01T00:00:00", "quarter", 1).as_deref(), Some("2026-Q2"));
        assert_eq!(period_expression("2026-04-01", "hour", 1), None);
        assert_eq!(period_expression("x", "day", 1), None);
    }
}
