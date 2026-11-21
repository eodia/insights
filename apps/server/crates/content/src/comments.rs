//! Commentaires des cartes et annotations des dates d'un graphique (`content/comments.ts`).
//! Qui peut ouvrir le tableau de bord (ou la question) les lit et ajoute les siens ; on retire
//! les siens — un éditeur de l'élément, tous.

use crate::access::Access;
use crate::common::{arr, exec, many, one, person, present, text, val};
use crate::items::{access_of, get_dashboard, get_question};
use crate::notifications::{notify_mentions, About};
use eodia_base::db::Row;
use eodia_base::error::{forbidden, invalid, not_found};
use eodia_base::users::summary_of;
use eodia_base::{params, Actor, AppError, AppState, Shared};
use serde_json::{Map, Value};

// ── Commentaires ─────────────────────────────────────────────────────────────

pub async fn list_card_comments(st: &AppState, actor: &Actor, dashboard_id: &str) -> Result<Vec<Value>, AppError> {
    get_dashboard(st, actor, dashboard_id).await?;
    let rows = many(
        st,
        "SELECT id, card_id, user_id, body, created_at, edited_at FROM card_comment WHERE dashboard_id = $1 ORDER BY created_at",
        &params![dashboard_id],
    )
    .await?;
    let ids: Vec<Option<&str>> = rows.iter().map(|r| text(r, "user_id")).collect();
    let authors = summary_of(st, &ids).await?;
    Ok(rows
        .iter()
        .map(|r| {
            let mut m = Map::new();
            m.insert("id".into(), val(r, "id"));
            m.insert("card".into(), val(r, "card_id"));
            m.insert("body".into(), val(r, "body"));
            m.insert("author".into(), person(&authors, text(r, "user_id")));
            m.insert("created_at".into(), val(r, "created_at"));
            m.insert("edited_at".into(), val(r, "edited_at"));
            m.insert("mine".into(), Value::Bool(text(r, "user_id") == Some(actor.user_id.as_str())));
            Value::Object(m)
        })
        .collect())
}

fn has_card(d: &Value, card: &str) -> bool {
    arr(d.get("cards")).iter().any(|c| c.get("id").and_then(Value::as_str) == Some(card))
}

pub async fn add_card_comment(st: &Shared, actor: &Actor, dashboard_id: &str, card: &str, body: &str) -> Result<(), AppError> {
    let d = get_dashboard(st, actor, dashboard_id).await?;
    if !has_card(&d, card) {
        return Err(not_found(Some("Carte introuvable.")));
    }
    exec(
        st,
        "INSERT INTO card_comment (dashboard_id, card_id, user_id, body) VALUES ($1, $2, $3, $4)",
        &params![dashboard_id, card, actor.user_id, crate::common::js_trim(body)],
    )
    .await?;
    notify_mentions(st, actor, About { dashboard: Some(dashboard_id), question: None, card: Some(card) }, body).await
}

pub async fn delete_card_comment(st: &AppState, actor: &Actor, dashboard_id: &str, id: &str) -> Result<(), AppError> {
    let d = get_dashboard(st, actor, dashboard_id).await?;
    let row = one(st, "SELECT user_id FROM card_comment WHERE id = $1 AND dashboard_id = $2", &params![id, dashboard_id])
        .await?
        .ok_or_else(|| not_found(Some("Commentaire introuvable.")))?;
    if text(&row, "user_id") != Some(actor.user_id.as_str()) && access_of(&d) == Access::View {
        return Err(forbidden(Some("Ce commentaire est à quelqu’un d’autre.")));
    }
    exec(st, "DELETE FROM card_comment WHERE id = $1", &params![id]).await?;
    Ok(())
}

// ── Annotations ─────────────────────────────────────────────────────────────

const SELECT: &str = "SELECT id, question_id, dashboard_id, card_id, to_char(at, 'YYYY-MM-DD') AS at, to_char(end_at, 'YYYY-MM-DD') AS end_at, label, color, user_id FROM annotation";

async fn to_annotations(st: &AppState, actor: &Actor, rows: &[Row]) -> Result<Vec<Value>, AppError> {
    let ids: Vec<Option<&str>> = rows.iter().map(|r| text(r, "user_id")).collect();
    let authors = summary_of(st, &ids).await?;
    Ok(rows
        .iter()
        .map(|r| {
            let mut m = Map::new();
            m.insert("id".into(), val(r, "id"));
            m.insert("question".into(), val(r, "question_id"));
            m.insert("dashboard".into(), val(r, "dashboard_id"));
            m.insert("card".into(), val(r, "card_id"));
            m.insert("at".into(), val(r, "at"));
            m.insert("end".into(), val(r, "end_at"));
            m.insert("label".into(), val(r, "label"));
            m.insert("color".into(), val(r, "color"));
            m.insert("author".into(), person(&authors, text(r, "user_id")));
            m.insert("mine".into(), Value::Bool(text(r, "user_id") == Some(actor.user_id.as_str())));
            Value::Object(m)
        })
        .collect())
}

/// A question's annotations: wherever it shows, they show.
pub async fn question_annotations(st: &AppState, actor: &Actor, question_id: &str) -> Result<Vec<Value>, AppError> {
    get_question(st, actor, question_id).await?;
    let rows = many(st, &format!("{SELECT} WHERE question_id = $1 ORDER BY at"), &params![question_id]).await?;
    to_annotations(st, actor, &rows).await
}

/// A dashboard's annotations: its cards' own, and those of the questions its cards show.
pub async fn dashboard_annotations(st: &AppState, actor: &Actor, dashboard_id: &str) -> Result<Vec<Value>, AppError> {
    let d = get_dashboard(st, actor, dashboard_id).await?;
    let mut questions: Vec<Value> = vec![];
    for c in arr(d.get("cards")) {
        if let Some(q) = c.get("question").filter(|q| crate::common::truthy(Some(q))) {
            if !questions.contains(q) {
                questions.push(q.clone());
            }
        }
    }
    let rows = many(
        st,
        &format!("{SELECT} WHERE dashboard_id = $1 OR question_id = ANY($2::uuid[]) ORDER BY at"),
        &params![dashboard_id, questions],
    )
    .await?;
    to_annotations(st, actor, &rows).await
}

/// Adds an annotation (`ANNOTATION_INPUT`): on a question, or on a dashboard's card.
pub async fn add_annotation(st: &Shared, actor: &Actor, input: &Value) -> Result<(), AppError> {
    let s = |k: &str| present(input.get(k)).and_then(Value::as_str).filter(|v| !v.is_empty());
    let (question, dashboard, card) = (s("question"), s("dashboard"), s("card"));
    if let Some(q) = question {
        get_question(st, actor, q).await?;
    } else if let (Some(d), Some(c)) = (dashboard, card) {
        let d = get_dashboard(st, actor, d).await?;
        if !has_card(&d, c) {
            return Err(not_found(Some("Carte introuvable.")));
        }
    } else {
        return Err(invalid("Une annotation porte sur une question, ou sur une carte d’un tableau de bord.", None));
    }
    let at = input["at"].as_str().unwrap_or_default();
    if let Some(end) = s("end") {
        // Compared as JavaScript compares strings: by UTF-16 code units.
        if end.encode_utf16().lt(at.encode_utf16()) {
            return Err(invalid("La fin d’une période vient après son début.", None));
        }
    }
    let label = input["label"].as_str().unwrap_or_default();
    exec(
        st,
        "INSERT INTO annotation (workspace_id, question_id, dashboard_id, card_id, at, end_at, label, color, user_id) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
        &params![
            actor.workspace_id,
            present(input.get("question")),
            if question.is_some() { None } else { present(input.get("dashboard")) },
            if question.is_some() { None } else { present(input.get("card")) },
            input["at"],
            present(input.get("end")),
            crate::common::js_trim(label),
            present(input.get("color")),
            actor.user_id
        ],
    )
    .await?;
    let about = match question {
        Some(q) => About { dashboard: None, question: Some(q), card: None },
        None => About { dashboard, question: None, card },
    };
    notify_mentions(st, actor, about, label).await
}

pub async fn delete_annotation(st: &AppState, actor: &Actor, id: &str) -> Result<(), AppError> {
    let row = one(st, &format!("{SELECT} WHERE id = $1 AND workspace_id = $2"), &params![id, actor.workspace_id])
        .await?
        .ok_or_else(|| not_found(Some("Annotation introuvable.")))?;
    if text(&row, "user_id") != Some(actor.user_id.as_str()) {
        let access = match text(&row, "question_id") {
            Some(q) => access_of(&get_question(st, actor, q).await?),
            None => access_of(&get_dashboard(st, actor, text(&row, "dashboard_id").unwrap_or_default()).await?),
        };
        if access == Access::View {
            return Err(forbidden(Some("Cette annotation est à quelqu’un d’autre.")));
        }
    }
    exec(st, "DELETE FROM annotation WHERE id = $1", &params![id]).await?;
    Ok(())
}
