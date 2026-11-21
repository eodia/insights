//! L'assemblage du serveur, tel `apps/api/src/server.ts` : en-tête CSP, point de décision OPA de
//! Trino, santé, document OpenAPI, puis les routes `/api/*` des domaines derrière les couches
//! `limit` (taille du corps) → `finish` (langue des erreurs) → `identify` → `demo_guard`.
//!
//! Le reste répond comme Hono chez Node : une route inconnue de `/api/*` passe par les mêmes
//! couches (jeton refusé, CSRF…) puis rend `404 Not Found` en texte ; une méthode qu'un chemin
//! statique ne sert pas retente la route paramétrée voisine (`GET /datasources/test` →
//! `/datasources/{id}`), comme le routeur de Hono qui essaie toutes les routes.

use crate::error::{internal, json_response};
use crate::i18n::{localize, Locale};
use crate::limits::{self, MAX_BODY, MAX_COPILOT_BODY};
use crate::state::Shared;
use crate::{actor, demo_guard, layers, opa, trino};
use axum::body::{to_bytes, Body};
use axum::extract::{Path, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode, Uri};
use axum::middleware::{from_fn, from_fn_with_state, Next};
use axum::response::Response;
use axum::routing::{get, post};
use axum::Router;
use serde_json::{json, Value};
use std::sync::LazyLock;
use tower::ServiceExt;

/// `POST /internal/opa/:secret/:kind`: Trino asks, for every statement, what a person may do.
pub async fn opa_endpoint(State(st): State<Shared>, Path((secret, kind)): Path<(String, String)>, req: Request) -> Response {
    if secret != st.cfg.opa_secret {
        return json_response(StatusCode::FORBIDDEN, &json!({ "error": "forbidden" }));
    }
    let (parts, body) = req.into_parts();
    let bytes = to_bytes(body, MAX_BODY).await.unwrap_or_default();
    let snap = match st.snapshot().await {
        Ok(s) => s,
        Err(e) => return e.respond(Locale::Fr, st.cfg.dev, "POST", parts.uri.path()),
    };
    // A question about the host's source, for a person: their rights there first (from memory,
    // mostly). Any other source never waits for the host.
    if let Some(rights) = &st.delegated {
        if let Some(person) = opa::delegated_person_of(&snap, &bytes) {
            rights.get(&person).await;
        }
    }
    json_response(StatusCode::OK, &opa::answer(&snap, &st.cfg.trino_service_user, &kind, &bytes))
}

/// `GET /api/health`.
pub async fn health(State(st): State<Shared>) -> Response {
    json_response(StatusCode::OK, &json!({ "ok": true, "trino": trino::info_up(&st).await }))
}

/// Node's OpenAPI document, in French (`tools/gen-openapi.mjs`).
static OPENAPI: LazyLock<Value> = LazyLock::new(|| serde_json::from_str(include_str!("../assets/openapi.json")).expect("openapi.json"));

/// The summaries and descriptions of the document, in another language.
fn translate(node: &mut Value, locale: Locale) {
    match node {
        Value::Array(items) => items.iter_mut().for_each(|v| translate(v, locale)),
        Value::Object(map) => {
            for (k, v) in map.iter_mut() {
                match v {
                    Value::String(s) if k == "summary" || k == "description" => *s = localize(s, locale),
                    _ => translate(v, locale),
                }
            }
        }
        _ => {}
    }
}

/// `GET /api/v1/openapi.json`: the document, served at this instance's public address and read in
/// the caller's language.
async fn openapi(State(st): State<Shared>, headers: HeaderMap) -> Response {
    let mut doc = OPENAPI.clone();
    doc["servers"] = json!([{ "url": st.cfg.public_url }]);
    let locale = layers::locale_of(&headers);
    if locale != Locale::Fr {
        translate(&mut doc, locale);
    }
    json_response(StatusCode::OK, &doc)
}

/// Hono's answer when no route matches.
fn not_found() -> Response {
    let mut res = Response::new(Body::from("404 Not Found"));
    *res.status_mut() = StatusCode::NOT_FOUND;
    res.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("text/plain; charset=UTF-8"));
    res
}

/// A path under `/api/*`, where Node's middlewares run even for an unknown route.
fn under_api(path: &str) -> bool {
    path == "/api" || path.starts_with("/api/")
}

/// The unknown routes of `/api/*`: through identity, demo guard and language, then 404.
fn unknown_api(st: &Shared) -> Router {
    let mut r = Router::new().fallback(|| async { not_found() });
    if st.cfg.demo_public {
        r = r.layer(from_fn_with_state(st.clone(), demo_guard::demo_guard));
    }
    r.layer(from_fn_with_state(st.clone(), actor::identify)).layer(from_fn_with_state(st.clone(), layers::finish)).with_state(st.clone())
}

async fn unknown(api: Router, req: Request) -> Response {
    if !under_api(req.uri().path()) {
        return not_found();
    }
    api.oneshot(req).await.unwrap_or_else(|e| match e {})
}

/// The mark of a request no route matched, in [`redispatch`]'s attempts.
#[derive(Clone, Copy)]
struct Unmatched;

fn unmatched() -> Response {
    let mut res = Response::new(Body::empty());
    res.extensions_mut().insert(Unmatched);
    res
}

/// The path a re-dispatched request came with, given back to it once routed.
#[derive(Clone)]
struct Redispatched(Uri);

async fn restore_uri(mut req: Request, next: Next) -> Response {
    if let Some(Redispatched(uri)) = req.extensions_mut().remove::<Redispatched>() {
        *req.uri_mut() = uri;
    }
    next.run(req).await
}

/// A path that matches a static route of another method: Hono would try the parameterized route
/// beside it. A segment's first character, percent-encoded, no longer matches the static one but
/// still reads the same to a `{param}`; the segments are tried from the last one.
async fn redispatch(routes: Router, api: Router, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let Ok(bytes) = to_bytes(body, MAX_COPILOT_BODY).await else {
        return json_response(StatusCode::PAYLOAD_TOO_LARGE, &json!({ "error": { "code": "INVALID_INPUT", "message": "Corps de requête trop volumineux." } }));
    };
    let rebuild = |uri: Uri| {
        let mut req = Request::new(Body::from(bytes.clone()));
        *req.method_mut() = parts.method.clone();
        *req.uri_mut() = uri;
        *req.version_mut() = parts.version;
        *req.headers_mut() = parts.headers.clone();
        *req.extensions_mut() = parts.extensions.clone();
        req
    };
    let path = parts.uri.path();
    let query = parts.uri.query().map(|q| format!("?{q}")).unwrap_or_default();
    let segments: Vec<&str> = path.split('/').collect();
    for i in (1..segments.len()).rev() {
        let Some(first) = segments[i].bytes().next().filter(u8::is_ascii_alphanumeric) else { continue };
        let mut tried: Vec<String> = segments.iter().map(|s| s.to_string()).collect();
        tried[i] = format!("%{first:02X}{}", &segments[i][1..]);
        let Ok(uri) = format!("{}{query}", tried.join("/")).parse::<Uri>() else { continue };
        let mut req = rebuild(uri);
        req.extensions_mut().insert(Redispatched(parts.uri.clone()));
        let res = routes.clone().oneshot(req).await.unwrap_or_else(|e| match e {});
        if res.extensions().get::<Unmatched>().is_none() {
            return res;
        }
    }
    unknown(api, rebuild(parts.uri.clone())).await
}

/// The whole application: `api` holds the domains' `/api/*` routes.
pub fn build(st: Shared, api: Router<Shared>) -> Router {
    let mut api = api.route("/api/v1/openapi.json", get(openapi));
    if st.cfg.demo_public {
        api = api.route_layer(from_fn_with_state(st.clone(), demo_guard::demo_guard));
    }
    api = api
        .route_layer(from_fn_with_state(st.clone(), actor::identify))
        .route_layer(from_fn_with_state(st.clone(), layers::finish))
        .route_layer(from_fn(limits::limit))
        .route_layer(from_fn(restore_uri));
    let routes = Router::new().route("/internal/opa/{secret}/{kind}", post(opa_endpoint)).route("/api/health", get(health)).merge(api);
    let unknown_api = unknown_api(&st);
    let attempts = routes.clone().fallback(|| async { unmatched() }).method_not_allowed_fallback(|| async { unmatched() }).with_state(st.clone());
    let api = unknown_api.clone();
    let routes = routes.fallback(move |req: Request| unknown(api.clone(), req)).method_not_allowed_fallback(move |req: Request| redispatch(attempts.clone(), unknown_api.clone(), req));
    routes.layer(from_fn_with_state(st.clone(), layers::frame_ancestors)).with_state(st)
}

/// The permission snapshot loaded in the background, once the server listens.
pub fn warm(st: &Shared) {
    let st = st.clone();
    tokio::spawn(async move {
        match st.snapshot().await {
            Ok(s) => println!("Instantané des droits chargé ({} sources).", s.datasources.len()),
            Err(e) => eprintln!("Instantané des droits indisponible pour l'instant : {}", internal(e)),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config;
    use crate::state::AppState;
    use axum::http::Method;

    fn app() -> Router {
        let st = AppState::new(config::load_from(|_| None, None)).unwrap();
        let routes = Router::new()
            .route("/api/v1/things/import", post(|| async { "import" }))
            .route("/api/v1/things/{id}", get(|Path(id): Path<String>| async move { format!("get {id}") }));
        build(st, routes)
    }

    async fn call(app: &Router, method: Method, path: &str) -> (StatusCode, String, String) {
        let req = Request::builder().method(method).uri(path).body(Body::empty()).unwrap();
        let res = app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let kind = res.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
        let body = to_bytes(res.into_body(), usize::MAX).await.unwrap();
        (status, kind, String::from_utf8_lossy(&body).into_owned())
    }

    #[tokio::test]
    async fn unknown_routes_answer_like_hono() {
        let app = app();
        for (method, path) in [(Method::GET, "/nothing"), (Method::GET, "/api/v1/nothing"), (Method::POST, "/api/nothing/at/all"), (Method::DELETE, "/api/v1/things/1")] {
            let (status, kind, body) = call(&app, method, path).await;
            assert_eq!((status, kind.as_str(), body.as_str()), (StatusCode::NOT_FOUND, "text/plain; charset=UTF-8", "404 Not Found"), "{path}");
        }
    }

    #[tokio::test]
    async fn a_static_path_of_another_method_falls_to_the_parameter() {
        let app = app();
        assert_eq!(call(&app, Method::GET, "/api/v1/things/import").await.2, "get import");
        assert_eq!(call(&app, Method::POST, "/api/v1/things/import").await.2, "import");
        assert_eq!(call(&app, Method::GET, "/api/v1/things/abc").await.2, "get abc");
    }

    #[tokio::test]
    async fn openapi_is_served_at_the_public_address() {
        let app = app();
        let (status, _, body) = call(&app, Method::GET, "/api/v1/openapi.json").await;
        assert_eq!(status, StatusCode::OK);
        let doc: Value = serde_json::from_str(&body).unwrap();
        let st = AppState::new(config::load_from(|_| None, None)).unwrap();
        assert_eq!(doc["servers"], json!([{ "url": st.cfg.public_url }]));
        assert!(doc["paths"].as_object().is_some_and(|p| p.len() > 100));
    }
}
