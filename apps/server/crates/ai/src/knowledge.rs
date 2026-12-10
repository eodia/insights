//! Ce que le copilote sait du métier de l'équipe : ses **compétences** (des consignes écrites par
//! un administrateur, que le modèle charge avec `use_skill` quand la demande s'y prête), son
//! **glossaire** (les mots de l'équipe reliés aux colonnes et métriques) — et les **avis** 👍/👎
//! laissés sur ses réponses, que les administrateurs relisent pour les améliorer.
//!
//! Le glossaire ne donne aucun droit : ses liens sont résolus avec les tables et métriques que la
//! personne peut lire, ceux qu'elle ne voit pas sont tus.

use std::collections::HashMap;

use eodia_base::actor::require_admin;
use eodia_base::audit::{audit, Audited};
use eodia_base::db::{self, Row};
use eodia_base::error::{invalid, not_found};
use eodia_base::{params, Actor, AppError, AppState};
use eodia_sources::metadata::{list_tables, ListTables};
use serde_json::{json, Map, Value};

use crate::copilot::{fold, js_str};
use crate::providers::utf16_prefix;

/// What the glossary may take of the context sent with a message.
const GLOSSARY_BUDGET: usize = 6000;
/// …and the names of the terms left out, after it.
const OTHER_TERMS_BUDGET: usize = 1500;
const MAX_SKILLS_LISTED: usize = 60;

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).map(str::trim).unwrap_or("")
}

/// One line, its blank lines and runs of spaces brought to one space: the context's `[Contexte]`
/// block ends at the first blank line.
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

// ── Compétences ─────────────────────────────────────────────────────────────

const SKILL_COLUMNS: &str = "id, name, description, instructions, enabled, updated_at";

pub async fn list_skills(st: &AppState, actor: &Actor) -> Result<Vec<Row>, AppError> {
    require_admin(st, actor).await?;
    let c = st.db().await?;
    db::many(&c, &format!("SELECT {SKILL_COLUMNS} FROM ai_skill WHERE workspace_id = $1 ORDER BY lower(name)"), &params![actor.workspace_id]).await
}

async fn name_taken(st: &AppState, table: &str, column: &str, workspace: &str, name: &str, id: Option<&str>) -> Result<bool, AppError> {
    let c = st.db().await?;
    let row = db::one(
        &c,
        &format!("SELECT 1 AS x FROM {table} WHERE workspace_id = $1 AND lower({column}) = lower($2) AND ($3::uuid IS NULL OR id <> $3::uuid)"),
        &params![workspace, name, id],
    )
    .await?;
    Ok(row.is_some())
}

/// Creates a skill (`id` absent) or replaces one.
pub async fn save_skill(st: &AppState, actor: &Actor, id: Option<&str>, input: &Value) -> Result<Row, AppError> {
    require_admin(st, actor).await?;
    let name = s(input, "name");
    if name_taken(st, "ai_skill", "name", &actor.workspace_id, name, id).await? {
        return Err(invalid("Une compétence porte déjà ce nom.", None));
    }
    let enabled = input.get("enabled").and_then(Value::as_bool).unwrap_or(true);
    let c = st.db().await?;
    let row = match id {
        Some(id) => db::one(
            &c,
            &format!(
                "UPDATE ai_skill SET name = $3, description = $4, instructions = $5, enabled = $6, updated_at = now()
                  WHERE id = $1 AND workspace_id = $2 RETURNING {SKILL_COLUMNS}"
            ),
            &params![id, actor.workspace_id, name, s(input, "description"), s(input, "instructions"), enabled],
        )
        .await?
        .ok_or_else(|| not_found(Some("Compétence introuvable.")))?,
        None => db::one(
            &c,
            &format!(
                "INSERT INTO ai_skill (workspace_id, name, description, instructions, enabled, created_by)
                 VALUES ($1, $2, $3, $4, $5, $6) RETURNING {SKILL_COLUMNS}"
            ),
            &params![actor.workspace_id, name, s(input, "description"), s(input, "instructions"), enabled, actor.user_id],
        )
        .await?
        .ok_or_else(|| invalid("Compétence non créée.", None))?,
    };
    drop(c);
    let saved = js_str(row.get("id"));
    let action = if id.is_some() { "ai_skill.update" } else { "ai_skill.create" };
    audit(st, Some(&Audited::from(actor)), action, Some(("ai_skill", Some(&saved))), json!({ "name": name, "enabled": enabled })).await;
    Ok(row)
}

pub async fn delete_skill(st: &AppState, actor: &Actor, id: &str) -> Result<(), AppError> {
    require_admin(st, actor).await?;
    let c = st.db().await?;
    let n = db::exec(&c, "DELETE FROM ai_skill WHERE id = $1 AND workspace_id = $2", &params![id, actor.workspace_id]).await?;
    drop(c);
    if n == 0 {
        return Err(not_found(Some("Compétence introuvable.")));
    }
    audit(st, Some(&Audited::from(actor)), "ai_skill.delete", Some(("ai_skill", Some(id))), json!({})).await;
    Ok(())
}

/// The instructions of a skill the copilot asks for, by its name: `(name, instructions)`.
pub async fn skill_instructions(st: &AppState, actor: &Actor, name: &str) -> Result<Option<(String, String)>, AppError> {
    let c = st.db().await?;
    let rows = db::many(&c, "SELECT name, instructions FROM ai_skill WHERE workspace_id = $1 AND enabled", &params![actor.workspace_id]).await?;
    let wanted = fold(name.trim().trim_matches(['«', '»', '"', '\'', ' ']));
    Ok(rows.iter().find(|r| fold(&js_str(r.get("name"))) == wanted).map(|r| (js_str(r.get("name")), js_str(r.get("instructions")))))
}

// ── Glossaire ───────────────────────────────────────────────────────────────

const TERM_COLUMNS: &str = "id, term, synonyms, definition, refs, updated_at";

pub async fn list_glossary(st: &AppState, actor: &Actor) -> Result<Vec<Row>, AppError> {
    require_admin(st, actor).await?;
    let c = st.db().await?;
    db::many(&c, &format!("SELECT {TERM_COLUMNS} FROM ai_glossary WHERE workspace_id = $1 ORDER BY lower(term)"), &params![actor.workspace_id]).await
}

/// The synonyms given, trimmed, without the term itself nor twice the same.
fn clean_synonyms(term: &str, input: &Value) -> Vec<String> {
    let mut seen = vec![fold(term)];
    let mut out = vec![];
    for v in input.get("synonyms").and_then(Value::as_array).into_iter().flatten() {
        let w = v.as_str().map(str::trim).unwrap_or("");
        if !w.is_empty() && !seen.contains(&fold(w)) {
            seen.push(fold(w));
            out.push(w.to_string());
        }
    }
    out
}

pub async fn save_term(st: &AppState, actor: &Actor, id: Option<&str>, input: &Value) -> Result<Row, AppError> {
    require_admin(st, actor).await?;
    let term = s(input, "term");
    if name_taken(st, "ai_glossary", "term", &actor.workspace_id, term, id).await? {
        return Err(invalid("Ce terme est déjà dans le glossaire.", None));
    }
    let synonyms = clean_synonyms(term, input);
    let refs: Vec<Value> = input
        .get("refs")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|r| json!({ "kind": s(r, "kind"), "id": s(r, "id") }))
        .collect();
    let c = st.db().await?;
    let row = match id {
        Some(id) => db::one(
            &c,
            &format!(
                "UPDATE ai_glossary SET term = $3, synonyms = $4, definition = $5, refs = $6, updated_at = now()
                  WHERE id = $1 AND workspace_id = $2 RETURNING {TERM_COLUMNS}"
            ),
            &params![id, actor.workspace_id, term, synonyms, s(input, "definition"), Value::Array(refs).to_string()],
        )
        .await?
        .ok_or_else(|| not_found(Some("Terme introuvable.")))?,
        None => db::one(
            &c,
            &format!(
                "INSERT INTO ai_glossary (workspace_id, term, synonyms, definition, refs, created_by)
                 VALUES ($1, $2, $3, $4, $5, $6) RETURNING {TERM_COLUMNS}"
            ),
            &params![actor.workspace_id, term, synonyms, s(input, "definition"), Value::Array(refs).to_string(), actor.user_id],
        )
        .await?
        .ok_or_else(|| invalid("Terme non créé.", None))?,
    };
    drop(c);
    let saved = js_str(row.get("id"));
    let action = if id.is_some() { "ai_glossary.update" } else { "ai_glossary.create" };
    audit(st, Some(&Audited::from(actor)), action, Some(("ai_glossary", Some(&saved))), json!({ "term": term })).await;
    Ok(row)
}

pub async fn delete_term(st: &AppState, actor: &Actor, id: &str) -> Result<(), AppError> {
    require_admin(st, actor).await?;
    let c = st.db().await?;
    let n = db::exec(&c, "DELETE FROM ai_glossary WHERE id = $1 AND workspace_id = $2", &params![id, actor.workspace_id]).await?;
    drop(c);
    if n == 0 {
        return Err(not_found(Some("Terme introuvable.")));
    }
    audit(st, Some(&Audited::from(actor)), "ai_glossary.delete", Some(("ai_glossary", Some(id))), json!({})).await;
    Ok(())
}

/// Whether `word` (folded) stands in `text` (folded) as a word of its own, not inside another.
fn has_word(text: &str, word: &str) -> bool {
    if word.is_empty() {
        return false;
    }
    let mut from = 0;
    while let Some(at) = text[from..].find(word) {
        let start = from + at;
        let end = start + word.len();
        let before = text[..start].chars().next_back();
        let after = text[end..].chars().next();
        if !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric) {
            return true;
        }
        from = start + text[start..].chars().next().map(char::len_utf8).unwrap_or(1);
    }
    false
}

/// The words a glossary entry answers to: its term, then its synonyms.
fn words_of(entry: &Row) -> Vec<String> {
    let mut out = vec![js_str(entry.get("term"))];
    out.extend(entry.get("synonyms").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(String::from));
    out
}

/// Where a glossary entry points, as the copilot reads it — only what the person may read.
struct Links {
    columns: HashMap<String, String>,
    metrics: HashMap<String, String>,
}

impl Links {
    async fn of(st: &AppState, actor: &Actor) -> Result<Self, AppError> {
        let mut columns = HashMap::new();
        for t in list_tables(st, actor, ListTables { datasource: None, include_removed: false, with_columns: true }).await? {
            let table = js_str(t.get("qualified"));
            let table_id = js_str(t.get("id"));
            for c in t.get("columns").and_then(Value::as_array).into_iter().flatten() {
                columns.insert(js_str(c.get("id")), format!("colonne {} de {table} (table {table_id})", js_str(c.get("name"))));
            }
        }
        let mut metrics = HashMap::new();
        for m in eodia_content::items::list_by_type(st, actor, "metric").await? {
            metrics.insert(js_str(m.get("id")), format!("métrique « {} » ({})", js_str(m.get("name")), js_str(m.get("id"))));
        }
        Ok(Self { columns, metrics })
    }

    fn line(&self, entry: &Row) -> String {
        let words = words_of(entry);
        let also = if words.len() > 1 { format!(" (aussi : {})", words[1..].join(", ")) } else { String::new() };
        let definition = one_line(&js_str(entry.get("definition")));
        let links: Vec<&String> = entry
            .get("refs")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|r| {
                let id = js_str(r.get("id"));
                match r.get("kind").and_then(Value::as_str) {
                    Some("column") => self.columns.get(&id),
                    Some("metric") => self.metrics.get(&id),
                    _ => None,
                }
            })
            .collect();
        let links = if links.is_empty() { String::new() } else { format!(" → {}", links.iter().map(|l| l.as_str()).collect::<Vec<_>>().join(" ; ")) };
        format!("- « {} »{also} : {definition}{links}", words[0])
    }
}

/// What the copilot knows of the team for this message: its skills, and the glossary — the
/// entries the message speaks of first, then the others as room allows.
pub struct Knowledge {
    pub text: String,
    pub skills: bool,
}

pub async fn knowledge_for(st: &AppState, actor: &Actor, message: &str) -> Result<Knowledge, AppError> {
    let c = st.db().await?;
    let skills = db::many(
        &c,
        "SELECT name, description FROM ai_skill WHERE workspace_id = $1 AND enabled ORDER BY lower(name)",
        &params![actor.workspace_id],
    )
    .await?;
    let glossary = db::many(&c, "SELECT term, synonyms, definition, refs FROM ai_glossary WHERE workspace_id = $1 ORDER BY lower(term)", &params![actor.workspace_id]).await?;
    drop(c);
    let mut parts = vec![];
    if !skills.is_empty() {
        let lines: Vec<String> = skills
            .iter()
            .take(MAX_SKILLS_LISTED)
            .map(|k| format!("- « {} » : {}", js_str(k.get("name")), utf16_prefix(&one_line(&js_str(k.get("description"))), 300)))
            .collect();
        parts.push(format!(
            "Compétences de l'équipe — charge celle qui convient avec use_skill avant de répondre, puis suis ses consignes :\n{}",
            lines.join("\n")
        ));
    }
    if !glossary.is_empty() {
        let folded = fold(message);
        let (mut said, others): (Vec<&Row>, Vec<&Row>) = glossary.iter().partition(|e| words_of(e).iter().any(|w| has_word(&folded, &fold(w.trim()))));
        let links = Links::of(st, actor).await?;
        let mut lines = vec![];
        let mut used = 0;
        let mut left = vec![];
        said.extend(others.iter().copied());
        let matched = glossary.len() - others.len();
        for (i, e) in said.iter().enumerate() {
            let line = links.line(e);
            // What the message speaks of is always given; the rest only while there is room.
            if i < matched || used + line.len() <= GLOSSARY_BUDGET {
                used += line.len();
                lines.push(line);
            } else {
                left.push(js_str(e.get("term")));
            }
        }
        let mut text = format!("Glossaire de l'équipe — le sens de ses mots ; préfère ces colonnes et métriques :\n{}", lines.join("\n"));
        if !left.is_empty() {
            text.push_str(&format!("\nAutres termes du glossaire (demande leur sens si besoin) : {}", utf16_prefix(&left.join(", "), OTHER_TERMS_BUDGET)));
        }
        parts.push(text);
    }
    Ok(Knowledge { text: parts.join("\n"), skills: !skills.is_empty() })
}

// ── Avis ────────────────────────────────────────────────────────────────────

/// What an answer was, read from the conversation: the question before it, its text, its tools and
/// the skills it loaded. `turn` counts the person's messages from 0.
fn answer_of(turns: &[Value], turn: usize) -> Option<(String, String, Vec<String>, Vec<String>)> {
    let mut users = 0usize;
    let mut question = None;
    let (mut answer, mut tools, mut skills) = (String::new(), vec![], vec![]);
    for t in turns {
        let user = t.get("role").and_then(Value::as_str) == Some("user");
        if user {
            if question.is_some() {
                break;
            }
            if users == turn {
                question = Some(js_str(t.get("text")));
            }
            users += 1;
            continue;
        }
        if question.is_none() {
            continue;
        }
        for p in t.get("parts").and_then(Value::as_array).into_iter().flatten() {
            match p.get("type").and_then(Value::as_str) {
                Some("text") => answer.push_str(&js_str(p.get("text"))),
                Some("tool") => {
                    let name = js_str(p.get("name"));
                    if let Some(skill) = p.get("skill").and_then(Value::as_str).filter(|_| p.get("ok") != Some(&Value::Bool(false))) {
                        if !skills.iter().any(|s| s == skill) {
                            skills.push(skill.to_string());
                        }
                    }
                    if !tools.contains(&name) {
                        tools.push(name);
                    }
                }
                _ => {}
            }
        }
    }
    question.map(|q| (q, answer, tools, skills))
}

/// `rating` 1 or -1 gives an opinion on an answer of one's own conversation; 0 takes it back.
pub async fn rate_answer(st: &AppState, actor: &Actor, conversation: &str, turn: usize, rating: i64, comment: &str) -> Result<(), AppError> {
    let read = crate::conversations::read_conversation(st, actor, conversation).await?;
    let c = st.db().await?;
    if rating == 0 {
        db::exec(&c, "DELETE FROM ai_feedback WHERE conversation_id = $1 AND turn = $2", &params![conversation, turn]).await?;
        return Ok(());
    }
    let turns = read.get("turns").and_then(Value::as_array).cloned().unwrap_or_default();
    let (question, answer, tools, skills) = answer_of(&turns, turn).ok_or_else(|| not_found(Some("Réponse introuvable.")))?;
    db::exec(
        &c,
        "INSERT INTO ai_feedback (workspace_id, user_id, conversation_id, turn, rating, comment, question, answer, tools, skills, context_kind)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)
         ON CONFLICT (conversation_id, turn) DO UPDATE SET rating = EXCLUDED.rating, comment = EXCLUDED.comment, question = EXCLUDED.question,
           answer = EXCLUDED.answer, tools = EXCLUDED.tools, skills = EXCLUDED.skills, updated_at = now()",
        &params![
            actor.workspace_id,
            actor.user_id,
            conversation,
            turn,
            rating,
            comment.trim(),
            utf16_prefix(&question, 8000),
            utf16_prefix(&answer, 20_000),
            tools,
            skills,
            read.get("kind").cloned().unwrap_or(Value::Null)
        ],
    )
    .await?;
    Ok(())
}

/// The opinions given on a conversation's answers, by the rank of the question they follow.
pub async fn ratings_of(st: &AppState, conversation: &str) -> Result<HashMap<usize, Value>, AppError> {
    let c = st.db().await?;
    let rows = db::many(&c, "SELECT turn, rating, comment FROM ai_feedback WHERE conversation_id = $1", &params![conversation]).await?;
    Ok(rows
        .iter()
        .filter_map(|r| {
            let turn = r.get("turn").and_then(Value::as_u64)? as usize;
            Some((turn, json!({ "rating": r.get("rating"), "comment": r.get("comment") })))
        })
        .collect())
}

/// What the administrators read: the opinions of the space, newest first, and their tally.
pub async fn list_feedback(st: &AppState, actor: &Actor, rating: Option<i64>, skill: Option<&str>) -> Result<Value, AppError> {
    require_admin(st, actor).await?;
    let c = st.db().await?;
    let items = db::many(
        &c,
        "SELECT f.id, f.rating, f.comment, f.question, f.answer, f.tools, f.skills, f.context_kind, f.created_at, f.conversation_id,
                u.name AS user_name, u.email AS user_email
           FROM ai_feedback f LEFT JOIN app_user u ON u.id = f.user_id
          WHERE f.workspace_id = $1 AND ($2::int IS NULL OR f.rating = $2::int) AND ($3::text IS NULL OR $3::text = ANY(f.skills))
          ORDER BY f.created_at DESC LIMIT 300",
        &params![actor.workspace_id, rating, skill],
    )
    .await?;
    let total = db::one(
        &c,
        "SELECT count(*) FILTER (WHERE rating = 1)::int AS up, count(*) FILTER (WHERE rating = -1)::int AS down FROM ai_feedback WHERE workspace_id = $1",
        &params![actor.workspace_id],
    )
    .await?
    .unwrap_or_default();
    let skills = db::many(
        &c,
        "SELECT s AS skill, count(*) FILTER (WHERE rating = 1)::int AS up, count(*) FILTER (WHERE rating = -1)::int AS down
           FROM ai_feedback, unnest(skills) AS s WHERE workspace_id = $1 GROUP BY s ORDER BY count(*) DESC, s",
        &params![actor.workspace_id],
    )
    .await?;
    let mut out = Map::new();
    out.insert("items".into(), json!(items));
    out.insert("up".into(), total.get("up").cloned().unwrap_or(json!(0)));
    out.insert("down".into(), total.get("down").cloned().unwrap_or(json!(0)));
    out.insert("skills".into(), json!(skills));
    Ok(Value::Object(out))
}

/// An opinion read and dealt with.
pub async fn delete_feedback(st: &AppState, actor: &Actor, id: &str) -> Result<(), AppError> {
    require_admin(st, actor).await?;
    let c = st.db().await?;
    db::exec(&c, "DELETE FROM ai_feedback WHERE id = $1 AND workspace_id = $2", &params![id, actor.workspace_id]).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_stand_alone() {
        assert!(has_word("le ca du mois", "ca"));
        assert!(has_word("ca", "ca"));
        assert!(has_word("quel ca ?", "ca"));
        assert!(!has_word("le cadre", "ca"));
        assert!(!has_word("deca", "ca"));
        assert!(has_word("les clients actifs du mois", "clients actifs"));
        assert!(has_word("x é ca", "ca"));
    }

    #[test]
    fn an_answer_follows_its_question() {
        let turns = vec![
            json!({ "role": "user", "text": "Q1" }),
            json!({ "role": "assistant", "parts": [{ "type": "text", "text": "R1" }] }),
            json!({ "role": "user", "text": "Q2" }),
            json!({ "role": "assistant", "parts": [
                { "type": "tool", "name": "use_skill", "ok": true, "skill": "Ventes" },
                { "type": "tool", "name": "run_query", "ok": true },
                { "type": "text", "text": "R2" },
            ] }),
        ];
        let (q, a, tools, skills) = answer_of(&turns, 1).unwrap();
        assert_eq!((q.as_str(), a.as_str()), ("Q2", "R2"));
        assert_eq!(tools, ["use_skill", "run_query"]);
        assert_eq!(skills, ["Ventes"]);
        assert_eq!(answer_of(&turns, 0).unwrap().1, "R1");
        assert!(answer_of(&turns, 2).is_none());
    }
}
