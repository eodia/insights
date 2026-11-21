//! Les erreurs de l'API, à l'identique de l'API Node (`errors.ts`, `app.onError`) :
//! `{ error: { code, message, details?, ref? } }`, le message traduit dans la langue de la requête.
//!
//! Un gestionnaire rend `Result<_, AppError>` : la réponse porte l'erreur en extension
//! ([`ErrorInfo`]), et la couche [`crate::layers::finish`] la rend dans la langue de la
//! requête, avec sa référence (`ref`) quand elle est journalisée — comme `onError`.

use crate::i18n::{localize, Locale};
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use serde_json::{json, Map, Value};

#[derive(Debug, Clone, PartialEq)]
pub struct AppError {
    pub code: &'static str,
    pub message: String,
    pub details: Option<Value>,
}

/// The error a response stands for, for the `finish` layer to render.
#[derive(Debug, Clone)]
pub struct ErrorInfo(pub AppError);

/// `STATUS` of errors.ts.
pub fn status_of(code: &str) -> u16 {
    match code {
        "UNAUTHENTICATED" => 401,
        "FORBIDDEN" | "CSRF" | "DATA_ACCESS_DENIED" => 403,
        "NOT_FOUND" => 404,
        "INVALID_INPUT" | "QUERY_FAILED" | "CONNECTION_FAILED" | "AI_DISABLED" => 400,
        "CONFLICT" | "SETUP_REQUIRED" | "OTHER_WORKSPACE" => 409,
        "RATE_LIMITED" | "AI_QUOTA" => 429,
        "QUERY_TIMEOUT" => 408,
        "QUERY_CANCELLED" => 499,
        "ENGINE_UNAVAILABLE" => 503,
        _ => 500,
    }
}

impl AppError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self { code, message: message.into(), details: None }
    }
    pub fn with_details(mut self, details: Value) -> Self {
        self.details = Some(details);
        self
    }
    pub fn status(&self) -> u16 {
        status_of(self.code)
    }

    /// The body `onError` sends: the message in `locale`, `ref` when the error is logged
    /// (always from 500, and in development every refusal but 401).
    pub fn body(&self, locale: Locale, dev: bool, method: &str, path: &str) -> Value {
        let status = self.status();
        let logged = status >= 500 || (dev && status >= 400 && status != 401);
        let mut body = Map::new();
        body.insert("code".into(), json!(self.code));
        body.insert("message".into(), json!(localize(&self.message, locale)));
        if let Some(d) = &self.details {
            body.insert("details".into(), d.clone());
        }
        if logged {
            let r = new_ref();
            if status >= 500 {
                eprintln!("[{status}] {method} {path} — {} (ref {r}) {}", self.code, self.message);
            } else {
                eprintln!("[{status}] {method} {path} — {}: {} (ref {r})", self.code, self.message);
            }
            body.insert("ref".into(), json!(r));
        }
        json!({ "error": body })
    }

    /// The response, its message in the request's language.
    pub fn respond(&self, locale: Locale, dev: bool, method: &str, path: &str) -> Response {
        json_response(self.status_code(), &self.body(locale, dev, method, path))
    }

    pub fn status_code(&self) -> StatusCode {
        StatusCode::from_u16(self.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR)
    }
}

impl std::fmt::Display for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for AppError {}

/// Rendered in French and unreferenced here; the `finish` layer renders it for the request.
impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let mut body = Map::new();
        body.insert("code".into(), json!(self.code));
        body.insert("message".into(), json!(self.message));
        if let Some(d) = &self.details {
            body.insert("details".into(), d.clone());
        }
        let mut res = json_response(self.status_code(), &json!({ "error": body }));
        res.extensions_mut().insert(ErrorInfo(self));
        res
    }
}

/// An unexpected failure: logged, and « Erreur interne du serveur. » for the caller.
pub fn internal(err: impl std::fmt::Display) -> AppError {
    eprintln!("[500] {err}");
    AppError::new("INTERNAL", "Erreur interne du serveur.")
}

/// `notFound()`.
pub fn not_found(message: Option<&str>) -> AppError {
    AppError::new("NOT_FOUND", message.unwrap_or("Élément introuvable."))
}

/// `forbidden()`.
pub fn forbidden(message: Option<&str>) -> AppError {
    AppError::new("FORBIDDEN", message.unwrap_or("Vous n'avez pas accès à cet élément."))
}

/// `invalid()`.
pub fn invalid(message: impl Into<String>, details: Option<Value>) -> AppError {
    let e = AppError::new("INVALID_INPUT", message);
    match details {
        Some(d) => e.with_details(d),
        None => e,
    }
}

impl From<tokio_postgres::Error> for AppError {
    fn from(e: tokio_postgres::Error) -> Self {
        internal(e)
    }
}

impl From<deadpool_postgres::PoolError> for AppError {
    fn from(e: deadpool_postgres::PoolError) -> Self {
        internal(e)
    }
}

pub fn new_ref() -> String {
    let mut b = [0u8; 4];
    let _ = getrandom::getrandom(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// A JSON body as Hono's `c.json` sends it.
pub fn json_response(status: StatusCode, value: &Value) -> Response {
    let mut res = (status, serde_json::to_string(value).unwrap_or_default()).into_response();
    res.headers_mut().insert("content-type", HeaderValue::from_static("application/json"));
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statuses_as_errors_ts() {
        for (code, status) in [("UNAUTHENTICATED", 401), ("CSRF", 403), ("OTHER_WORKSPACE", 409), ("AI_QUOTA", 429), ("QUERY_CANCELLED", 499), ("CONNECTION_FAILED", 400), ("X", 500)] {
            assert_eq!(status_of(code), status, "{code}");
        }
    }

    #[test]
    fn bodies_as_on_error() {
        let e = invalid("Adresse e-mail invalide.", Some(json!([1])));
        let b = e.body(Locale::Fr, false, "POST", "/x");
        assert_eq!(b, json!({ "error": { "code": "INVALID_INPUT", "message": "Adresse e-mail invalide.", "details": [1] } }));
        let b = AppError::new("INTERNAL", "Erreur interne du serveur.").body(Locale::Fr, false, "GET", "/x");
        assert_eq!(b["error"]["ref"].as_str().map(str::len), Some(8));
        assert!(AppError::new("UNAUTHENTICATED", "x").body(Locale::Fr, true, "GET", "/").get("error").unwrap().get("ref").is_none());
    }
}
