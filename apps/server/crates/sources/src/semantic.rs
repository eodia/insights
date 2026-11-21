//! Pré-devine le type sémantique et le format d'une colonne (`sources/semantic.ts`), d'après son
//! nom, son type et son empreinte. Une proposition seulement : ce que la personne choisit dans
//! « Structure » prime et n'est jamais écrasé par une synchronisation.

use crate::util::strip_accents;
use eodia_base::rows::kind_of_trino_type;
use regex::Regex;
use serde_json::{json, Value};
use std::sync::LazyLock;

fn fold(s: &str) -> String {
    strip_accents(s).to_lowercase()
}

const TEXT: &[&str] = &["text"];
const NUM: &[&str] = &["number"];
const TIME: &[&str] = &["date", "datetime"];
const TEXT_NUM: &[&str] = &["text", "number"];

static RULES: LazyLock<Vec<(&'static str, Regex, &'static [&'static str])>> = LazyLock::new(|| {
    let r = |t: &'static str, re: &str, k: &'static [&'static str]| (t, Regex::new(re).unwrap(), k);
    vec![
        r("email", r"(^|_)(e?mail|courriel)(_|$)", TEXT),
        r("avatar_url", r"avatar", TEXT),
        r("image_url", r"(image|photo|picture|img|logo|vignette)", TEXT),
        r("url", r"(url|lien|link|site_?web|website)", TEXT),
        r("phone", r"(phone|tel(ephone)?|mobile|portable|fax)", TEXT),
        r("zip", r"(code_?postal|zip|postcode|postal_code|^cp$)", TEXT_NUM),
        r("country", r"(^|_)(pays|country|nation)(_|$)", TEXT),
        r("region", r"(region|state|province|departement)", TEXT),
        r("city", r"(ville|city|commune|town|localite)", TEXT),
        r("address", r"(adresse|address|rue|street)", TEXT),
        r("latitude", r"(^|_)lat(itude)?$", NUM),
        r("longitude", r"(^|_)(lon|lng|long|longitude)$", NUM),
        r("birth_date", r"(naissance|birth|dob|anniversaire)", TIME),
        r("cancelled_at", r"(annul|cancel)", TIME),
        r("updated_at", r"(updated|modifi|mis_a_jour|maj_le|_maj$|last_update)", TIME),
        r("created_at", r"(cree|created|creation|inscri|signup|registered|date_ajout)", TIME),
        r("discount", r"(remise|discount|rabais|reduction)", NUM),
        r("cost", r"(cout|cost|achat|depense|expense)", NUM),
        r("price", r"(prix|price|tarif|pu_|unit_price)", NUM),
        r("amount", r"(montant|amount|total|revenue|chiffre|^ca$|_ca$|ca_|salaire|salary|frais|budget)", NUM),
        r("percentage", r"(pourcent|percent|pct|taux|ratio|rate$)", NUM),
        r("rating", r"(^|_)(note|rating|stars|etoiles?|satisfaction|nps)(_|$)", NUM),
        r("score", r"score", NUM),
        r("duration", r"(duree|duration|delai|elapsed|temps_)", NUM),
        r("quantity", r"(quantite|qty|quantity|^nb_|_nb$|nombre|stock|count$)", NUM),
        r("status", r"(statut|status|etat|state$|stage|etape)", TEXT),
        r("title", r"(^|_)(titre|title|sujet|subject)(_|$)", TEXT),
        r("entity_name", r"^(nom|name|libelle|label|raison_sociale|full_?name|nom_complet)$", TEXT),
        r("comment", r"(commentaire|comment|remarque|note_libre|avis_texte|message)", TEXT),
        r("description", r"(description|desc$|resume|summary|details?)", TEXT),
        r("event_at", r"(_le$|_at$|^date|date$|_on$|survenu|timestamp)", TIME),
    ]
});

static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(^id$|_id$)").unwrap());

/// What the guess reads of a fingerprint (`Fingerprint` of the contracts).
#[derive(Debug, Clone, Copy, Default)]
pub struct Fp {
    pub sample: f64,
    pub nulls: f64,
    pub distinct: f64,
    pub avg_length: Option<f64>,
}

impl Fp {
    pub fn of(v: &Value) -> Option<Self> {
        let o = v.as_object()?;
        let n = |k: &str| o.get(k).and_then(Value::as_f64).unwrap_or(0.0);
        Some(Self { sample: n("sample"), nulls: n("nulls"), distinct: n("distinct"), avg_length: o.get("avg_length").and_then(Value::as_f64) })
    }
}

pub fn guess_semantic(name: &str, ty: &str, pk: bool, fk: bool, fp: Option<Fp>) -> Option<&'static str> {
    if pk {
        return Some("pk");
    }
    if fk {
        return Some("fk");
    }
    let kind = kind_of_trino_type(ty);
    let name = fold(name);
    if kind == "json" {
        return Some("json");
    }
    if kind == "boolean" {
        return Some("business_boolean");
    }
    for (t, re, kinds) in RULES.iter() {
        if kinds.contains(&kind) && re.is_match(&name) {
            return Some(t);
        }
    }
    // An identifier-looking number pointing nowhere: no meaning to guess.
    if ID.is_match(&name) {
        return None;
    }
    if let Some(fp) = fp.filter(|f| kind == "text" && f.sample > 0.0) {
        let non_null = fp.sample - fp.nulls;
        let avg = fp.avg_length.unwrap_or(0.0);
        if non_null > 0.0 && fp.distinct <= 50.0 && fp.distinct / non_null < 0.3 && avg < 40.0 {
            return Some("category");
        }
        if avg > 80.0 {
            return Some("description");
        }
    }
    if kind == "date" || kind == "datetime" {
        return Some("event_at");
    }
    None
}

/// The format a semantic type suggests; the person can change it.
pub fn default_format(semantic: Option<&str>, name: &str) -> Value {
    let n = fold(name);
    let m = |re: &str| Regex::new(re).unwrap().is_match(&n);
    match semantic {
        Some("amount" | "price" | "cost" | "discount") => json!({ "number_style": "currency", "currency": "EUR", "decimals": 2 }),
        Some("percentage") => json!({ "number_style": "percent", "percent_ratio": true, "decimals": 1 }),
        Some("rating") => json!({ "number_style": "rating", "rating_max": 5, "decimals": 1 }),
        Some("duration") => {
            let unit = if m(r"_h$|heure|hour") {
                "h"
            } else if m(r"_min$|minute") {
                "min"
            } else if m(r"_ms$") {
                "ms"
            } else if m(r"_j$|jour|day") {
                "d"
            } else {
                "s"
            };
            json!({ "number_style": "duration", "duration_unit": unit })
        }
        Some("quantity") => json!({ "number_style": "integer" }),
        Some("latitude" | "longitude") => json!({ "number_style": "decimal", "decimals": 4, "separators": false }),
        Some("pk" | "fk" | "zip") => json!({ "separators": false }),
        Some("birth_date") => json!({ "date_style": "long", "time": "none" }),
        _ => json!({}),
    }
}

/// Whether a column's values make a list worth keeping (filters, colours, pictograms).
pub fn keeps_values(kind: &str, semantic: Option<&str>, fp: Option<Fp>) -> bool {
    let Some(fp) = fp else { return false };
    if fp.distinct == 0.0 || fp.distinct > 1000.0 {
        return false;
    }
    const NEVER: [&str; 12] = ["pk", "email", "url", "image_url", "avatar_url", "phone", "description", "comment", "json", "address", "latitude", "longitude"];
    if semantic.is_some_and(|s| NEVER.contains(&s)) {
        return false;
    }
    match kind {
        "boolean" | "text" => true,
        "number" => matches!(semantic, Some("rating" | "category" | "status")) || fp.distinct <= 20.0,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guesses_as_node() {
        assert_eq!(guess_semantic("E-mail", "varchar", false, false, None), None);
        assert_eq!(guess_semantic("email", "varchar", false, false, None), Some("email"));
        assert_eq!(guess_semantic("Montant_TTC", "decimal(10,2)", false, false, None), Some("amount"));
        assert_eq!(guess_semantic("créé_le", "timestamp(3)", false, false, None), Some("created_at"));
        assert_eq!(guess_semantic("client_id", "integer", false, false, None), None);
        assert_eq!(guess_semantic("x", "integer", true, false, None), Some("pk"));
        let fp = Fp { sample: 100.0, nulls: 0.0, distinct: 5.0, avg_length: Some(7.0) };
        assert_eq!(guess_semantic("segment", "varchar", false, false, Some(fp)), Some("category"));
        assert_eq!(guess_semantic("jour", "date", false, false, None), Some("event_at"));
    }

    #[test]
    fn formats_in_node_key_order() {
        assert_eq!(serde_json::to_string(&default_format(Some("price"), "prix")).unwrap(), r#"{"number_style":"currency","currency":"EUR","decimals":2}"#);
        assert_eq!(default_format(Some("duration"), "duree_min")["duration_unit"], "min");
        assert_eq!(default_format(None, "x"), json!({}));
    }

    #[test]
    fn keeps_values_as_node() {
        let fp = Some(Fp { sample: 10.0, nulls: 0.0, distinct: 30.0, avg_length: None });
        assert!(keeps_values("text", None, fp));
        assert!(!keeps_values("number", None, fp));
        assert!(keeps_values("number", Some("rating"), fp));
        assert!(!keeps_values("text", Some("email"), fp));
    }
}
