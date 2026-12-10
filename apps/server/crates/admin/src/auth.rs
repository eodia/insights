//! Sessions et « qui suis-je » (`apps/api/src/routes/auth.ts`, `packages/core/src/auth/users.ts`) :
//! mêmes cookies, mêmes tables, mêmes réponses que l'API Node.

use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::Response;
use eodia_base::audit::{audit, Audited};
use eodia_base::crypto::verify_password;
use eodia_base::decide::{is_admin, is_instance_admin, query_level, rights_of, user_of};
use eodia_base::http::{client_ip, cookie, header, ok, set_cookie, CookieOptions};
use eodia_base::snapshot::QueryLevel;
use eodia_base::{users, Actor, ApiResult, AppError, Input, Shared, Valid};
use eodia_contracts::zod::{object, string, Schema};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::sync::LazyLock;

const SESSION_COOKIE: &str = eodia_base::actor::SESSION_COOKIE;

#[derive(Deserialize)]
pub struct Login {
    pub email: String,
    pub password: String,
}

static LOGIN: LazyLock<Schema> = LazyLock::new(|| object(vec![("email", string().min(3).max(320)), ("password", string().min(1).max(500))]));

impl Input for Login {
    fn schema() -> &'static Schema {
        &LOGIN
    }
}

/// `setSession`.
pub(crate) fn set_session(st: &Shared, res: &mut Response, token: &str) {
    let o = CookieOptions {
        max_age: Some(st.cfg.session_days as i64 * 86_400),
        path: Some("/".into()),
        http_only: true,
        secure: st.cfg.cookie_secure,
        same_site: Some("Lax"),
    };
    set_cookie(res, SESSION_COOKIE, token, &o);
}

/// `POST /api/auth/login` (`loginWithPassword`): the same refusal whether the address or the
/// password is wrong.
pub async fn login(State(st): State<Shared>, headers: HeaderMap, Valid(input): Valid<Login>) -> ApiResult {
    if !st.cfg.password_login {
        return Err(AppError::new("FORBIDDEN", "La connexion par mot de passe est désactivée."));
    }
    let ip = client_ip(&headers);
    let email = input.email.trim().to_lowercase();
    let c = st.db().await?;
    let row = c.query_opt("SELECT id::text, password_hash, active FROM app_user WHERE email = $1::text::citext", &[&email]).await?;
    drop(c);
    let stored: Option<String> = match &row {
        Some(r) => r.get(1),
        None => Some("scrypt$AAAA$AAAA".into()),
    };
    let password = input.password;
    // scrypt costs ~16 MiB and tens of milliseconds: off the async threads.
    let good = tokio::task::spawn_blocking(move || verify_password(&password, stored.as_deref())).await.unwrap_or(false);
    let Some(user_id) = row.filter(|r| good && r.get::<_, bool>(2)).map(|r| r.get::<_, String>(0)) else {
        let mut details = Map::new();
        details.insert("email".into(), json!(email));
        if let Some(ip) = &ip {
            details.insert("ip".into(), json!(ip));
        }
        audit(&st, None, "auth.login_failed", None, Value::Object(details)).await;
        return Err(AppError::new("UNAUTHENTICATED", "Adresse ou mot de passe incorrect."));
    };
    let token = users::open_session(&st, &user_id, ip.as_deref(), header(&headers, "user-agent")).await?;
    audit(&st, Some(&Audited::person(&user_id, ip)), "auth.login", Some(("user", Some(&user_id))), json!({})).await;
    let mut res = ok();
    set_session(&st, &mut res, &token);
    Ok(res)
}

/// `POST /api/auth/logout`.
pub async fn logout(State(st): State<Shared>, headers: HeaderMap) -> ApiResult {
    if let Some(token) = cookie(&headers, SESSION_COOKIE).filter(|t| !t.is_empty()) {
        users::close_session(&st, &token).await?;
    }
    let mut res = ok();
    // Hono's `deleteCookie(c, name, { path: '/' })`.
    set_cookie(&mut res, SESSION_COOKIE, "", &CookieOptions { max_age: Some(0), path: Some("/".into()), ..Default::default() });
    Ok(res)
}

const USER: &str = "SELECT id::text, name, email::text, color::text, locale::text FROM app_user WHERE id = $1::text::uuid";
/// `listWorkspaces`.
const SPACES: &str = "SELECT w.id::text, w.name, w.description, w.color::text, w.icon, w.archived, me.role::text,
            (SELECT count(*)::int FROM workspace_member m WHERE m.workspace_id = w.id) AS members
     FROM workspace w LEFT JOIN workspace_member me ON me.workspace_id = w.id AND me.user_id = $1::text::uuid
     WHERE ($2 OR me.user_id IS NOT NULL) AND (NOT w.archived OR $2)
     ORDER BY w.archived, lower(w.name)";
const GROUPS: &str =
    "SELECT g.id::text, g.name FROM user_group g WHERE g.id = ANY($1::text[]::uuid[]) AND g.workspace_id = $2::text::uuid ORDER BY g.kind, g.name";
const MANAGERS: &str = "SELECT count(*)::int FROM folder_permission fp JOIN folder f ON f.id = fp.folder_id
     WHERE fp.access = 'manage' AND fp.group_id = ANY($1::text[]::uuid[]) AND f.workspace_id = $2::text::uuid";
const PERSONAL: &str = "SELECT id::text FROM folder WHERE personal_owner_id = $1::text::uuid AND workspace_id = $2::text::uuid";

type P<'a> = &'a (dyn tokio_postgres::types::ToSql + Sync);

/// `me()`: who is signed in, where, and what they may do.
pub async fn me_of(st: &Shared, actor: &Actor) -> Result<Value, AppError> {
    let snap = st.snapshot().await?;
    let c = st.db().await?;
    let uid = actor.user_id.as_str();
    let ws = actor.workspace_id.as_str();
    let gone = || AppError::new("UNAUTHENTICATED", "Session expirée.");
    let who = actor.principal();
    let self_here = match user_of(&snap, &who) {
        Some(u) if !ws.is_empty() => u,
        _ => {
            c.query_opt(USER, &[&uid]).await?.ok_or_else(gone)?;
            return Err(AppError::new("FORBIDDEN", "Vous n’appartenez à aucun espace : demandez à un administrateur de vous y ajouter."));
        }
    };
    let rights = rights_of(&snap, &who);
    let admin = is_admin(&snap, &who);
    let instance_admin = is_instance_admin(&snap, uid);
    let use_sql = admin || snap.datasources.keys().any(|ds| matches!(query_level(&snap, &who, ds), QueryLevel::Sql | QueryLevel::Native));
    let groups: Vec<String> = self_here.groups.iter().cloned().collect();
    // Prepared once per connection, then sent together: one round trip to PostgreSQL.
    let (s_user, s_spaces, s_groups, s_managers, s_personal) =
        tokio::try_join!(c.prepare_cached(USER), c.prepare_cached(SPACES), c.prepare_cached(GROUPS), c.prepare_cached(MANAGERS), c.prepare_cached(PERSONAL))?;
    let p_user: [P; 1] = [&uid];
    let p_spaces: [P; 2] = [&uid, &instance_admin];
    let p_groups: [P; 2] = [&groups, &ws];
    let p_personal: [P; 2] = [&uid, &ws];
    let (user, spaces, member_groups, managers, personal) = tokio::try_join!(
        c.query_opt(&s_user, &p_user),
        c.query(&s_spaces, &p_spaces),
        c.query(&s_groups, &p_groups),
        c.query_one(&s_managers, &p_groups),
        c.query_opt(&s_personal, &p_personal),
    )?;
    let user = user.ok_or_else(gone)?;
    let workspaces: Vec<Value> = spaces
        .iter()
        .map(|r| {
            json!({
                "id": r.get::<_, String>(0),
                "name": r.get::<_, String>(1),
                "description": r.get::<_, Option<String>>(2),
                "color": r.get::<_, Option<String>>(3),
                "icon": r.get::<_, Option<String>>(4),
                "role": r.get::<_, Option<String>>(6),
                "members": r.get::<_, i32>(7),
                "archived": r.get::<_, bool>(5),
            })
        })
        .collect();
    let Some(workspace) = workspaces.iter().find(|w| w["id"] == ws).cloned() else {
        return Err(AppError::new("FORBIDDEN", "Espace introuvable."));
    };
    let personal = match personal {
        Some(r) => r.get::<_, String>(0),
        None => eodia_base::workspaces::personal_folder(&c, uid, ws).await?,
    };
    let managers: i32 = managers.get(0);
    Ok(json!({
        "id": user.get::<_, String>(0),
        "name": user.get::<_, String>(1),
        "email": user.get::<_, String>(2),
        "color": user.get::<_, Option<String>>(3),
        "locale": user.get::<_, Option<String>>(4),
        "is_admin": admin,
        "is_instance_admin": instance_admin,
        "groups": member_groups.iter().map(|r| json!({ "id": r.get::<_, String>(0), "name": r.get::<_, String>(1) })).collect::<Vec<_>>(),
        "personal_folder": personal,
        "workspace": workspace,
        "workspaces": workspaces,
        "can": {
            "manage_sources": rights.contains("manage_sources"),
            "manage_metadata": rights.contains("manage_metadata"),
            "manage_permissions": rights.contains("manage_permissions"),
            "use_sql": use_sql,
            "create_folders": admin || managers > 0,
            "manage_workspace": admin,
            "create_workspaces": instance_admin,
        },
        "ai_enabled": st.cfg.ai_enabled(),
        "map_tiles": st.cfg.map_tiles,
        "map_tiles_attribution": st.cfg.map_tiles_attribution,
        "map_carto_key": st.cfg.map_carto_key,
    }))
}

/// `GET /api/v1/me`.
pub async fn me(State(st): State<Shared>, actor: Actor) -> ApiResult {
    Ok(eodia_base::http::json(&me_of(&st, &actor).await?))
}
