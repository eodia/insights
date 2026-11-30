//! The summary card (`packages/core/src/ai/summary.ts`): a few lines the assistant writes from a
//! dashboard's cards — their results as the reader sees them, the filters applied —, as the
//! card's prompt asks. Every card runs as the reader, through the dashboard: the summary knows
//! nothing they could not see. Its text is kept a few minutes for the same filters.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use eodia_base::error::{internal, invalid, not_found};
use eodia_base::{Actor, AppError, Shared};
use eodia_contracts::constants::summary_limits;
use eodia_query::engine::{self, CardRun, Failure};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;

use crate::attachments::js_trim;
use crate::copilot::{js_str, stringify, truthy};
use crate::providers::{provider_for, utf16_prefix, Provider};

const SYSTEM: &str = "Tu rédiges le résumé d'un tableau de bord d'eodia insights, un outil de BI, pour les personnes qui le lisent.
On te donne la consigne de l'auteur du tableau, les filtres appliqués et les résultats de quelques cartes (en CSV, parfois tronqués).
Règles :
- Suis la consigne. Sans consigne de forme : trois à cinq phrases ou puces, les chiffres qui comptent, une tendance, un point d'attention.
- Ne cite que des chiffres présents dans les données ; arrondis-les comme un lecteur pressé (12,4 k€, 18 %). N'invente rien ; si les données ne suffisent pas, dis-le en une phrase.
- Markdown simple : **gras** pour les chiffres clés, des puces au besoin, pas de titre.
- Pas de préambule (« Voici le résumé… ») ni de conclusion générique.";

/// `ANSWER_IN`: the reader's language.
pub fn write_in(locale: &str) -> &'static str {
    match locale {
        "en" => "Write in English.",
        "es" => "Escribe en español.",
        _ => "Écris en français.",
    }
}

const KEPT: Duration = Duration::from_secs(10 * 60);

#[derive(Default)]
struct Kept(Mutex<HashMap<String, (String, String, Instant)>>);

/// A summary: its text and when it was written.
pub struct Summary {
    pub text: String,
    pub at: String,
}

/// A cell as text in CSV: quoted when it must be.
fn cell(value: Option<&Value>) -> String {
    let s = match value {
        None | Some(Value::Null) => return String::new(),
        Some(v @ (Value::Array(_) | Value::Object(_))) => stringify(v),
        Some(v) => js_str(Some(v)),
    };
    if s.contains(['"', ',', '\n']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s
    }
}

/// `parameterHasValue`; a value neither text nor list fails as it does in Node.
fn has_value(v: Option<&Value>) -> Result<bool, AppError> {
    match v {
        None | Some(Value::Null) => Ok(false),
        Some(Value::String(s)) => Ok(!js_trim(s).is_empty()),
        Some(Value::Array(a)) => Ok(a.iter().any(|x| !x.is_null() && x.as_str() != Some(""))),
        Some(_) => Err(internal("value.some is not a function")),
    }
}

fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// The text blocks of a turn, joined and trimmed.
pub fn text_of(content: &[Value]) -> String {
    let all: String = content
        .iter()
        .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
        .map(|b| js_str(b.get("text")))
        .collect();
    js_trim(&all).to_string()
}

/// `INSERT INTO ai_call …`, its failure ignored.
pub async fn log_call(st: &Shared, actor: &Actor, provider: &Provider, kind: &str, usage: (i64, i64), started: Instant, error: Option<&str>) {
    let Ok(c) = st.db().await else { return };
    let none: Vec<String> = vec![];
    let _ = eodia_base::db::exec(
        &c,
        "INSERT INTO ai_call (user_id, provider, model, context_kind, input_tokens, output_tokens, tools, duration_ms, error) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
        &eodia_base::params![actor.user_id, provider.name, provider.model, kind, usage.0, usage.1, none, started.elapsed().as_millis() as u64, error],
    )
    .await;
}

/// One turn without tools: the text, or the provider's error, logged either way.
pub async fn ask(st: &Shared, actor: &Actor, provider: &Provider, system: &str, message: String, kind: &str) -> Result<String, String> {
    let started = Instant::now();
    let mut ignore = |_: &str| {};
    let messages = [json!({ "role": "user", "content": message })];
    let r = provider.turn(system, &[], &messages, &mut ignore, &CancellationToken::new()).await;
    match r {
        Ok(turn) => {
            log_call(st, actor, provider, kind, (turn.input, turn.output), started, None).await;
            Ok(text_of(&turn.content))
        }
        Err(e) => {
            log_call(st, actor, provider, kind, (0, 0), started, Some(&e.message)).await;
            Err(e.message)
        }
    }
}

/// `summarizeCard`: the summary of a card of kind `summary`, the filters at `values`. An editor
/// may send the card as it is being set (`draft`): it is read, the dashboard being theirs to change.
#[allow(clippy::too_many_arguments)]
pub async fn summarize_card(
    st: &Shared,
    actor: &Actor,
    dashboard_id: &str,
    card_id: &str,
    values: &Map<String, Value>,
    locale: &str,
    draft: Option<&Value>,
    fresh: bool,
    locked: Option<&Map<String, Value>>,
) -> Result<Summary, AppError> {
    let Some(provider) = provider_for(&st.cfg.ai) else {
        return Err(AppError::new("AI_DISABLED", "L'assistant n'est pas configuré sur cette instance (clé de fournisseur absente)."));
    };
    let d = eodia_content::items::get_dashboard(st, actor, dashboard_id).await?;
    let cards = d.get("cards").and_then(Value::as_array).cloned().unwrap_or_default();
    let saved = cards.iter().find(|c| c.get("id").and_then(Value::as_str) == Some(card_id));
    let card = match draft {
        Some(dr) if dr.get("id").and_then(Value::as_str) == Some(card_id) && d.get("access").and_then(Value::as_str) != Some("view") => Some(dr),
        _ => saved,
    };
    let Some(card) = card.filter(|c| c.get("kind").and_then(Value::as_str) == Some("summary") && truthy(c.get("summary"))) else {
        return Err(not_found(Some("Carte introuvable.")));
    };
    let summary = &card["summary"];
    let prompt = summary.get("prompt").and_then(Value::as_str).ok_or_else(|| internal("summary.prompt"))?;
    let chosen = summary.get("cards").and_then(Value::as_array).ok_or_else(|| internal("summary.cards"))?;
    if js_trim(prompt).is_empty() && chosen.is_empty() {
        return Err(invalid("Donnez une consigne et choisissez les cartes à résumer.", None));
    }
    let mut merged = values.clone();
    for (k, v) in locked.into_iter().flatten() {
        merged.insert(k.clone(), v.clone());
    }

    let key = {
        let mut h = Sha256::new();
        h.update(stringify(&json!([d.get("id"), d.get("updated_at"), card, merged, locale, actor.user_id])).as_bytes());
        format!("{:x}", h.finalize())
    };
    let kept = st.ext::<Kept>();
    if !fresh {
        if let Some((text, at, until)) = kept.0.lock().unwrap().get(&key) {
            if *until > Instant::now() {
                return Ok(Summary { text: text.clone(), at: at.clone() });
            }
        }
    }

    // The filters as the reader reads them.
    let mut filters = vec![];
    for p in d.get("parameters").and_then(Value::as_array).cloned().unwrap_or_default() {
        let id = js_str(p.get("id"));
        if has_value(merged.get(&id))? {
            let label = if truthy(p.get("label")) { js_str(p.get("label")) } else { id.clone() };
            let shown = merged.get(&id).map(stringify).unwrap_or_default();
            filters.push(format!("- {label} : {shown}"));
        }
    }
    let filters = filters.join("\n");

    // Each card as CSV, a few rows: what the summary reads.
    let mut budget = summary_limits::CHARS;
    let mut blocks: Vec<String> = vec![];
    for id in chosen.iter().take(summary_limits::CARDS as usize) {
        let id = js_str(Some(id));
        let source = cards.iter().find(|c| js_str(c.get("id")) == id && c.get("kind").and_then(Value::as_str) == Some("question"));
        let Some(source) = source else { continue };
        if budget <= 0 {
            continue;
        }
        let mut title = if truthy(source.get("title")) { js_str(source.get("title")) } else { String::new() };
        if title.is_empty() && truthy(source.get("question")) {
            title = match eodia_content::items::get_question(st, actor, &js_str(source.get("question"))).await {
                Ok(q) => js_str(q.get("name")),
                Err(_) => String::new(),
            };
        }
        if title.is_empty() {
            title = "Carte".into();
        }
        let opts = CardRun { origin: Some("card"), locked: locked.cloned().unwrap_or_default(), ..Default::default() };
        match engine::run_card(st, actor, &js_str(d.get("id")), &id, &merged, opts).await {
            Ok(result) => {
                let all = result.get("columns").and_then(Value::as_array).cloned().unwrap_or_default();
                let shown: Vec<(usize, &Value)> = all.iter().enumerate().filter(|(_, c)| !truthy(c.get("hidden"))).collect();
                let rows = result.get("rows").and_then(Value::as_array).cloned().unwrap_or_default();
                let taken = &rows[..rows.len().min(summary_limits::ROWS as usize)];
                let mut lines = vec![shown.iter().map(|(_, c)| cell(c.get("label"))).collect::<Vec<_>>().join(",")];
                for r in taken {
                    lines.push(shown.iter().map(|(i, _)| cell(r.get(*i))).collect::<Vec<_>>().join(","));
                }
                let mut csv = lines.join("\n");
                if csv.encode_utf16().count() as i64 > budget {
                    csv = format!("{}\n…", utf16_prefix(&csv, budget as usize));
                }
                budget -= csv.encode_utf16().count() as i64;
                let more = if rows.len() > taken.len() { format!(" ({} premières lignes sur {})", taken.len(), rows.len()) } else { String::new() };
                blocks.push(format!("### {title}{more}\n```csv\n{csv}\n```"));
            }
            // A card the reader may not read stays out, said so.
            Err(Failure::App(e)) => blocks.push(format!("### {title}\n(illisible : {})", e.message)),
        }
    }

    let prompt = js_trim(prompt);
    let description = if truthy(d.get("description")) { format!(" — {}", js_str(d.get("description"))) } else { String::new() };
    let message = [
        format!("Consigne : {}", if prompt.is_empty() { "Résume ce que montrent ces cartes." } else { prompt }),
        format!("Tableau de bord : {}{description}", js_str(d.get("name"))),
        if filters.is_empty() { "Aucun filtre appliqué.".to_string() } else { format!("Filtres appliqués :\n{filters}") },
        if blocks.is_empty() {
            "Aucune carte choisie : réponds à la consigne sans données, ou dis qu’il en faut.".to_string()
        } else {
            format!("Données :\n\n{}", blocks.join("\n\n"))
        },
        write_in(locale).to_string(),
    ]
    .join("\n\n");

    let text = ask(st, actor, &provider, SYSTEM, message, "summary").await.map_err(internal)?;
    let at = now_iso();
    let mut map = kept.0.lock().unwrap();
    let now = Instant::now();
    map.retain(|_, v| v.2 >= now);
    if map.len() < 500 {
        map.insert(key, (text.clone(), at.clone(), now + KEPT));
    }
    Ok(Summary { text, at })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cells_quote_when_they_must() {
        assert_eq!(cell(Some(&json!("a,b"))), "\"a,b\"");
        assert_eq!(cell(Some(&json!("dit \"oui\""))), "\"dit \"\"oui\"\"\"");
        assert_eq!(cell(Some(&json!(1.5))), "1.5");
        assert_eq!(cell(Some(&json!({ "a": 1 }))), "\"{\"\"a\"\":1}\"");
        assert_eq!(cell(None), "");
    }
}
