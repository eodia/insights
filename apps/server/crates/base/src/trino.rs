//! Le protocole client HTTP de Trino (`POST /v1/statement`, puis `nextUri` jusqu'au bout), comme
//! `packages/engine/src/trino.ts` : chaque requête porte l'identité de la personne
//! (`X-Trino-User`), Trino demande à l'OPA ce qu'elle peut lire.

use crate::state::AppState;
use axum::body::Body;
use axum::http::{Method, Request};
use base64::Engine;
use http_body_util::BodyExt;
use serde_json::Value;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

pub struct TrinoResult {
    /// `(name, type)`.
    pub columns: Vec<(String, String)>,
    pub data: Vec<Vec<Value>>,
    pub truncated: bool,
}

#[derive(Debug)]
pub enum TrinoError {
    /// Trino refused the statement (HTTP 200 with an `error`).
    Query { message: String, location: Option<(i64, i64)> },
    Cancelled,
    Timeout(u64),
    /// Transport, HTTP status or unexpected payload: the message `trino.ts` would give.
    Connection(String),
}

const CANCEL_TIMEOUT: Duration = Duration::from_secs(2);

async fn send(st: &AppState, method: Method, uri: &str, user: &str, body: Option<String>) -> Result<(u16, Vec<u8>), String> {
    send_with(st, method, uri, user, body, &[]).await
}

async fn send_with(st: &AppState, method: Method, uri: &str, user: &str, body: Option<String>, extra: &[(&'static str, String)]) -> Result<(u16, Vec<u8>), String> {
    let mut req = Request::builder()
        .method(method)
        .uri(uri)
        .header("x-trino-user", user)
        .header("x-trino-source", "eodia-insights")
        .header("user-agent", "eodia-server");
    for (name, value) in extra {
        req = req.header(*name, value.as_str());
    }
    if let Some(password) = &st.cfg.trino_password {
        let basic = base64::engine::general_purpose::STANDARD.encode(format!("{}:{password}", st.cfg.trino_service_user));
        req = req.header("authorization", format!("Basic {basic}"));
    }
    let req = req
        .body(body.map(Body::from).unwrap_or_else(Body::empty))
        .map_err(|e| e.to_string())?;
    let res = st.http.request(req).await.map_err(|e| connection_message(&st.cfg.trino_url, &e))?;
    let status = res.status().as_u16();
    let bytes = res.into_body().collect().await.map_err(|e| e.to_string())?.to_bytes();
    Ok((status, bytes.to_vec()))
}

fn connection_message(server: &str, err: &hyper_util::client::legacy::Error) -> String {
    let text = format!("{err:?}");
    if err.is_connect() && (text.contains("ConnectionRefused") || text.contains("10061") || text.contains("refused")) {
        format!("Connexion refusée par {server}. Vérifiez que le coordinateur Trino est démarré et que le port est correct.")
    } else if text.contains("dns error") {
        format!("Hôte introuvable ({server}). Vérifiez le nom d'hôte.")
    } else if text.contains("TimedOut") {
        format!("Délai dépassé en contactant {server}.")
    } else {
        format!("Impossible de joindre le coordinateur Trino ({server}) : {err}")
    }
}

fn status_message(server: &str, status: u16) -> String {
    match status {
        401 => format!("Authentification refusée par le coordinateur Trino ({server}). Vérifiez l'utilisateur et le mot de passe."),
        403 => format!("Accès refusé par le coordinateur Trino ({server})."),
        s => format!("Le serveur {server} a répondu HTTP {s}. Vérifiez l'URL et le port du coordinateur Trino."),
    }
}

/// Best-effort server-side cancellation, bounded so it never hangs.
pub async fn cancel_query(st: &AppState, query_id: &str) {
    let uri = format!("{}/v1/query/{query_id}", st.cfg.trino_url);
    let _ = tokio::time::timeout(CANCEL_TIMEOUT, send(st, Method::DELETE, &uri, &st.cfg.trino_service_user, None)).await;
}

/// Cancels the statement on Trino when the request that runs it is dropped — the browser gone.
struct DropGuard {
    st: Arc<AppState>,
    query_id: Option<String>,
    armed: bool,
}

impl Drop for DropGuard {
    fn drop(&mut self) {
        if let (true, Some(id)) = (self.armed, self.query_id.take()) {
            let st = self.st.clone();
            if let Ok(rt) = tokio::runtime::Handle::try_current() {
                rt.spawn(async move { cancel_query(&st, &id).await });
            }
        }
    }
}

fn query_error(err: &Value) -> TrinoError {
    let message = err.get("message").and_then(Value::as_str).unwrap_or("Erreur Trino inconnue.").to_string();
    let loc = err.get("errorLocation");
    let line = loc.and_then(|l| l.get("lineNumber")).and_then(Value::as_i64).filter(|n| *n != 0);
    let location = line.map(|l| (l, loc.and_then(|x| x.get("columnNumber")).and_then(Value::as_i64).unwrap_or(1)));
    TrinoError::Query { message, location }
}

/// One statement for [`run_statement`]: what `RunOptions` + `TrinoTarget` say in `trino.ts`.
pub struct Statement<'a> {
    pub sql: &'a str,
    /// `X-Trino-User`: the identity OPA decides for (`principal`), never someone else's.
    pub user: &'a str,
    pub max_rows: usize,
    /// 0: no deadline.
    pub timeout_ms: u64,
    pub catalog: Option<&'a str>,
    pub schema: Option<&'a str>,
    /// `X-Trino-Extra-Credential`; `None` asks the basedb hook, as `engine.credentialsFor`.
    pub extra_credential: Option<Vec<(String, String)>>,
    pub cancel: CancellationToken,
    /// Receives the Trino query id as soon as it is known, for cancellation.
    pub query_id: Option<Arc<Mutex<Option<String>>>>,
}

impl<'a> Statement<'a> {
    pub fn new(sql: &'a str, user: &'a str) -> Self {
        Self { sql, user, max_rows: usize::MAX, timeout_ms: 0, catalog: None, schema: None, extra_credential: None, cancel: CancellationToken::new(), query_id: None }
    }
}

/// Runs one statement as `user` and drains its result, at most `max_rows` rows.
pub async fn run(
    st: Arc<AppState>,
    sql: &str,
    user: &str,
    max_rows: usize,
    timeout_ms: u64,
    cancel: CancellationToken,
    query_id_slot: Option<Arc<Mutex<Option<String>>>>,
) -> Result<TrinoResult, TrinoError> {
    let mut s = Statement::new(sql, user);
    s.max_rows = max_rows;
    s.timeout_ms = timeout_ms;
    s.cancel = cancel;
    s.query_id = query_id_slot;
    run_statement(st, s).await
}

/// A statement of the service itself (catalogs, introspection): `trinoServiceUser`, 120 s.
pub async fn service(st: Arc<AppState>, sql: &str) -> Result<TrinoResult, TrinoError> {
    let user = st.cfg.trino_service_user.clone();
    let mut s = Statement::new(sql, &user);
    s.timeout_ms = SERVICE_TIMEOUT_MS;
    s.extra_credential = Some(vec![]);
    run_statement(st.clone(), s).await
}

pub const SERVICE_TIMEOUT_MS: u64 = 120_000;

/// `extraCredentialHeader`: each name and value encoded as `encodeURIComponent`, so a password
/// may hold commas, equals and spaces.
pub fn extra_credential_header(credentials: &[(String, String)]) -> String {
    fn encode(s: &str) -> String {
        let mut out = String::with_capacity(s.len());
        for b in s.bytes() {
            if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
                out.push(b as char);
            } else {
                out.push_str(&format!("%{b:02X}"));
            }
        }
        out
    }
    credentials.iter().map(|(k, v)| format!("{}={}", encode(k), encode(v))).collect::<Vec<_>>().join(", ")
}

/// Runs a [`Statement`] and drains its result.
pub async fn run_statement(st: Arc<AppState>, s: Statement<'_>) -> Result<TrinoResult, TrinoError> {
    let query = s.sql.trim().trim_end_matches(';').trim();
    if query.is_empty() {
        return Err(TrinoError::Connection("Empty SQL statement".into()));
    }
    let credential = match s.extra_credential {
        Some(c) => c,
        None => match crate::host::credentials_for(&st, s.user, query).await {
            Some(c) => c,
            None => match st.basedb_rights() {
                Some(hook) => hook.credentials(s.user, query).await.unwrap_or_default(),
                None => vec![],
            },
        },
    };
    let mut extra: Vec<(&'static str, String)> = vec![];
    if let Some(c) = s.catalog.filter(|c| !c.is_empty()) {
        extra.push(("x-trino-catalog", c.to_string()));
    }
    if let Some(schema) = s.schema.filter(|c| !c.is_empty()) {
        extra.push(("x-trino-schema", schema.to_string()));
    }
    if !credential.is_empty() {
        extra.push(("x-trino-extra-credential", extra_credential_header(&credential)));
    }
    let deadline = (s.timeout_ms > 0).then(|| Instant::now() + Duration::from_millis(s.timeout_ms));
    let mut guard = DropGuard { st: st.clone(), query_id: None, armed: true };
    let (user, max_rows, cancel) = (s.user, s.max_rows, s.cancel);

    let outcome = drain(&st, query, user, max_rows, deadline, &cancel, &mut guard, s.query_id, &extra).await;
    let id = guard.query_id.clone();
    match &outcome {
        Ok(r) if r.truncated => {
            if let Some(id) = &id {
                cancel_query(&st, id).await;
            }
        }
        Err(TrinoError::Cancelled) | Err(TrinoError::Timeout(_)) => {
            if let Some(id) = &id {
                cancel_query(&st, id).await;
            }
        }
        _ => {}
    }
    guard.armed = false;
    outcome
}

#[allow(clippy::too_many_arguments)]
async fn drain(
    st: &AppState,
    query: &str,
    user: &str,
    max_rows: usize,
    deadline: Option<Instant>,
    cancel: &CancellationToken,
    guard: &mut DropGuard,
    slot: Option<Arc<Mutex<Option<String>>>>,
    extra: &[(&'static str, String)],
) -> Result<TrinoResult, TrinoError> {
    let server = st.cfg.trino_url.as_str();
    let mut columns: Vec<(String, String)> = vec![];
    let mut data: Vec<Vec<Value>> = vec![];
    let mut truncated = false;

    // Each round-trip bounded by the deadline and the cancellation.
    let step = |method: Method, uri: String, body: Option<String>| async move {
        let call = send_with(st, method, &uri, user, body, extra);
        let left = deadline.map(|d| d.saturating_duration_since(Instant::now()));
        tokio::select! {
            _ = cancel.cancelled() => Err(TrinoError::Cancelled),
            r = async {
                match left {
                    Some(left) => tokio::time::timeout(left, call).await.map_err(|_| TrinoError::Timeout(0))?,
                    None => call.await,
                }
                .map_err(TrinoError::Connection)
            } => r,
        }
    };

    if cancel.is_cancelled() {
        return Err(TrinoError::Cancelled);
    }
    let (status, body) = step(Method::POST, format!("{server}/v1/statement"), Some(query.to_string())).await?;
    if status != 200 {
        return Err(TrinoError::Connection(status_message(server, status)));
    }
    let mut chunk: Value = serde_json::from_slice(&body)
        .map_err(|_| TrinoError::Connection("Réponse inattendue du coordinateur Trino (payload /v1/statement invalide).".into()))?;
    if !chunk.is_object() {
        return Err(TrinoError::Connection("Réponse inattendue du coordinateur Trino (payload /v1/statement invalide).".into()));
    }
    loop {
        if cancel.is_cancelled() {
            return Err(TrinoError::Cancelled);
        }
        if let Some(err) = chunk.get("error").filter(|e| !e.is_null()) {
            return Err(query_error(err));
        }
        if let Some(id) = chunk.get("id").and_then(Value::as_str) {
            if guard.query_id.as_deref() != Some(id) {
                guard.query_id = Some(id.to_string());
                if let Some(slot) = &slot {
                    *slot.lock().unwrap() = Some(id.to_string());
                }
            }
        }
        if columns.is_empty() {
            if let Some(cols) = chunk.get("columns").and_then(Value::as_array).filter(|c| !c.is_empty()) {
                columns = cols
                    .iter()
                    .map(|c| {
                        let name = c.get("name").and_then(Value::as_str).unwrap_or("").to_string();
                        let ty = c.get("type").and_then(Value::as_str).unwrap_or("unknown").to_string();
                        (name, ty)
                    })
                    .collect();
            }
        }
        if let Some(Value::Array(rows)) = chunk.get_mut("data").map(Value::take) {
            for row in rows {
                if data.len() >= max_rows {
                    truncated = true;
                    break;
                }
                data.push(match row {
                    Value::Array(cells) => cells,
                    other => vec![other],
                });
            }
        }
        if truncated {
            break;
        }
        if deadline.is_some_and(|d| Instant::now() > d) {
            return Err(TrinoError::Timeout(0));
        }
        let Some(next) = chunk.get("nextUri").and_then(Value::as_str).map(String::from) else { break };
        // The coordinator busy: the protocol says ask again.
        let mut tries = 0;
        let body = loop {
            let (status, body) = step(Method::GET, next.clone(), None).await?;
            match status {
                200 => break body,
                502..=504 if tries < 20 => {
                    tries += 1;
                    tokio::time::sleep(Duration::from_millis(50 * tries)).await;
                }
                s => return Err(TrinoError::Connection(status_message(server, s))),
            }
        };
        chunk = serde_json::from_slice(&body)
            .map_err(|_| TrinoError::Connection("Réponse inattendue du coordinateur Trino (payload /v1/statement invalide).".into()))?;
    }
    if columns.is_empty() && !data.is_empty() {
        let width = data.iter().map(Vec::len).max().unwrap_or(0);
        columns = (0..width).map(|i| (format!("_col{i}"), "unknown".to_string())).collect();
    }
    Ok(TrinoResult { columns, data, truncated })
}

/// `GET /v1/info`: up, and done starting.
pub async fn info_up(st: &AppState) -> bool {
    info(st).await.0
}

/// `engine.info()`: up (and done starting), and the coordinator's version.
pub async fn info(st: &AppState) -> (bool, Option<String>) {
    let uri = format!("{}/v1/info", st.cfg.trino_url);
    match tokio::time::timeout(Duration::from_secs(3), send(st, Method::GET, &uri, &st.cfg.trino_service_user, None)).await {
        Ok(Ok((200, body))) => match serde_json::from_slice::<Value>(&body) {
            Ok(v) => (v.get("starting") != Some(&Value::Bool(true)), v.pointer("/nodeVersion/version").and_then(Value::as_str).map(String::from)),
            Err(_) => (false, None),
        },
        _ => (false, None),
    }
}

/// `quoteTrinoIdent`: `"name"`, inner quotes doubled.
pub fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// `quoteTrinoString`: `'text'`, inner quotes doubled.
pub fn quote_string(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// `quoteTrinoTable`: each dotted part quoted.
pub fn quote_table(name: &str) -> String {
    name.split('.').map(quote_ident).collect::<Vec<_>>().join(".")
}

/// The result as rows of objects, `columns` zipped with `data` (homonyms overwrite), as `TrinoResult.rows`.
pub fn row_objects(r: &TrinoResult) -> Vec<serde_json::Map<String, Value>> {
    r.data
        .iter()
        .map(|row| r.columns.iter().zip(row.iter()).map(|((name, _), v)| (name.clone(), v.clone())).collect())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_each_extra_credential() {
        let c = vec![("delegated_user".to_string(), "reader_ab12".to_string()), ("delegated_password".to_string(), "a,b=c d%".to_string())];
        assert_eq!(extra_credential_header(&c), "delegated_user=reader_ab12, delegated_password=a%2Cb%3Dc%20d%25");
    }

    #[test]
    fn quotes_as_trino_ts() {
        assert_eq!(quote_ident("a\"b"), "\"a\"\"b\"");
        assert_eq!(quote_string("l'a"), "'l''a'");
        assert_eq!(quote_table("cat.sch.t"), "\"cat\".\"sch\".\"t\"");
    }
}