//! `packages/core/src/ai/providers.ts` : les fournisseurs de modèles. Le format canonique d'une
//! conversation est celui de l'API Messages d'Anthropic (blocs de contenu) ; l'adaptateur
//! compatible OpenAI (OpenAI, Mistral, serveurs compatibles) le traduit à l'aller et au retour,
//! vers `/chat/completions` ou, avec `AI_OPENAI_RESPONSE_TYPE=responses`, vers `/responses`.
//!
//! Les requêtes HTTP sont celles de Node : pour Anthropic, celles du SDK `@anthropic-ai/sdk`
//! (en-têtes `x-stainless-*`, `?beta=true`, deux nouvelles tentatives sur 408/409/429/5xx), pour
//! les autres celles de `fetch`. Le client est propre au fournisseur : rustls et les racines du
//! magasin système (proxy d'entreprise compris), sans vérification si `AI_PROVIDER_SSL_VERIFY=false`.

use std::sync::OnceLock;
use std::time::Duration;

use eodia_base::config::{Ai, AiProvider, OpenAiApi};
use futures_util::StreamExt;
use serde_json::{json, Map, Value};
use tokio_util::sync::CancellationToken;

/// The version of the SDK whose requests these are.
const SDK_VERSION: &str = "0.131.0";
/// The Node runtime the SDK reported when these requests were recorded.
const RUNTIME_VERSION: &str = "v24.19.0";
const MAX_RETRIES: u32 = 2;

/// Models that accept the server-side refusal fallback (`fallbacks: "default"`).
const FALLBACK_MODELS: &[&str] = &["claude-opus-5-5", "claude-opus-5", "claude-sonnet-5-5", "claude-fable-5-1"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Anthropic,
    OpenAi,
}

/// A configured provider (`Provider`).
#[derive(Clone)]
pub struct Provider {
    pub name: &'static str,
    pub model: String,
    kind: Kind,
    api_key: String,
    base_url: Option<String>,
    openai_api: OpenAiApi,
    client: reqwest::Client,
}

/// `TurnResult`.
#[derive(Debug, Clone)]
pub struct Turn {
    pub content: Vec<Value>,
    pub stop_reason: String,
    pub input: i64,
    pub output: i64,
}

/// A turn that failed: the provider's message, and — when it is over its rate limit or
/// overloaded — how many seconds to wait before trying again.
#[derive(Debug, Clone)]
pub struct ProviderError {
    pub message: String,
    pub retry_after: Option<u64>,
}

impl From<String> for ProviderError {
    fn from(message: String) -> Self {
        Self { message, retry_after: None }
    }
}

impl From<&str> for ProviderError {
    fn from(message: &str) -> Self {
        message.to_string().into()
    }
}

/// The least wait shown before a new attempt: under it, the limit has rarely been lifted.
const MIN_RATE_WAIT: u64 = 20;
const MAX_RATE_WAIT: u64 = 120;

fn rate_limited(message: String, after: Option<Duration>) -> ProviderError {
    let secs = after.map(|d| d.as_secs_f64().ceil() as u64).unwrap_or(0);
    ProviderError { message, retry_after: Some(secs.clamp(MIN_RATE_WAIT, MAX_RATE_WAIT)) }
}

fn client(ssl_verify: bool) -> reqwest::Client {
    static VERIFIED: OnceLock<reqwest::Client> = OnceLock::new();
    static UNVERIFIED: OnceLock<reqwest::Client> = OnceLock::new();
    let make = || {
        reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .danger_accept_invalid_certs(!ssl_verify)
            .build()
            .expect("client HTTPS du fournisseur")
    };
    if ssl_verify { VERIFIED.get_or_init(make) } else { UNVERIFIED.get_or_init(make) }.clone()
}

/// `providerFor`: none without a key — or, for a compatible server, without its address.
pub fn provider_for(cfg: &Ai) -> Option<Provider> {
    let key = cfg.api_key.clone().filter(|k| !k.is_empty())?;
    let (name, kind, base_url) = match cfg.provider {
        AiProvider::None => return None,
        AiProvider::Anthropic => ("anthropic", Kind::Anthropic, cfg.base_url.clone()),
        AiProvider::Openai => ("openai", Kind::OpenAi, Some(cfg.base_url.clone().unwrap_or_else(|| "https://api.openai.com/v1".into()))),
        AiProvider::Mistral => ("mistral", Kind::OpenAi, Some(cfg.base_url.clone().unwrap_or_else(|| "https://api.mistral.ai/v1".into()))),
        AiProvider::OpenaiCompatible => ("openai-compatible", Kind::OpenAi, Some(cfg.base_url.clone()?)),
    };
    Some(Provider { name, model: cfg.model.clone(), kind, api_key: key, base_url, openai_api: cfg.openai_api, client: client(cfg.ssl_verify) })
}

impl Provider {
    /// One turn: the model's answer, its text streamed to `on_text` as it comes.
    pub async fn turn(
        &self,
        system: &str,
        tools: &[Value],
        messages: &[Value],
        on_text: &mut (dyn FnMut(&str) + Send),
        cancel: &CancellationToken,
    ) -> Result<Turn, ProviderError> {
        match self.kind {
            Kind::Anthropic => self.anthropic(system, tools, messages, on_text, cancel).await,
            Kind::OpenAi if self.openai_api == OpenAiApi::Responses => self.responses(system, tools, messages, on_text, cancel).await,
            Kind::OpenAi => self.openai(system, tools, messages, on_text, cancel).await,
        }
    }

    // ── Anthropic ───────────────────────────────────────────────────────────

    fn anthropic_body(&self, system: &str, tools: &[Value], messages: &[Value]) -> Value {
        let fallback = FALLBACK_MODELS.contains(&self.model.as_str());
        let tools: Vec<Value> = tools
            .iter()
            .map(|t| {
                let mut t = t.as_object().cloned().unwrap_or_default();
                t.insert("eager_input_streaming".into(), Value::Bool(true));
                Value::Object(t)
            })
            .collect();
        let mut body = Map::new();
        body.insert("model".into(), json!(self.model));
        body.insert("max_tokens".into(), json!(16000));
        body.insert("system".into(), json!([{ "type": "text", "text": system, "cache_control": { "type": "ephemeral" } }]));
        body.insert("tools".into(), Value::Array(tools));
        body.insert("messages".into(), Value::Array(messages.to_vec()));
        body.insert("thinking".into(), json!({ "type": "adaptive" }));
        body.insert("output_config".into(), json!({ "effort": "medium" }));
        if fallback {
            body.insert("fallbacks".into(), json!("default"));
        }
        body.insert("stream".into(), Value::Bool(true));
        Value::Object(body)
    }

    async fn anthropic(
        &self,
        system: &str,
        tools: &[Value],
        messages: &[Value],
        on_text: &mut (dyn FnMut(&str) + Send),
        cancel: &CancellationToken,
    ) -> Result<Turn, ProviderError> {
        let base = self.base_url.clone().unwrap_or_else(|| "https://api.anthropic.com".into());
        let url = format!("{}/v1/messages?beta=true", base.trim_end_matches('/'));
        let body = serde_json::to_string(&self.anthropic_body(system, tools, messages)).map_err(|e| e.to_string())?;
        let fallback = FALLBACK_MODELS.contains(&self.model.as_str());
        let mut attempt = 0;
        let res = loop {
            let mut req = self
                .client
                .post(&url)
                .header("accept", "application/json")
                .header("user-agent", format!("Anthropic/JS {SDK_VERSION}"))
                .header("x-stainless-retry-count", attempt.to_string())
                .header("x-stainless-timeout", "600")
                .header("x-stainless-lang", "js")
                .header("x-stainless-package-version", SDK_VERSION)
                .header("x-stainless-os", stainless_os())
                .header("x-stainless-arch", stainless_arch())
                .header("x-stainless-runtime", "node")
                .header("x-stainless-runtime-version", RUNTIME_VERSION)
                .header("anthropic-version", "2023-06-01")
                .header("x-api-key", &self.api_key)
                .header("content-type", "application/json");
            if fallback {
                req = req.header("anthropic-beta", "server-side-fallback-2026-07-01");
            }
            req = req
                .header("x-stainless-helper-method", "stream")
                .header("accept-language", "*")
                .header("sec-fetch-mode", "cors")
                .timeout(Duration::from_secs(600))
                .body(body.clone());
            let sent = tokio::select! {
                r = req.send() => r,
                _ = cancel.cancelled() => return Err("Request was aborted.".into()),
            };
            match sent {
                Err(_) => {
                    if attempt < MAX_RETRIES {
                        retry_sleep(attempt, None, cancel).await?;
                        attempt += 1;
                        continue;
                    }
                    return Err("Connection error.".into());
                }
                Ok(res) if !res.status().is_success() => {
                    let status = res.status().as_u16();
                    let should = match res.headers().get("x-should-retry").and_then(|v| v.to_str().ok()) {
                        Some("true") => true,
                        Some("false") => false,
                        _ => matches!(status, 408 | 409 | 429) || status >= 500,
                    };
                    if should && attempt < MAX_RETRIES {
                        let after = retry_after(res.headers());
                        retry_sleep(attempt, after, cancel).await?;
                        attempt += 1;
                        continue;
                    }
                    let after = retry_after_unbounded(res.headers());
                    let text = res.text().await.unwrap_or_default();
                    let message = api_error_message(status, &text);
                    if matches!(status, 429 | 529) {
                        return Err(rate_limited(message, after));
                    }
                    return Err(message.into());
                }
                Ok(res) => break res,
            }
        };
        let mut snapshot: Option<Map<String, Value>> = None;
        let mut buffers: Vec<Option<String>> = vec![];
        let mut stopped = false;
        let mut sse = SseReader::default();
        let mut stream = res.bytes_stream();
        loop {
            let chunk = tokio::select! {
                c = stream.next() => c,
                _ = cancel.cancelled() => return Err("Request was aborted.".into()),
            };
            let events = match chunk {
                None => sse.finish(),
                Some(Err(_)) => return Err("terminated".into()),
                Some(Ok(bytes)) => sse.push(&bytes),
            };
            for (event, data) in events {
                if event.as_deref() == Some("error") {
                    let parsed: Value = serde_json::from_str(&data).unwrap_or(Value::String(data.clone()));
                    let message = api_error_body(None, &parsed);
                    let kind = parsed.pointer("/error/type").and_then(Value::as_str);
                    if matches!(kind, Some("rate_limit_error" | "overloaded_error")) {
                        return Err(rate_limited(message, None));
                    }
                    return Err(message.into());
                }
                let Ok(ev) = serde_json::from_str::<Value>(&data) else { continue };
                accumulate(&mut snapshot, &mut buffers, &mut stopped, &ev, on_text);
            }
            if chunk_done(&sse) {
                break;
            }
        }
        let message = match (snapshot, stopped) {
            (Some(m), true) => m,
            _ => return Err("stream ended without producing a Message with role=assistant".into()),
        };
        let usage = message.get("usage").cloned().unwrap_or(Value::Null);
        let num = |k: &str| usage.get(k).and_then(Value::as_i64).unwrap_or(0);
        Ok(Turn {
            content: message.get("content").and_then(Value::as_array).cloned().unwrap_or_default(),
            stop_reason: message.get("stop_reason").and_then(Value::as_str).unwrap_or("end_turn").to_string(),
            input: num("input_tokens") + num("cache_read_input_tokens"),
            output: num("output_tokens"),
        })
    }

    // ── Compatible OpenAI ───────────────────────────────────────────────────

    /// POSTs `body` to `{base}{path}` as `fetch` would; a refusal becomes the provider's error.
    async fn openai_send(&self, path: &str, body: &Value, cancel: &CancellationToken) -> Result<reqwest::Response, ProviderError> {
        let base = self.base_url.clone().unwrap_or_default();
        let base = base.strip_suffix('/').unwrap_or(&base);
        let req = self
            .client
            .post(format!("{base}{path}"))
            .header("content-type", "application/json")
            .header("authorization", format!("Bearer {}", self.api_key))
            .header("accept", "*/*")
            .header("accept-language", "*")
            .header("sec-fetch-mode", "cors")
            .header("user-agent", "node")
            .body(serde_json::to_string(body).map_err(|e| e.to_string())?);
        let res = tokio::select! {
            r = req.send() => r.map_err(|_| "fetch failed".to_string())?,
            _ = cancel.cancelled() => return Err("This operation was aborted".into()),
        };
        if !res.status().is_success() {
            let status = res.status().as_u16();
            let after = retry_after_unbounded(res.headers());
            let text = res.text().await.unwrap_or_default();
            let message = format!("Le fournisseur {} a répondu {status} : {}", self.name, utf16_prefix(&text, 300));
            if status == 429 {
                return Err(rate_limited(message, after));
            }
            return Err(message.into());
        }
        Ok(res)
    }

    async fn openai(
        &self,
        system: &str,
        tools: &[Value],
        messages: &[Value],
        on_text: &mut (dyn FnMut(&str) + Send),
        cancel: &CancellationToken,
    ) -> Result<Turn, ProviderError> {
        let body = json!({
            "model": self.model,
            "stream": true,
            "stream_options": { "include_usage": true },
            "messages": to_openai(system, messages),
            "tools": tools.iter().map(|t| json!({
                "type": "function",
                "function": { "name": t.get("name"), "description": t.get("description"), "parameters": t.get("input_schema") },
            })).collect::<Vec<_>>(),
        });
        let res = self.openai_send("/chat/completions", &body, cancel).await?;
        let mut text = String::new();
        let mut calls: Vec<(i64, String, String, String)> = vec![];
        let (mut input, mut output) = (0i64, 0i64);
        let mut finish = "stop".to_string();
        let mut buffer: Vec<u8> = vec![];
        let mut stream = res.bytes_stream();
        loop {
            let chunk = tokio::select! {
                c = stream.next() => c,
                _ = cancel.cancelled() => return Err("This operation was aborted".into()),
            };
            match chunk {
                None => break,
                Some(Err(_)) => return Err("terminated".into()),
                Some(Ok(bytes)) => buffer.extend_from_slice(&bytes),
            }
            while let Some(nl) = buffer.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = buffer.drain(..=nl).collect();
                let line = String::from_utf8_lossy(&line[..line.len() - 1]).trim().to_string();
                let Some(data) = line.strip_prefix("data:") else { continue };
                let data = data.trim();
                if data == "[DONE]" {
                    continue;
                }
                let event: Value = serde_json::from_str(data).map_err(|e| e.to_string())?;
                let choice = event.get("choices").and_then(|c| c.get(0));
                if let Some(delta) = choice.and_then(|c| c.pointer("/delta/content")).and_then(Value::as_str).filter(|s| !s.is_empty()) {
                    text.push_str(delta);
                    on_text(delta);
                }
                for tc in choice.and_then(|c| c.pointer("/delta/tool_calls")).and_then(Value::as_array).into_iter().flatten() {
                    let index = tc.get("index").and_then(Value::as_i64).unwrap_or(0);
                    let id = tc.get("id").and_then(Value::as_str).filter(|s| !s.is_empty());
                    let pos = match calls.iter().position(|c| c.0 == index) {
                        Some(p) => p,
                        None => {
                            calls.push((index, id.map(String::from).unwrap_or_else(|| format!("call_{index}")), String::new(), String::new()));
                            calls.len() - 1
                        }
                    };
                    let cur = &mut calls[pos];
                    if let Some(id) = id {
                        cur.1 = id.to_string();
                    }
                    if let Some(n) = tc.pointer("/function/name").and_then(Value::as_str) {
                        cur.2.push_str(n);
                    }
                    if let Some(a) = tc.pointer("/function/arguments").and_then(Value::as_str) {
                        cur.3.push_str(a);
                    }
                }
                if let Some(f) = choice.and_then(|c| c.get("finish_reason")).and_then(Value::as_str).filter(|s| !s.is_empty()) {
                    finish = f.to_string();
                }
                if let Some(u) = event.get("usage").filter(|u| u.is_object()) {
                    input = u.get("prompt_tokens").and_then(Value::as_i64).unwrap_or(0);
                    output = u.get("completion_tokens").and_then(Value::as_i64).unwrap_or(0);
                }
            }
        }
        let mut content = vec![];
        if !text.is_empty() {
            content.push(json!({ "type": "text", "text": text }));
        }
        for (_, id, name, args) in &calls {
            let input = if args.is_empty() {
                json!({})
            } else {
                serde_json::from_str::<Value>(args).unwrap_or_else(|_| json!({ "INVALID_JSON": args }))
            };
            content.push(json!({ "type": "tool_use", "id": id, "name": name, "input": input }));
        }
        let stop_reason = if !calls.is_empty() {
            "tool_use"
        } else if finish == "length" {
            "max_tokens"
        } else {
            "end_turn"
        };
        Ok(Turn { content, stop_reason: stop_reason.into(), input, output })
    }

    // ── OpenAI Responses (`AI_OPENAI_RESPONSE_TYPE=responses`) ──────────────

    async fn responses(
        &self,
        system: &str,
        tools: &[Value],
        messages: &[Value],
        on_text: &mut (dyn FnMut(&str) + Send),
        cancel: &CancellationToken,
    ) -> Result<Turn, ProviderError> {
        // `store: false`: the whole conversation is sent each turn, nothing is kept by the provider.
        // `strict: false`: strict functions would demand every property be required.
        let body = json!({
            "model": self.model,
            "stream": true,
            "store": false,
            "instructions": system,
            "input": to_responses(messages),
            "tools": tools.iter().map(|t| json!({
                "type": "function",
                "name": t.get("name"),
                "description": t.get("description"),
                "parameters": t.get("input_schema"),
                "strict": false,
            })).collect::<Vec<_>>(),
        });
        let res = self.openai_send("/responses", &body, cancel).await?;
        let mut acc = ResponsesStream::default();
        let mut sse = SseReader::default();
        let mut stream = res.bytes_stream();
        loop {
            let chunk = tokio::select! {
                c = stream.next() => c,
                _ = cancel.cancelled() => return Err("This operation was aborted".into()),
            };
            let (events, end) = match chunk {
                None => (sse.finish(), true),
                Some(Err(_)) => return Err("terminated".into()),
                Some(Ok(bytes)) => (sse.push(&bytes), false),
            };
            for (_, data) in events {
                if data.trim() == "[DONE]" {
                    continue;
                }
                let event: Value = serde_json::from_str(&data).map_err(|e| e.to_string())?;
                acc.event(&event, on_text).map_err(|e| format!("Le fournisseur {} a répondu : {e}", self.name))?;
            }
            if end {
                break;
            }
        }
        Ok(acc.turn())
    }
}

/// What a Responses stream says, gathered as its events come.
#[derive(Default)]
struct ResponsesStream {
    text: String,
    /// `(output_index, call_id, name, arguments)`.
    calls: Vec<(i64, String, String, String)>,
    input: i64,
    output: i64,
    incomplete: bool,
}

impl ResponsesStream {
    fn call(&mut self, index: i64) -> &mut (i64, String, String, String) {
        let pos = match self.calls.iter().position(|c| c.0 == index) {
            Some(p) => p,
            None => {
                self.calls.push((index, format!("call_{index}"), String::new(), String::new()));
                self.calls.len() - 1
            }
        };
        &mut self.calls[pos]
    }

    fn event(&mut self, event: &Value, on_text: &mut (dyn FnMut(&str) + Send)) -> Result<(), String> {
        let s = |v: &Value, p: &str| v.pointer(p).and_then(Value::as_str).map(String::from);
        let index = event.get("output_index").and_then(Value::as_i64).unwrap_or(0);
        match event.get("type").and_then(Value::as_str).unwrap_or("") {
            "response.output_text.delta" => {
                if let Some(delta) = event.get("delta").and_then(Value::as_str).filter(|d| !d.is_empty()) {
                    self.text.push_str(delta);
                    on_text(delta);
                }
            }
            kind @ ("response.output_item.added" | "response.output_item.done") => {
                let item = event.get("item").cloned().unwrap_or(Value::Null);
                if item.get("type").and_then(Value::as_str) == Some("function_call") {
                    let done = kind.ends_with("done");
                    let cur = self.call(index);
                    if let Some(id) = s(&item, "/call_id").filter(|v| !v.is_empty()) {
                        cur.1 = id;
                    }
                    if let Some(name) = s(&item, "/name").filter(|v| !v.is_empty()) {
                        cur.2 = name;
                    }
                    // The finished item carries the whole arguments: they replace the deltas.
                    if let Some(args) = s(&item, "/arguments").filter(|a| done || !a.is_empty()) {
                        cur.3 = args;
                    }
                }
            }
            "response.function_call_arguments.delta" => {
                if let Some(delta) = event.get("delta").and_then(Value::as_str) {
                    self.call(index).3.push_str(delta);
                }
            }
            "response.completed" | "response.incomplete" => {
                let r = event.get("response").cloned().unwrap_or(Value::Null);
                self.input = r.pointer("/usage/input_tokens").and_then(Value::as_i64).unwrap_or(0);
                self.output = r.pointer("/usage/output_tokens").and_then(Value::as_i64).unwrap_or(0);
                self.incomplete = r.get("status").and_then(Value::as_str) == Some("incomplete")
                    && s(&r, "/incomplete_details/reason").as_deref() != Some("content_filter");
            }
            "response.failed" => {
                return Err(s(event, "/response/error/message").unwrap_or_else(|| "la réponse a échoué".into()));
            }
            "error" => {
                return Err(s(event, "/message").or_else(|| s(event, "/error/message")).unwrap_or_else(|| "erreur".into()));
            }
            _ => {}
        }
        Ok(())
    }

    fn turn(self) -> Turn {
        let mut content = vec![];
        if !self.text.is_empty() {
            content.push(json!({ "type": "text", "text": self.text }));
        }
        for (_, id, name, args) in &self.calls {
            let input = if args.is_empty() {
                json!({})
            } else {
                serde_json::from_str::<Value>(args).unwrap_or_else(|_| json!({ "INVALID_JSON": args }))
            };
            content.push(json!({ "type": "tool_use", "id": id, "name": name, "input": input }));
        }
        let stop_reason = if !self.calls.is_empty() {
            "tool_use"
        } else if self.incomplete {
            "max_tokens"
        } else {
            "end_turn"
        };
        Turn { content, stop_reason: stop_reason.into(), input: self.input, output: self.output }
    }
}

fn stainless_os() -> &'static str {
    match std::env::consts::OS {
        "windows" => "Windows",
        "macos" => "MacOS",
        "linux" => "Linux",
        "freebsd" => "FreeBSD",
        "openbsd" => "OpenBSD",
        "android" => "Android",
        "ios" => "iOS",
        other => other,
    }
}

fn stainless_arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "x64",
        "x86" => "x32",
        "aarch64" => "arm64",
        "arm" => "arm",
        _ => "unknown",
    }
}

fn retry_after(headers: &reqwest::header::HeaderMap) -> Option<Duration> {
    retry_after_unbounded(headers).filter(|d| *d < Duration::from_secs(60))
}

/// The wait the provider asks for (`retry-after-ms`, `retry-after`), however long.
fn retry_after_unbounded(headers: &reqwest::header::HeaderMap) -> Option<Duration> {
    let get = |k: &str| headers.get(k).and_then(|v| v.to_str().ok());
    if let Some(ms) = get("retry-after-ms").and_then(|v| v.parse::<f64>().ok()) {
        return Some(Duration::from_secs_f64(ms.max(0.0) / 1000.0));
    }
    let raw = get("retry-after")?;
    let secs = match raw.parse::<f64>() {
        Ok(s) => s,
        Err(_) => {
            let at = chrono::DateTime::parse_from_rfc2822(raw).ok()?;
            (at.timestamp_millis() - chrono::Utc::now().timestamp_millis()) as f64 / 1000.0
        }
    };
    Some(Duration::from_secs_f64(secs.max(0.0)))
}

/// The SDK's wait before a new attempt: `retry-after` when given, else 0.5 s doubling, up to 8 s,
/// less a jitter of up to a quarter.
async fn retry_sleep(attempt: u32, after: Option<Duration>, cancel: &CancellationToken) -> Result<(), String> {
    let wait = after.unwrap_or_else(|| {
        let base = (0.5 * 2f64.powi(attempt as i32)).min(8.0);
        let jitter = 1.0 - jitter_fraction() * 0.25;
        Duration::from_secs_f64(base * jitter)
    });
    tokio::select! {
        _ = tokio::time::sleep(wait) => Ok(()),
        _ = cancel.cancelled() => Err("Request was aborted.".into()),
    }
}

fn jitter_fraction() -> f64 {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
    (nanos % 1000) as f64 / 1000.0
}

/// `APIError.makeMessage`: the status, then the body's `message`, or the body itself.
fn api_error_message(status: u16, text: &str) -> String {
    // `makeStatusError`: a JSON body is the error; any other text, the message as it is.
    match serde_json::from_str::<Value>(text) {
        _ if text.is_empty() => format!("{status} status code (no body)"),
        Ok(body) => api_error_body(Some(status), &body),
        Err(_) => format!("{status} {text}"),
    }
}

fn api_error_body(status: Option<u16>, body: &Value) -> String {
    let msg = match body.get("message") {
        Some(Value::String(s)) if !s.is_empty() => s.clone(),
        Some(m) if !m.is_null() && m != &Value::Bool(false) && m.as_str() != Some("") => m.to_string(),
        _ => match body {
            Value::String(s) => serde_json::to_string(s).unwrap_or_default(),
            other => other.to_string(),
        },
    };
    match status {
        Some(s) => format!("{s} {msg}"),
        None => msg,
    }
}

fn chunk_done(sse: &SseReader) -> bool {
    sse.ended
}

/// `BetaMessageStream#accumulateMessage`: the message as its events build it.
fn accumulate(
    snapshot: &mut Option<Map<String, Value>>,
    buffers: &mut Vec<Option<String>>,
    stopped: &mut bool,
    ev: &Value,
    on_text: &mut (dyn FnMut(&str) + Send),
) {
    let kind = ev.get("type").and_then(Value::as_str).unwrap_or("");
    if kind == "message_start" {
        *snapshot = ev.get("message").and_then(Value::as_object).cloned();
        buffers.clear();
        return;
    }
    let Some(message) = snapshot.as_mut() else { return };
    match kind {
        "message_delta" => {
            if let Some(delta) = ev.get("delta") {
                message.insert("stop_reason".into(), delta.get("stop_reason").cloned().unwrap_or(Value::Null));
                if let Some(s) = delta.get("stop_sequence") {
                    message.insert("stop_sequence".into(), s.clone());
                }
            }
            if let Some(u) = ev.get("usage").and_then(Value::as_object) {
                let usage = message.entry("usage").or_insert_with(|| json!({}));
                if let Some(usage) = usage.as_object_mut() {
                    usage.insert("output_tokens".into(), u.get("output_tokens").cloned().unwrap_or(Value::Null));
                    for k in ["input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens", "server_tool_use"] {
                        if let Some(v) = u.get(k).filter(|v| !v.is_null()) {
                            usage.insert(k.into(), v.clone());
                        }
                    }
                }
            }
        }
        "message_stop" => *stopped = true,
        "content_block_start" => {
            if let (Some(content), Some(block)) = (message.get_mut("content").and_then(Value::as_array_mut), ev.get("content_block")) {
                content.push(block.clone());
                buffers.push(None);
            }
        }
        "content_block_delta" => {
            let index = ev.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
            let Some(block) = message.get_mut("content").and_then(Value::as_array_mut).and_then(|c| c.get_mut(index)) else { return };
            let Some(block) = block.as_object_mut() else { return };
            let delta = ev.get("delta").cloned().unwrap_or(Value::Null);
            let btype = block.get("type").and_then(Value::as_str).unwrap_or("").to_string();
            match delta.get("type").and_then(Value::as_str).unwrap_or("") {
                "text_delta" if btype == "text" => {
                    let add = delta.get("text").and_then(Value::as_str).unwrap_or("");
                    let text = format!("{}{add}", block.get("text").and_then(Value::as_str).unwrap_or(""));
                    block.insert("text".into(), Value::String(text));
                    on_text(add);
                }
                "citations_delta" if btype == "text" => {
                    let list = block.entry("citations").or_insert_with(|| json!([]));
                    if !list.is_array() {
                        *list = json!([]);
                    }
                    if let (Some(list), Some(c)) = (list.as_array_mut(), delta.get("citation")) {
                        list.push(c.clone());
                    }
                }
                "input_json_delta" if matches!(btype.as_str(), "tool_use" | "server_tool_use" | "mcp_tool_use") => {
                    while buffers.len() <= index {
                        buffers.push(None);
                    }
                    let buf = buffers[index].get_or_insert_with(String::new);
                    buf.push_str(delta.get("partial_json").and_then(Value::as_str).unwrap_or(""));
                    if !buf.is_empty() {
                        let parsed = serde_json::from_str::<Value>(buf).unwrap_or_else(|_| partial_parse(buf));
                        block.remove("input");
                        block.insert("input".into(), parsed);
                    }
                }
                "thinking_delta" if btype == "thinking" => {
                    let add = delta.get("thinking").and_then(Value::as_str).unwrap_or("");
                    let text = format!("{}{add}", block.get("thinking").and_then(Value::as_str).unwrap_or(""));
                    block.insert("thinking".into(), Value::String(text));
                }
                "signature_delta" if btype == "thinking" => {
                    block.insert("signature".into(), delta.get("signature").cloned().unwrap_or(Value::Null));
                }
                _ => {}
            }
        }
        _ => {}
    }
}

/// An incomplete JSON object, closed as far as it goes (the SDK's `partialParse`, for the
/// rare stream that stops inside a tool call).
fn partial_parse(text: &str) -> Value {
    let mut stack = vec![];
    let mut in_str = false;
    let mut escaped = false;
    for c in text.chars() {
        if in_str {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_str = false;
            }
            continue;
        }
        match c {
            '"' => in_str = true,
            '{' => stack.push('}'),
            '[' => stack.push(']'),
            '}' | ']' => {
                stack.pop();
            }
            _ => {}
        }
    }
    let mut closed = text.trim_end().trim_end_matches(',').to_string();
    if in_str {
        closed.push('"');
    }
    while let Some(c) = stack.pop() {
        closed.push(c);
    }
    serde_json::from_str(&closed).unwrap_or_else(|_| json!({}))
}

/// Server-sent events, as the SDK's `SSEDecoder` reads them.
#[derive(Default)]
struct SseReader {
    buffer: Vec<u8>,
    event: Option<String>,
    data: Vec<String>,
    ended: bool,
}

impl SseReader {
    fn push(&mut self, bytes: &[u8]) -> Vec<(Option<String>, String)> {
        self.buffer.extend_from_slice(bytes);
        let mut out = vec![];
        while let Some(pos) = self.buffer.iter().position(|b| *b == b'\n' || *b == b'\r') {
            let mut end = pos + 1;
            if self.buffer[pos] == b'\r' {
                if end >= self.buffer.len() {
                    break;
                }
                if self.buffer[end] == b'\n' {
                    end += 1;
                }
            }
            let line = String::from_utf8_lossy(&self.buffer[..pos]).to_string();
            self.buffer.drain(..end);
            self.line(&line, &mut out);
        }
        out
    }

    fn line(&mut self, line: &str, out: &mut Vec<(Option<String>, String)>) {
        if line.is_empty() {
            if self.event.is_some() || !self.data.is_empty() {
                out.push((self.event.take(), self.data.join("\n")));
                self.data.clear();
            }
            return;
        }
        if line.starts_with(':') {
            return;
        }
        let (field, value) = match line.find(':') {
            Some(i) => (&line[..i], line[i + 1..].strip_prefix(' ').unwrap_or(&line[i + 1..])),
            None => (line, ""),
        };
        match field {
            "event" => self.event = Some(value.to_string()),
            "data" => self.data.push(value.to_string()),
            _ => {}
        }
    }

    fn finish(&mut self) -> Vec<(Option<String>, String)> {
        self.ended = true;
        let mut out = vec![];
        if !self.buffer.is_empty() {
            let line = String::from_utf8_lossy(&self.buffer).to_string();
            self.buffer.clear();
            self.line(&line, &mut out);
        }
        self.line("", &mut out);
        out
    }
}

/// The first `n` UTF-16 units of a text, as JavaScript's `slice(0, n)`.
pub fn utf16_prefix(s: &str, n: usize) -> String {
    let mut units = 0;
    let mut end = 0;
    for (i, c) in s.char_indices() {
        let w = c.len_utf16();
        if units + w > n {
            break;
        }
        units += w;
        end = i + c.len_utf8();
    }
    s[..end].to_string()
}

/// What introduces, for OpenAI-like APIs, the picture a tool gave back.
const TOOL_IMAGE: &str = "[Image renvoy?e par l'outil]";

/// The pictures in a tool's result, as `data:` URLs.
fn tool_images(result: &Value) -> Vec<String> {
    let blocks = result.get("content").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    blocks
        .iter()
        .filter(|b| b.get("type").and_then(Value::as_str) == Some("image") && b.pointer("/source/type").and_then(Value::as_str) == Some("base64"))
        .map(|b| {
            let media = b.pointer("/source/media_type").and_then(Value::as_str).unwrap_or("");
            let data = b.pointer("/source/data").and_then(Value::as_str).unwrap_or("");
            format!("data:{media};base64,{data}")
        })
        .collect()
}

/// `toOpenAi`: the canonical conversation, as chat completions take it.
pub fn to_openai(system: &str, messages: &[Value]) -> Vec<Value> {
    let mut out = vec![json!({ "role": "system", "content": system })];
    for m in messages {
        let blocks: Vec<Value> = match m.get("content") {
            Some(Value::String(s)) => vec![json!({ "type": "text", "text": s })],
            Some(Value::Array(a)) => a.clone(),
            _ => vec![],
        };
        let btype = |b: &Value| b.get("type").and_then(Value::as_str).unwrap_or("").to_string();
        if m.get("role").and_then(Value::as_str) == Some("assistant") {
            let text: String = blocks.iter().filter(|b| btype(b) == "text").filter_map(|b| b.get("text").and_then(Value::as_str)).collect();
            let calls: Vec<Value> = blocks
                .iter()
                .filter(|b| btype(b) == "tool_use")
                .map(|b| {
                    json!({
                        "id": b.get("id"),
                        "type": "function",
                        "function": { "name": b.get("name"), "arguments": serde_json::to_string(b.get("input").unwrap_or(&Value::Null)).unwrap_or_default() },
                    })
                })
                .collect();
            let mut msg = json!({ "role": "assistant", "content": if text.is_empty() { Value::Null } else { Value::String(text) } });
            if !calls.is_empty() {
                msg["tool_calls"] = Value::Array(calls);
            }
            out.push(msg);
        } else {
            let mut parts: Vec<Value> = vec![];
            for b in &blocks {
                match btype(b).as_str() {
                    "tool_result" => {
                        let content = match b.get("content") {
                            Some(Value::String(s)) => s.clone(),
                            Some(Value::Array(a)) => a.iter().map(|c| c.get("text").and_then(Value::as_str).unwrap_or("")).collect(),
                            _ => String::new(),
                        };
                        out.push(json!({ "role": "tool", "tool_call_id": b.get("tool_use_id"), "content": content }));
                        // A tool's picture: tool messages take text only, it follows as the person's.
                        for url in tool_images(b) {
                            parts.push(json!({ "type": "text", "text": TOOL_IMAGE }));
                            parts.push(json!({ "type": "image_url", "image_url": { "url": url } }));
                        }
                    }
                    "text" => parts.push(json!({ "type": "text", "text": b.get("text") })),
                    "image" if b.pointer("/source/type").and_then(Value::as_str) == Some("base64") => {
                        let media = b.pointer("/source/media_type").and_then(Value::as_str).unwrap_or("");
                        let data = b.pointer("/source/data").and_then(Value::as_str).unwrap_or("");
                        parts.push(json!({ "type": "image_url", "image_url": { "url": format!("data:{media};base64,{data}") } }));
                    }
                    _ => {}
                }
            }
            if parts.iter().any(|p| p["type"] == "image_url") {
                out.push(json!({ "role": "user", "content": parts }));
            } else if !parts.is_empty() {
                let joined = parts.iter().map(|p| p["text"].as_str().unwrap_or("")).collect::<Vec<_>>().join("\n\n");
                out.push(json!({ "role": "user", "content": joined }));
            }
        }
    }
    out
}

/// The canonical conversation as the Responses API takes it (the system prompt goes in `instructions`).
pub fn to_responses(messages: &[Value]) -> Vec<Value> {
    let mut out = vec![];
    for m in messages {
        let blocks: Vec<Value> = match m.get("content") {
            Some(Value::String(s)) => vec![json!({ "type": "text", "text": s })],
            Some(Value::Array(a)) => a.clone(),
            _ => vec![],
        };
        let btype = |b: &Value| b.get("type").and_then(Value::as_str).unwrap_or("").to_string();
        if m.get("role").and_then(Value::as_str) == Some("assistant") {
            let text: String = blocks.iter().filter(|b| btype(b) == "text").filter_map(|b| b.get("text").and_then(Value::as_str)).collect();
            if !text.is_empty() {
                out.push(json!({ "role": "assistant", "content": text }));
            }
            for b in blocks.iter().filter(|b| btype(b) == "tool_use") {
                out.push(json!({
                    "type": "function_call",
                    "call_id": b.get("id"),
                    "name": b.get("name"),
                    "arguments": serde_json::to_string(b.get("input").unwrap_or(&Value::Null)).unwrap_or_default(),
                }));
            }
        } else {
            let mut parts: Vec<Value> = vec![];
            for b in &blocks {
                match btype(b).as_str() {
                    "tool_result" => {
                        let content = match b.get("content") {
                            Some(Value::String(s)) => s.clone(),
                            Some(Value::Array(a)) => a.iter().map(|c| c.get("text").and_then(Value::as_str).unwrap_or("")).collect(),
                            _ => String::new(),
                        };
                        out.push(json!({ "type": "function_call_output", "call_id": b.get("tool_use_id"), "output": content }));
                        for url in tool_images(b) {
                            parts.push(json!({ "type": "input_text", "text": TOOL_IMAGE }));
                            parts.push(json!({ "type": "input_image", "image_url": url }));
                        }
                    }
                    "text" => parts.push(json!({ "type": "input_text", "text": b.get("text") })),
                    "image" if b.pointer("/source/type").and_then(Value::as_str) == Some("base64") => {
                        let media = b.pointer("/source/media_type").and_then(Value::as_str).unwrap_or("");
                        let data = b.pointer("/source/data").and_then(Value::as_str).unwrap_or("");
                        parts.push(json!({ "type": "input_image", "image_url": format!("data:{media};base64,{data}") }));
                    }
                    _ => {}
                }
            }
            if parts.iter().any(|p| p["type"] == "input_image") {
                out.push(json!({ "role": "user", "content": parts }));
            } else if !parts.is_empty() {
                let joined = parts.iter().map(|p| p["text"].as_str().unwrap_or("")).collect::<Vec<_>>().join("\n\n");
                out.push(json!({ "role": "user", "content": joined }));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_messages_follow_the_sdk() {
        assert_eq!(api_error_message(500, ""), "500 status code (no body)");
        assert_eq!(
            api_error_message(400, r#"{"type":"error","error":{"type":"invalid_request_error","message":"x"}}"#),
            r#"400 {"type":"error","error":{"type":"invalid_request_error","message":"x"}}"#
        );
        assert_eq!(api_error_message(401, r#"{"message":"nope"}"#), "401 nope");
        assert_eq!(api_error_message(502, "Bad gateway"), "502 Bad gateway");
    }

    #[test]
    fn rate_limit_waits_at_least_twenty_seconds() {
        let wait = |headers: &[(&'static str, &str)]| {
            let mut h = reqwest::header::HeaderMap::new();
            for (k, v) in headers {
                h.insert(*k, v.parse().unwrap());
            }
            rate_limited("429".into(), retry_after_unbounded(&h)).retry_after
        };
        assert_eq!(wait(&[]), Some(20));
        assert_eq!(wait(&[("retry-after", "3")]), Some(20));
        assert_eq!(wait(&[("retry-after", "75")]), Some(75));
        assert_eq!(wait(&[("retry-after-ms", "30500")]), Some(31));
        assert_eq!(wait(&[("retry-after", "3600")]), Some(120));
    }

    #[test]
    fn sse_events_cut_anywhere() {
        let mut r = SseReader::default();
        let mut out = r.push(b"event: ping\ndata: {\"a\"");
        out.extend(r.push(b":1}\r\n\r\nevent: x\ndata: 2\n"));
        out.extend(r.finish());
        assert_eq!(out, vec![(Some("ping".into()), "{\"a\":1}".into()), (Some("x".into()), "2".into())]);
    }

    #[test]
    fn openai_messages() {
        let m = vec![
            json!({ "role": "user", "content": [{ "type": "text", "text": "a" }, { "type": "text", "text": "b" }] }),
            json!({ "role": "assistant", "content": [{ "type": "thinking", "thinking": "t" }, { "type": "tool_use", "id": "c1", "name": "n", "input": { "x": 1 } }] }),
            json!({ "role": "user", "content": [{ "type": "tool_result", "tool_use_id": "c1", "content": "ok" }] }),
            json!({ "role": "user", "content": "s" }),
        ];
        let out = to_openai("sys", &m);
        assert_eq!(
            Value::Array(out),
            json!([
                { "role": "system", "content": "sys" },
                { "role": "user", "content": "a\n\nb" },
                { "role": "assistant", "content": null, "tool_calls": [{ "id": "c1", "type": "function", "function": { "name": "n", "arguments": "{\"x\":1}" } }] },
                { "role": "tool", "tool_call_id": "c1", "content": "ok" },
                { "role": "user", "content": "s" },
            ])
        );
    }

    #[test]
    fn responses_messages() {
        let m = vec![
            json!({ "role": "user", "content": [{ "type": "text", "text": "a" }, { "type": "image", "source": { "type": "base64", "media_type": "image/png", "data": "QQ==" } }] }),
            json!({ "role": "assistant", "content": [{ "type": "text", "text": "je regarde" }, { "type": "tool_use", "id": "c1", "name": "n", "input": { "x": 1 } }] }),
            json!({ "role": "user", "content": [{ "type": "tool_result", "tool_use_id": "c1", "content": [{ "type": "text", "text": "ok" }] }] }),
            json!({ "role": "user", "content": "s" }),
        ];
        assert_eq!(
            Value::Array(to_responses(&m)),
            json!([
                { "role": "user", "content": [{ "type": "input_text", "text": "a" }, { "type": "input_image", "image_url": "data:image/png;base64,QQ==" }] },
                { "role": "assistant", "content": "je regarde" },
                { "type": "function_call", "call_id": "c1", "name": "n", "arguments": "{\"x\":1}" },
                { "type": "function_call_output", "call_id": "c1", "output": "ok" },
                { "role": "user", "content": "s" },
            ])
        );
    }

    #[test]
    fn tool_pictures_follow_as_the_persons() {
        let shot = json!({ "type": "image", "source": { "type": "base64", "media_type": "image/jpeg", "data": "QQ==" } });
        let m = vec![
            json!({ "role": "assistant", "content": [{ "type": "tool_use", "id": "c1", "name": "look_at_screen", "input": {} }] }),
            json!({ "role": "user", "content": [{ "type": "tool_result", "tool_use_id": "c1", "content": [{ "type": "text", "text": "Capture :" }, shot] }] }),
        ];
        let chat = to_openai("sys", &m);
        assert_eq!(chat[2], json!({ "role": "tool", "tool_call_id": "c1", "content": "Capture :" }));
        assert_eq!(chat[3]["content"][1], json!({ "type": "image_url", "image_url": { "url": "data:image/jpeg;base64,QQ==" } }));
        let responses = to_responses(&m);
        assert_eq!(responses[1], json!({ "type": "function_call_output", "call_id": "c1", "output": "Capture :" }));
        assert_eq!(responses[2]["content"][1], json!({ "type": "input_image", "image_url": "data:image/jpeg;base64,QQ==" }));
    }

    #[test]
    fn responses_stream_gives_text_calls_and_usage() {
        let mut acc = ResponsesStream::default();
        let mut seen = String::new();
        let mut on_text = |t: &str| seen.push_str(t);
        for e in [
            json!({ "type": "response.created", "response": {} }),
            json!({ "type": "response.output_text.delta", "output_index": 0, "delta": "Je " }),
            json!({ "type": "response.output_text.delta", "output_index": 0, "delta": "regarde." }),
            json!({ "type": "response.output_item.added", "output_index": 1, "item": { "type": "function_call", "call_id": "call_a", "name": "run_query", "arguments": "" } }),
            json!({ "type": "response.function_call_arguments.delta", "output_index": 1, "delta": "{\"sql\":" }),
            json!({ "type": "response.function_call_arguments.delta", "output_index": 1, "delta": "\"SELECT 1\"}" }),
            json!({ "type": "response.output_item.done", "output_index": 1, "item": { "type": "function_call", "call_id": "call_a", "name": "run_query", "arguments": "{\"sql\":\"SELECT 1\"}" } }),
            json!({ "type": "response.completed", "response": { "status": "completed", "usage": { "input_tokens": 12, "output_tokens": 7 } } }),
        ] {
            acc.event(&e, &mut on_text).unwrap();
        }
        let turn = acc.turn();
        assert_eq!(seen, "Je regarde.");
        assert_eq!(turn.stop_reason, "tool_use");
        assert_eq!((turn.input, turn.output), (12, 7));
        assert_eq!(
            Value::Array(turn.content),
            json!([
                { "type": "text", "text": "Je regarde." },
                { "type": "tool_use", "id": "call_a", "name": "run_query", "input": { "sql": "SELECT 1" } },
            ])
        );

        let mut cut = ResponsesStream::default();
        cut.event(&json!({ "type": "response.incomplete", "response": { "status": "incomplete", "incomplete_details": { "reason": "max_output_tokens" } } }), &mut |_| {}).unwrap();
        assert_eq!(cut.turn().stop_reason, "max_tokens");
        let failed = ResponsesStream::default().event(&json!({ "type": "response.failed", "response": { "error": { "message": "modèle inconnu" } } }), &mut |_| {});
        assert_eq!(failed, Err("modèle inconnu".into()));
    }

    #[test]
    fn partial_json_closes() {
        assert_eq!(partial_parse(r#"{"a":[1,2"#), json!({ "a": [1, 2] }));
        assert_eq!(partial_parse(r#"{"a":"x"#), json!({ "a": "x" }));
    }
}
