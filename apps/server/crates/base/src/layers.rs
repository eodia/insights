//! Les couches HTTP communes, dans l'ordre de `apps/api/src/server.ts` :
//! `Content-Security-Policy` (cadre basedb), rendu des erreurs et traduction des messages
//! (`app.onError` + la couche de langue de `/api/*`).

use crate::error::ErrorInfo;
use crate::http::header;
use crate::i18n::{localize, request_locale, Locale};
use crate::state::Shared;
use axum::body::{to_bytes, Body};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue};
use axum::middleware::Next;
use axum::response::Response;
use serde_json::Value;

/// The language of a request: the interface's cookie, else the browser's.
pub fn locale_of(headers: &HeaderMap) -> Locale {
    request_locale(header(headers, "cookie"), header(headers, "accept-language"))
}

/// `onError` and the language layer: an [`ErrorInfo`] response rendered for the request (its
/// message translated, `ref` when logged); any other JSON error under `/api/` translated.
pub async fn finish(State(st): State<Shared>, req: Request, next: Next) -> Response {
    let locale = locale_of(req.headers());
    let method = req.method().to_string();
    let path = req.uri().path().to_string();
    let res = next.run(req).await;
    // The host's own route answers as Node's does, outside the error and language layers.
    if path == crate::actor::HOST_SOURCE_PATH {
        return res;
    }
    if let Some(ErrorInfo(err)) = res.extensions().get::<ErrorInfo>().cloned() {
        let mut out = err.respond(locale, st.cfg.dev, &method, &path);
        for (k, v) in res.headers() {
            if k != "content-type" && k != "content-length" {
                out.headers_mut().append(k.clone(), v.clone());
            }
        }
        return out;
    }
    if locale == Locale::Fr || res.status().as_u16() < 400 || !path.starts_with("/api/") {
        return res;
    }
    if !header(res.headers(), "content-type").is_some_and(|c| c.contains("application/json")) {
        return res;
    }
    let (mut parts, body) = res.into_parts();
    let Ok(bytes) = to_bytes(body, 4 * 1024 * 1024).await else { return Response::from_parts(parts, Body::empty()) };
    let mut value: Value = match serde_json::from_slice(&bytes) {
        Ok(v) => v,
        Err(_) => return Response::from_parts(parts, Body::from(bytes)),
    };
    let Some(message) = value.pointer("/error/message").and_then(Value::as_str).map(String::from) else {
        return Response::from_parts(parts, Body::from(bytes));
    };
    value["error"]["message"] = Value::String(localize(&message, locale));
    parts.headers.remove("content-length");
    Response::from_parts(parts, Body::from(serde_json::to_vec(&value).unwrap_or_default()))
}

/// Shown inside basedb's page (`BASEDB_PUBLIC_URL`): only it — and this origin — may frame us.
pub async fn frame_ancestors(State(st): State<Shared>, req: Request, next: Next) -> Response {
    let mut res = next.run(req).await;
    if let Some(framer) = st.cfg.frame_ancestors() {
        if !res.headers().contains_key("content-security-policy") {
            if let Ok(v) = HeaderValue::from_str(&format!("frame-ancestors 'self' {framer}")) {
                res.headers_mut().insert("content-security-policy", v);
            }
        }
    }
    res
}
