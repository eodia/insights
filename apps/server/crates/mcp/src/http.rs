//! The Streamable HTTP transport of `apps/mcp/src/server.ts`, without sessions: every `POST /mcp`
//! carries its token (`Authorization: Bearer eoi_…`), handed as is to the API. The checks come in
//! Node's order — the server's own (method, token, body), then the SDK's (`Accept`,
//! `Content-Type`, messages, protocol version) — and the answers stream as Server-Sent Events,
//! each response as soon as it is ready, the stream closed once every request has its own.

use std::collections::{HashMap, HashSet};
use std::convert::Infallible;
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode};
use axum::response::Response;
use axum::routing::any;
use axum::Router;
use futures_util::stream::{FuturesUnordered, StreamExt};
use serde_json::{json, Value};
use tokio::sync::mpsc;

use crate::api::{Api, Backend};
use crate::js::{is_js_space, utf16_len};
use crate::protocol::{self, id_key, Step, SUPPORTED, VERSION};
use crate::tools::Ctx;

const MAX_BODY: usize = 4 * 1024 * 1024;
const MAX_BATCH: usize = 100;
const KEEP_ALIVE: Duration = Duration::from_secs(15);

// Tokens travel in a header, never in a cookie: letting any origin call is safe, and lets
// browser-based MCP inspectors reach the server.
const CORS: [(&str, &str); 4] = [
    ("access-control-allow-origin", "*"),
    ("access-control-allow-methods", "POST, GET, DELETE, OPTIONS"),
    ("access-control-allow-headers", "authorization, content-type, accept, mcp-session-id, mcp-protocol-version, last-event-id"),
    ("access-control-expose-headers", "mcp-session-id, mcp-protocol-version"),
];

#[derive(Clone)]
struct Mcp {
    backend: Backend,
    web: String,
}

/// `/mcp` (and `/mcp/`), to merge into the application's router: nothing else is answered here.
pub fn router(backend: Backend) -> Router {
    let st = Mcp { backend, web: crate::web_url() };
    Router::new().route("/mcp", any(handle)).route("/mcp/", any(handle)).with_state(st)
}

/// The standalone server (`eodia-mcp`): `/mcp`, `/health`, and an MCP error everywhere else.
pub fn standalone_router(backend: Backend) -> Router {
    let st = Mcp { backend, web: crate::web_url() };
    Router::new().fallback(handle).with_state(st)
}

async fn handle(State(st): State<Mcp>, req: Request) -> Response {
    let mut res = serve(&st, req).await;
    let h = res.headers_mut();
    for (k, v) in CORS {
        h.insert(k, HeaderValue::from_static(v));
    }
    res
}

fn rpc_error(status: u16, code: i64, message: &str) -> Response {
    let body = json!({ "jsonrpc": "2.0", "error": { "code": code, "message": message }, "id": null });
    Response::builder()
        .status(status)
        .header("content-type", "application/json")
        .body(Body::from(serde_json::to_vec(&body).unwrap_or_default()))
        .unwrap_or_default()
}

/// A header as Node reads it: bytes as Latin-1.
fn latin1(v: &HeaderValue) -> String {
    v.as_bytes().iter().map(|&b| b as char).collect()
}

/// `req.headers.get(name)` of a `Request`: every value, joined by `, `.
fn joined(headers: &HeaderMap, name: &str) -> Option<String> {
    let values: Vec<String> = headers.get_all(name).iter().map(latin1).collect();
    (!values.is_empty()).then(|| values.join(", "))
}

async fn serve(st: &Mcp, req: Request) -> Response {
    let method = req.method().clone();
    if method == Method::OPTIONS {
        return Response::builder().status(StatusCode::NO_CONTENT).body(Body::empty()).unwrap_or_default();
    }
    let path = req.uri().path().to_string();
    if path == "/health" {
        return Response::builder()
            .header("content-type", "application/json")
            .body(Body::from(json!({ "ok": true, "version": VERSION }).to_string()))
            .unwrap_or_default();
    }
    if path != "/mcp" && path != "/mcp/" {
        return rpc_error(404, -32000, "Introuvable : le point MCP est /mcp.");
    }
    if method != Method::POST {
        // Stateless: no session to resume a stream on, nor to close.
        let mut res = rpc_error(405, -32000, "Méthode non autorisée : ce serveur est sans session, utilisez POST.");
        res.headers_mut().insert("allow", HeaderValue::from_static("POST, OPTIONS"));
        return res;
    }
    let auth = req.headers().get("authorization").map(latin1).unwrap_or_default();
    if !auth.starts_with("Bearer ") || utf16_len(&auth) < 12 {
        let mut res = rpc_error(
            401,
            -32001,
            "Jeton manquant : en-tête « Authorization: Bearer eoi_… » attendu (jeton d'intégration avec la surface MCP).",
        );
        res.headers_mut().insert("www-authenticate", HeaderValue::from_static("Bearer realm=\"eodia-insights\""));
        return res;
    }
    let token = auth[7..].trim_matches(is_js_space).to_string();
    let headers = req.headers().clone();
    let raw = match axum::body::to_bytes(req.into_body(), MAX_BODY).await {
        Ok(b) => b,
        Err(_) => return rpc_error(400, -32700, "Corps de requête trop volumineux."),
    };
    let body: Option<Value> = if raw.is_empty() {
        None
    } else {
        match serde_json::from_str::<Value>(&String::from_utf8_lossy(&raw)) {
            Ok(v) => Some(eodia_base::jsnum::js_json(v)),
            Err(_) => return rpc_error(400, -32700, "JSON invalide."),
        }
    };
    let ctx = Ctx { api: Api::new(st.backend.clone(), &token), web: st.web.clone() };
    transport(ctx, &headers, body)
}

/// `WebStandardStreamableHTTPServerTransport.handlePostRequest`, stateless.
fn transport(ctx: Ctx, headers: &HeaderMap, body: Option<Value>) -> Response {
    let accept = joined(headers, "accept").unwrap_or_default();
    if !accept.contains("application/json") || !accept.contains("text/event-stream") {
        return rpc_error(406, -32000, "Not Acceptable: Client must accept both application/json and text/event-stream");
    }
    let content_type = headers.get("content-type").map(latin1);
    if !content_type.as_deref().is_some_and(is_json_content_type) {
        return rpc_error(415, -32000, "Unsupported Media Type: Content-Type must be application/json");
    }
    let Some(body) = body else {
        return rpc_error(400, -32700, "Parse error: Invalid JSON");
    };
    if body.as_array().is_some_and(|a| a.len() > MAX_BATCH) {
        return rpc_error(400, -32600, &format!("Invalid Request: Batch must not exceed {MAX_BATCH} messages"));
    }
    let messages = match body {
        Value::Array(a) => a,
        one => vec![one],
    };
    if !messages.iter().all(protocol::is_message) {
        return rpc_error(400, -32700, "Parse error: Invalid JSON-RPC message");
    }
    let initializing = messages.iter().any(protocol::is_initialize);
    if initializing && messages.len() > 1 {
        return rpc_error(400, -32600, "Invalid Request: Only one initialization request is allowed");
    }
    if !initializing {
        if let Some(version) = joined(headers, "mcp-protocol-version") {
            if !SUPPORTED.contains(&version.as_str()) {
                return rpc_error(
                    400,
                    -32000,
                    &format!("Bad Request: Unsupported protocol version: {version} (supported versions: {})", SUPPORTED.join(", ")),
                );
            }
        }
    }
    if !messages.iter().any(protocol::is_request) {
        // Notifications and responses alone: nothing to answer.
        return Response::builder().status(StatusCode::ACCEPTED).body(Body::empty()).unwrap_or_default();
    }
    let (tx, rx) = mpsc::unbounded_channel::<Bytes>();
    tokio::spawn(answer(ctx, messages, tx));
    let stream = futures_util::stream::unfold(rx, |mut rx| async move { rx.recv().await.map(|b| (Ok::<_, Infallible>(b), rx)) });
    Response::builder()
        .status(StatusCode::OK)
        .header("content-type", "text/event-stream")
        .header("cache-control", "no-cache, no-transform")
        .header("connection", "keep-alive")
        .header("x-accel-buffering", "no")
        .body(Body::from_stream(stream))
        .unwrap_or_default()
}

/// A tool call still to run.
pub(crate) type Pending = std::pin::Pin<Box<dyn std::future::Future<Output = Value> + Send>>;

/// A `tools/call` polled once: its answer if it needs nothing more (no API call), else the
/// future, to run in its own task.
pub(crate) fn try_now(
    ctx: &Ctx,
    id: Value,
    name: String,
    arguments: Option<Value>,
) -> Result<(u8, Value), Pending> {
    let level = crate::tools::early_level(&name, arguments.as_ref());
    let ctx = ctx.clone();
    let mut fut: Pending =
        Box::pin(async move { protocol::call(&ctx, &id, &name, arguments.as_ref()).await });
    let mut cx = std::task::Context::from_waker(futures_util::task::noop_waker_ref());
    match fut.as_mut().poll(&mut cx) {
        std::task::Poll::Ready(response) => Ok((level, response)),
        std::task::Poll::Pending => Err(fut),
    }
}

/// The messages of one POST, answered on its stream.
///
/// The order is Node's: during the dispatch, `Method not found` at once; then the handlers'
/// answers that need no I/O, by the number of microtask rounds each takes (its level), in the
/// batch's order within a level; then the tool calls, as each completes. `notifications/cancelled`
/// drops the answer of the request before it with that id.
async fn answer(ctx: Ctx, messages: Vec<Value>, tx: mpsc::UnboundedSender<Bytes>) {
    let mut ready: Vec<(u8, usize, Value)> = Vec::new();
    let mut calls = Vec::new();
    // `_requestHandlerAbortControllers`: the last request of each id, until it is cancelled.
    let mut latest: HashMap<String, usize> = HashMap::new();
    let mut cancelled: HashSet<usize> = HashSet::new();
    let mut expected: HashSet<String> = HashSet::new();
    for (i, msg) in messages.iter().enumerate() {
        if protocol::is_request(msg) {
            expected.insert(id_key(&msg["id"]));
        }
        match protocol::step(msg) {
            Step::Immediate(response) => ready.push((0, i, response)),
            Step::Reply { id, response, level } => {
                latest.insert(id_key(&id), i);
                ready.push((level, i, response));
            }
            Step::Call { id, name, arguments } => {
                latest.insert(id_key(&id), i);
                match try_now(&ctx, id, name, arguments) {
                    Ok((level, response)) => ready.push((level, i, response)),
                    Err(fut) => calls.push((i, fut)),
                }
            }
            Step::Cancel(id) => {
                if let Some(i) = latest.get(&id_key(&id)) {
                    cancelled.insert(*i);
                }
            }
            Step::Ignore => {}
        }
    }
    let mut out = Stream { tx, expected, answered: HashSet::new(), closed: false };
    ready.sort_by_key(|(level, i, _)| (*level, *i));
    for (_, i, response) in ready {
        if !cancelled.contains(&i) {
            out.send(&response);
        }
    }
    // Each tool runs in its own task: it goes to its end even if the client has left.
    let mut running: FuturesUnordered<_> = calls
        .into_iter()
        .map(|(i, fut)| {
            let task = tokio::spawn(fut);
            async move { (i, task.await) }
        })
        .collect();
    let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + KEEP_ALIVE, KEEP_ALIVE);
    while !out.closed {
        tokio::select! {
            next = running.next(), if !running.is_empty() => {
                if let Some((i, Ok(response))) = next {
                    if !cancelled.contains(&i) {
                        out.send(&response);
                    }
                }
            }
            _ = tick.tick() => {
                if out.tx.send(Bytes::from_static(b": keepalive\n\n")).is_err() {
                    return;
                }
            }
        }
    }
}

/// One POST's event stream, closed once every request id has its response.
struct Stream {
    tx: mpsc::UnboundedSender<Bytes>,
    expected: HashSet<String>,
    answered: HashSet<String>,
    closed: bool,
}

impl Stream {
    fn send(&mut self, response: &Value) {
        if self.closed {
            // `No connection established for request ID`: a duplicate id's second answer is lost.
            return;
        }
        let data = serde_json::to_string(response).unwrap_or_default();
        let _ = self.tx.send(Bytes::from(format!("event: message\ndata: {data}\n\n")));
        self.answered.insert(id_key(&response["id"]));
        if self.expected.iter().all(|id| self.answered.contains(id)) {
            self.closed = true;
        }
    }
}

/// `isJsonContentType`: the media type (`type/subtype`, parameters aside) is `application/json`.
pub fn is_json_content_type(header: &str) -> bool {
    if header == "application/json" {
        return true;
    }
    let essence = header.split(';').next().unwrap_or_default().trim_matches(is_js_space).to_lowercase();
    if essence != "application/json" {
        return false;
    }
    // `content-type`'s parser accepts it, or the tail after the media type holds no comma.
    strict_parameters(header) || !header.chars().skip(essence.chars().count()).any(|c| c == ',')
}

/// The parameters' grammar of the `content-type` package (RFC 9110).
fn strict_parameters(header: &str) -> bool {
    use std::sync::OnceLock;
    static PARAM: OnceLock<regex::Regex> = OnceLock::new();
    let re = PARAM.get_or_init(|| {
        regex::Regex::new(
            r#"^; *[!#$%&'*+.^_`|~0-9A-Za-z-]+ *= *("(?:[\x0b\x20\x21\x23-\x5b\x5d-\x7e\x{80}-\x{ff}]|\\[\x0b\x20-\x{ff}])*"|[!#$%&'*+.^_`|~0-9A-Za-z-]+) *"#,
        )
        .expect("regex")
    });
    let Some(mut rest) = header.find(';').map(|i| &header[i..]) else { return true };
    while !rest.is_empty() {
        match re.find(rest) {
            Some(m) if m.end() > 0 => rest = &rest[m.end()..],
            _ => return false,
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_content_types() {
        assert!(is_json_content_type("application/json"));
        assert!(is_json_content_type("Application/JSON; charset=utf-8"));
        assert!(is_json_content_type("application/json;"));
        assert!(is_json_content_type("application/json; a=\"x,y\""));
        assert!(!is_json_content_type("application/json;a=b,c"));
        assert!(!is_json_content_type("text/plain; a=application/json"));
        assert!(!is_json_content_type("text/plain"));
    }
}
