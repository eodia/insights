//! Les espaces de travail (`packages/core/src/workspaces.ts`, `apps/api/src/routes/workspaces.ts`) :
//! les espaces eux-mêmes et leurs membres. Le cloisonnement, lui, vit dans `decide` et l'index
//! du contenu.

use crate::util::{read, s};
use axum::extract::{Path, Request, State};
use eodia_base::actor::{require_admin, require_right};
use eodia_base::audit::{audit, Audited};
use eodia_base::cache::cache_clear;
use eodia_base::decide::{is_admin, is_instance_admin, principal, user_of};
use eodia_base::error::{forbidden, invalid, not_found};
use eodia_base::http::{json, ok};
use eodia_base::workspaces::add_member;
use eodia_base::{db, params, Actor, ApiResult, AppError, MaybeActor, Shared};
use eodia_contracts::constants::LOOK_COLORS;
use eodia_contracts::schemas::ICON;
use eodia_contracts::zod::{boolean, enumeration, object, string, Schema};
use serde_json::{json, Map, Value};
use std::sync::LazyLock;

static WORKSPACE_INPUT: LazyLock<Schema> = LazyLock::new(|| {
    object(vec![
        ("name", string().min(1).max(80)),
        ("description", string().max(500).nullable().optional()),
        ("color", enumeration(LOOK_COLORS).nullable().optional()),
        ("icon", ICON.clone().nullable().optional()),
    ])
});
static WORKSPACE_PATCH: LazyLock<Schema> = LazyLock::new(|| WORKSPACE_INPUT.clone().partial().extend(vec![("archived", boolean().optional())]));
static MEMBER_INPUT: LazyLock<Schema> = LazyLock::new(|| object(vec![("role", enumeration(&["admin", "member"]).nullable())]));

/// `listWorkspaces`: the spaces a person can enter, with their role in each — every space for
/// the instance's administrators.
pub async fn list_workspaces(st: &Shared, user_id: &str) -> Result<Vec<db::Row>, AppError> {
    let all = is_instance_admin(&*st.snapshot().await?, user_id);
    let c = st.db().await?;
    db::many(
        &c,
        "SELECT w.id, w.name, w.description, w.color, w.icon, me.role,
           (SELECT count(*)::int FROM workspace_member m WHERE m.workspace_id = w.id) AS members, w.archived
         FROM workspace w LEFT JOIN workspace_member me ON me.workspace_id = w.id AND me.user_id = $1
         WHERE ($2 OR me.user_id IS NOT NULL) AND (NOT w.archived OR $2)
         ORDER BY w.archived, lower(w.name)",
        &params![user_id, all],
    )
    .await
}

/// `getWorkspace`.
pub async fn get_workspace(st: &Shared, actor: &Actor, id: &str) -> Result<db::Row, AppError> {
    list_workspaces(st, &actor.user_id)
        .await?
        .into_iter()
        .find(|w| w.get("id").and_then(Value::as_str) == Some(id))
        .ok_or_else(|| not_found(Some("Espace introuvable.")))
}

/// `assertManages`: its administrators, and the instance's.
async fn assert_manages(st: &Shared, actor: &Actor, id: &str) -> Result<(), AppError> {
    if !is_admin(&*st.snapshot().await?, &principal(&actor.user_id, id)) {
        return Err(forbidden(Some("Réservé aux administrateurs de l’espace.")));
    }
    Ok(())
}

/// `createWorkspace`: by an administrator of the instance, who becomes its first administrator.
pub async fn create_workspace(st: &Shared, actor: &Actor, input: &Value) -> Result<db::Row, AppError> {
    if !is_instance_admin(&*st.snapshot().await?, &actor.user_id) {
        return Err(forbidden(Some("Seuls les administrateurs de l’instance créent des espaces.")));
    }
    let name = s(input, "name").unwrap_or_default().trim().to_string();
    if name.is_empty() {
        return Err(invalid("Donnez un nom à l’espace.", None));
    }
    let field = |k: &str| input.get(k).cloned().unwrap_or(Value::Null);
    let mut client = st.db().await?;
    let c = client.transaction().await?;
    if db::one(&c, "SELECT 1 FROM workspace WHERE lower(name) = lower($1)", &params![name]).await?.is_some() {
        return Err(AppError::new("CONFLICT", "Un espace porte déjà ce nom."));
    }
    let row = db::one(
        &c,
        "INSERT INTO workspace (name, description, color, icon, created_by) VALUES ($1, $2, $3, $4, $5) RETURNING id",
        &params![name, field("description"), field("color"), field("icon"), actor.user_id],
    )
    .await?;
    let id = row.and_then(|r| r.get("id").and_then(Value::as_str).map(String::from)).unwrap_or_default();
    db::exec(
        &c,
        "INSERT INTO user_group (name, kind, description, workspace_id) VALUES ('Tous les membres', 'all', 'Chaque membre de l''espace en fait partie', $1)",
        &params![id],
    )
    .await?;
    db::exec(&c, "INSERT INTO workspace_member (workspace_id, user_id, role) VALUES ($1, $2, 'admin')", &params![id, actor.user_id]).await?;
    c.commit().await?;
    drop(client);
    st.changed();
    let mut who = Audited::from(actor);
    who.workspace_id = Some(id.clone());
    audit(st, Some(&who), "workspace.create", Some(("workspace", Some(&id))), json!({ "name": name })).await;
    get_workspace(st, actor, &id).await
}

/// `updateWorkspace`: its name and look — by its administrators; archiving, by the instance's.
pub async fn update_workspace(st: &Shared, actor: &Actor, id: &str, patch: &Map<String, Value>) -> Result<db::Row, AppError> {
    assert_manages(st, actor, id).await?;
    let archived = patch.get("archived");
    if archived.is_some() && !is_instance_admin(&*st.snapshot().await?, &actor.user_id) {
        return Err(forbidden(Some("Seuls les administrateurs de l’instance archivent un espace.")));
    }
    let c = st.db().await?;
    if let Some(name) = patch.get("name").and_then(Value::as_str) {
        let name = name.trim();
        if name.is_empty() {
            return Err(invalid("Donnez un nom à l’espace.", None));
        }
        if db::one(&c, "SELECT 1 FROM workspace WHERE lower(name) = lower($1) AND id <> $2", &params![name, id]).await?.is_some() {
            return Err(AppError::new("CONFLICT", "Un espace porte déjà ce nom."));
        }
    }
    let archiving = archived == Some(&Value::Bool(true));
    if archiving {
        let others = db::one(&c, "SELECT count(*)::int AS n FROM workspace WHERE NOT archived AND id <> $1", &params![id]).await?;
        if others.and_then(|r| r.get("n").and_then(Value::as_i64)).unwrap_or(0) == 0 {
            return Err(invalid("Il faut garder au moins un espace ouvert.", None));
        }
    }
    // The fields sent, in their order — `null` kept: it clears.
    let fields: Vec<(&str, Value)> = patch
        .iter()
        .filter(|(k, _)| matches!(k.as_str(), "name" | "description" | "color" | "icon" | "archived"))
        .map(|(k, v)| (k.as_str(), if k == "name" { Value::from(v.as_str().unwrap_or_default().trim()) } else { v.clone() }))
        .collect();
    if !fields.is_empty() {
        let set: Vec<String> = fields.iter().enumerate().map(|(i, (k, _))| format!("{k} = ${}", i + 2)).collect();
        let mut p = vec![db::p(id)];
        p.extend(fields.iter().map(|(_, v)| db::p(v)));
        db::exec(&c, &format!("UPDATE workspace SET {} WHERE id = $1", set.join(", ")), &p).await?;
    }
    drop(c);
    st.changed();
    if archiving {
        cache_clear(st).await?;
    }
    let names: Vec<&str> = fields.iter().map(|(k, _)| *k).collect();
    audit(st, Some(&Audited::from(actor)), "workspace.update", Some(("workspace", Some(id))), json!({ "fields": names })).await;
    get_workspace(st, actor, id).await
}

/// `switchWorkspace`: the space the person's next session opens in.
pub async fn switch_workspace(st: &Shared, actor: &Actor, id: &str) -> Result<db::Row, AppError> {
    if user_of(&*st.snapshot().await?, &principal(&actor.user_id, id)).is_none() {
        return Err(not_found(Some("Espace introuvable.")));
    }
    let c = st.db().await?;
    db::exec(&c, "UPDATE app_user SET workspace_id = $2 WHERE id = $1", &params![actor.user_id, id]).await?;
    drop(c);
    st.changed();
    get_workspace(st, actor, id).await
}

/// `listMembers`: the members of the current space, for its administrators.
pub async fn list_members(st: &Shared, actor: &Actor) -> Result<Vec<db::Row>, AppError> {
    assert_manages(st, actor, &actor.workspace_id).await?;
    let c = st.db().await?;
    db::many(
        &c,
        "SELECT u.id, u.name, u.email, u.color, m.role, m.added_at FROM workspace_member m JOIN app_user u ON u.id = m.user_id
         WHERE m.workspace_id = $1 ORDER BY lower(u.name)",
        &params![actor.workspace_id],
    )
    .await
}

/// `setMember`: adds a person to the current space, changes their role, or (`None`) takes them
/// out of it — with their groups there. A space keeps at least one administrator.
pub async fn set_member(st: &Shared, actor: &Actor, user_id: &str, role: Option<&str>) -> Result<(), AppError> {
    let ws = actor.workspace_id.as_str();
    assert_manages(st, actor, ws).await?;
    let mut client = st.db().await?;
    if db::one(&client, "SELECT 1 FROM app_user WHERE id = $1", &params![user_id]).await?.is_none() {
        return Err(not_found(Some("Personne introuvable.")));
    }
    let c = client.transaction().await?;
    match role {
        None => {
            db::exec(&c, "DELETE FROM workspace_member WHERE workspace_id = $1 AND user_id = $2", &params![ws, user_id]).await?;
            db::exec(
                &c,
                "DELETE FROM group_member WHERE user_id = $2 AND group_id IN (SELECT id FROM user_group WHERE workspace_id = $1)",
                &params![ws, user_id],
            )
            .await?;
        }
        Some(role) => add_member(&c, ws, user_id, role).await?,
    }
    let admins = db::one(&c, "SELECT count(*)::int AS n FROM workspace_member WHERE workspace_id = $1 AND role = 'admin'", &params![ws]).await?;
    if admins.and_then(|r| r.get("n").and_then(Value::as_i64)).unwrap_or(0) == 0 {
        return Err(invalid("Un espace garde au moins un administrateur.", None));
    }
    c.commit().await?;
    drop(client);
    st.changed();
    // Someone who left the space (or lost its administration) must not read it from the cache.
    cache_clear(st).await?;
    audit(
        st,
        Some(&Audited::from(actor)),
        if role.is_none() { "workspace.member_remove" } else { "workspace.member_set" },
        Some(("user", Some(user_id))),
        json!({ "role": role }),
    )
    .await;
    Ok(())
}

async fn workspaces(State(st): State<Shared>, actor: Actor) -> ApiResult {
    Ok(json(&list_workspaces(&st, &actor.user_id).await?))
}

async fn workspaces_all(State(st): State<Shared>, actor: Actor) -> ApiResult {
    require_right(&st, &actor, "manage_sources").await?;
    let c = st.db().await?;
    Ok(json(&db::many(&c, "SELECT id, name, color, icon FROM workspace WHERE NOT archived ORDER BY lower(name)", &params![]).await?))
}

async fn workspace_create(State(st): State<Shared>, actor: MaybeActor, req: Request) -> ApiResult {
    let (input, actor) = read!(actor, req, WORKSPACE_INPUT);
    Ok(json(&create_workspace(&st, &actor, &input).await?))
}

async fn workspace_update(State(st): State<Shared>, Path(id): Path<String>, actor: MaybeActor, req: Request) -> ApiResult {
    let (patch, actor) = read!(actor, req, WORKSPACE_PATCH);
    Ok(json(&update_workspace(&st, &actor, &id, patch.as_object().unwrap_or(&Map::new())).await?))
}

async fn workspace_switch(State(st): State<Shared>, Path(id): Path<String>, actor: Actor) -> ApiResult {
    Ok(json(&switch_workspace(&st, &actor, &id).await?))
}

async fn members(State(st): State<Shared>, actor: Actor) -> ApiResult {
    Ok(json(&list_members(&st, &actor).await?))
}

async fn people(State(st): State<Shared>, actor: Actor) -> ApiResult {
    require_admin(&st, &actor).await?;
    let c = st.db().await?;
    Ok(json(
        &db::many(
            &c,
            "SELECT u.id, u.name, u.email, u.color, m.role FROM app_user u
             LEFT JOIN workspace_member m ON m.user_id = u.id AND m.workspace_id = $1
             WHERE u.active ORDER BY u.name",
            &params![actor.workspace_id],
        )
        .await?,
    ))
}

async fn member_put(State(st): State<Shared>, Path(user): Path<String>, actor: MaybeActor, req: Request) -> ApiResult {
    let (input, actor) = read!(actor, req, MEMBER_INPUT);
    set_member(&st, &actor, &user, s(&input, "role")).await?;
    Ok(ok())
}

/// The routes of this module.
pub(crate) fn routes() -> axum::Router<Shared> {
    use axum::routing::{get, patch, post, put};
    axum::Router::new()
        .route("/api/v1/workspaces", get(workspaces).post(workspace_create))
        .route("/api/v1/workspaces/all", get(workspaces_all))
        .route("/api/v1/workspaces/{id}", patch(workspace_update))
        .route("/api/v1/workspaces/{id}/switch", post(workspace_switch))
        .route("/api/v1/workspace/members", get(members))
        .route("/api/v1/workspace/people", get(people))
        .route("/api/v1/workspace/members/{user}", put(member_put))
}
