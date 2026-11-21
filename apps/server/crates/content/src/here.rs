//! `notHere` (`workspaces.ts`): an element that is not where the person looks. When it lives in
//! another space the person also belongs to, say which; otherwise it is simply not found.

use eodia_base::decide::{principal, user_of};
use eodia_base::error::not_found;
use eodia_base::{params, Actor, AppError, AppState, Via};
use serde_json::json;

pub async fn not_here(st: &AppState, actor: &Actor, kind: &str, id: &str, what: Option<&str>) -> AppError {
    let table = match kind {
        "folder" => "folder",
        "dashboard" => "dashboard",
        _ => "question",
    };
    let sql = format!("SELECT x.workspace_id, w.name FROM {table} x JOIN workspace w ON w.id = x.workspace_id WHERE x.id = $1");
    let row = crate::common::one(st, &sql, &params![id]).await.ok().flatten();
    if let Some(r) = row {
        let ws = crate::common::text(&r, "workspace_id").unwrap_or_default();
        let name = crate::common::text(&r, "name").unwrap_or_default();
        if ws != actor.workspace_id && actor.via == Via::Session {
            if let Ok(snap) = st.snapshot().await {
                if user_of(&snap, &principal(&actor.user_id, ws)).is_some() {
                    return AppError::new("OTHER_WORKSPACE", format!("Cet élément est dans l’espace « {name} »."))
                        .with_details(json!({ "workspace": { "id": ws, "name": name } }));
                }
            }
        }
    }
    not_found(what)
}
