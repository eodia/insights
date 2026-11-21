//! Les conversations du copilote et de l'assistant (`listConversations`, `readConversation`,
//! `renameConversation`, `deleteConversation`, `assistantInfo` de `copilot.ts`).

use std::collections::HashSet;
use std::sync::LazyLock;

use eodia_base::audit::{audit, Audited};
use eodia_base::config::Ai;
use eodia_base::db;
use eodia_base::error::not_found;
use eodia_base::{params, Actor, AppError, AppState};
use regex::Regex;
use serde_json::{json, Map, Value};

use crate::attachments::{attachment_of, js_trim};
use crate::copilot::{js_str, truthy};
use crate::providers::provider_for;

/// The conversations of a person, newest first — the assistant's, or the panel's.
pub async fn list_conversations(st: &AppState, actor: &Actor, kind: Option<&str>) -> Result<Vec<Map<String, Value>>, AppError> {
    let filter = match kind {
        Some("assistant") => "AND context_kind = 'assistant'",
        Some("panel") => "AND context_kind <> 'assistant'",
        _ => "",
    };
    let c = st.db().await?;
    db::many(
        &c,
        &format!(
            "SELECT id, context_kind, context_id, title, updated_at FROM ai_conversation WHERE user_id = $1 AND workspace_id = $2 {filter}
     ORDER BY updated_at DESC LIMIT 200"
        ),
        &params![actor.user_id, actor.workspace_id],
    )
    .await
}

fn blocks_of(m: &Value) -> Vec<Value> {
    match m.get("content") {
        Some(Value::String(s)) => vec![json!({ "type": "text", "text": s })],
        Some(Value::Array(a)) => a.clone(),
        _ => vec![],
    }
}

fn kind_of(b: &Value) -> &str {
    b.get("type").and_then(Value::as_str).unwrap_or("")
}

/// What a conversation shows, turn by turn: the person's words, and the assistant's text, steps,
/// charts and proposals in order.
pub async fn read_conversation(st: &AppState, actor: &Actor, id: &str) -> Result<Value, AppError> {
    static CONTEXT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\[Contexte\][\s\S]*?\n\n").unwrap());
    let c = st.db().await?;
    let row = db::one(
        &c,
        "SELECT id, title, context_kind, messages FROM ai_conversation WHERE id = $1 AND user_id = $2 AND workspace_id = $3",
        &params![id, actor.user_id, actor.workspace_id],
    )
    .await?
    .ok_or_else(|| not_found(Some("Conversation introuvable.")))?;
    drop(c);
    let messages = row.get("messages").and_then(Value::as_array).cloned().unwrap_or_default();
    let mut failed: HashSet<String> = HashSet::new();
    for m in &messages {
        if m.get("role").and_then(Value::as_str) != Some("user") {
            continue;
        }
        if let Some(blocks) = m.get("content").and_then(Value::as_array) {
            for b in blocks {
                if kind_of(b) == "tool_result" && truthy(b.get("is_error")) && truthy(b.get("tool_use_id")) {
                    failed.insert(js_str(b.get("tool_use_id")));
                }
            }
        }
    }
    // A turn: the person's (`text`, `attachments`) or the assistant's (`parts`).
    let mut turns: Vec<Map<String, Value>> = vec![];
    for m in &messages {
        let blocks = blocks_of(m);
        if m.get("role").and_then(Value::as_str) == Some("user") {
            let mut attachments: Vec<Map<String, Value>> = vec![];
            let mut text = String::new();
            for b in &blocks {
                let shown = if kind_of(b) == "text" { attachment_of(b.get("text").and_then(Value::as_str).unwrap_or("")) } else { None };
                if let Some((name, format)) = shown {
                    let mut a = Map::new();
                    a.insert("name".into(), json!(name));
                    a.insert("format".into(), json!(format));
                    attachments.push(a);
                } else if kind_of(b) == "text" {
                    if let Some(t) = b.get("text").filter(|t| !t.is_null()) {
                        text.push_str(&js_str(Some(t)));
                    }
                } else if kind_of(b) == "image" && b.pointer("/source/type").and_then(Value::as_str) == Some("base64") {
                    if let Some(named) = attachments.last_mut() {
                        if named.get("format").and_then(Value::as_str) == Some("image") && !truthy(named.get("src")) {
                            let src = format!("data:{};base64,{}", js_str(b.pointer("/source/media_type")), js_str(b.pointer("/source/data")));
                            named.insert("src".into(), json!(src));
                        }
                    }
                }
            }
            let text = js_trim(&CONTEXT.replace(&text, "")).to_string();
            if !text.is_empty() || !attachments.is_empty() {
                let mut t = Map::new();
                t.insert("role".into(), json!("user"));
                t.insert("text".into(), json!(text));
                if !attachments.is_empty() {
                    t.insert("attachments".into(), json!(attachments));
                }
                turns.push(t);
            }
            continue;
        }
        if turns.last().and_then(|t| t.get("role")).and_then(Value::as_str) != Some("assistant") {
            let mut t = Map::new();
            t.insert("role".into(), json!("assistant"));
            t.insert("parts".into(), json!([]));
            turns.push(t);
        }
        let last = turns.last_mut().and_then(|t| t.get_mut("parts")).and_then(Value::as_array_mut).expect("parts");
        for b in &blocks {
            if kind_of(b) == "text" && truthy(b.get("text")) {
                last.push(json!({ "type": "text", "text": b.get("text") }));
            } else if kind_of(b) == "tool_use" && truthy(b.get("name")) {
                let name = js_str(b.get("name"));
                let input = b.get("input").filter(|i| !i.is_null()).cloned().unwrap_or(json!({}));
                let id = b.get("id").filter(|i| !i.is_null()).map(|i| js_str(Some(i))).unwrap_or_default();
                let ok = !failed.contains(&id);
                last.push(json!({ "type": "tool", "name": name, "ok": ok }));
                let sql = input.get("sql").filter(|s| s.is_string());
                let str_or = |k: &str, d: &str| match input.get(k) {
                    None | Some(Value::Null) => d.to_string(),
                    v => js_str(v),
                };
                if name == "show_chart" && ok && sql.is_some() {
                    let mut chart = Map::new();
                    chart.insert("id".into(), json!(id));
                    chart.insert("title".into(), json!(str_or("title", "")));
                    if truthy(input.get("description")) {
                        chart.insert("description".into(), json!(js_str(input.get("description"))));
                    }
                    chart.insert("query".into(), json!({ "kind": "sql", "sql": sql }));
                    chart.insert("visualization".into(), json!({ "type": str_or("visualization", "table") }));
                    last.push(json!({ "type": "chart", "chart": chart }));
                } else if name == "propose_question" && ok && sql.is_some() {
                    last.push(json!({
                        "type": "proposal",
                        "proposal": {
                            "id": id,
                            "kind": "question",
                            "name": str_or("name", ""),
                            "query": { "kind": "sql", "sql": sql },
                            "visualization": { "type": str_or("visualization", "table") },
                        },
                    }));
                }
            }
        }
    }
    // The panel's flat form, kept for it.
    let flat: Vec<Value> = turns
        .iter()
        .map(|t| {
            if t.get("role").and_then(Value::as_str) == Some("user") {
                Value::Object(t.clone())
            } else {
                let text: String = t
                    .get("parts")
                    .and_then(Value::as_array)
                    .map(|p| p.iter().filter(|p| kind_of(p) == "text").map(|p| js_str(p.get("text"))).collect())
                    .unwrap_or_default();
                json!({ "role": "assistant", "text": text })
            }
        })
        .collect();
    Ok(json!({ "id": row.get("id"), "title": row.get("title"), "kind": row.get("context_kind"), "turns": turns, "messages": flat }))
}

/// `renameConversation`: the title is already trimmed and checked by the route.
pub async fn rename_conversation(st: &AppState, actor: &Actor, id: &str, title: &str) -> Result<(), AppError> {
    let title = crate::providers::utf16_prefix(js_trim(title), 120);
    let c = st.db().await?;
    db::exec(&c, "UPDATE ai_conversation SET title = $3 WHERE id = $1 AND user_id = $2", &params![id, actor.user_id, title]).await?;
    Ok(())
}

pub async fn delete_conversation(st: &AppState, actor: &Actor, id: &str) -> Result<(), AppError> {
    let c = st.db().await?;
    db::exec(&c, "DELETE FROM ai_conversation WHERE id = $1 AND user_id = $2", &params![id, actor.user_id]).await?;
    drop(c);
    audit(st, Some(&Audited::from(actor)), "copilot.delete_conversation", Some(("conversation", Some(id))), json!({})).await;
    Ok(())
}

/// Which model answers, for the assistant to say so.
pub fn assistant_info(ai: &Ai) -> Value {
    match provider_for(ai) {
        Some(p) => json!({ "enabled": true, "provider": p.name, "model": p.model }),
        None => json!({ "enabled": false }),
    }
}
