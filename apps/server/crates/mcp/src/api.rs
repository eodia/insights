//! `apps/mcp/src/api.ts` : l'API d'eodia insights sous le jeton de l'appelant. Le serveur MCP ne
//! lit jamais les données lui-même : chaque outil passe par l'API, donc par Trino et ses droits.
//!
//! Deux chemins, mêmes requêtes (`/api…`, `authorization: Bearer`, `x-eodia-surface: mcp`) :
//! - en mémoire, dans `eodia-server` : la requête est servie par le routeur de l'application,
//!   sans passer par le réseau — mêmes couches (jeton, surface, espace, erreurs) que par HTTP ;
//! - par HTTP (binaire `eodia-mcp`, stdio) : vers `API_URL` / `EODIA_URL`.

use axum::body::Body;
use axum::http::{Method, Request};
use axum::Router;
use eodia_base::jsnum::js_json;
use http_body_util::BodyExt;
use serde_json::Value;
use tower::ServiceExt;

/// `ApiCallError`: an answer other than 2xx, or no answer.
#[derive(Debug, Clone)]
pub struct ApiError {
    pub status: u16,
    pub code: String,
    pub message: String,
}

/// Where the API is.
#[derive(Clone)]
pub enum Backend {
    /// The application's own router (`eodia-server`).
    InMemory(Router),
    /// Another server, by HTTP.
    Http { base: String, client: reqwest::Client },
}

impl Backend {
    pub fn http(base: &str) -> Self {
        let client = reqwest::Client::builder().no_proxy().build().unwrap_or_default();
        Backend::Http { base: base.trim_end_matches('/').to_string(), client }
    }
}

/// `EodiaApi`: the backend, under one person's token.
#[derive(Clone)]
pub struct Api {
    backend: Backend,
    token: String,
}

impl Api {
    pub fn new(backend: Backend, token: &str) -> Self {
        Self { backend, token: token.to_string() }
    }

    pub async fn get(&self, path: &str) -> Result<Value, ApiError> {
        self.request(Method::GET, path, None).await
    }

    pub async fn post(&self, path: &str, body: &Value) -> Result<Value, ApiError> {
        self.request(Method::POST, path, Some(body)).await
    }

    async fn request(&self, method: Method, path: &str, body: Option<&Value>) -> Result<Value, ApiError> {
        let payload = body.map(|b| serde_json::to_vec(b).unwrap_or_default());
        let (status, bytes) = match &self.backend {
            Backend::InMemory(router) => {
                // A network call never answers at once in Node: neither does this one (see
                // `tools::early_level`).
                tokio::task::yield_now().await;
                let mut req = Request::builder()
                    .method(method)
                    .uri(format!("/api{path}"))
                    .header("host", "localhost")
                    .header("user-agent", "eodia-mcp")
                    .header("authorization", format!("Bearer {}", self.token))
                    // Tells the API this call comes through MCP: a token issued for MCP alone is accepted.
                    .header("x-eodia-surface", "mcp");
                if payload.is_some() {
                    req = req.header("content-type", "application/json");
                }
                let req = req.body(Body::from(payload.unwrap_or_default())).map_err(|e| unreachable("mémoire", &e.to_string()))?;
                let res = router.clone().oneshot(req).await.unwrap_or_else(|e| match e {});
                let status = res.status().as_u16();
                let bytes = res.into_body().collect().await.map(|b| b.to_bytes()).unwrap_or_default();
                (status, bytes)
            }
            Backend::Http { base, client } => {
                let mut req = client
                    .request(method, format!("{base}/api{path}"))
                    .header("authorization", format!("Bearer {}", self.token))
                    .header("x-eodia-surface", "mcp");
                if let Some(p) = payload {
                    req = req.header("content-type", "application/json").body(p);
                }
                // undici says only `fetch failed`, whatever the cause.
                let res = req.send().await.map_err(|_| unreachable(base, "fetch failed"))?;
                let status = res.status().as_u16();
                let bytes = res.bytes().await.map_err(|_| unreachable(base, "fetch failed"))?;
                (status, bytes)
            }
        };
        if !(200..300).contains(&status) {
            let payload: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
            let error = &payload["error"];
            return Err(ApiError {
                status,
                code: error["code"].as_str().map(String::from).unwrap_or_else(|| "HTTP".into()),
                message: error["message"].as_str().map(String::from).unwrap_or_else(|| format!("Erreur HTTP {status}")),
            });
        }
        serde_json::from_slice::<Value>(&bytes).map(js_json).map_err(|e| ApiError {
            status: 0,
            code: String::new(),
            message: format!("Unexpected token in JSON: {e}"),
        })
    }
}

fn unreachable(base: &str, detail: &str) -> ApiError {
    ApiError { status: 502, code: "UNREACHABLE".into(), message: format!("API eodia insights injoignable ({base}) : {detail}") }
}

/// Whether an `ApiError` came from an unreadable body (Node: a `SyntaxError`, not an `ApiCallError`).
pub fn is_syntax(e: &ApiError) -> bool {
    e.status == 0
}
