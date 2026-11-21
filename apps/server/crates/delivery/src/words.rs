//! Les mots de ce qui part — e-mails, messages dans un canal — dans la langue de qui les lit
//! (`delivery/words.ts`).

use crate::intl::{day_short, Lang};
use chrono::NaiveDate;
use regex::Regex;
use std::sync::LazyLock;

fn pick(lang: Lang, fr: &'static str, en: &'static str, es: &'static str) -> &'static str {
    match lang {
        Lang::Fr => fr,
        Lang::En => en,
        Lang::Es => es,
    }
}

/// `isLocale(locale) ? locale : 'fr'`.
fn lang(locale: &str) -> Lang {
    match locale {
        "en" => Lang::En,
        "es" => Lang::Es,
        _ => Lang::Fr,
    }
}

fn template(locale: &str, key: &str) -> &'static str {
    let l = lang(locale);
    match key {
        "open" => pick(l, "Ouvrir le tableau de bord", "Open the dashboard", "Abrir el panel"),
        "openQuestion" => pick(l, "Ouvrir la question", "Open the question", "Abrir la pregunta"),
        "attached" => pick(l, "Le tableau de bord est joint à ce message.", "The dashboard is attached to this message.", "El panel va adjunto a este mensaje."),
        "pdf" => pick(l, "Télécharger le PDF", "Download the PDF", "Descargar el PDF"),
        "filters" => pick(l, "Filtres", "Filters", "Filtros"),
        "sentBy" => pick(
            l,
            "Envoyé par eodia insights à la demande de {name}. Les chiffres sont ceux que vous verriez en ouvrant le tableau.",
            "Sent by eodia insights on behalf of {name}. The figures are those you would see opening the dashboard.",
            "Enviado por eodia insights a petición de {name}. Las cifras son las que vería al abrir el panel.",
        ),
        "sentChannel" => pick(l, "Envoyé par eodia insights à la demande de {name}.", "Sent by eodia insights on behalf of {name}.", "Enviado por eodia insights a petición de {name}."),
        "more" => pick(l, "… et {count} lignes de plus", "… and {count} more rows", "… y {count} filas más"),
        "noRows" => pick(l, "Aucune ligne.", "No rows.", "Ninguna fila."),
        "failed" => pick(l, "Cette carte n’a pas pu être calculée : {error}", "This card could not be computed: {error}", "Esta tarjeta no se pudo calcular: {error}"),
        "alertSubject" => pick(l, "Alerte : {name}", "Alert: {name}", "Alerta: {name}"),
        "alertRows" => pick(l, "La question « {question} » renvoie {count} ligne(s).", "The question “{question}” returns {count} row(s).", "La pregunta «{question}» devuelve {count} fila(s)."),
        "alertNoRows" => pick(l, "La question « {question} » ne renvoie plus aucune ligne.", "The question “{question}” returns no rows any more.", "La pregunta «{question}» ya no devuelve ninguna fila."),
        "alertValue" => pick(l, "{column} vaut {value} ({op} {threshold}).", "{column} is {value} ({op} {threshold}).", "{column} vale {value} ({op} {threshold})."),
        "alertWhy" => pick(
            l,
            "Vous recevez ce message parce que {name} a créé cette alerte sur eodia insights.",
            "You receive this message because {name} set up this alert on eodia insights.",
            "Recibe este mensaje porque {name} creó esta alerta en eodia insights.",
        ),
        "test" => pick(l, "[Essai] ", "[Test] ", "[Prueba] "),
        _ => "",
    }
}

/// `word(locale, key, vars)`: `{name}` replaced by its value, by nothing when absent.
pub fn word(locale: &str, key: &str, vars: &[(&str, &str)]) -> String {
    static VAR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{(\w+)\}").unwrap());
    VAR.replace_all(template(locale, key), |c: &regex::Captures| vars.iter().find(|(k, _)| *k == &c[1]).map(|(_, v)| v.to_string()).unwrap_or_default())
        .into_owned()
}

pub fn op_sign(op: &str) -> &'static str {
    match op {
        "lt" => "<",
        "lte" => "≤",
        "gt" => ">",
        "gte" => "≥",
        "eq" => "=",
        "ne" => "≠",
        _ => "",
    }
}

pub fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' | '<' | '>' | '"' | '\'' => out.push_str(&format!("&#{};", c as u32)),
            _ => out.push(c),
        }
    }
    out
}

fn period(token: &str, l: Lang) -> Option<&'static str> {
    Some(match token {
        "today" => pick(l, "aujourd’hui", "today", "hoy"),
        "yesterday" => pick(l, "hier", "yesterday", "ayer"),
        "thisweek" => pick(l, "cette semaine", "this week", "esta semana"),
        "lastweek" => pick(l, "la semaine dernière", "last week", "la semana pasada"),
        "thismonth" => pick(l, "ce mois-ci", "this month", "este mes"),
        "lastmonth" => pick(l, "le mois dernier", "last month", "el mes pasado"),
        "thisquarter" => pick(l, "ce trimestre", "this quarter", "este trimestre"),
        "lastquarter" => pick(l, "le trimestre dernier", "last quarter", "el trimestre pasado"),
        "thisyear" => pick(l, "cette année", "this year", "este año"),
        "lastyear" => pick(l, "l’année dernière", "last year", "el año pasado"),
        _ => return None,
    })
}

fn past_unit(unit: &str, l: Lang) -> Option<&'static str> {
    Some(match unit {
        "days" => pick(l, "{n} derniers jours", "last {n} days", "últimos {n} días"),
        "weeks" => pick(l, "{n} dernières semaines", "last {n} weeks", "últimas {n} semanas"),
        "months" => pick(l, "{n} derniers mois", "last {n} months", "últimos {n} meses"),
        "quarters" => pick(l, "{n} derniers trimestres", "last {n} quarters", "últimos {n} trimestres"),
        "years" => pick(l, "{n} dernières années", "last {n} years", "últimos {n} años"),
        _ => return None,
    })
}

/// `periodLabel`: a date filter's value as people say it.
pub fn period_label(value: &str, locale: &str) -> String {
    static PAST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:past|last)(\d+)(days|weeks|months|quarters|years)$").unwrap());
    static DAY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d{4}-\d{2}-\d{2}$").unwrap());
    static SIDE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(before|after):").unwrap());
    let l = lang(locale);
    let code = match l {
        Lang::Fr => "fr",
        Lang::En => "en",
        Lang::Es => "es",
    };
    let one = |token: &str| -> String {
        if let Some(known) = period(token, l) {
            return known.to_string();
        }
        if let Some(c) = PAST.captures(token) {
            return past_unit(&c[2], l).map(|t| t.replacen("{n}", &c[1], 1)).unwrap_or_else(|| token.to_string());
        }
        if DAY.is_match(token) {
            return match NaiveDate::parse_from_str(token, "%Y-%m-%d") {
                Ok(d) => day_short(code, d),
                Err(_) => "Invalid Date".into(),
            };
        }
        token.to_string()
    };
    let mut parts = value.split('~');
    let from = parts.next().unwrap_or("");
    match parts.next() {
        None => one(&SIDE.replace(value, "")),
        Some(to) => format!("{} → {}", if from.is_empty() { "…".to_string() } else { one(from) }, if to.is_empty() { "…".to_string() } else { one(to) }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_words_and_periods() {
        assert_eq!(word("en", "more", &[("count", "3")]), "… and 3 more rows");
        assert_eq!(word("de", "alertSubject", &[("name", "X")]), "Alerte : X");
        assert_eq!(word("fr", "sentBy", &[]), "Envoyé par eodia insights à la demande de . Les chiffres sont ceux que vous verriez en ouvrant le tableau.");
        assert_eq!(escape_html("<a href=\"x\">'&'</a>"), "&#60;a href=&#34;x&#34;&#62;&#39;&#38;&#39;&#60;/a&#62;");
        assert_eq!(period_label("past12months", "fr"), "12 derniers mois");
        assert_eq!(period_label("before:2024-01-03", "en"), "Jan 3, 2024");
        assert_eq!(period_label("2024-01-03~", "es"), "3 ene 2024 → …");
        assert_eq!(period_label("thisweek~lastweek", "xx"), "cette semaine → la semaine dernière");
    }
}
