//! Les vues d'un tableau de bord (`content/dashboard-views.ts`) : filtres et onglet gardés sous
//! un nom, par qui l'ouvre — les siennes, ou partagées avec tous ceux qui peuvent l'ouvrir.

use crate::common::{arr, js_trim, many, person, text, truthy, val};
use crate::items::get_dashboard;
use eodia_base::db;
use eodia_base::error::{forbidden, not_found};
use eodia_base::users::summary_of;
use eodia_base::{params, Actor, AppError, AppState};
use serde_json::{json, Map, Value};

pub async fn list_dashboard_views(st: &AppState, actor: &Actor, dashboard_id: &str) -> Result<Vec<Value>, AppError> {
    get_dashboard(st, actor, dashboard_id).await?;
    let rows = many(
        st,
        "SELECT id, user_id, name, filter_values, tab, shared, is_default FROM dashboard_view
      WHERE dashboard_id = $1 AND (user_id = $2 OR shared)
      ORDER BY (user_id = $2) DESC, lower(name)",
        &params![dashboard_id, actor.user_id],
    )
    .await?;
    let ids: Vec<Option<&str>> = rows.iter().map(|r| text(r, "user_id")).collect();
    let authors = summary_of(st, &ids).await?;
    Ok(rows
        .iter()
        .map(|r| {
            let mine = text(r, "user_id") == Some(actor.user_id.as_str());
            let mut m = Map::new();
            m.insert("id".into(), val(r, "id"));
            m.insert("name".into(), val(r, "name"));
            m.insert("values".into(), val(r, "filter_values"));
            m.insert("tab".into(), val(r, "tab"));
            m.insert("shared".into(), val(r, "shared"));
            // A default is its author's: a shared view is no one else's default.
            m.insert("is_default".into(), Value::Bool(truthy(r.get("is_default")) && mine));
            m.insert("mine".into(), Value::Bool(mine));
            m.insert("author".into(), person(&authors, text(r, "user_id")));
            Value::Object(m)
        })
        .collect())
}

async fn own_view(st: &AppState, actor: &Actor, dashboard_id: &str, id: &str) -> Result<(), AppError> {
    let row = crate::common::one(st, "SELECT user_id FROM dashboard_view WHERE id = $1 AND dashboard_id = $2", &params![id, dashboard_id])
        .await?
        .ok_or_else(|| not_found(Some("Vue introuvable.")))?;
    if text(&row, "user_id") != Some(actor.user_id.as_str()) {
        return Err(forbidden(Some("Cette vue est à quelqu’un d’autre : enregistrez-en une à vous.")));
    }
    Ok(())
}

/// Keeps a view (`SAVED_VIEW_INPUT`) — a new one, or one of one's own, `id` given. One default
/// per person and dashboard.
pub async fn save_dashboard_view(st: &AppState, actor: &Actor, dashboard_id: &str, input: &Value, id: Option<&str>) -> Result<Value, AppError> {
    let d = get_dashboard(st, actor, dashboard_id).await?;
    // Only the dashboard's filters are kept, and its tabs.
    let known: Vec<&Value> = arr(d.get("parameters")).iter().filter_map(|p| p.get("id")).collect();
    let mut values = Map::new();
    for (k, v) in input["values"].as_object().into_iter().flatten() {
        if known.iter().any(|p| p.as_str() == Some(k.as_str())) {
            values.insert(k.clone(), v.clone());
        }
    }
    let values = Value::Object(values);
    let tab = input
        .get("tab")
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty() && arr(d.get("tabs")).iter().any(|x| x["id"] == *t));
    let name = js_trim(input["name"].as_str().unwrap_or_default());
    let shared = truthy(input.get("shared"));
    let is_default = truthy(input.get("is_default"));
    let json_values = serde_json::to_string(&values).unwrap_or_else(|_| "{}".into());
    let mut c = st.db().await?;
    let t = c.transaction().await?;
    if is_default {
        db::exec(&t, "UPDATE dashboard_view SET is_default = false WHERE dashboard_id = $1 AND user_id = $2", &params![dashboard_id, actor.user_id]).await?;
    }
    let view_id = match id {
        Some(id) => {
            own_view(st, actor, dashboard_id, id).await?;
            db::exec(
                &t,
                "UPDATE dashboard_view SET name = $2, filter_values = $3, tab = $4, shared = $5, is_default = $6, updated_at = now() WHERE id = $1",
                &params![id, name, json_values, tab, shared, is_default],
            )
            .await?;
            Value::from(id)
        }
        None => {
            let row = db::one(
                &t,
                "INSERT INTO dashboard_view (dashboard_id, user_id, name, filter_values, tab, shared, is_default) VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING id",
                &params![dashboard_id, actor.user_id, name, json_values, tab, shared, is_default],
            )
            .await?;
            row.as_ref().map(|r| val(r, "id")).unwrap_or(Value::Null)
        }
    };
    t.commit().await?;
    Ok(json!({
        "id": view_id,
        "name": name,
        "values": values,
        "tab": tab,
        "shared": shared,
        "is_default": is_default,
        "mine": true,
        "author": null,
    }))
}

pub async fn delete_dashboard_view(st: &AppState, actor: &Actor, dashboard_id: &str, id: &str) -> Result<(), AppError> {
    get_dashboard(st, actor, dashboard_id).await?;
    own_view(st, actor, dashboard_id, id).await?;
    crate::common::exec(st, "DELETE FROM dashboard_view WHERE id = $1", &params![id]).await?;
    Ok(())
}
