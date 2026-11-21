//! Les espaces (`workspaces.ts`) dont le socle a besoin : l'espace où une personne travaille,
//! son dossier personnel, l'adhésion, l'espace par défaut. Le reste (liste, création,
//! membres…) appartient au lot `admin`.

use crate::db::{self, Param};
use crate::decide::{is_instance_admin, principal, user_of};
use crate::error::{not_found, AppError};
use crate::params;
use crate::snapshot::Snapshot;
use deadpool_postgres::GenericClient;
use serde_json::Value;

/// `workspaceFor`: the space asked for when the person may enter it, else their last, else their
/// first; any open space for an administrator of the instance; else `''`.
pub fn workspace_for(snap: &Snapshot, user_id: &str, requested: Option<&str>) -> String {
    let open = |id: &str| !id.is_empty() && user_of(snap, &principal(user_id, id)).is_some();
    if let Some(r) = requested.filter(|r| open(r)) {
        return r.to_string();
    }
    if let Some(home) = snap.users.get(user_id).and_then(|u| u.home.as_deref()).filter(|h| open(h)) {
        return home.to_string();
    }
    if let Some(m) = snap.members.get(user_id) {
        if let Some(id) = m.keys().find(|id| open(id)) {
            return id.clone();
        }
    }
    if is_instance_admin(snap, user_id) {
        if let Some(w) = snap.workspaces.values().find(|w| !w.archived) {
            return w.id.clone();
        }
    }
    String::new()
}

fn id_of(row: Option<db::Row>) -> Option<String> {
    row.and_then(|r| r.get("id").and_then(Value::as_str).map(String::from))
}

/// `personalFolder`: the person's personal folder in a space, made the first time they need it.
pub async fn personal_folder<C: GenericClient + Sync>(c: &C, user_id: &str, workspace_id: &str) -> Result<String, AppError> {
    let found = db::one(c, "SELECT id FROM folder WHERE personal_owner_id = $1 AND workspace_id = $2", &params![user_id, workspace_id]).await?;
    if let Some(id) = id_of(found) {
        return Ok(id);
    }
    let made = db::one(
        c,
        "INSERT INTO folder (name, personal_owner_id, created_by, workspace_id)
         SELECT 'Dossier de ' || name, id, id, $2 FROM app_user WHERE id = $1
         ON CONFLICT (workspace_id, personal_owner_id) WHERE personal_owner_id IS NOT NULL DO UPDATE SET name = folder.name
         RETURNING id",
        &params![user_id, workspace_id],
    )
    .await?;
    id_of(made).ok_or_else(|| not_found(Some("Personne introuvable.")))
}

/// `addMember`.
pub async fn add_member<C: GenericClient + Sync>(c: &C, workspace_id: &str, user_id: &str, role: &str) -> Result<(), AppError> {
    db::exec(
        c,
        "INSERT INTO workspace_member (workspace_id, user_id, role) VALUES ($1, $2, $3)
         ON CONFLICT (workspace_id, user_id) DO UPDATE SET role = EXCLUDED.role",
        &[Param::Json(workspace_id.into()), Param::Json(user_id.into()), Param::Json(role.into())],
    )
    .await?;
    Ok(())
}

/// `defaultWorkspace`: the oldest open space.
pub async fn default_workspace<C: GenericClient + Sync>(c: &C) -> Result<String, AppError> {
    let row = db::one(c, "SELECT id FROM workspace WHERE NOT archived ORDER BY created_at LIMIT 1", &params![]).await?;
    id_of(row).ok_or_else(|| AppError::new("INTERNAL", "Aucun espace ouvert sur cette instance."))
}
