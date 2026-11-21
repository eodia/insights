//! La démo publique (`apps/api/src/demo-guard.ts`, `DEMO_PUBLIC=1`) : ce qui touche à
//! l'instance elle-même est verrouillé, le contenu de « Équipe data » ne se modifie pas.

use crate::db;
use crate::error::AppError;
use crate::params;
use crate::state::Shared;
use axum::body::{to_bytes, Body};
use axum::extract::{Request, State};
use axum::http::Method;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use regex::Regex;
use serde_json::Value;
use std::sync::OnceLock;

/// `DEMO_AUTHOR_EMAIL` (`core/src/demo.ts`).
pub const DEMO_AUTHOR_EMAIL: &str = "equipe-data@eodia.local";

struct Rules {
    schedules: Regex,
    admin: Regex,
    source_post: Regex,
    source_item: Regex,
    workspaces: Regex,
    switch: Regex,
    item: Regex,
}

fn rules() -> &'static Rules {
    static R: OnceLock<Rules> = OnceLock::new();
    R.get_or_init(|| Rules {
        schedules: Regex::new(r"^/api/v1/(subscriptions|alerts)(/|$)").unwrap(),
        admin: Regex::new(r"^/api/v1/(admin|permissions)/").unwrap(),
        source_post: Regex::new(r"^/api/v1/datasources(/test)?$").unwrap(),
        source_item: Regex::new(r"^/api/v1/datasources/[^/]+(/shares)?$").unwrap(),
        workspaces: Regex::new(r"^/api/v1/workspace(s|/members)").unwrap(),
        switch: Regex::new(r"^/api/v1/workspaces/[^/]+/switch$").unwrap(),
        item: Regex::new(r"^/api/v1/(questions|dashboards|folders)/([0-9a-f-]{36})$").unwrap(),
    })
}

/// What the path alone refuses.
pub fn refusal(method: &Method, path: &str) -> Option<&'static str> {
    let r = rules();
    if r.schedules.is_match(path) {
        return Some("Démo publique : les envois automatiques et les alertes ne se programment pas.");
    }
    if r.admin.is_match(path) {
        return Some("Démo publique : les personnes, les groupes et les droits se consultent mais ne se modifient pas.");
    }
    if (*method == Method::POST && r.source_post.is_match(path)) || r.source_item.is_match(path) {
        return Some("Démo publique : les connexions aux bases de données ne se modifient pas.");
    }
    if r.workspaces.is_match(path) && !r.switch.is_match(path) {
        return Some("Démo publique : les espaces et leurs membres se consultent mais ne se modifient pas.");
    }
    None
}

async fn check(st: &Shared, method: &Method, path: &str, body: &[u8]) -> Result<(), AppError> {
    if let Some(m) = refusal(method, path) {
        return Err(AppError::new("FORBIDDEN", m));
    }
    if *method == Method::PATCH && path == "/api/v1/me" {
        let b: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
        if b.get("password").is_some() || b.get("name").is_some() {
            return Err(AppError::new("FORBIDDEN", "Démo publique : le compte de démonstration ne se modifie pas."));
        }
    }
    if let Some(c) = rules().item.captures(path) {
        if matches!(*method, Method::PATCH | Method::PUT | Method::DELETE) {
            let table = match &c[1] {
                "questions" => "question",
                "dashboards" => "dashboard",
                _ => "folder",
            };
            let client = st.db().await?;
            let sql = format!("SELECT 1 FROM {table} x JOIN app_user u ON u.id = x.created_by WHERE x.id = $1 AND u.email = $2");
            if db::one(&client, &sql, &params![&c[2], DEMO_AUTHOR_EMAIL]).await?.is_some() {
                return Err(AppError::new(
                    "FORBIDDEN",
                    "Démo publique : ce contenu de démonstration est protégé. Dupliquez-le pour le modifier à votre guise.",
                ));
            }
        }
    }
    Ok(())
}

/// `demoGuard`: after `identify`, before the routes.
pub async fn demo_guard(State(st): State<Shared>, req: Request, next: Next) -> Response {
    let method = req.method().clone();
    if matches!(method, Method::GET | Method::HEAD | Method::OPTIONS) {
        return next.run(req).await;
    }
    let path = req.uri().path().to_string();
    let (parts, body) = req.into_parts();
    let bytes = to_bytes(body, crate::limits::MAX_BODY).await.unwrap_or_default();
    if let Err(e) = check(&st, &method, &path, &bytes).await {
        return e.into_response();
    }
    next.run(Request::from_parts(parts, Body::from(bytes))).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_as_node() {
        assert!(refusal(&Method::POST, "/api/v1/alerts").is_some());
        assert!(refusal(&Method::DELETE, "/api/v1/admin/users/x").is_some());
        assert!(refusal(&Method::POST, "/api/v1/datasources/test").is_some());
        assert!(refusal(&Method::POST, "/api/v1/datasources/x/sync").is_none());
        assert!(refusal(&Method::PATCH, "/api/v1/datasources/x").is_some());
        assert!(refusal(&Method::POST, "/api/v1/workspaces/x/switch").is_none());
        assert!(refusal(&Method::POST, "/api/v1/workspaces").is_some());
        assert!(refusal(&Method::POST, "/api/v1/questions").is_none());
    }
}
