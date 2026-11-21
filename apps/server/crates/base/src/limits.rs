//! La taille des corps de requête : 16 Mo, 80 Mo pour un tour du copilote (ses pièces jointes en
//! base64). Au-delà, `413 { error: { code: 'INVALID_INPUT', … } }` avant tout gestionnaire.

use crate::error::json_response;
use axum::body::{to_bytes, Body};
use axum::extract::Request;
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::Response;
use serde_json::json;

/// The largest body a route reads.
pub const MAX_BODY: usize = 16 * 1024 * 1024;

/// The copilot's turn carries up to five files of 10 MB in base64 (about 67 MB).
pub const MAX_COPILOT_BODY: usize = 80 * 1024 * 1024;

fn body_limit(path: &str) -> usize {
    if path == "/api/v1/copilot" { MAX_COPILOT_BODY } else { MAX_BODY }
}

/// The body read whole, refused past its limit.
pub async fn limit(req: Request, next: Next) -> Response {
    let (parts, body) = req.into_parts();
    match to_bytes(body, body_limit(parts.uri.path())).await {
        Ok(bytes) => next.run(Request::from_parts(parts, Body::from(bytes))).await,
        Err(_) => json_response(
            StatusCode::PAYLOAD_TOO_LARGE,
            &json!({ "error": { "code": "INVALID_INPUT", "message": "Corps de requête trop volumineux." } }),
        ),
    }
}