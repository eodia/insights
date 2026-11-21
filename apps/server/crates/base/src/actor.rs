//! Qui appelle (`identify` de `apps/api/src/http.ts`) : jeton de rendu `eor_…`, jeton basedb
//! (JWT), jeton d'intégration `eoi_…`, ou cookie de session — avec la garde CSRF de ce dernier.
//! La couche [`identify`] pose l'identité dans la requête ; les gestionnaires la prennent par
//! les extracteurs [`Actor`] (refus 401 sinon) ou [`MaybeActor`].

use crate::crypto::sha256_hex;
use crate::decide::{is_admin, is_instance_admin, principal, rights_of};
use crate::error::{json_response, AppError};
use crate::http::{client_ip, cookie, header};
use crate::state::{AppState, Shared};
use crate::{basedb, host, render, workspaces};

/// The host's service call (`server.ts`), outside the identity chain.
pub const HOST_SOURCE_PATH: &str = "/api/v1/host/source";
use axum::extract::{FromRequestParts, Request, State};
use axum::http::request::Parts;
use axum::http::{Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde_json::json;

pub const SESSION_COOKIE: &str = "eodia_session";
pub const TOKEN_PREFIX: &str = "eoi_";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Via {
    Session,
    Token,
    Share,
    Embed,
    System,
    Render,
}

impl Via {
    pub fn as_str(self) -> &'static str {
        match self {
            Via::Session => "session",
            Via::Token => "token",
            Via::Share => "share",
            Via::Embed => "embed",
            Via::System => "system",
            Via::Render => "render",
        }
    }
}

/// Who acts (`Actor` of `core/src/context.ts`).
#[derive(Debug, Clone)]
pub struct Actor {
    pub user_id: String,
    /// The space they act in; `''` when none.
    pub workspace_id: String,
    pub via: Via,
    /// For a token: the surfaces it may use.
    pub surfaces: Option<Vec<String>>,
    pub session_id: Option<String>,
    pub ip: Option<String>,
    /// The identity data is read under, when not the person's own: a signed embed's visitor.
    pub data_user: Option<String>,
}

impl Actor {
    pub fn new(user_id: impl Into<String>, workspace_id: impl Into<String>, via: Via) -> Self {
        Self { user_id: user_id.into(), workspace_id: workspace_id.into(), via, surfaces: None, session_id: None, ip: None, data_user: None }
    }

    /// `principalOf`: what Trino is told, what every decision is about.
    pub fn principal(&self) -> String {
        self.data_user.clone().unwrap_or_else(|| principal(&self.user_id, &self.workspace_id))
    }
}

/// The identity `identify` found for this request (none: anonymous).
#[derive(Debug, Clone)]
pub struct Identity(pub Option<Actor>);

fn unauthenticated() -> AppError {
    AppError::new("UNAUTHENTICATED", "Connectez-vous pour continuer.")
}

/// `actorOf(c)`: the caller, else 401.
impl<S: Send + Sync> FromRequestParts<S> for Actor {
    type Rejection = AppError;
    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, AppError> {
        parts.extensions.get::<Identity>().and_then(|i| i.0.clone()).ok_or_else(unauthenticated)
    }
}

/// `c.get('actor')`: the caller, if any.
pub struct MaybeActor(pub Option<Actor>);

impl MaybeActor {
    /// `actorOf(c)` once the input is validated (Node validates before it asks who calls).
    pub fn required(self) -> Result<Actor, AppError> {
        self.0.ok_or_else(unauthenticated)
    }
}

impl<S: Send + Sync> FromRequestParts<S> for MaybeActor {
    type Rejection = std::convert::Infallible;
    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        Ok(MaybeActor(parts.extensions.get::<Identity>().and_then(|i| i.0.clone())))
    }
}

/// `requireRight`: a right of administration in the current space.
pub async fn require_right(st: &AppState, actor: &Actor, right: &str) -> Result<(), AppError> {
    let snap = st.snapshot().await?;
    if !rights_of(&snap, &actor.principal()).contains(right) {
        return Err(AppError::new("FORBIDDEN", "Cette action demande un droit d’administration."));
    }
    Ok(())
}

/// `requireAdmin`: an administrator of the current space (or of the instance).
pub async fn require_admin(st: &AppState, actor: &Actor) -> Result<(), AppError> {
    let snap = st.snapshot().await?;
    if !is_admin(&snap, &actor.principal()) {
        return Err(AppError::new("FORBIDDEN", "Réservé aux administrateurs."));
    }
    Ok(())
}

/// `requireInstanceAdmin`: what concerns every space.
pub async fn require_instance_admin(st: &AppState, actor: &Actor) -> Result<(), AppError> {
    let snap = st.snapshot().await?;
    if !is_instance_admin(&snap, &actor.user_id) {
        return Err(AppError::new("FORBIDDEN", "Réservé aux administrateurs de l’instance."));
    }
    Ok(())
}

/// `actorFromSession`: the person behind a session cookie, in the space asked for when they may
/// enter it — else the one they last worked in.
pub async fn actor_from_session(st: &AppState, token: &str, ip: Option<String>, requested: Option<&str>) -> Result<Option<Actor>, AppError> {
    let id = sha256_hex(token);
    let client = st.db().await?;
    let stmt = client
        .prepare_cached(
            "SELECT s.user_id::text, (extract(epoch from now() - s.last_seen_at) > 60) FROM session s JOIN app_user u ON u.id = s.user_id
             WHERE s.id = $1 AND s.expires_at > now() AND u.active",
        )
        .await?;
    let row = client.query_opt(&stmt, &[&id]).await?;
    drop(client);
    let Some(row) = row else { return Ok(None) };
    let user_id: String = row.get(0);
    if row.get::<_, bool>(1) {
        let pool = st.pool.clone();
        let id = id.clone();
        tokio::spawn(async move {
            if let Ok(c) = pool.get().await {
                let _ = c.execute("UPDATE session SET last_seen_at = now() WHERE id = $1", &[&id]).await;
            }
        });
    }
    let snap = st.snapshot().await?;
    let workspace_id = workspaces::workspace_for(&snap, &user_id, requested);
    let mut actor = Actor::new(user_id, workspace_id, Via::Session);
    actor.session_id = Some(id);
    actor.ip = ip;
    Ok(Some(actor))
}

/// `actorFromToken`: an integration token, valid on the surfaces it declares.
pub async fn actor_from_token(st: &AppState, token: &str, surface: &str, ip: Option<String>) -> Result<Option<Actor>, AppError> {
    if !token.starts_with(TOKEN_PREFIX) {
        return Ok(None);
    }
    let client = st.db().await?;
    let stmt = client
        .prepare_cached(
            "SELECT t.id::text, t.user_id::text, t.surfaces::text[], t.workspace_id::text FROM api_token t JOIN app_user u ON u.id = t.user_id
             WHERE t.token_hash = $1 AND t.revoked_at IS NULL AND (t.expires_at IS NULL OR t.expires_at > now()) AND u.active",
        )
        .await?;
    let Some(row) = client.query_opt(&stmt, &[&sha256_hex(token)]).await? else { return Ok(None) };
    let surfaces: Vec<String> = row.get(2);
    if !surfaces.iter().any(|s| s == surface) {
        return Ok(None);
    }
    let id: String = row.get(0);
    let pool = st.pool.clone();
    tokio::spawn(async move {
        if let Ok(c) = pool.get().await {
            let _ = c.execute("UPDATE api_token SET last_used_at = now() WHERE id = $1::text::uuid", &[&id]).await;
        }
    });
    let mut actor = Actor::new(row.get::<_, String>(1), row.get::<_, Option<String>>(3).unwrap_or_default(), Via::Token);
    actor.surfaces = Some(surfaces);
    actor.ip = ip;
    Ok(Some(actor))
}

fn refusal(status: StatusCode, code: &'static str, message: &str) -> Response {
    // Localized by `finish`, as any error body.
    json_response(status, &json!({ "error": { "code": code, "message": message } }))
}

/// `identify(core)`: resolves who is calling; refuses only a bad token or a write without CSRF.
pub async fn identify(State(st): State<Shared>, mut req: Request, next: Next) -> Response {
    // The host calling as its service, outside the people's identities (`PUT /api/v1/host/source`).
    if req.uri().path() == HOST_SOURCE_PATH {
        req.extensions_mut().insert(Identity(None));
        return next.run(req).await;
    }
    let ip = client_ip(req.headers());
    let path = req.uri().path().to_string();
    let method = req.method().clone();
    let auth = header(req.headers(), "authorization").map(String::from);
    let bearer = auth.as_deref().and_then(|a| a.strip_prefix("Bearer ")).map(|t| t.trim().to_string());
    let actor = match bearer {
        Some(token) if render::is_render_token(&token) => {
            let Some(grant) = render::read_render_token(&st.cfg.secret_key, &token) else {
                return refusal(StatusCode::UNAUTHORIZED, "UNAUTHENTICATED", "Jeton de rendu invalide ou expiré.");
            };
            if !render::allows(&grant, &method, &path) {
                return refusal(StatusCode::FORBIDDEN, "FORBIDDEN", "Un jeton de rendu ne lit que son tableau de bord.");
            }
            let mut a = Actor::new(grant.user_id, grant.workspace_id, Via::Render);
            a.ip = ip;
            Some(a)
        }
        Some(token) if host::is_host_token(&st.cfg, &token) => {
            // The host application, calling for the person it has signed in (auth/host.ts).
            match host::actor_from_host(&st, &token, ip).await {
                Ok(Some(a)) => Some(a),
                Ok(None) => return refusal(StatusCode::UNAUTHORIZED, "UNAUTHENTICATED", "Jeton de l'application hôte invalide ou expiré."),
                Err(e) => return e.into_response(),
            }
        }
        Some(token) if basedb::is_basedb_token(&st.cfg, &token) => {
            // basedb's people.
            match basedb::actor_from_basedb(&st, &token, ip).await {
                Ok(Some(a)) => Some(a),
                Ok(None) => return refusal(StatusCode::UNAUTHORIZED, "UNAUTHENTICATED", "Jeton basedb invalide ou expiré."),
                Err(e) => return e.into_response(),
            }
        }
        Some(token) => {
            let mcp = path.starts_with("/mcp") || header(req.headers(), "x-eodia-surface") == Some("mcp");
            match actor_from_token(&st, &token, if mcp { "mcp" } else { "rest" }, ip).await {
                Ok(Some(a)) => Some(a),
                Ok(None) => return refusal(StatusCode::UNAUTHORIZED, "UNAUTHENTICATED", "Jeton d'intégration invalide, expiré ou non autorisé sur cette surface."),
                Err(e) => return e.into_response(),
            }
        }
        None => {
            let mut actor = None;
            if let Some(token) = cookie(req.headers(), SESSION_COOKIE).filter(|t| !t.is_empty()) {
                let requested = header(req.headers(), "x-eodia-workspace").map(String::from);
                match actor_from_session(&st, &token, ip, requested.as_deref()).await {
                    Ok(a) => actor = a,
                    Err(e) => return e.into_response(),
                }
            }
            let writes = !matches!(method, Method::GET | Method::HEAD | Method::OPTIONS);
            if actor.is_some() && writes && header(req.headers(), "x-eodia-csrf") != Some("1") {
                return refusal(StatusCode::FORBIDDEN, "CSRF", "Requête refusée (protection CSRF).");
            }
            actor
        }
    };
    if let Some(a) = &actor {
        host::delegated_rights(&st, a).await;
    }
    if let (Some(a), Some(hook)) = (&actor, st.basedb_rights()) {
        if a.data_user.is_none() {
            hook.ensure(a).await;
        }
    }
    req.extensions_mut().insert(Identity(actor));
    next.run(req).await
}
