//! Un tableau de bord écrit : ses chiffres clés et les premières lignes de ses tableaux, carte
//! après carte — ce qu'un abonnement envoie quand aucune image n'est demandée ou possible
//! (`delivery/digest.ts`). Calculé comme le lecteur, comme toute autre requête.

use crate::intl::{date_time_medium, day_short, month_short, NumberFormat, Style};
use crate::words::{escape_html, word};
use chrono::{DateTime, Datelike, Local, NaiveDate, NaiveDateTime, TimeZone};
use eodia_base::{Actor, Shared};
use eodia_content::get_question;
use eodia_query::engine::{run_card, CardRun, Failure};
use eodia_query::export::js_stringify;
use regex::Regex;
use serde_json::{Map, Value};
use std::sync::LazyLock;

const MAX_CARDS: usize = 30;
const MAX_ROWS: usize = 8;
const MAX_COLUMNS: usize = 6;
const INTERACTIVE: [&str; 5] = ["filter", "buttons", "variable", "link", "embed"];

#[derive(Debug, Clone, Default)]
pub struct Table {
    pub head: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub more: usize,
}

#[derive(Debug, Clone, Default)]
pub struct DigestCard {
    pub title: String,
    pub figure: Option<String>,
    pub table: Option<Table>,
    pub text: Option<String>,
    pub error: Option<String>,
    pub heading: bool,
}

/// `new Date(s)` for the strings a result holds: a day, a date and time, with or without zone.
/// `None` when V8 would say `Invalid Date`.
fn parse_date(s: &str) -> Option<NaiveDateTime> {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(\d{4})-(\d{2})-(\d{2})(?:[T ](\d{2}):(\d{2})(?::(\d{2})(?:\.(\d{1,9}))?)?)?\s*(Z|[+-]\d{2}:?\d{2})?$").unwrap()
    });
    let c = RE.captures(s.trim())?;
    let n = |i: usize| c.get(i).map(|m| m.as_str().parse::<u32>().unwrap_or(0));
    let day = NaiveDate::from_ymd_opt(n(1)? as i32, n(2)?, n(3)?)?;
    let (h, m, sec) = (n(4).unwrap_or(0), n(5).unwrap_or(0), n(6).unwrap_or(0));
    let wall = day.and_hms_opt(h, m, sec)?;
    let Some(zone) = c.get(8).map(|z| z.as_str()) else {
        return Some(wall);
    };
    let offset = if zone == "Z" {
        0
    } else {
        let sign = if zone.starts_with('-') { -1 } else { 1 };
        let digits: String = zone[1..].chars().filter(char::is_ascii_digit).collect();
        sign * (digits[..2].parse::<i32>().ok()? * 3600 + digits[2..].parse::<i32>().ok()? * 60)
    };
    let instant: DateTime<chrono::Utc> = chrono::Utc.from_utc_datetime(&(wall - chrono::Duration::seconds(offset as i64)));
    Some(instant.with_timezone(&Local).naive_local())
}

/// `formatter(locale, column)`: a column's values as people read them.
struct Formatter {
    locale: String,
    number: NumberFormat,
    ratio: bool,
    prefix: String,
    suffix: String,
    unit: Option<String>,
}

impl Formatter {
    fn new(locale: &str, column: Option<&Value>) -> Self {
        let f = column.and_then(|c| c.get("format")).filter(|f| f.is_object());
        let get = |k: &str| f.and_then(|f| f.get(k)).filter(|v| !v.is_null());
        let percent = get("number_style").and_then(Value::as_str) == Some("percent");
        let style = if percent {
            Style::Percent
        } else if let Some(c) = get("currency").and_then(Value::as_str).filter(|c| !c.is_empty()) {
            Style::Currency(c.to_uppercase())
        } else {
            Style::Decimal
        };
        let decimals = get("decimals").and_then(Value::as_f64).map(|d| d as usize);
        let text = |k: &str| get(k).and_then(Value::as_str).unwrap_or("").to_string();
        Self {
            locale: locale.to_string(),
            number: NumberFormat::new(locale, style, decimals, decimals.unwrap_or(2)),
            ratio: !(percent && get("percent_ratio").and_then(Value::as_bool) == Some(false)),
            prefix: text("prefix"),
            suffix: text("suffix"),
            unit: column.and_then(|c| c.get("unit")).and_then(Value::as_str).filter(|u| !u.is_empty()).map(String::from),
        }
    }

    fn format(&self, v: &Value) -> String {
        static DAY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d{4}-\d{2}-\d{2}").unwrap());
        static STAMP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d{4}-\d{2}-\d{2}(T|\s|$)").unwrap());
        static MIDNIGHT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"T00:00(:00)?").unwrap());
        match v {
            Value::Null => return "—".into(),
            Value::Number(n) => {
                let n = n.as_f64().unwrap_or(f64::NAN);
                let n = if self.ratio { n } else { n / 100.0 };
                return format!("{}{}{}", self.prefix, self.number.format(n), self.suffix);
            }
            Value::Bool(b) => return if *b { "✓" } else { "✗" }.into(),
            _ => {}
        }
        if let (Value::String(s), Some(unit)) = (v, &self.unit) {
            if DAY.is_match(s) {
                if let Ok(d) = NaiveDate::parse_from_str(&s[..10], "%Y-%m-%d") {
                    match unit.as_str() {
                        "month" => return month_short(&self.locale, d),
                        "year" => return d.year().to_string(),
                        "quarter" => return format!("T{} {}", d.month0() / 3 + 1, d.year()),
                        _ => {}
                    }
                }
            }
        }
        let s = match v {
            Value::String(s) => s.clone(),
            other => js_stringify(other, 0),
        };
        if STAMP.is_match(&s) {
            if let Some(t) = parse_date(&s) {
                return if s.len() == 10 || MIDNIGHT.is_match(&s) { day_short(&self.locale, t.date()) } else { date_time_medium(&self.locale, t) };
            }
        }
        if s.encode_utf16().count() > 80 {
            format!("{}…", crate::channels::slice16(&s, 77))
        } else {
            s
        }
    }
}

fn digest_of(result: &Map<String, Value>, locale: &str) -> DigestCard {
    let empty = vec![];
    let columns = result.get("columns").and_then(Value::as_array).unwrap_or(&empty);
    let rows = result.get("rows").and_then(Value::as_array).unwrap_or(&empty);
    let formats: Vec<Formatter> = columns.iter().map(|c| Formatter::new(locale, Some(c))).collect();
    let plain = Formatter::new(locale, None);
    let fmt = |v: &Value, i: usize| formats.get(i).unwrap_or(&plain).format(v);
    let cell = |r: &Value, i: usize| r.get(i).cloned().unwrap_or(Value::Null);
    let metric = columns.iter().position(|c| c.get("role").and_then(Value::as_str) == Some("metric"));
    if rows.len() == 1 && (columns.len() == 1 || (metric.is_some() && columns.len() <= 2)) {
        let i = metric.unwrap_or(0);
        return DigestCard { figure: Some(fmt(&cell(&rows[0], i), i)), ..Default::default() };
    }
    let shown = &columns[..columns.len().min(MAX_COLUMNS)];
    let truncated = result.get("truncated").and_then(Value::as_bool).unwrap_or(false);
    DigestCard {
        table: Some(Table {
            head: shown.iter().map(|c| c.get("label").and_then(Value::as_str).unwrap_or("").to_string()).collect(),
            rows: rows.iter().take(MAX_ROWS).map(|r| (0..shown.len()).map(|i| fmt(&cell(r, i), i)).collect()).collect(),
            more: rows.len().saturating_sub(MAX_ROWS) + usize::from(truncated),
        }),
        ..Default::default()
    }
}

fn plain(markdown: &str) -> String {
    static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").unwrap());
    static MARK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[#*_`>]").unwrap());
    static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[([^\]]*)\]\([^)]*\)").unwrap());
    static SPACE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\s\u{feff}]+").unwrap());
    let s = TAG.replace_all(markdown, " ");
    let s = MARK.replace_all(&s, "");
    let s = LINK.replace_all(&s, "$1");
    SPACE.replace_all(&s, " ").trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}').to_string()
}

fn num(v: &Value, k: &str) -> f64 {
    v.get(k).and_then(Value::as_f64).unwrap_or(0.0)
}

fn text_of(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or("").to_string()
}

enum Unfolded<'a> {
    Pane(&'a Value),
    Card(&'a Value),
}

/// The cards of a tab (`at`, or the page's own when `root`) in reading order, a group's cards
/// in its place, pane after pane.
fn unfold<'a>(cards: &'a [Value], at: Option<&Value>, root: bool, interactive: bool, out: &mut Vec<Unfolded<'a>>, depth: usize) {
    let panes: std::collections::HashSet<&str> =
        cards.iter().filter_map(|c| c.get("group")?.get("panes")?.as_array()).flatten().filter_map(|p| p.get("id")?.as_str()).collect();
    let mut list: Vec<&Value> = cards
        .iter()
        .filter(|c| if root { !c.get("tab").and_then(Value::as_str).is_some_and(|t| panes.contains(t)) } else { c.get("tab") == at })
        .filter(|c| interactive || !INTERACTIVE.contains(&c.get("kind").and_then(Value::as_str).unwrap_or("")))
        .filter(|c| c.get("print") != Some(&Value::Bool(false)))
        .collect();
    list.sort_by(|a, b| (num(a, "y") - num(b, "y")).partial_cmp(&0.0).unwrap_or(std::cmp::Ordering::Equal).then((num(a, "x") - num(b, "x")).partial_cmp(&0.0).unwrap_or(std::cmp::Ordering::Equal)));
    for card in list {
        let group = card.get("group").filter(|_| card.get("kind").and_then(Value::as_str) == Some("group"));
        let Some(group) = group else {
            out.push(Unfolded::Card(card));
            continue;
        };
        if depth >= 4 {
            continue;
        }
        let own = group.get("panes").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
        let named = own.len() > 1 && group.get("style").and_then(Value::as_str) == Some("tabs");
        for pane in own {
            if named {
                out.push(Unfolded::Pane(pane));
            }
            unfold(cards, pane.get("id"), false, interactive, out, depth + 1);
        }
    }
}

/// `digestDashboard`: the cards of the tabs printed, in reading order, each written out.
pub async fn digest_dashboard(st: &Shared, actor: &Actor, dashboard: &Value, values: &Map<String, Value>, options: &Value, locale: &str) -> Vec<DigestCard> {
    let empty = vec![];
    let all_tabs = dashboard.get("tabs").and_then(Value::as_array).unwrap_or(&empty);
    let chosen: Vec<&str> = options.get("tabs").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    let tabs: Vec<Option<&Value>> = if all_tabs.is_empty() {
        vec![None]
    } else {
        all_tabs.iter().filter(|t| chosen.is_empty() || chosen.contains(&t.get("id").and_then(Value::as_str).unwrap_or(""))).map(Some).collect()
    };
    let interactive = options.get("interactive").and_then(Value::as_bool).unwrap_or(false);
    let cards = dashboard.get("cards").and_then(Value::as_array).unwrap_or(&empty);
    let dashboard_id = text_of(dashboard, "id");
    let mut out = vec![];
    for tab in &tabs {
        if let (Some(tab), true) = (tab, tabs.len() > 1) {
            out.push(DigestCard { title: text_of(tab, "label"), heading: true, ..Default::default() });
        }
        let mut list = vec![];
        unfold(cards, tab.and_then(|t| t.get("id")), tab.is_none(), interactive, &mut list, 0);
        for entry in list {
            if out.len() >= MAX_CARDS {
                return out;
            }
            let card = match entry {
                // A pane of a group: its name, as a heading.
                Unfolded::Pane(pane) => {
                    out.push(DigestCard { title: text_of(pane, "label"), heading: true, ..Default::default() });
                    continue;
                }
                Unfolded::Card(card) => card,
            };
            match card.get("kind").and_then(Value::as_str).unwrap_or("") {
                "heading" => out.push(DigestCard { title: text_of(card, "text"), heading: true, ..Default::default() }),
                "text" if !text_of(card, "text").is_empty() => {
                    out.push(DigestCard { title: text_of(card, "title"), text: Some(crate::channels::slice16(&plain(&text_of(card, "text")), 600)), ..Default::default() })
                }
                "question" => {
                    let mut title = text_of(card, "title");
                    if title.is_empty() {
                        let question = text_of(card, "question");
                        if !question.is_empty() {
                            title = get_question(st, actor, &question).await.map(|q| text_of(&q, "name")).unwrap_or_default();
                        }
                    }
                    let run = run_card(st, actor, &dashboard_id, &text_of(card, "id"), values, CardRun { origin: Some("subscription"), ..Default::default() }).await;
                    match run {
                        Ok(result) => out.push(DigestCard { title, ..digest_of(&result, locale) }),
                        Err(Failure::App(e)) => out.push(DigestCard { title, error: Some(e.message.clone()), ..Default::default() }),
                    }
                }
                _ => {}
            }
        }
    }
    out
}

/// `digestHtml`: e-mail HTML — inline styles, what mail clients understand.
pub fn digest_html(cards: &[DigestCard], locale: &str) -> String {
    cards
        .iter()
        .map(|c| {
            if c.heading {
                return format!(r#"<h3 style="margin:24px 0 8px;font-size:16px;color:#18181b">{}</h3>"#, escape_html(&c.title));
            }
            let title = if c.title.is_empty() {
                String::new()
            } else {
                format!(r#"<div style="font-size:13px;font-weight:600;color:#3f3f46;margin-bottom:6px">{}</div>"#, escape_html(&c.title))
            };
            let mut body = String::new();
            if let Some(error) = c.error.as_deref().filter(|e| !e.is_empty()) {
                body = format!(r#"<div style="font-size:12px;color:#b91c1c">{}</div>"#, escape_html(&word(locale, "failed", &[("error", error)])));
            } else if let Some(figure) = &c.figure {
                body = format!(r#"<div style="font-size:28px;font-weight:700;color:#18181b">{}</div>"#, escape_html(figure));
            } else if let Some(text) = c.text.as_deref().filter(|t| !t.is_empty()) {
                body = format!(r#"<div style="font-size:13px;color:#52525b;line-height:1.5">{}</div>"#, escape_html(text));
            } else if let Some(t) = &c.table {
                if t.rows.is_empty() {
                    body = format!(r#"<div style="font-size:12px;color:#71717a">{}</div>"#, escape_html(&word(locale, "noRows", &[])));
                } else {
                    let th: String = t
                        .head
                        .iter()
                        .map(|h| format!(r#"<th style="text-align:left;padding:4px 8px;border-bottom:1px solid #e4e4e7;font-weight:600;color:#52525b">{}</th>"#, escape_html(h)))
                        .collect();
                    let tr: String = t
                        .rows
                        .iter()
                        .map(|r| {
                            let tds: String = r.iter().map(|v| format!(r#"<td style="padding:4px 8px;border-bottom:1px solid #f4f4f5;color:#18181b">{}</td>"#, escape_html(v))).collect();
                            format!("<tr>{tds}</tr>")
                        })
                        .collect();
                    let more = if t.more > 0 {
                        format!(r#"<div style="font-size:11px;color:#71717a;margin-top:4px">{}</div>"#, escape_html(&word(locale, "more", &[("count", &t.more.to_string())])))
                    } else {
                        String::new()
                    };
                    body = format!(r#"<table style="border-collapse:collapse;font-size:12px;width:100%"><thead><tr>{th}</tr></thead><tbody>{tr}</tbody></table>{more}"#);
                }
            }
            format!(r#"<div style="border:1px solid #e4e4e7;border-radius:10px;padding:12px 14px;margin:0 0 10px">{title}{body}</div>"#)
        })
        .collect()
}

/// `digestText`: the e-mail's text part.
pub fn digest_text(cards: &[DigestCard], locale: &str) -> String {
    cards
        .iter()
        .map(|c| {
            if c.heading {
                format!("\n## {}", c.title)
            } else if let Some(error) = c.error.as_deref().filter(|e| !e.is_empty()) {
                format!("{}\n  {}", c.title, word(locale, "failed", &[("error", error)]))
            } else if let Some(figure) = &c.figure {
                format!("{} : {figure}", c.title)
            } else if let Some(text) = c.text.as_deref().filter(|t| !t.is_empty()) {
                text.to_string()
            } else if let Some(t) = &c.table {
                format!("{}\n{}", c.title, t.rows.iter().map(|r| format!("  {}", r.join(" · "))).collect::<Vec<_>>().join("\n"))
            } else {
                c.title.clone()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// `digestLines`: a few lines for a channel.
pub fn digest_lines(cards: &[DigestCard], limit: usize) -> Vec<String> {
    let mut lines = vec![];
    for c in cards {
        if lines.len() >= limit {
            break;
        }
        if let Some(figure) = &c.figure {
            lines.push(format!("**{}** : {figure}", c.title));
        } else if let Some(t) = c.table.as_ref().filter(|t| !t.rows.is_empty()) {
            let heads: Vec<String> = t.rows.iter().take(3).map(|r| r.iter().take(2).cloned().collect::<Vec<_>>().join(" ")).collect();
            lines.push(format!("**{}** : {}", c.title, heads.join(" · ")));
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn writes_values_as_node() {
        let col = json!({ "format": { "currency": "EUR", "decimals": 0 } });
        let f = Formatter::new("fr", Some(&col));
        assert_eq!(f.format(&json!(1234.5)), "1\u{202f}235\u{a0}€");
        let pct = Formatter::new("en", Some(&json!({ "format": { "number_style": "percent", "percent_ratio": false } })));
        assert_eq!(pct.format(&json!(12.5)), "12.5%");
        let month = Formatter::new("fr", Some(&json!({ "unit": "quarter" })));
        assert_eq!(month.format(&json!("2024-05-03")), "T2 2024");
        let plain = Formatter::new("fr", None);
        assert_eq!(plain.format(&json!("2024-05-03")), "3 mai 2024");
        assert_eq!(plain.format(&json!("2024-05-03 09:05:00.000")), "3 mai 2024, 09:05");
        assert_eq!(plain.format(&json!(true)), "✓");
        assert_eq!(plain.format(&json!([1, "a"])), "[1,\"a\"]");
        assert_eq!(plain.format(&Value::String("x".repeat(81))), format!("{}…", "x".repeat(77)));
        assert_eq!(super::plain("# Titre\n\n**gras** [lien](http://x) <b>a</b>"), "Titre gras lien a");
    }
}
