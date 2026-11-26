//! Le compte de la personne (`apps/api/src/routes/auth.ts`, `packages/core/src/auth/users.ts`) :
//! état de l'instance, premier administrateur, invitations, profil, jetons d'intégration.

use crate::auth::{me_of, set_session};
use crate::util::{body, meta, read, s};
use axum::extract::{Path, Request, State};
use axum::http::HeaderMap;
use eodia_base::audit::{audit, Audited};
use eodia_base::crypto::{hash_password, random_token, sha256_hex, verify_password};
use eodia_base::error::{internal, not_found};
use eodia_base::http::{json, ok};
use eodia_base::mailer::{mail_enabled, send_password_reset};
use eodia_base::users::{create_user, create_user_in, open_session, validate_password, NewUser};
use eodia_base::workspaces::{add_member, personal_folder};
use eodia_base::{db, params, Actor, ApiResult, AppError, MaybeActor, Shared, Via};
use eodia_contracts::zod::{array, enumeration, number, object, string, Schema};
use serde_json::{json, Value};
use std::sync::LazyLock;

/// The demonstration's accounts (`demo.ts`), shown on the sign-in page of a demo instance.
pub const DEMO_ADMIN_EMAIL: &str = "admin@eodia.local";
pub const DEMO_ADMIN_PASSWORD: &str = "eodia-insights";
pub const DEMO_ANALYST_EMAIL: &str = "analyste@eodia.local";

static SETUP: LazyLock<Schema> =
    LazyLock::new(|| object(vec![("email", string().email()), ("name", string().min(1).max(120)), ("password", string().min(8).max(500))]));
static ACCEPT: LazyLock<Schema> = LazyLock::new(|| object(vec![("name", string().min(1).max(120)), ("password", string().min(8).max(500))]));
static RESET_INPUT: LazyLock<Schema> = LazyLock::new(|| object(vec![("password", string().min(8).max(500))]));
static FORGOT: LazyLock<Schema> = LazyLock::new(|| object(vec![("email", string().min(3).max(320))]));
static PROFILE: LazyLock<Schema> = LazyLock::new(|| {
    object(vec![
        ("name", string().min(1).max(120).optional()),
        ("locale", string().max(10).optional()),
        ("password", object(vec![("current", string()), ("next", string().min(8).max(500))]).optional()),
    ])
});
static TOKEN_INPUT: LazyLock<Schema> = LazyLock::new(|| {
    object(vec![
        ("name", string().min(1).max(120)),
        ("surfaces", array(enumeration(&["rest", "mcp"])).min(1)),
        ("expires_days", number().int().min(1.0).max(3650.0).nullable().optional()),
    ])
});

/// `needsSetup`: no one yet.
pub async fn needs_setup(st: &Shared) -> Result<bool, AppError> {
    let c = st.db().await?;
    let n: i32 = c.query_one("SELECT count(*)::int FROM app_user", &[]).await?.get(0);
    Ok(n == 0)
}

/// `GET /api/auth/state`.
pub async fn state(State(st): State<Shared>, actor: MaybeActor) -> ApiResult {
    let cfg = &st.cfg;
    Ok(json(&json!({
        "setup_required": needs_setup(&st).await?,
        "password": cfg.password_login,
        "password_reset": self_reset_enabled(&st),
        "oidc": cfg.oidc.as_ref().map(|o| json!({ "label": o.label })),
        "demo": cfg.demo.then(|| json!({
            "email": DEMO_ADMIN_EMAIL,
            "password": DEMO_ADMIN_PASSWORD,
            "analyst": DEMO_ANALYST_EMAIL,
            "public": cfg.demo_public,
        })),
        "signed_in": actor.0.is_some(),
    })))
}

/// `POST /api/auth/setup`: the first administrator.
pub async fn setup(State(st): State<Shared>, headers: HeaderMap, req: Request) -> ApiResult {
    let input = body!(req, SETUP);
    if !needs_setup(&st).await? {
        return Err(AppError::new("CONFLICT", "L'instance est déjà configurée."));
    }
    let id = create_user(
        &st,
        &NewUser {
            email: s(&input, "email").unwrap_or_default().into(),
            name: s(&input, "name").unwrap_or_default().into(),
            password: s(&input, "password").map(String::from),
            admin: true,
            ..Default::default()
        },
    )
    .await?;
    let (ip, ua) = meta(&headers);
    let token = open_session(&st, &id, ip.as_deref(), ua.as_deref()).await?;
    let mut res = ok();
    set_session(&st, &mut res, &token);
    Ok(res)
}

// ── Invitations ─────────────────────────────────────────────────────────────

/// An invitation still valid (`readInvitation`).
pub struct Invitation {
    pub id: String,
    pub email: String,
    pub name: Option<String>,
    pub groups: Vec<String>,
    pub inviter: Option<String>,
    pub workspace_id: Option<String>,
    pub workspace_role: String,
    pub workspace: Option<String>,
}

/// `readInvitation`.
pub async fn read_invitation(st: &Shared, token: &str) -> Result<Invitation, AppError> {
    let c = st.db().await?;
    let row = c
        .query_opt(
            "SELECT i.id::text, i.email::text, i.name, i.groups::text[], u.name AS inviter, i.workspace_id::text, i.workspace_role::text, w.name AS workspace
             FROM invitation i LEFT JOIN app_user u ON u.id = i.invited_by LEFT JOIN workspace w ON w.id = i.workspace_id
             WHERE i.token_hash = $1 AND i.accepted_at IS NULL AND i.expires_at > now()",
            &[&sha256_hex(token)],
        )
        .await?
        .ok_or_else(|| not_found(Some("Invitation expirée ou déjà utilisée.")))?;
    Ok(Invitation {
        id: row.get(0),
        email: row.get(1),
        name: row.get(2),
        groups: row.get::<_, Option<Vec<String>>>(3).unwrap_or_default(),
        inviter: row.get(4),
        workspace_id: row.get(5),
        workspace_role: row.get(6),
        workspace: row.get(7),
    })
}

/// `GET /api/auth/invitation/:token`.
pub async fn invitation(State(st): State<Shared>, Path(token): Path<String>) -> ApiResult {
    let inv = read_invitation(&st, &token).await?;
    Ok(json(&json!({ "email": inv.email, "name": inv.name, "inviter": inv.inviter })))
}

/// An account that never had a way in (`pendingAccount`).
const PENDING: &str = "SELECT u.id::text FROM app_user u
     WHERE u.email = $1 AND u.password_hash IS NULL AND u.last_login_at IS NULL
       AND NOT EXISTS (SELECT 1 FROM auth_identity i WHERE i.user_id = u.id)";

/// `acceptInvitation`: the account made (or completed), then a session opened.
pub async fn accept_invitation(st: &Shared, token: &str, name: &str, password: &str, ip: Option<&str>, ua: Option<&str>) -> Result<String, AppError> {
    let inv = read_invitation(st, token).await?;
    let mut client = st.db().await?;
    let tx = client.transaction().await?;
    let user_id = match db::one(&tx, PENDING, &params![inv.email]).await?.and_then(|r| r.get("id").and_then(Value::as_str).map(String::from)) {
        Some(pending) => {
            validate_password(password)?;
            let p = password.to_string();
            let hash = tokio::task::spawn_blocking(move || hash_password(&p)).await.map_err(internal)?;
            let name = match name.trim() {
                "" => inv.email.clone(),
                n => n.to_string(),
            };
            db::exec(&tx, "UPDATE app_user SET name = $2, password_hash = $3, active = true WHERE id = $1", &params![pending, name, hash]).await?;
            if let Some(ws) = &inv.workspace_id {
                add_member(&tx, ws, &pending, &inv.workspace_role).await?;
                personal_folder(&tx, &pending, ws).await?;
            }
            for g in &inv.groups {
                db::exec(&tx, "INSERT INTO group_member (group_id, user_id) VALUES ($1, $2) ON CONFLICT DO NOTHING", &params![g, pending]).await?;
            }
            db::exec(&tx, "UPDATE invitation SET accepted_at = now() WHERE id = $1", &params![inv.id]).await?;
            pending
        }
        None => {
            let id = create_user_in(
                st,
                &tx,
                &NewUser {
                    email: inv.email.clone(),
                    name: name.to_string(),
                    password: Some(password.to_string()),
                    groups: inv.groups.clone(),
                    workspace: inv.workspace_id.clone().map(|w| (w, inv.workspace_role.clone())),
                    ..Default::default()
                },
            )
            .await?;
            db::exec(&tx, "UPDATE invitation SET accepted_at = now() WHERE id = $1", &params![inv.id]).await?;
            id
        }
    };
    tx.commit().await?;
    drop(client);
    st.changed();
    audit(st, Some(&Audited::person(&user_id, None)), "invitation.accept", Some(("invitation", Some(&inv.id))), json!({})).await;
    open_session(st, &user_id, ip, ua).await
}

/// `POST /api/auth/invitation/:token`.
pub async fn accept(State(st): State<Shared>, Path(token): Path<String>, headers: HeaderMap, req: Request) -> ApiResult {
    let input = body!(req, ACCEPT);
    let (ip, ua) = meta(&headers);
    let session =
        accept_invitation(&st, &token, s(&input, "name").unwrap_or_default(), s(&input, "password").unwrap_or_default(), ip.as_deref(), ua.as_deref())
            .await?;
    let mut res = ok();
    set_session(&st, &mut res, &session);
    Ok(res)
}

// ── Réinitialisation du mot de passe ────────────────────────────────────────

/// « Mot de passe oublié » from the sign-in page: only when the link can go by e-mail.
fn self_reset_enabled(st: &Shared) -> bool {
    st.cfg.password_login && mail_enabled(st) && !st.cfg.demo_public
}

/// An active account with a password, that has not asked for a link in the last minute.
const FORGOTTEN: &str = "SELECT u.id::text AS id, u.email::text AS email FROM app_user u
     WHERE u.email = $1::text::citext AND u.active AND u.password_hash IS NOT NULL
       AND NOT EXISTS (SELECT 1 FROM password_reset r WHERE r.user_id = u.id AND r.created_at > now() - interval '1 minute')";

/// `POST /api/auth/password-reset`: a reset link sent by e-mail. The same answer whether the
/// address is known or not, and the e-mail goes after the answer, so neither tells.
pub async fn forgot_password(State(st): State<Shared>, headers: HeaderMap, req: Request) -> ApiResult {
    let input = body!(req, FORGOT);
    if !self_reset_enabled(&st) {
        return Err(AppError::new("FORBIDDEN", "Demandez un lien de réinitialisation à un administrateur."));
    }
    let email = s(&input, "email").unwrap_or_default().trim().to_lowercase();
    let (ip, _) = meta(&headers);
    let c = st.db().await?;
    let row = db::one(&c, FORGOTTEN, &params![email]).await?;
    drop(c);
    let uid = row.as_ref().and_then(|r| r.get("id").and_then(Value::as_str)).map(String::from);
    let mut details = json!({ "email": email });
    if let Some(ip) = &ip {
        details["ip"] = json!(ip);
    }
    audit(&st, uid.as_deref().map(|u| Audited::person(u, ip.clone())).as_ref(), "auth.password_reset_request", uid.as_deref().map(|u| ("user", Some(u))), details).await;
    if let Some(uid) = uid {
        let st = st.clone();
        tokio::spawn(async move {
            match crate::people::insert_password_reset(&st, &uid, None).await {
                Ok((id, url)) => {
                    if let Err(e) = send_password_reset(&st, &id, &email, &url, None).await {
                        eprintln!("réinitialisation du mot de passe : e-mail non envoyé ({})", e.message);
                    }
                }
                Err(e) => eprintln!("réinitialisation du mot de passe : {}", e.message),
            }
        });
    }
    Ok(ok())
}

const RESET: &str = "SELECT r.id::text AS id, u.id::text AS user_id, u.email::text AS email, u.name
     FROM password_reset r JOIN app_user u ON u.id = r.user_id
     WHERE r.token_hash = $1 AND r.used_at IS NULL AND r.expires_at > now() AND u.active";

/// The link still valid, or a 404 — also when password sign-in is off.
fn valid_reset(st: &Shared, row: Option<db::Row>) -> Result<db::Row, AppError> {
    row.filter(|_| st.cfg.password_login).ok_or_else(|| not_found(Some("Lien expiré ou déjà utilisé.")))
}

/// `GET /api/auth/password-reset/:token`: whose password the link resets.
pub async fn password_reset(State(st): State<Shared>, Path(token): Path<String>) -> ApiResult {
    let c = st.db().await?;
    let row = valid_reset(&st, db::one(&c, RESET, &params![sha256_hex(&token)]).await?)?;
    Ok(json(&json!({ "email": row.get("email"), "name": row.get("name") })))
}

/// The new password set, the link spent, every other session closed — then a session opened.
pub async fn reset_password(st: &Shared, token: &str, password: &str, ip: Option<&str>, ua: Option<&str>) -> Result<String, AppError> {
    validate_password(password)?;
    let p = password.to_string();
    let hash = tokio::task::spawn_blocking(move || hash_password(&p)).await.map_err(internal)?;
    let mut client = st.db().await?;
    let tx = client.transaction().await?;
    let row = valid_reset(st, db::one(&tx, &format!("{RESET} FOR UPDATE OF r"), &params![sha256_hex(token)]).await?)?;
    let user_id = row.get("user_id").and_then(Value::as_str).unwrap_or_default().to_string();
    let id = row.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
    db::exec(&tx, "UPDATE app_user SET password_hash = $2 WHERE id = $1", &params![user_id, hash]).await?;
    db::exec(&tx, "UPDATE password_reset SET used_at = now() WHERE id = $1", &params![id]).await?;
    db::exec(&tx, "DELETE FROM password_reset WHERE user_id = $1 AND used_at IS NULL", &params![user_id]).await?;
    db::exec(&tx, "DELETE FROM session WHERE user_id = $1", &params![user_id]).await?;
    tx.commit().await?;
    drop(client);
    st.changed();
    audit(st, Some(&Audited::person(&user_id, None)), "user.password_reset_used", Some(("user", Some(&user_id))), json!({})).await;
    open_session(st, &user_id, ip, ua).await
}

/// `POST /api/auth/password-reset/:token`.
pub async fn use_password_reset(State(st): State<Shared>, Path(token): Path<String>, headers: HeaderMap, req: Request) -> ApiResult {
    let input = body!(req, RESET_INPUT);
    let (ip, ua) = meta(&headers);
    let session = reset_password(&st, &token, s(&input, "password").unwrap_or_default(), ip.as_deref(), ua.as_deref()).await?;
    let mut res = ok();
    set_session(&st, &mut res, &session);
    Ok(res)
}

// ── Profil ──────────────────────────────────────────────────────────────────

/// `updateProfile`.
pub async fn update_profile(st: &Shared, actor: &Actor, patch: &Value) -> Result<(), AppError> {
    let c = st.db().await?;
    let uid = actor.user_id.as_str();
    if let Some(name) = s(patch, "name") {
        db::exec(&c, "UPDATE app_user SET name = $2 WHERE id = $1", &params![uid, name.trim()]).await?;
    }
    if let Some(locale) = s(patch, "locale") {
        db::exec(&c, "UPDATE app_user SET locale = $2 WHERE id = $1", &params![uid, locale]).await?;
    }
    if let Some(pw) = patch.get("password").filter(|v| v.is_object()) {
        let current = s(pw, "current").unwrap_or_default().to_string();
        let next = s(pw, "next").unwrap_or_default().to_string();
        let stored: Option<String> = db::one(&c, "SELECT password_hash FROM app_user WHERE id = $1", &params![uid])
            .await?
            .and_then(|r| r.get("password_hash").and_then(Value::as_str).map(String::from));
        if let Some(stored) = stored.filter(|h| !h.is_empty()) {
            let good = tokio::task::spawn_blocking(move || verify_password(&current, Some(&stored))).await.unwrap_or(false);
            if !good {
                return Err(AppError::new("FORBIDDEN", "Le mot de passe actuel est incorrect."));
            }
        }
        validate_password(&next)?;
        let hash = tokio::task::spawn_blocking(move || hash_password(&next)).await.map_err(internal)?;
        db::exec(&c, "UPDATE app_user SET password_hash = $2 WHERE id = $1", &params![uid, hash]).await?;
        db::exec(&c, "DELETE FROM session WHERE user_id = $1 AND id <> $2", &params![uid, actor.session_id.clone().unwrap_or_default()]).await?;
        audit(st, Some(&Audited::from(actor)), "auth.password_change", Some(("user", Some(uid))), json!({})).await;
    }
    st.changed();
    Ok(())
}

/// `PATCH /api/v1/me`: the profile changed, then who is signed in.
pub async fn patch_me(State(st): State<Shared>, actor: MaybeActor, req: Request) -> ApiResult {
    let (patch, actor) = read!(actor, req, PROFILE);
    update_profile(&st, &actor, &patch).await?;
    Ok(json(&me_of(&st, &actor).await?))
}

// ── Jetons d'intégration ────────────────────────────────────────────────────

/// `listApiTokens`.
pub async fn list_api_tokens(st: &Shared, user_id: &str) -> Result<Vec<db::Row>, AppError> {
    let c = st.db().await?;
    db::many(
        &c,
        "SELECT t.id, t.name, t.prefix, t.surfaces, t.created_at, t.last_used_at, t.expires_at,
                jsonb_build_object('id', w.id, 'name', w.name) AS workspace
         FROM api_token t JOIN workspace w ON w.id = t.workspace_id
         WHERE t.user_id = $1 AND t.revoked_at IS NULL ORDER BY t.created_at DESC",
        &params![user_id],
    )
    .await
}

/// `createApiToken`: `{ id, token }`, the token shown only once.
pub async fn create_api_token(st: &Shared, actor: &Actor, input: &Value) -> Result<Value, AppError> {
    let token = format!("{}{}", eodia_base::actor::TOKEN_PREFIX, random_token(24));
    let name = s(input, "name").unwrap_or_default();
    let label = match name.trim() {
        "" => "Jeton",
        n => n,
    };
    let c = st.db().await?;
    let row = db::one(
        &c,
        "INSERT INTO api_token (user_id, name, prefix, token_hash, surfaces, expires_at, workspace_id)
         VALUES ($1, $2, $3, $4, $5, CASE WHEN $6::int IS NULL THEN NULL ELSE now() + make_interval(days => $6::int) END, $7) RETURNING id",
        &params![actor.user_id, label, token[..10], sha256_hex(&token), input["surfaces"], input.get("expires_days").cloned().unwrap_or(Value::Null), actor.workspace_id],
    )
    .await?;
    let id = crate::util::id_of(row);
    audit(st, Some(&Audited::from(actor)), "token.create", Some(("api_token", id.as_str())), json!({ "name": name })).await;
    Ok(json!({ "id": id, "token": token }))
}

/// `revokeApiToken`.
pub async fn revoke_api_token(st: &Shared, actor: &Actor, id: &str) -> Result<(), AppError> {
    let c = st.db().await?;
    let n = db::exec(&c, "UPDATE api_token SET revoked_at = now() WHERE id = $1 AND user_id = $2 AND revoked_at IS NULL", &params![id, actor.user_id]).await?;
    if n == 0 {
        return Err(not_found(Some("Jeton introuvable.")));
    }
    audit(st, Some(&Audited::from(actor)), "token.revoke", Some(("api_token", Some(id))), json!({})).await;
    Ok(())
}

/// `GET /api/v1/me/tokens`.
pub async fn tokens(State(st): State<Shared>, actor: Actor) -> ApiResult {
    Ok(json(&list_api_tokens(&st, &actor.user_id).await?))
}

/// `POST /api/v1/me/tokens`.
pub async fn token_create(State(st): State<Shared>, actor: MaybeActor, req: Request) -> ApiResult {
    let (input, actor) = read!(actor, req, TOKEN_INPUT);
    if actor.via == Via::Token {
        return Err(AppError::new("FORBIDDEN", "Un jeton ne crée pas de jeton."));
    }
    Ok(json(&create_api_token(&st, &actor, &input).await?))
}

/// `DELETE /api/v1/me/tokens/:id`.
pub async fn token_revoke(State(st): State<Shared>, Path(id): Path<String>, actor: Actor) -> ApiResult {
    revoke_api_token(&st, &actor, &id).await?;
    Ok(ok())
}
