//! Les messages de l'API dans la langue de la personne, et la langue d'une requête
//! (`requestLocaleOf` de `@eodia/contracts`). Les messages s'écrivent en français ; leurs
//! traductions sont `crates/base/i18n/<code>.json` (la phrase française comme clé, `{1}`, `{2}`…
//! à la place de ce que le message calcule), lues à la compilation. `pnpm i18n` les vérifie
//! (`tooling/i18n/extract-api.mjs`).

use regex::Regex;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Locale {
    Fr,
    En,
    Es,
}

struct Catalog {
    exact: std::collections::HashMap<String, String>,
    patterns: Vec<(Regex, String)>,
}

/// A catalog `{ "phrase française": "traduction" }`, in its order (patterns are tried in it).
fn parse_catalog(source: &str) -> Catalog {
    let entries: indexmap::IndexMap<String, String> = serde_json::from_str(source).expect("catalogue i18n");
    let placeholder = Regex::new(r"\{\d+\}").unwrap();
    let mut exact = std::collections::HashMap::new();
    let mut patterns = Vec::new();
    for (key, text) in entries {
        if placeholder.is_match(&key) {
            let parts: Vec<String> = placeholder.split(&key).map(regex::escape).collect();
            if let Ok(re) = Regex::new(&format!("^{}$", parts.join(r"([\s\S]*?)"))) {
                patterns.push((re, text.clone()));
            }
        }
        exact.insert(key, text);
    }
    Catalog { exact, patterns }
}

fn catalog(locale: Locale) -> Option<&'static Catalog> {
    static EN: OnceLock<Catalog> = OnceLock::new();
    static ES: OnceLock<Catalog> = OnceLock::new();
    match locale {
        Locale::Fr => None,
        Locale::En => Some(EN.get_or_init(|| parse_catalog(include_str!("../i18n/en.json")))),
        Locale::Es => Some(ES.get_or_init(|| parse_catalog(include_str!("../i18n/es.json")))),
    }
}

/// A French message of the API in `locale`; one nobody translated stays French.
pub fn localize(message: &str, locale: Locale) -> String {
    let Some(cat) = catalog(locale) else { return message.to_string() };
    if let Some(t) = cat.exact.get(message) {
        return t.clone();
    }
    static GROUP: OnceLock<Regex> = OnceLock::new();
    let group = GROUP.get_or_init(|| Regex::new(r"\{(\d+)\}").unwrap());
    for (re, text) in &cat.patterns {
        if let Some(m) = re.captures(message) {
            return group
                .replace_all(text, |c: &regex::Captures| {
                    let n: usize = c[1].parse().unwrap_or(usize::MAX);
                    m.get(n).map(|g| g.as_str().to_string()).unwrap_or_else(|| c[0].to_string())
                })
                .into_owned();
        }
    }
    message.to_string()
}

fn locale_of_tag(tag: &str) -> Option<Locale> {
    let lower = tag.trim().to_lowercase();
    let language = lower.split(['-', '_']).next().unwrap_or("");
    match language {
        "fr" => Some(Locale::Fr),
        "en" => Some(Locale::En),
        "es" => Some(Locale::Es),
        _ => None,
    }
}

/// Parses a JS-`Number`-like weight; unparsable → 0, as `Number.isFinite` would refuse it.
fn weight_of(q: &str) -> f64 {
    crate::jsnum::js_number(q).filter(|n| n.is_finite()).unwrap_or(0.0)
}

fn accepted_languages(header: Option<&str>) -> Vec<String> {
    let Some(header) = header else { return vec![] };
    let mut entries: Vec<(String, f64, usize)> = header
        .split(',')
        .enumerate()
        .map(|(index, part)| {
            let mut it = part.trim().split(';');
            let tag = it.next().unwrap_or("").trim().to_string();
            let q = it.map(|p| p.trim()).find(|p| p.starts_with("q="));
            let weight = match q {
                None => 1.0,
                Some(q) => weight_of(&q[2..]),
            };
            (tag, weight, index)
        })
        .filter(|(tag, w, _)| !tag.is_empty() && tag != "*" && *w > 0.0)
        .collect();
    entries.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal).then(a.2.cmp(&b.2)));
    entries.into_iter().map(|e| e.0).collect()
}

/// The language of a request: the cookie's choice, else the browser's, else English.
pub fn request_locale(cookie: Option<&str>, accept_language: Option<&str>) -> Locale {
    if let Some(cookie) = cookie {
        let chosen = cookie
            .split(';')
            .map(|p| p.trim())
            .find(|p| p.starts_with("eodia-locale="))
            .map(|p| &p["eodia-locale=".len()..]);
        match chosen {
            Some("fr") => return Locale::Fr,
            Some("en") => return Locale::En,
            Some("es") => return Locale::Es,
            _ => {}
        }
    }
    for tag in accepted_languages(accept_language) {
        if let Some(l) = locale_of_tag(&tag) {
            return l;
        }
    }
    Locale::En
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translates_exact_and_patterns() {
        assert_eq!(localize("Connectez-vous pour continuer.", Locale::En), "Sign in to continue.");
        assert_eq!(localize("Connectez-vous pour continuer.", Locale::Fr), "Connectez-vous pour continuer.");
        assert_eq!(localize("{1} ligne(s)", Locale::En), "{1} row(s)");
        assert_eq!(localize("12 ligne(s)", Locale::En), "12 row(s)");
        assert_eq!(localize("Un message inconnu", Locale::En), "Un message inconnu");
        assert!(catalog(Locale::En).unwrap().exact.len() > 100);
        // The same sentences in every language.
        let es = catalog(Locale::Es).unwrap();
        let en = catalog(Locale::En).unwrap();
        assert_eq!(es.exact.len(), en.exact.len());
        assert!(en.exact.keys().all(|k| es.exact.contains_key(k)));
    }

    #[test]
    fn reads_the_locale() {
        assert_eq!(request_locale(Some("a=b; eodia-locale=es"), Some("fr")), Locale::Es);
        assert_eq!(request_locale(None, Some("de-DE,fr;q=0.8,en;q=0.9")), Locale::En);
        assert_eq!(request_locale(None, Some("de,fr-FR;q=0.5")), Locale::Fr);
        assert_eq!(request_locale(None, None), Locale::En);
    }
}
