//! Les personnes et les invitations (`apps/api/src/routes/admin.ts`, `packages/core/src/auth/users.ts`) :
//! liste, création, modification, suppression ; annuaire du partage ; invitations.

use crate::perms::list_groups;
use crate::util::{id_of, read, s, strings};
use axum::extract::{Path, Request, State};
use eodia_base::actor::{require_admin, require_instance_admin};
use eodia_base::audit::{audit, Audited};
use eodia_base::crypto::{random_token, sha256_hex};
use eodia_base::decide::is_instance_admin;
use eodia_base::error::{invalid, not_found};
use eodia_base::http::{json, ok};
use eodia_base::mailer::{mail_enabled, send_invitation, send_password_reset};
use eodia_base::users::{create_user, NewUser};
use eodia_base::{db, params, Actor, ApiResult, AppError, MaybeActor, Shared};
use eodia_contracts::zod::{array, boolean, enumeration, object, record, string, Schema};
use regex::Regex;
use serde_json::{json, Map, Value};
use std::sync::LazyLock;

static USER_INPUT: LazyLock<Schema> = LazyLock::new(|| {
    object(vec![
        ("email", string().email()),
        ("name", string().min(1).max(120)),
        ("password", string().min(8).max(500).optional()),
        ("groups", array(string()).optional()),
        ("attributes", record(string(), string().max(500)).optional()),
    ])
});
static USER_PATCH: LazyLock<Schema> = LazyLock::new(|| {
    object(vec![
        ("name", string().min(1).max(120).optional()),
        ("active", boolean().optional()),
        ("groups", array(string()).optional()),
        ("attributes", record(string(), string().max(500)).optional()),
    ])
});
static INVITATION_INPUT: LazyLock<Schema> = LazyLock::new(|| {
    object(vec![
        ("email", string().email()),
        ("name", string().max(120).optional()),
        ("groups", array(string()).optional()),
        ("role", enumeration(&["admin", "member"]).optional()),
        ("send", boolean().optional()),
    ])
});
static RENEW_INPUT: LazyLock<Schema> = LazyLock::new(|| object(vec![("send", boolean().optional())]));

static ATTRIBUTE_KEY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z_][A-Za-z0-9_]{0,63}$").unwrap());

fn audited(actor: &Actor) -> Audited {
    Audited::from(actor)
}

// ── Personnes ───────────────────────────────────────────────────────────────

/// `listUsers`: the members of the current space — everyone, for an administrator of the instance.
pub async fn list_users(st: &Shared, actor: &Actor) -> Result<Vec<Value>, AppError> {
    let snap = st.snapshot().await?;
    let everyone = is_instance_admin(&snap, &actor.user_id);
    let c = st.db().await?;
    let rows = db::many(
        &c,
        "SELECT u.id, u.name, u.email, u.color, u.active, u.created_at, u.last_login_at,
          (SELECT array_agg(m.group_id) FROM group_member m JOIN user_group g ON g.id = m.group_id
            WHERE m.user_id = u.id AND (g.workspace_id = $1 OR g.kind = 'admin')) AS groups,
          (SELECT jsonb_object_agg(key, value) FROM user_attribute WHERE user_id = u.id) AS attributes,
          u.password_hash IS NOT NULL AS password,
          (SELECT array_agg(DISTINCT provider) FROM auth_identity WHERE user_id = u.id) AS providers
        FROM app_user u
        WHERE $2 OR EXISTS (SELECT 1 FROM workspace_member wm WHERE wm.user_id = u.id AND wm.workspace_id = $1)
        ORDER BY u.name",
        &params![actor.workspace_id, everyone],
    )
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| {
            let mut auth: Vec<Value> = vec![];
            if r.get("password") == Some(&Value::Bool(true)) {
                auth.push(json!("password"));
            }
            if let Some(Value::Array(p)) = r.get("providers") {
                auth.extend(p.iter().cloned());
            }
            let or = |k: &str, d: Value| r.get(k).filter(|v| !v.is_null()).cloned().unwrap_or(d);
            json!({
                "id": r["id"],
                "name": r["name"],
                "email": r["email"],
                "color": r["color"],
                "active": r["active"],
                "groups": or("groups", json!([])),
                "attributes": or("attributes", json!({})),
                "created_at": r["created_at"],
                "last_login_at": r["last_login_at"],
                "auth": auth,
            })
        })
        .collect())
}

/// `updateUser`: name, activation (the instance's administrators), groups of the current space,
/// attributes.
pub async fn update_user(st: &Shared, actor: &Actor, id: &str, patch: &Map<String, Value>) -> Result<(), AppError> {
    let snap = st.snapshot().await?;
    let instance_admin = is_instance_admin(&snap, &actor.user_id);
    let member_here = snap.members.get(id).is_some_and(|m| m.contains_key(&actor.workspace_id));
    if !instance_admin && !member_here {
        return Err(not_found(Some("Personne introuvable.")));
    }
    let mut client = st.db().await?;
    let c = client.transaction().await?;
    if db::one(&c, "SELECT 1 FROM app_user WHERE id = $1", &params![id]).await?.is_none() {
        return Err(not_found(Some("Personne introuvable.")));
    }
    if let Some(name) = patch.get("name").and_then(Value::as_str) {
        db::exec(&c, "UPDATE app_user SET name = $2 WHERE id = $1", &params![id, name.trim()]).await?;
    }
    if let Some(active) = patch.get("active").and_then(Value::as_bool) {
        if !instance_admin {
            return Err(AppError::new("FORBIDDEN", "Seuls les administrateurs de l’instance désactivent un compte."));
        }
        if id == actor.user_id && !active {
            return Err(invalid("Vous ne pouvez pas vous désactiver vous-même.", None));
        }
        db::exec(&c, "UPDATE app_user SET active = $2 WHERE id = $1", &params![id, active]).await?;
        if !active {
            db::exec(&c, "DELETE FROM session WHERE user_id = $1", &params![id]).await?;
        }
    }
    if let Some(groups) = patch.get("groups").filter(|g| g.is_array()) {
        let groups = strings(groups);
        let admin = db::one(&c, "SELECT id FROM user_group WHERE kind = 'admin'", &params![]).await?.and_then(|r| r.get("id").and_then(Value::as_str).map(String::from));
        if let Some(admin) = admin.filter(|_| instance_admin) {
            let keeps = groups.contains(&admin);
            if id == actor.user_id && !keeps {
                return Err(invalid("Vous ne pouvez pas vous retirer vous-même des administrateurs.", None));
            }
            if keeps {
                db::exec(&c, "INSERT INTO group_member (group_id, user_id) VALUES ($1, $2) ON CONFLICT DO NOTHING", &params![admin, id]).await?;
            } else {
                db::exec(&c, "DELETE FROM group_member WHERE group_id = $1 AND user_id = $2", &params![admin, id]).await?;
            }
        }
        db::exec(
            &c,
            "DELETE FROM group_member WHERE user_id = $1 AND group_id IN (SELECT id FROM user_group WHERE kind = 'custom' AND workspace_id = $2)",
            &params![id, actor.workspace_id],
        )
        .await?;
        for g in &groups {
            db::exec(
                &c,
                "INSERT INTO group_member (group_id, user_id)
                 SELECT $1, $2 WHERE EXISTS (SELECT 1 FROM user_group WHERE id = $1 AND kind = 'custom' AND workspace_id = $3) ON CONFLICT DO NOTHING",
                &params![g, id, actor.workspace_id],
            )
            .await?;
        }
    }
    if let Some(attributes) = patch.get("attributes").and_then(Value::as_object) {
        db::exec(&c, "DELETE FROM user_attribute WHERE user_id = $1 AND source = 'manual'", &params![id]).await?;
        for (k, v) in attributes {
            if !ATTRIBUTE_KEY.is_match(k) {
                return Err(invalid(format!("Nom d'attribut invalide : {k}"), None));
            }
            db::exec(
                &c,
                "INSERT INTO user_attribute (user_id, key, value) VALUES ($1, $2, $3) ON CONFLICT (user_id, key) DO UPDATE SET value = EXCLUDED.value, source = 'manual'",
                &params![id, k, v],
            )
            .await?;
        }
    }
    c.commit().await?;
    drop(client);
    st.changed();
    let fields: Vec<&String> = patch.keys().collect();
    audit(st, Some(&audited(actor)), "user.update", Some(("user", Some(id))), json!({ "fields": fields })).await;
    Ok(())
}

/// `deleteUser`: for good, by an administrator of the instance — their personal folders and what
/// they hold go with them; what they made elsewhere stays, without an author.
pub async fn delete_user(st: &Shared, actor: &Actor, id: &str) -> Result<(), AppError> {
    let snap = st.snapshot().await?;
    if !is_instance_admin(&snap, &actor.user_id) {
        return Err(AppError::new("FORBIDDEN", "Seuls les administrateurs de l’instance suppriment un compte."));
    }
    if id == actor.user_id {
        return Err(invalid("Vous ne pouvez pas supprimer votre propre compte.", None));
    }
    let mut client = st.db().await?;
    let c = client.transaction().await?;
    let email = db::one(&c, "SELECT email FROM app_user WHERE id = $1", &params![id])
        .await?
        .and_then(|r| r.get("email").cloned())
        .ok_or_else(|| not_found(Some("Personne introuvable.")))?;
    const TREE: &str = "WITH RECURSIVE tree AS (
        SELECT id FROM folder WHERE personal_owner_id = $1
        UNION ALL SELECT f.id FROM folder f JOIN tree t ON f.parent_id = t.id)";
    db::exec(&c, &format!("{TREE} DELETE FROM question WHERE folder_id IN (SELECT id FROM tree)"), &params![id]).await?;
    db::exec(&c, &format!("{TREE} DELETE FROM dashboard WHERE folder_id IN (SELECT id FROM tree)"), &params![id]).await?;
    db::exec(&c, "DELETE FROM folder WHERE personal_owner_id = $1", &params![id]).await?;
    db::exec(&c, "DELETE FROM invitation WHERE email = $1 AND accepted_at IS NULL", &params![email]).await?;
    db::exec(&c, "DELETE FROM app_user WHERE id = $1", &params![id]).await?;
    c.commit().await?;
    drop(client);
    st.changed();
    audit(st, Some(&audited(actor)), "user.delete", Some(("user", Some(id))), json!({ "email": email })).await;
    Ok(())
}

async fn users(State(st): State<Shared>, actor: Actor) -> ApiResult {
    require_admin(&st, &actor).await?;
    Ok(json(&list_users(&st, &actor).await?))
}

async fn user_create(State(st): State<Shared>, actor: MaybeActor, req: Request) -> ApiResult {
    let (input, actor) = read!(actor, req, USER_INPUT);
    require_admin(&st, &actor).await?;
    let attributes = input
        .get("attributes")
        .and_then(Value::as_object)
        .map(|m| m.iter().map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_string())).collect())
        .unwrap_or_default();
    let id = create_user(
        &st,
        &NewUser {
            email: s(&input, "email").unwrap_or_default().into(),
            name: s(&input, "name").unwrap_or_default().into(),
            password: s(&input, "password").map(String::from),
            admin: false,
            groups: input.get("groups").map(strings).unwrap_or_default(),
            attributes,
            workspace: Some((actor.workspace_id.clone(), "member".into())),
        },
    )
    .await?;
    Ok(json(&json!({ "id": id })))
}

async fn user_update(State(st): State<Shared>, Path(id): Path<String>, actor: MaybeActor, req: Request) -> ApiResult {
    let (patch, actor) = read!(actor, req, USER_PATCH);
    require_admin(&st, &actor).await?;
    update_user(&st, &actor, &id, patch.as_object().unwrap_or(&Map::new())).await?;
    Ok(ok())
}

async fn user_delete(State(st): State<Shared>, Path(id): Path<String>, actor: Actor) -> ApiResult {
    require_admin(&st, &actor).await?;
    delete_user(&st, &actor, &id).await?;
    Ok(ok())
}

/// `GET /api/v1/directory`: the members of the current space and its groups — those its content
/// can be shared with.
async fn directory(State(st): State<Shared>, actor: Actor) -> ApiResult {
    let c = st.db().await?;
    let users = db::many(
        &c,
        "SELECT u.id, u.name, u.email, u.color FROM app_user u JOIN workspace_member m ON m.user_id = u.id AND m.workspace_id = $1
       WHERE u.active ORDER BY u.name",
        &params![actor.workspace_id],
    )
    .await?;
    drop(c);
    Ok(json(&json!({ "users": users, "groups": list_groups(&st, &actor).await? })))
}

// ── Invitations ─────────────────────────────────────────────────────────────

/// `listInvitations`: the pending invitations into the current space.
pub async fn list_invitations(st: &Shared, actor: &Actor) -> Result<Vec<db::Row>, AppError> {
    let c = st.db().await?;
    db::many(
        &c,
        "SELECT i.id, i.email, i.name, i.groups, i.created_at, i.expires_at, i.emailed_at, u.name AS invited_by, i.workspace_role AS role
         FROM invitation i LEFT JOIN app_user u ON u.id = i.invited_by
         WHERE i.accepted_at IS NULL AND i.expires_at > now() AND i.workspace_id = $1 ORDER BY i.created_at DESC",
        &params![actor.workspace_id],
    )
    .await
}

/// `createInvitation`: `(id, url)`, the link shown only once.
pub async fn create_invitation(st: &Shared, actor: &Actor, input: &Value) -> Result<(Value, String), AppError> {
    let email = s(input, "email").unwrap_or_default().trim().to_lowercase();
    let c = st.db().await?;
    let exists = db::one(&c, "SELECT id FROM app_user WHERE email = $1", &params![email]).await?;
    if let Some(existing) = exists.and_then(|r| r.get("id").and_then(Value::as_str).map(String::from)) {
        let snap = st.snapshot().await?;
        let theirs = is_instance_admin(&snap, &actor.user_id) || snap.members.get(&existing).is_some_and(|m| m.contains_key(&actor.workspace_id));
        let pending = theirs
            && db::one(
                &c,
                "SELECT u.id FROM app_user u
                 WHERE u.email = $1 AND u.password_hash IS NULL AND u.last_login_at IS NULL
                   AND NOT EXISTS (SELECT 1 FROM auth_identity i WHERE i.user_id = u.id)",
                &params![email],
            )
            .await?
            .is_some();
        if !pending {
            return Err(AppError::new("CONFLICT", "Cette personne a déjà un compte : ajoutez-la plutôt aux membres de l’espace."));
        }
    }
    let wanted = input.get("groups").map(strings).unwrap_or_default();
    let groups: Vec<Value> = db::many(&c, "SELECT id FROM user_group WHERE id = ANY($1) AND kind = 'custom' AND workspace_id = $2", &params![wanted, actor.workspace_id])
        .await?
        .into_iter()
        .filter_map(|r| r.get("id").cloned())
        .collect();
    let token = random_token(32);
    let row = db::one(
        &c,
        "INSERT INTO invitation (email, name, token_hash, groups, invited_by, expires_at, workspace_id, workspace_role)
         VALUES ($1, $2, $3, $4, $5, now() + interval '7 days', $6, $7) RETURNING id",
        &params![email, input.get("name").cloned().unwrap_or(Value::Null), sha256_hex(&token), groups, actor.user_id, actor.workspace_id, s(input, "role").unwrap_or("member")],
    )
    .await?;
    drop(c);
    let id = id_of(row);
    let url = format!("{}/invitation/{token}", st.cfg.public_url);
    audit(st, Some(&audited(actor)), "invitation.create", Some(("invitation", id.as_str())), json!({ "email": email })).await;
    Ok((id, url))
}

/// `renewInvitation`: a new link, valid seven days again — the old one stops working.
pub async fn renew_invitation(st: &Shared, actor: &Actor, id: &str) -> Result<(String, String), AppError> {
    let token = random_token(32);
    let c = st.db().await?;
    let email = db::one(
        &c,
        "UPDATE invitation SET token_hash = $3, expires_at = now() + interval '7 days', emailed_at = NULL
         WHERE id = $1 AND accepted_at IS NULL AND workspace_id = $2 RETURNING email",
        &params![id, actor.workspace_id, sha256_hex(&token)],
    )
    .await?
    .and_then(|r| r.get("email").and_then(Value::as_str).map(String::from))
    .ok_or_else(|| not_found(Some("Invitation introuvable ou déjà acceptée.")))?;
    drop(c);
    audit(st, Some(&audited(actor)), "invitation.renew", Some(("invitation", Some(id))), json!({ "email": email })).await;
    Ok((email, format!("{}/invitation/{token}", st.cfg.public_url)))
}

/// `revokeInvitation`.
pub async fn revoke_invitation(st: &Shared, actor: &Actor, id: &str) -> Result<(), AppError> {
    let c = st.db().await?;
    db::exec(&c, "DELETE FROM invitation WHERE id = $1 AND accepted_at IS NULL AND workspace_id = $2", &params![id, actor.workspace_id]).await?;
    drop(c);
    audit(st, Some(&audited(actor)), "invitation.revoke", Some(("invitation", Some(id))), json!({})).await;
    Ok(())
}

/// The invitation sent by e-mail when asked and SMTP is set — `false` when it could not go.
async fn mail_invitation(st: &Shared, actor: &Actor, send: Option<bool>, id: &str, email: &str, url: &str) -> Result<bool, AppError> {
    if send == Some(false) || !mail_enabled(st) {
        return Ok(false);
    }
    let c = st.db().await?;
    let inviter = db::one(&c, "SELECT name FROM app_user WHERE id = $1", &params![actor.user_id])
        .await?
        .and_then(|r| r.get("name").and_then(Value::as_str).map(String::from))
        .unwrap_or_else(|| "Un administrateur".into());
    drop(c);
    Ok(send_invitation(st, id, email, url, &inviter).await.unwrap_or(false))
}

async fn invitations(State(st): State<Shared>, actor: Actor) -> ApiResult {
    require_admin(&st, &actor).await?;
    Ok(json(&json!({ "invitations": list_invitations(&st, &actor).await?, "mail": mail_enabled(&st) })))
}

async fn invitation_create(State(st): State<Shared>, actor: MaybeActor, req: Request) -> ApiResult {
    let (input, actor) = read!(actor, req, INVITATION_INPUT);
    require_admin(&st, &actor).await?;
    let (id, url) = create_invitation(&st, &actor, &input).await?;
    let emailed =
        mail_invitation(&st, &actor, input.get("send").and_then(Value::as_bool), id.as_str().unwrap_or_default(), s(&input, "email").unwrap_or_default(), &url)
            .await?;
    Ok(json(&json!({ "id": id, "url": url, "emailed": emailed })))
}

async fn invitation_renew(State(st): State<Shared>, Path(id): Path<String>, actor: MaybeActor, req: Request) -> ApiResult {
    let (input, actor) = read!(actor, req, RENEW_INPUT);
    require_admin(&st, &actor).await?;
    let (email, url) = renew_invitation(&st, &actor, &id).await?;
    let emailed = mail_invitation(&st, &actor, input.get("send").and_then(Value::as_bool), &id, &email, &url).await?;
    Ok(json(&json!({ "id": id, "url": url, "emailed": emailed })))
}

async fn invitation_revoke(State(st): State<Shared>, Path(id): Path<String>, actor: Actor) -> ApiResult {
    require_admin(&st, &actor).await?;
    revoke_invitation(&st, &actor, &id).await?;
    Ok(ok())
}

// ── Réinitialisation du mot de passe ────────────────────────────────────────

/// A one-time link that lets a person choose a new password, valid 24 hours — `(id, email, url)`.
/// Their current password keeps working until the link is used; a new link replaces the previous one.
pub async fn create_password_reset(st: &Shared, actor: &Actor, user: &str) -> Result<(String, String, String), AppError> {
    if !st.cfg.password_login {
        return Err(invalid("La connexion par mot de passe est désactivée sur cette instance.", None));
    }
    let c = st.db().await?;
    let row = db::one(&c, "SELECT id, email::text AS email, active FROM app_user WHERE id::text = $1", &params![user])
        .await?
        .ok_or_else(|| not_found(Some("Personne introuvable.")))?;
    if row.get("active") != Some(&Value::Bool(true)) {
        return Err(invalid("Réactivez d’abord ce compte.", None));
    }
    let email = row.get("email").and_then(Value::as_str).unwrap_or_default().to_string();
    let uid = row.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
    db::exec(&c, "DELETE FROM password_reset WHERE user_id = $1 AND used_at IS NULL", &params![uid]).await?;
    drop(c);
    let (id, url) = insert_password_reset(st, &uid, Some(&actor.user_id)).await?;
    audit(st, Some(&audited(actor)), "user.password_reset", Some(("user", Some(uid.as_str()))), json!({ "email": email })).await;
    Ok((id, email, url))
}

/// A new reset link for this person, valid 24 hours — `(id, url)`; the token itself is not kept.
pub(crate) async fn insert_password_reset(st: &Shared, user_id: &str, created_by: Option<&str>) -> Result<(String, String), AppError> {
    let token = random_token(32);
    let c = st.db().await?;
    let reset = db::one(
        &c,
        "INSERT INTO password_reset (user_id, token_hash, created_by, expires_at) VALUES ($1, $2, $3, now() + interval '24 hours') RETURNING id",
        &params![user_id, sha256_hex(&token), created_by],
    )
    .await?;
    let id = id_of(reset).as_str().unwrap_or_default().to_string();
    Ok((id, format!("{}/reset-password/{token}", st.cfg.public_url)))
}

async fn password_reset(State(st): State<Shared>, Path(id): Path<String>, actor: MaybeActor, req: Request) -> ApiResult {
    let (input, actor) = read!(actor, req, RENEW_INPUT);
    require_instance_admin(&st, &actor).await?;
    let (reset, email, url) = create_password_reset(&st, &actor, &id).await?;
    let emailed = if input.get("send").and_then(Value::as_bool) != Some(false) && mail_enabled(&st) {
        let c = st.db().await?;
        let admin = db::one(&c, "SELECT name FROM app_user WHERE id = $1", &params![actor.user_id])
            .await?
            .and_then(|r| r.get("name").and_then(Value::as_str).map(String::from))
            .unwrap_or_else(|| "Un administrateur".into());
        drop(c);
        send_password_reset(&st, &reset, &email, &url, Some(&admin)).await.unwrap_or(false)
    } else {
        false
    };
    Ok(json(&json!({ "url": url, "emailed": emailed })))
}

/// The routes of this module.
pub(crate) fn routes() -> axum::Router<Shared> {
    use axum::routing::{delete, get, patch, post};
    axum::Router::new()
        .route("/api/v1/admin/users", get(users).post(user_create))
        .route("/api/v1/admin/users/{id}", patch(user_update).delete(user_delete))
        .route("/api/v1/admin/users/{id}/password-reset", post(password_reset))
        .route("/api/v1/directory", get(directory))
        .route("/api/v1/admin/invitations", get(invitations).post(invitation_create))
        .route("/api/v1/admin/invitations/{id}/renew", post(invitation_renew))
        .route("/api/v1/admin/invitations/{id}", delete(invitation_revoke))
}
