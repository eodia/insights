//! Petits outils partagés par les routes du domaine : lecture du corps avant l'identité (comme
//! `@hono/zod-openapi`), chaîne de requête façon Hono, redirections, « changé ».

use axum::extract::Request;
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri};
use axum::response::Response;
use eodia_base::http::{client_ip, header};
use eodia_base::{Actor, ApiResult, AppError, MaybeActor, Shared, ValidJson};
use eodia_contracts::zod::Schema;
use serde_json::{Map, Value};

/// The body validated, then the caller — as Node validates before it asks who calls.
pub(crate) async fn body_and_actor(actor: MaybeActor, req: Request, schema: &Schema) -> Result<(Value, Actor), Box<ApiResult>> {
    let body = match ValidJson::read(req, schema).await {
        Ok(v) => v,
        Err(refusal) => return Err(Box::new(Ok(refusal))),
    };
    match actor.required() {
        Ok(a) => Ok((body, a)),
        Err(e) => Err(Box::new(Err(e))),
    }
}

/// `read!(actor, req, SCHEMA)`: `(body, actor)`, or the refusal returned.
macro_rules! read {
    ($actor:expr, $req:expr, $schema:expr) => {
        match $crate::util::body_and_actor($actor, $req, &$schema).await {
            Ok(x) => x,
            Err(r) => return *r,
        }
    };
}
pub(crate) use read;

/// `body!(req, SCHEMA)`: the validated body of a public route, or the refusal returned.
macro_rules! body {
    ($req:expr, $schema:expr) => {
        match eodia_base::ValidJson::read($req, &$schema).await {
            Ok(x) => x,
            Err(r) => return Ok(r),
        }
    };
}
pub(crate) use body;

/// The query string as Hono reads it: every value a string, the first one when repeated.
pub(crate) fn query_map(uri: &Uri) -> Map<String, Value> {
    let mut map = Map::new();
    for pair in uri.query().unwrap_or("").split('&').filter(|s| !s.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let dec = |s: &str| eodia_base::http::percent_decode(&s.replace('+', " ")).unwrap_or_else(|| s.to_string());
        map.entry(dec(k)).or_insert_with(|| Value::String(dec(v)));
    }
    map
}

/// `c.req.query(name)`.
pub(crate) fn query(uri: &Uri, name: &str) -> Option<String> {
    query_map(uri).remove(name).and_then(|v| v.as_str().map(String::from))
}

/// A string field of a validated body.
pub(crate) fn s<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str)
}

/// The strings of an array field (`groups`, `users`…).
pub(crate) fn strings(v: &Value) -> Vec<String> {
    v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default()
}

/// `meta(c)`: the caller's address and browser, kept with a session.
pub(crate) fn meta(headers: &HeaderMap) -> (Option<String>, Option<String>) {
    (client_ip(headers), header(headers, "user-agent").map(String::from))
}

/// `c.redirect(url)`: a 302, no body.
pub(crate) fn redirect(url: &str) -> Response {
    let mut res = Response::new(axum::body::Body::empty());
    *res.status_mut() = StatusCode::FOUND;
    if let Ok(v) = HeaderValue::from_str(url) {
        res.headers_mut().insert("location", v);
    }
    res
}

/// `inApp(c, path)`: a page of the interface, under the path it is served from.
pub(crate) fn in_app(st: &Shared, path: &str) -> String {
    let base = st.cfg.base_path.as_str();
    if base.is_empty() || path == base || path.starts_with(&format!("{base}/")) || path.starts_with(&format!("{base}?")) {
        return path.to_string();
    }
    format!("{base}{path}")
}

/// `changed(core)` of `permissions.ts`: the snapshot reloaded and the results cache emptied —
/// a result read under the old rights must not be served under the new ones.
pub(crate) async fn changed(st: &Shared) -> Result<(), AppError> {
    st.changed();
    eodia_base::cache::cache_clear(st).await?;
    Ok(())
}

/// The id of a row returned by an `INSERT … RETURNING id`.
pub(crate) fn id_of(row: Option<eodia_base::db::Row>) -> Value {
    row.and_then(|r| r.get("id").cloned()).unwrap_or(Value::Null)
}
