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
use eodia_contracts::zod::{any, array, boolean, enumeration, number, object, record, string, unknown, Schema};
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
pub mod knowledge;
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

static SKILL_INPUT: LazyLock<Schema> = LazyLock::new(|| {
    object(vec![
        ("name", string().trim().min(1).max(80)),
        ("description", string().max(500).default(json!(""))),
        ("instructions", string().max(20_000).default(json!(""))),
        ("enabled", boolean().default(json!(true))),
    ])
});

static TERM_INPUT: LazyLock<Schema> = LazyLock::new(|| {
    object(vec![
        ("term", string().trim().min(1).max(120)),
        ("synonyms", array(string().max(120)).max(30).default(json!([]))),
        ("definition", string().max(2000).default(json!(""))),
        ("refs", array(object(vec![("kind", enumeration(&["column", "metric"])), ("id", string().uuid())])).max(20).default(json!([]))),
    ])
});

static FEEDBACK_INPUT: LazyLock<Schema> = LazyLock::new(|| {
    object(vec![
        ("turn", number().int().min(0).max(10_000)),
        ("rating", number().int().min(-1).max(1)),
        ("comment", string().max(2000).default(json!(""))),
    ])
});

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
    // `no-transform`: a relay that compresses (Next's) would hold the events until the end.
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache, no-transform"));
    h.insert("x-accel-buffering", HeaderValue::from_static("no"));
    h.insert(header::CONNECTION, HeaderValue::from_static("keep-alive"));
    Ok(res)
}

/// `POST /api/v1/copilot/captures/:id`: the browser's picture of the screen, for the turn that
/// asked for it — `{ image: "data:image/…;base64,…" }`, or `{ error }` when it could not take it.
async fn capture_route(actor: MaybeActor, Path(id): Path<String>, req: Request) -> ApiResult {
    let actor = actor.required()?;
    let limit = copilot::MAX_CAPTURE_BYTES.div_ceil(3) * 4 + 1024;
    let bytes = to_bytes(req.into_body(), limit).await.map_err(|_| invalid("Capture trop lourde (5 Mo au plus).", None))?;
    let body: Value = serde_json::from_slice(&bytes).map_err(|_| invalid("Capture invalide.", None))?;
    let capture = match (body.get("image").and_then(Value::as_str), body.get("error").and_then(Value::as_str)) {
        (Some(image), _) => {
            let (head, data) = image.split_once(";base64,").ok_or_else(|| invalid("Capture invalide.", None))?;
            let media = head.strip_prefix("data:").filter(|m| ["image/png", "image/jpeg", "image/webp"].contains(m));
            Ok((media.ok_or_else(|| invalid("Capture invalide.", None))?.to_string(), data.to_string()))
        }
        (None, Some(e)) => Err(providers::utf16_prefix(e, 300)),
        (None, None) => return Err(invalid("Capture invalide.", None)),
    };
    if !copilot::deliver_capture(&actor.user_id, &id, capture) {
        return Err(eodia_base::AppError::new("NOT_FOUND", "Aucune capture n'est attendue."));
    }
    Ok(ok())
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

/// `POST /api/v1/copilot/conversations/:id/feedback`: 👍 (1), 👎 (-1), or taken back (0).
async fn feedback_route(State(st): State<Shared>, actor: MaybeActor, Path(id): Path<String>, req: Request) -> ApiResult {
    let body = body!(req, FEEDBACK_INPUT);
    let actor = actor.required()?;
    if !copilot::is_uuid(&id) {
        return Err(eodia_base::error::not_found(Some("Conversation introuvable.")));
    }
    let turn = body["turn"].as_f64().unwrap_or(0.0) as usize;
    let rating = body["rating"].as_f64().unwrap_or(0.0) as i64;
    knowledge::rate_answer(&st, &actor, &id, turn, rating, body["comment"].as_str().unwrap_or("")).await?;
    Ok(ok())
}

#[derive(serde::Deserialize)]
struct FeedbackQuery {
    rating: Option<i64>,
    skill: Option<String>,
}

/// `GET /api/v1/ai/feedback`: what the administrators read.
async fn feedback_list(State(st): State<Shared>, actor: MaybeActor, axum::extract::Query(q): axum::extract::Query<FeedbackQuery>) -> ApiResult {
    let actor = actor.required()?;
    let skill = q.skill.as_deref().filter(|s| !s.is_empty());
    Ok(json(&knowledge::list_feedback(&st, &actor, q.rating.filter(|r| *r != 0), skill).await?))
}

async fn feedback_delete(State(st): State<Shared>, actor: MaybeActor, Path(id): Path<String>) -> ApiResult {
    let actor = actor.required()?;
    knowledge::delete_feedback(&st, &actor, &uuid_or_missing(&id, "Avis introuvable.")?).await?;
    Ok(ok())
}

/// A path's id, refused as missing when it is not a uuid (PostgreSQL would refuse it worse).
fn uuid_or_missing(id: &str, message: &str) -> Result<String, eodia_base::AppError> {
    if copilot::is_uuid(id) {
        Ok(id.to_string())
    } else {
        Err(eodia_base::error::not_found(Some(message)))
    }
}

async fn skills_list(State(st): State<Shared>, actor: MaybeActor) -> ApiResult {
    let actor = actor.required()?;
    Ok(json(&knowledge::list_skills(&st, &actor).await?))
}

async fn skill_create(State(st): State<Shared>, actor: MaybeActor, req: Request) -> ApiResult {
    let body = body!(req, SKILL_INPUT);
    let actor = actor.required()?;
    Ok(json(&knowledge::save_skill(&st, &actor, None, &body).await?))
}

async fn skill_update(State(st): State<Shared>, actor: MaybeActor, Path(id): Path<String>, req: Request) -> ApiResult {
    let body = body!(req, SKILL_INPUT);
    let actor = actor.required()?;
    let id = uuid_or_missing(&id, "Compétence introuvable.")?;
    Ok(json(&knowledge::save_skill(&st, &actor, Some(&id), &body).await?))
}

async fn skill_delete(State(st): State<Shared>, actor: MaybeActor, Path(id): Path<String>) -> ApiResult {
    let actor = actor.required()?;
    knowledge::delete_skill(&st, &actor, &uuid_or_missing(&id, "Compétence introuvable.")?).await?;
    Ok(ok())
}

async fn glossary_list(State(st): State<Shared>, actor: MaybeActor) -> ApiResult {
    let actor = actor.required()?;
    Ok(json(&knowledge::list_glossary(&st, &actor).await?))
}

async fn term_create(State(st): State<Shared>, actor: MaybeActor, req: Request) -> ApiResult {
    let body = body!(req, TERM_INPUT);
    let actor = actor.required()?;
    Ok(json(&knowledge::save_term(&st, &actor, None, &body).await?))
}

async fn term_update(State(st): State<Shared>, actor: MaybeActor, Path(id): Path<String>, req: Request) -> ApiResult {
    let body = body!(req, TERM_INPUT);
    let actor = actor.required()?;
    let id = uuid_or_missing(&id, "Terme introuvable.")?;
    Ok(json(&knowledge::save_term(&st, &actor, Some(&id), &body).await?))
}

async fn term_delete(State(st): State<Shared>, actor: MaybeActor, Path(id): Path<String>) -> ApiResult {
    let actor = actor.required()?;
    knowledge::delete_term(&st, &actor, &uuid_or_missing(&id, "Terme introuvable.")?).await?;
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
        .route("/api/v1/copilot/captures/{id}", post(capture_route))
        .route("/api/v1/copilot/conversations", get(conversations_route))
        .route("/api/v1/copilot/conversations/{id}", get(conversation_read).patch(conversation_rename).delete(conversation_delete))
        .route("/api/v1/copilot/conversations/{id}/feedback", post(feedback_route))
        .route("/api/v1/ai/feedback", get(feedback_list))
        .route("/api/v1/ai/feedback/{id}", axum::routing::delete(feedback_delete))
        .route("/api/v1/ai/skills", get(skills_list).post(skill_create))
        .route("/api/v1/ai/skills/{id}", axum::routing::patch(skill_update).delete(skill_delete))
        .route("/api/v1/ai/glossary", get(glossary_list).post(term_create))
        .route("/api/v1/ai/glossary/{id}", axum::routing::patch(term_update).delete(term_delete))
        .route("/api/v1/dashboards/{id}/cards/{card}/summary", post(summary_route))
        .route("/api/public/links/{token}/cards/{card}/summary", post(shared_summary_route))
        .route("/api/v1/explain", post(explain_route))
        .route("/api/v1/performance/advice", post(advice_route))
}

/// Les jobs de ce domaine et ses tâches périodiques (voir `eodia_base::jobs`) : l'IA n'en a pas.
pub fn jobs() -> eodia_base::jobs::Jobs {
    eodia_base::jobs::Jobs::new()
}
