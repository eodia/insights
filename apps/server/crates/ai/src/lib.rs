//! Intelligence artificielle : copilote (SSE), conversations, résumés de cartes, « Pourquoi ça
//! bouge ? » et conseils de performance (`packages/core/src/ai/*`, `query/explain.ts`,
//! `adviseQuery` de `query/performance.ts`, routes de `sharing.ts` et `content.ts`).
//!
//! Toute donnée lue par l'IA l'est par le moteur de requêtes, sous l'identité de la personne :
//! le modèle ne voit que ce qu'elle a le droit de voir. Le serveur MCP (`apps/mcp`) n'est pas
//! porté : voir le README.

use std::convert::Infallible;
use std::sync::LazyLock;

use axum::body::{to_bytes, Body, Bytes};
use axum::extract::{Path, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::Response;
use axum::routing::{get, post};
use eodia_base::error::invalid;
use eodia_base::http::{json, ok};
use eodia_base::i18n::{localize, request_locale, Locale};
use eodia_base::jsnum::js_json;
use eodia_base::{ApiResult, MaybeActor, Shared, ValidJson};
use eodia_contracts::schemas::EXPLAIN_INPUT;
use eodia_contracts::zod::{any, array, boolean, object, record, string, unknown, Schema};
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

// Le graphe des crates (README, « Contribuer à la migration ») : ces domaines sont en dessous.
use eodia_content as _;
use eodia_sources as _;

pub mod advice;
pub mod attachments;
pub mod conversations;
pub mod copilot;
pub mod explain;
pub mod intl;
pub mod pdf;
pub mod providers;
pub mod summary;

use attachments::{MAX_ATTACHMENTS, MAX_ATTACHMENT_BYTES};
use copilot::{copilot_turn, stringify, TurnInput};

macro_rules! body {
    ($req:expr, $schema:expr) => {
        match ValidJson::read($req, &$schema).await {
            Ok(v) => v,
            Err(refusal) => return Ok(refusal),
        }
    };
}

static COPILOT_INPUT: LazyLock<Schema> = LazyLock::new(|| {
    object(vec![
        ("conversation", string().nullable().optional()),
        // Empty when files alone are sent: « what does this say? » goes without saying.
        ("message", string().max(8000).default(json!(""))),
        ("allow_run", boolean().nullable().optional()),
        ("resume", boolean().nullable().optional()),
        ("context", record(string(), any()).nullable().optional()),
        (
            "attachments",
            array(object(vec![
                ("name", string().min(1).max(255)),
                ("type", string().max(200).nullable().optional()),
                ("data", string().max(((MAX_ATTACHMENT_BYTES * 4).div_ceil(3) + 4) as f64)),
            ]))
            .max(MAX_ATTACHMENTS as f64)
            .nullable()
            .optional(),
        ),
    ])
});

static CONVERSATION_PATCH: LazyLock<Schema> = LazyLock::new(|| object(vec![("title", string().trim().min(1).max(120))]));

static CARD_SUMMARY_RUN: LazyLock<Schema> = LazyLock::new(|| {
    object(vec![
        ("values", record(string(), any()).optional()),
        ("fresh", boolean().optional()),
        ("card", record(string(), unknown()).optional()),
    ])
});

static ADVICE_INPUT: LazyLock<Schema> = LazyLock::new(|| object(vec![("sql", string().min(1).max(200_000))]));

fn locale_of(headers: &HeaderMap) -> Locale {
    let h = |k: header::HeaderName| headers.get(k).and_then(|v| v.to_str().ok());
    request_locale(h(header::COOKIE), h(header::ACCEPT_LANGUAGE))
}

fn locale_code(l: Locale) -> &'static str {
    match l {
        Locale::Fr => "fr",
        Locale::En => "en",
        Locale::Es => "es",
    }
}

/// `writeSSE`: one event of the stream.
fn sse(event: &Value) -> Bytes {
    let kind = event.get("type").and_then(Value::as_str).unwrap_or("");
    Bytes::from(format!("event: {kind}\ndata: {}\n\n", stringify(event)))
}

/// `POST /api/v1/copilot`: one turn of a conversation, in Server-Sent Events. Once the stream is
/// open, every error is an `error` event; the person leaving cancels the provider's call.
async fn copilot_route(State(st): State<Shared>, actor: MaybeActor, req: Request) -> ApiResult {
    let actor = actor.required()?;
    let locale = locale_of(req.headers());
    let bytes = to_bytes(req.into_body(), usize::MAX).await.unwrap_or_default();
    let raw = serde_json::from_slice::<Value>(&bytes).map(js_json).unwrap_or(Value::Null);
    let input = match COPILOT_INPUT.parse(&raw) {
        Ok(v) => v,
        Err(issues) => {
            let files = issues.iter().any(|i| i.pointer("/path/0").and_then(Value::as_str) == Some("attachments"));
            let message = if files {
                format!("{MAX_ATTACHMENTS} pièces jointes au plus par message, de 10 Mo chacune.")
            } else {
                "Message invalide.".to_string()
            };
            return Err(invalid(message, None));
        }
    };
    let message = input["message"].as_str().unwrap_or("").to_string();
    let files: Vec<Value> = input.get("attachments").and_then(Value::as_array).cloned().unwrap_or_default();
    let resume = input.get("resume").and_then(Value::as_bool).unwrap_or(false);
    if !resume && attachments::js_trim(&message).is_empty() && files.is_empty() {
        return Err(invalid("Message invalide.", None));
    }
    let conversation = input.get("conversation").and_then(Value::as_str).filter(|c| !c.is_empty()).map(String::from);
    if resume && conversation.is_none() {
        return Err(invalid("Rien à reprendre dans cette conversation.", None));
    }
    let turn = TurnInput {
        conversation,
        context: input.get("context").filter(|c| !c.is_null()).cloned().unwrap_or_else(|| json!({ "kind": "general" })),
        message,
        allow_run: input.get("allow_run").and_then(Value::as_bool).unwrap_or(false),
        attachments: files,
        resume,
    };

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Bytes>();
    let cancel = CancellationToken::new();
    let done = CancellationToken::new();
    {
        let (tx, cancel, done) = (tx.clone(), cancel.clone(), done.clone());
        tokio::spawn(async move {
            tokio::select! {
                _ = tx.closed() => cancel.cancel(),
                _ = done.cancelled() => {}
            }
        });
    }
    tokio::spawn(async move {
        let emit = |mut e: Value| {
            if e.get("type").and_then(Value::as_str) == Some("tool_result") {
                let summary = e.get("summary").and_then(Value::as_str).unwrap_or("").to_string();
                e["summary"] = json!(localize(&summary, locale));
            }
            let _ = tx.send(sse(&e));
        };
        if let Err(e) = copilot_turn(&st, &actor, turn, &emit, &cancel).await {
            let _ = tx.send(sse(&json!({ "type": "error", "message": localize(&e.message, locale) })));
        }
        done.cancel();
    });
    let stream = futures_util::stream::poll_fn(move |cx| rx.poll_recv(cx).map(|b| b.map(Ok::<_, Infallible>)));
    let mut res = Response::new(Body::from_stream(stream));
    *res.status_mut() = StatusCode::OK;
    let h = res.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/event-stream"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    h.insert(header::CONNECTION, HeaderValue::from_static("keep-alive"));
    Ok(res)
}

/// `GET /api/v1/copilot/info`: which model answers.
async fn info_route(State(st): State<Shared>) -> ApiResult {
    Ok(json(&conversations::assistant_info(&st.cfg.ai)))
}

#[derive(serde::Deserialize)]
struct KindQuery {
    kind: Option<String>,
}

/// `GET /api/v1/copilot/conversations`.
async fn conversations_route(
    State(st): State<Shared>,
    actor: MaybeActor,
    axum::extract::Query(q): axum::extract::Query<KindQuery>,
) -> ApiResult {
    let actor = actor.required()?;
    Ok(json(&conversations::list_conversations(&st, &actor, q.kind.as_deref()).await?))
}

/// `GET /api/v1/copilot/conversations/:id`.
async fn conversation_read(State(st): State<Shared>, actor: MaybeActor, Path(id): Path<String>) -> ApiResult {
    let actor = actor.required()?;
    Ok(json(&conversations::read_conversation(&st, &actor, &id).await?))
}

/// `PATCH /api/v1/copilot/conversations/:id`.
async fn conversation_rename(State(st): State<Shared>, actor: MaybeActor, Path(id): Path<String>, req: Request) -> ApiResult {
    let body = body!(req, CONVERSATION_PATCH);
    let actor = actor.required()?;
    conversations::rename_conversation(&st, &actor, &id, body["title"].as_str().unwrap_or("")).await?;
    Ok(ok())
}

/// `DELETE /api/v1/copilot/conversations/:id`.
async fn conversation_delete(State(st): State<Shared>, actor: MaybeActor, Path(id): Path<String>) -> ApiResult {
    let actor = actor.required()?;
    conversations::delete_conversation(&st, &actor, &id).await?;
    Ok(ok())
}

/// `POST /api/v1/dashboards/:id/cards/:card/summary`.
async fn summary_route(State(st): State<Shared>, actor: MaybeActor, Path((id, card)): Path<(String, String)>, req: Request) -> ApiResult {
    let locale = locale_code(locale_of(req.headers()));
    let body = body!(req, CARD_SUMMARY_RUN);
    let actor = actor.required()?;
    let values = body.get("values").and_then(Value::as_object).cloned().unwrap_or_default();
    let fresh = body.get("fresh").and_then(Value::as_bool).unwrap_or(false);
    let draft = body.get("card").filter(|c| c.is_object());
    let s = summary::summarize_card(&st, &actor, &id, &card, &values, locale, draft, fresh, None).await?;
    Ok(json(&json!({ "text": s.text, "at": s.at })))
}

static PUBLIC_RUN: LazyLock<Schema> = LazyLock::new(|| {
    object(vec![
        ("values", record(string(), any()).optional()),
        ("parameters", record(string(), any()).optional()),
        ("stale", boolean().optional()),
    ])
});

/// `POST /api/public/links/:token/cards/:card/summary`: a shared dashboard's summary, its locked
/// values over the visitor's.
async fn shared_summary_route(State(st): State<Shared>, viewer: MaybeActor, Path((token, card)): Path<(String, String)>, req: Request) -> ApiResult {
    let locale = locale_code(locale_of(req.headers()));
    let body = body!(req, PUBLIC_RUN);
    let link = eodia_delivery::links::open_share_link(&st, &token, viewer.0.as_ref()).await?;
    if link.kind != "dashboard" {
        return Err(eodia_base::AppError::new("NOT_FOUND", "Carte introuvable."));
    }
    let values = body.get("values").and_then(Value::as_object).cloned().unwrap_or_default();
    let s = summary::summarize_card(&st, &link.actor, &link.item_id, &card, &values, locale, None, false, Some(&link.locked)).await?;
    Ok(json(&json!({ "text": s.text, "at": s.at })))
}

/// `POST /api/v1/explain`.
async fn explain_route(State(st): State<Shared>, actor: MaybeActor, req: Request) -> ApiResult {
    let locale = locale_code(locale_of(req.headers()));
    let body = body!(req, EXPLAIN_INPUT);
    let actor = actor.required()?;
    Ok(json(&explain::explain_change(&st, &actor, &body, locale).await?))
}

/// `POST /api/v1/performance/advice`.
async fn advice_route(State(st): State<Shared>, actor: MaybeActor, req: Request) -> ApiResult {
    let locale = locale_code(locale_of(req.headers()));
    let body = body!(req, ADVICE_INPUT);
    let actor = actor.required()?;
    Ok(json(&advice::advise_query(&st, &actor, body["sql"].as_str().unwrap_or(""), locale).await?))
}

/// Les routes `/api/…` natives de ce domaine.
pub fn routes() -> axum::Router<Shared> {
    axum::Router::new()
        .route("/api/v1/copilot", post(copilot_route))
        .route("/api/v1/copilot/info", get(info_route))
        .route("/api/v1/copilot/conversations", get(conversations_route))
        .route("/api/v1/copilot/conversations/{id}", get(conversation_read).patch(conversation_rename).delete(conversation_delete))
        .route("/api/v1/dashboards/{id}/cards/{card}/summary", post(summary_route))
        .route("/api/public/links/{token}/cards/{card}/summary", post(shared_summary_route))
        .route("/api/v1/explain", post(explain_route))
        .route("/api/v1/performance/advice", post(advice_route))
}

/// Les jobs de ce domaine et ses tâches périodiques (voir `eodia_base::jobs`) : l'IA n'en a pas.
pub fn jobs() -> eodia_base::jobs::Jobs {
    eodia_base::jobs::Jobs::new()
}
