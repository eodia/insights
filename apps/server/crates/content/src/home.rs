//! L'accueil de chacun, disposé comme un tableau de bord à soi (`content/home.ts`) — seule sa
//! disposition est gardée ici ; chaque carte s'exécute sous les droits de la personne.
//! Et les snippets SQL de l'espace (`query/history.ts`, rangés ici par le README).

use crate::common::{exec, js_trim, many, one, present, text, val};
use crate::items::check_cards;
use eodia_base::audit::{audit, Audited};
use eodia_base::error::not_found;
use eodia_base::{params, Actor, AppError, AppState};
use eodia_contracts::schemas::HOME_LAYOUT;
use regex::Regex;
use serde_json::{json, Value};
use std::sync::LazyLock;

/// The person's layout; null when they never arranged it (the page then shows its own).
pub async fn get_home_layout(st: &AppState, actor: &Actor) -> Result<Value, AppError> {
    let Some(row) = one(st, "SELECT layout FROM user_home WHERE user_id = $1", &params![actor.user_id]).await? else {
        return Ok(Value::Null);
    };
    Ok(HOME_LAYOUT.parse(&val(&row, "layout")).unwrap_or(Value::Null))
}

/// Keeps the person's layout; null brings back the page's own.
pub async fn save_home_layout(st: &AppState, actor: &Actor, layout: &Value) -> Result<Value, AppError> {
    if layout.is_null() {
        exec(st, "DELETE FROM user_home WHERE user_id = $1", &params![actor.user_id]).await?;
        return Ok(Value::Null);
    }
    check_cards(layout.get("cards"))?;
    exec(
        st,
        "INSERT INTO user_home (user_id, layout) VALUES ($1, $2)
     ON CONFLICT (user_id) DO UPDATE SET layout = EXCLUDED.layout, updated_at = now()",
        &params![actor.user_id, serde_json::to_string(layout).unwrap_or_else(|_| "null".into())],
    )
    .await?;
    Ok(layout.clone())
}

// ── Snippets ────────────────────────────────────────────────────────────────

/// The snippets of the actor's space.
pub async fn list_snippets(st: &AppState, actor: &Actor) -> Result<Vec<Value>, AppError> {
    let rows = many(
        st,
        "SELECT id, name, description, content FROM snippet WHERE workspace_id = $1 ORDER BY name",
        &params![actor.workspace_id],
    )
    .await?;
    Ok(rows.into_iter().map(Value::Object).collect())
}

static SNIPPET_NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[\p{L}\p{N} _-]{1,80}$").expect("snippet name"));

/// Creates a snippet, or changes one of the space (`id` given).
pub async fn save_snippet(st: &AppState, actor: &Actor, input: &Value, id: Option<&str>) -> Result<Value, AppError> {
    let name = js_trim(input["name"].as_str().unwrap_or_default());
    // `{1,80}` counts UTF-16 units in JavaScript: a character beyond the BMP counts twice.
    if !SNIPPET_NAME.is_match(name) || crate::common::js_len(name) > 80 {
        return Err(AppError::new("INVALID_INPUT", "Nom de snippet invalide (lettres, chiffres, espaces, - et _)."));
    }
    let description = present(input.get("description")).cloned().unwrap_or(Value::Null);
    let row = match id.filter(|i| !i.is_empty()) {
        Some(id) => {
            one(
                st,
                "UPDATE snippet SET name = $2, description = $3, content = $4, updated_at = now() WHERE id = $1 AND workspace_id = $5 RETURNING id, name, description, content",
                &params![id, name, description, input["content"], actor.workspace_id],
            )
            .await?
        }
        None => {
            one(
                st,
                "INSERT INTO snippet (name, description, content, created_by, workspace_id) VALUES ($1, $2, $3, $4, $5) RETURNING id, name, description, content",
                &params![name, description, input["content"], actor.user_id, actor.workspace_id],
            )
            .await?
        }
    };
    let row = row.ok_or_else(|| not_found(Some("Snippet introuvable.")))?;
    let sid = text(&row, "id").unwrap_or_default().to_string();
    audit(st, Some(&Audited::from(actor)), "snippet.save", Some(("snippet", Some(&sid))), json!({ "name": name })).await;
    Ok(Value::Object(row))
}

pub async fn delete_snippet(st: &AppState, actor: &Actor, id: &str) -> Result<(), AppError> {
    exec(st, "DELETE FROM snippet WHERE id = $1 AND workspace_id = $2", &params![id, actor.workspace_id]).await?;
    audit(st, Some(&Audited::from(actor)), "snippet.delete", Some(("snippet", Some(id))), json!({})).await;
    Ok(())
}
