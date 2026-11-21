//! Thèmes (`content/themes.ts`) : l'habillage d'un tableau de bord et de son PDF, posé sur un
//! dossier (hérité par son contenu) ou sur un tableau de bord. Un thème n'ouvre aucun droit.

use crate::access::content_index;
use crate::common::{exec, many, one, present, text, val};
use eodia_base::audit::{audit, Audited};
use eodia_base::db::Row;
use eodia_base::decide::is_instance_admin;
use eodia_base::error::{forbidden, invalid, not_found};
use eodia_base::{params, Actor, AppError, AppState};
use eodia_contracts::schemas::THEME_SETTINGS;
use serde_json::{json, Map, Value};

fn dto(r: &Row) -> Map<String, Value> {
    // A setting written by an older version and no longer understood is dropped, not trusted.
    let settings = THEME_SETTINGS.parse(&val(r, "settings")).unwrap_or_else(|_| json!({}));
    let mut m = Map::new();
    m.insert("id".into(), val(r, "id"));
    m.insert("name".into(), val(r, "name"));
    m.insert("settings".into(), settings);
    m.insert("updated_at".into(), val(r, "updated_at"));
    m
}

/// Who may change a theme: an administrator of the space for its own; one of the instance for
/// those every space shares.
async fn assert_admin(st: &AppState, actor: &Actor, theme: Option<&Row>) -> Result<(), AppError> {
    let idx = content_index(st, &actor.user_id, &actor.workspace_id).await?;
    if !idx.admin {
        return Err(forbidden(Some("Seul un administrateur crée ou modifie un thème.")));
    }
    if let Some(t) = theme {
        if val(t, "workspace_id").is_null() && !is_instance_admin(&idx.snap, &actor.user_id) {
            return Err(forbidden(Some("Ce thème sert à tous les espaces : seul un administrateur de l’instance le modifie.")));
        }
    }
    Ok(())
}

pub async fn list_themes(st: &AppState, actor: &Actor) -> Result<Vec<Value>, AppError> {
    let rows = many(
        st,
        "SELECT id, name, settings, updated_at, workspace_id FROM theme WHERE (workspace_id IS NULL OR workspace_id = $1) ORDER BY name",
        &params![actor.workspace_id],
    )
    .await?;
    Ok(rows.iter().map(|r| Value::Object(dto(r))).collect())
}

async fn theme_row(st: &AppState, workspace_id: &str, id: &str) -> Result<Row, AppError> {
    one(
        st,
        "SELECT id, name, settings, updated_at, workspace_id FROM theme WHERE id = $1 AND (workspace_id IS NULL OR workspace_id = $2)",
        &params![id, workspace_id],
    )
    .await?
    .ok_or_else(|| not_found(Some("Thème introuvable.")))
}

pub async fn get_theme(st: &AppState, workspace_id: &str, id: &str) -> Result<Value, AppError> {
    Ok(Value::Object(dto(&theme_row(st, workspace_id, id).await?)))
}

pub async fn create_theme(st: &AppState, actor: &Actor, input: &Value) -> Result<Value, AppError> {
    assert_admin(st, actor, None).await?;
    let name = input["name"].as_str().unwrap_or_default();
    let row = one(
        st,
        "INSERT INTO theme (name, settings, created_by, workspace_id) VALUES ($1, $2, $3, $4) RETURNING id",
        &params![crate::common::js_trim(name), input["settings"].to_string(), actor.user_id, actor.workspace_id],
    )
    .await?
    .ok_or_else(|| invalid("Thème non créé.", None))?;
    let id = text(&row, "id").unwrap_or_default().to_string();
    audit(st, Some(&Audited::from(actor)), "theme.create", Some(("theme", Some(&id))), json!({ "name": name })).await;
    get_theme(st, &actor.workspace_id, &id).await
}

pub async fn update_theme(st: &AppState, actor: &Actor, id: &str, input: &Value) -> Result<Value, AppError> {
    let row = theme_row(st, &actor.workspace_id, id).await?;
    assert_admin(st, actor, Some(&row)).await?;
    let current = dto(&row);
    let name = present(input.get("name")).or(current.get("name")).and_then(Value::as_str).unwrap_or_default();
    let settings = present(input.get("settings")).or(current.get("settings")).cloned().unwrap_or(Value::Null);
    exec(
        st,
        "UPDATE theme SET name = $2, settings = $3, updated_at = now() WHERE id = $1",
        &params![id, crate::common::js_trim(name), settings.to_string()],
    )
    .await?;
    audit(st, Some(&Audited::from(actor)), "theme.update", Some(("theme", Some(id))), json!({ "fields": crate::common::keys(input) })).await;
    get_theme(st, &actor.workspace_id, id).await
}

pub async fn delete_theme(st: &AppState, actor: &Actor, id: &str) -> Result<(), AppError> {
    let row = theme_row(st, &actor.workspace_id, id).await?;
    assert_admin(st, actor, Some(&row)).await?;
    // Folders and dashboards that wore it fall back to what they inherit (ON DELETE SET NULL).
    exec(st, "DELETE FROM theme WHERE id = $1", &params![id]).await?;
    audit(st, Some(&Audited::from(actor)), "theme.delete", Some(("theme", Some(id))), json!({})).await;
    Ok(())
}

/// A theme may be set on a folder or a dashboard only if the space has it.
pub async fn check_theme(st: &AppState, workspace_id: &str, id: Option<&Value>) -> Result<(), AppError> {
    if let Some(id) = id.and_then(Value::as_str).filter(|s| !s.is_empty()) {
        theme_row(st, workspace_id, id).await?;
    }
    Ok(())
}

/// The dashboard a theme may come from: `{id, name, theme}`.
pub struct ThemedDashboard<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub theme: Option<&'a str>,
}

/// The theme worn by what sits in `folder`, and by `dashboard` when it has its own: the
/// dashboard's, else the folder's, else the nearest parent's that has one.
pub async fn resolve_theme(st: &AppState, folder: Option<&str>, dashboard: Option<ThemedDashboard<'_>>) -> Result<Value, AppError> {
    if let Some(d) = &dashboard {
        if let Some(theme) = d.theme.filter(|t| !t.is_empty()) {
            if let Some(t) = one(st, "SELECT id, name, settings, updated_at FROM theme WHERE id = $1", &params![theme]).await? {
                let mut m = dto(&t);
                m.insert("from".into(), json!({ "kind": "dashboard", "id": d.id, "name": d.name }));
                return Ok(Value::Object(m));
            }
        }
    }
    let Some(folder) = folder.filter(|f| !f.is_empty()) else { return Ok(Value::Null) };
    let r = one(
        st,
        "WITH RECURSIVE up AS (
       SELECT id, parent_id, theme_id, name, 0 AS depth FROM folder WHERE id = $1
       UNION ALL
       SELECT f.id, f.parent_id, f.theme_id, f.name, up.depth + 1 FROM folder f JOIN up ON f.id = up.parent_id WHERE up.depth < 64
     )
     SELECT t.id, t.name, t.settings, t.updated_at, up.id AS folder_id, up.name AS folder_name
       FROM up JOIN theme t ON t.id = up.theme_id
      ORDER BY up.depth LIMIT 1",
        &params![folder],
    )
    .await?;
    Ok(match r {
        Some(r) => {
            let mut m = dto(&r);
            m.insert("from".into(), json!({ "kind": "folder", "id": val(&r, "folder_id"), "name": val(&r, "folder_name") }));
            Value::Object(m)
        }
        None => Value::Null,
    })
}
