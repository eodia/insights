//! Jetons de rendu `eor_…` (`delivery/render.ts`) : la page d'impression lit un tableau de bord,
//! comme une personne, cinq minutes, et rien d'autre.

use crate::crypto::{b64url, hmac_sha256, lenient_base64, same};
use axum::http::Method;
use regex::Regex;
use serde_json::{json, Value};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

const PREFIX: &str = "eor_";
const TTL_MS: f64 = 5.0 * 60_000.0;

#[derive(Debug, Clone, PartialEq)]
pub struct RenderGrant {
    pub user_id: String,
    pub workspace_id: String,
    pub dashboard_id: String,
}

fn now_ms() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as f64).unwrap_or(0.0)
}

fn sign(key: &[u8; 32], body: &str) -> String {
    b64url(&hmac_sha256(key, format!("render:{body}").as_bytes()))
}

pub fn is_render_token(token: &str) -> bool {
    token.starts_with(PREFIX)
}

/// `renderToken`.
pub fn render_token(key: &[u8; 32], grant: &RenderGrant) -> String {
    let body = json!({ "u": grant.user_id, "w": grant.workspace_id, "d": grant.dashboard_id, "e": now_ms() + TTL_MS });
    let body = b64url(serde_json::to_string(&body).unwrap_or_default().as_bytes());
    format!("{PREFIX}{body}.{}", sign(key, &body))
}

/// `readRenderToken`: what it grants, nothing when forged or expired.
pub fn read_render_token(key: &[u8; 32], token: &str) -> Option<RenderGrant> {
    let rest = token.strip_prefix(PREFIX)?;
    let mut parts = rest.split('.');
    let body = parts.next().filter(|b| !b.is_empty())?;
    let signature = parts.next().filter(|s| !s.is_empty())?;
    if !same(sign(key, body).as_bytes(), signature.as_bytes()) {
        return None;
    }
    let p: Value = serde_json::from_slice(&lenient_base64(body)).ok()?;
    let e = p.get("e")?.as_f64()?;
    if e < now_ms() {
        return None;
    }
    let text = |k: &str| p.get(k).map(|v| v.as_str().map(String::from).unwrap_or_else(|| v.to_string()));
    Some(RenderGrant { user_id: text("u")?, workspace_id: text("w")?, dashboard_id: text("d")? })
}

/// What a render token may call: its dashboard, its questions, its cards run, `me`.
pub fn allows(grant: &RenderGrant, method: &Method, path: &str) -> bool {
    static QUESTION: OnceLock<Regex> = OnceLock::new();
    let d = &grant.dashboard_id;
    let question = QUESTION.get_or_init(|| Regex::new(r"^/api/v1/questions/[0-9a-f-]{36}$").unwrap());
    (*method == Method::GET && (path == format!("/api/v1/dashboards/{d}") || question.is_match(path) || path == "/api/v1/me"))
        || (*method == Method::POST && path.starts_with(&format!("/api/v1/dashboards/{d}/cards/")) && path.ends_with("/run"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_refuses_forgeries() {
        let key = [9u8; 32];
        let g = RenderGrant { user_id: "U".into(), workspace_id: "W".into(), dashboard_id: "D".into() };
        let t = render_token(&key, &g);
        assert_eq!(read_render_token(&key, &t), Some(g.clone()));
        assert_eq!(read_render_token(&[8u8; 32], &t), None);
        // Signed by Node with the same key, expired long ago (`e: 1`).
        assert_eq!(read_render_token(&key, "eor_eyJ1IjoiVSIsInciOiJXIiwiZCI6IkQiLCJlIjoxfQ.U2R9C-6pkFOM36q7Mjuzw9pjELiko6FwPN5luiBRRms"), None);
        assert!(allows(&g, &Method::GET, "/api/v1/dashboards/D"));
        assert!(allows(&g, &Method::POST, "/api/v1/dashboards/D/cards/c1/run"));
        assert!(!allows(&g, &Method::GET, "/api/v1/dashboards/E"));
        assert!(!allows(&g, &Method::DELETE, "/api/v1/dashboards/D"));
    }
}
