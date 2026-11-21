//! Les versions d'un tableau de bord (`content/versions.ts`) : chaque enregistrement garde son
//! état entier, pour voir qui a changé quoi, comparer, et en remettre une.

use crate::access::Access;
use crate::common::{exec, many, one, person, present, text, val};
use crate::items::{access_of, get_dashboard, update_dashboard_fields};
use eodia_base::error::{forbidden, not_found};
use eodia_base::users::summary_of;
use eodia_base::{params, Actor, AppError, AppState};
use serde_json::{Map, Value};

/// How many versions a dashboard keeps: the oldest go beyond.
const KEPT: u32 = 200;

/// What a version keeps of a dashboard: all one may change, nothing of who may see it.
const SNAPSHOT_KEYS: [&str; 10] = ["name", "description", "tabs", "cards", "parameters", "theme", "width", "auto_refresh", "cache_ttl", "preload"];

pub fn snapshot_of(d: &Value) -> Value {
    let mut m = Map::new();
    for k in SNAPSHOT_KEYS {
        if let Some(v) = d.get(k) {
            m.insert(k.into(), v.clone());
        }
    }
    Value::Object(m)
}

/// Keeps the dashboard as it now stands, as a version.
pub async fn keep_version(st: &AppState, actor: &Actor, d: &Value, note: Option<&str>) -> Result<(), AppError> {
    let snapshot = serde_json::to_string(&snapshot_of(d)).unwrap_or_else(|_| "{}".into());
    exec(
        st,
        "INSERT INTO dashboard_version (dashboard_id, snapshot, user_id, note) VALUES ($1, $2, $3, $4)",
        &params![d["id"], snapshot, actor.user_id, note],
    )
    .await?;
    exec(
        st,
        &format!("DELETE FROM dashboard_version WHERE dashboard_id = $1 AND id NOT IN (SELECT id FROM dashboard_version WHERE dashboard_id = $1 ORDER BY id DESC LIMIT {KEPT})"),
        &params![d["id"]],
    )
    .await?;
    Ok(())
}

/// The latest versions of a dashboard, newest first — for whoever may open it.
pub async fn list_dashboard_versions(st: &AppState, actor: &Actor, id: &str) -> Result<Vec<Value>, AppError> {
    get_dashboard(st, actor, id).await?;
    let rows = many(
        st,
        "SELECT id::text, snapshot, user_id, note, created_at FROM dashboard_version WHERE dashboard_id = $1 ORDER BY id DESC LIMIT 60",
        &params![id],
    )
    .await?;
    let ids: Vec<Option<&str>> = rows.iter().map(|r| text(r, "user_id")).collect();
    let people = summary_of(st, &ids).await?;
    Ok(rows
        .iter()
        .map(|r| {
            let mut m = Map::new();
            m.insert("id".into(), val(r, "id"));
            m.insert("at".into(), val(r, "created_at"));
            m.insert("author".into(), person(&people, text(r, "user_id")));
            m.insert("note".into(), val(r, "note"));
            m.insert("snapshot".into(), val(r, "snapshot"));
            Value::Object(m)
        })
        .collect())
}

/// Puts a version back: the dashboard becomes it again — as a new version.
pub async fn restore_dashboard_version(st: &AppState, actor: &Actor, id: &str, version_id: &str) -> Result<Value, AppError> {
    let current = get_dashboard(st, actor, id).await?;
    if !access_of(&current).at_least(Access::Edit) {
        return Err(forbidden(Some("Vous ne pouvez pas modifier ce tableau de bord.")));
    }
    let row = one(st, "SELECT snapshot, created_at FROM dashboard_version WHERE id = $1 AND dashboard_id = $2", &params![version_id, id])
        .await?
        .ok_or_else(|| not_found(Some("Version introuvable.")))?;
    let s = val(&row, "snapshot");
    // Every key is named — those the snapshot lacks stay as they are (`undefined`).
    let mut input = Map::new();
    for k in ["name", "description", "tabs", "cards", "parameters", "theme", "width", "auto_refresh", "cache_ttl", "preload"] {
        if let Some(v) = s.get(k) {
            input.insert(k.into(), v.clone());
        }
    }
    let fields = ["name", "description", "tabs", "cards", "parameters", "theme", "width", "auto_refresh", "cache_ttl", "preload"].iter().map(|k| Value::from(*k)).collect();
    let note = format!("restore:{}", present(row.get("created_at")).and_then(Value::as_str).unwrap_or_default());
    update_dashboard_fields(st, actor, id, &Value::Object(input), Some(&note), fields).await
}
