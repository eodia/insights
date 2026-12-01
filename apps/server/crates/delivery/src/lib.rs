//! Diffusion : abonnements (e-mail, Teams, Slack), alertes sur seuils, canaux, rendu PDF/PNG
//! par Gotenberg, liens de partage, pages publiques et intégrations signées.
//!
//! Routes : `GET /api/v1/delivery`, `/api/v1/subscriptions` (+ `:id`, `:id/send`),
//! `/api/v1/alerts` (+ `:id`, `:id/check`), `GET /api/public/files/:id/:file`,
//! `/api/v1/share-links` (+ `:kind/:id`, `:id`), `/api/public/links/:token` (+ `run`,
//! `cards/:card/run`), `/api/public/embed` (+ `run`). Jobs `deliver_subscription` et
//! `check_alert` ; chaque minute, les abonnements et alertes échus ; toutes les 6 h, la purge.
//! Le résumé d'une carte par lien public (`…/cards/:card/summary`) est servi par `eodia_ai`.

// Le graphe des crates (README, « Contribuer à la migration ») : ces domaines sont en dessous.
use eodia_admin as _;

pub mod alerts;
pub mod channels;
pub mod digest;
pub mod intl;
pub mod links;
pub mod render;
pub mod schedule;
pub mod subscriptions;
pub mod words;

use axum::body::Body;
use axum::extract::{Path, Request, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::Response;
use axum::routing::{get, patch, post, put};
use eodia_base::http::{json, json_status, ok};
use eodia_base::jobs::{enqueue, Enqueue, Jobs};
use eodia_base::mailer::mail_enabled;
use eodia_base::{ApiResult, AppError, Input, MaybeActor, Shared, ValidJson, ValidQuery};
use eodia_contracts::schemas::{ALERT_INPUT, SUBSCRIPTION_INPUT};
use eodia_contracts::zod::{any, array, boolean, enumeration, object, record, string, Schema};
use eodia_query::engine::{self, CardRun, Failure, Outcome, QuestionRun};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::collections::HashSet;
use std::sync::{LazyLock, Mutex};
use std::time::Instant;
use subscriptions::js_string;

fn answer(r: Outcome<Map<String, Value>>) -> ApiResult {
    match r {
        Ok(v) => Ok(json(&v)),
        Err(Failure::App(e)) => Err(e),
    }
}

/// The body validated, then the caller — as Node validates before it asks who calls.
macro_rules! read {
    ($actor:expr, $req:expr, $schema:expr) => {{
        let body = match ValidJson::read($req, &$schema).await {
            Ok(v) => v,
            Err(refusal) => return Ok(refusal),
        };
        (body, $actor.required()?)
    }};
}

/// The validated body of a public route.
macro_rules! body {
    ($req:expr, $schema:expr) => {
        match ValidJson::read($req, &$schema).await {
            Ok(v) => v,
            Err(refusal) => return Ok(refusal),
        }
    };
}

/// `c.json({ error }, 404)`: said as is, never translated.
fn raw_not_found(message: &str) -> Response {
    json_status(404, &json!({ "error": { "code": "NOT_FOUND", "message": message } }))
}

// ── Abonnements et alertes ──────────────────────────────────────────────────

static SEND: LazyLock<Schema> = LazyLock::new(|| object(vec![("only_me", boolean().default(json!(true)))]));

#[derive(Deserialize)]
pub struct DashboardQuery {
    dashboard: Option<String>,
}

impl Input for DashboardQuery {
    fn schema() -> &'static Schema {
        static S: LazyLock<Schema> = LazyLock::new(|| object(vec![("dashboard", string().uuid().optional())]));
        &S
    }
}

#[derive(Deserialize)]
pub struct QuestionQuery {
    question: Option<String>,
}

impl Input for QuestionQuery {
    fn schema() -> &'static Schema {
        static S: LazyLock<Schema> = LazyLock::new(|| object(vec![("question", string().uuid().optional())]));
        &S
    }
}

/// `GET /api/v1/delivery`: what the instance can send.
async fn capabilities(State(st): State<Shared>, actor: MaybeActor) -> ApiResult {
    actor.required()?;
    Ok(json(&json!({ "email": mail_enabled(&st), "render": render::render_enabled(&st) })))
}

async fn subscriptions_list(State(st): State<Shared>, actor: MaybeActor, ValidQuery(q): ValidQuery<DashboardQuery>) -> ApiResult {
    let actor = actor.required()?;
    let dashboard = q.dashboard.filter(|d| !d.is_empty());
    Ok(json(&subscriptions::list_subscriptions(&st, &actor, dashboard.as_deref()).await?))
}

async fn subscription_create(State(st): State<Shared>, actor: MaybeActor, req: Request) -> ApiResult {
    let (body, actor) = read!(actor, req, SUBSCRIPTION_INPUT);
    Ok(json(&subscriptions::save_subscription(&st, &actor, &body, None).await?))
}

async fn subscription_update(State(st): State<Shared>, Path(id): Path<String>, actor: MaybeActor, req: Request) -> ApiResult {
    let (body, actor) = read!(actor, req, SUBSCRIPTION_INPUT);
    Ok(json(&subscriptions::save_subscription(&st, &actor, &body, Some(&id)).await?))
}

async fn subscription_delete(State(st): State<Shared>, Path(id): Path<String>, actor: MaybeActor) -> ApiResult {
    let actor = actor.required()?;
    subscriptions::delete_subscription(&st, &actor, &id).await?;
    Ok(ok())
}

/// `POST /api/v1/subscriptions/:id/send`: a trial waits for its result; a real sending goes to
/// the worker.
async fn subscription_send(State(st): State<Shared>, Path(id): Path<String>, actor: MaybeActor, req: Request) -> ApiResult {
    let (body, actor) = read!(actor, req, SEND);
    // Checks the subscription is one's own (or one's to manage) before sending anything.
    let mine = subscriptions::list_subscriptions(&st, &actor, None).await?;
    if !mine.iter().any(|s| s["id"].as_str() == Some(id.as_str())) {
        return Ok(raw_not_found("Abonnement introuvable."));
    }
    if body["only_me"].as_bool().unwrap_or(true) {
        return Ok(json(&subscriptions::deliver_subscription(&st, &id, Some(&actor.user_id)).await?));
    }
    let job = enqueue(
        &st,
        "deliver_subscription",
        &json!({ "id": id }),
        Enqueue { dedupe: Some(format!("subscription:{id}")), created_by: Some(actor.user_id.clone()), ..Default::default() },
    )
    .await?;
    Ok(json(&json!({ "job": job })))
}

async fn alerts_list(State(st): State<Shared>, actor: MaybeActor, ValidQuery(q): ValidQuery<QuestionQuery>) -> ApiResult {
    let actor = actor.required()?;
    let question = q.question.filter(|d| !d.is_empty());
    Ok(json(&alerts::list_alerts(&st, &actor, question.as_deref()).await?))
}

async fn alert_create(State(st): State<Shared>, actor: MaybeActor, req: Request) -> ApiResult {
    let (body, actor) = read!(actor, req, ALERT_INPUT);
    Ok(json(&alerts::save_alert(&st, &actor, &body, None).await?))
}

async fn alert_update(State(st): State<Shared>, Path(id): Path<String>, actor: MaybeActor, req: Request) -> ApiResult {
    let (body, actor) = read!(actor, req, ALERT_INPUT);
    Ok(json(&alerts::save_alert(&st, &actor, &body, Some(&id)).await?))
}

async fn alert_delete(State(st): State<Shared>, Path(id): Path<String>, actor: MaybeActor) -> ApiResult {
    let actor = actor.required()?;
    alerts::delete_alert(&st, &actor, &id).await?;
    Ok(ok())
}

/// `POST /api/v1/alerts/:id/check`: checked now, and said if it holds.
async fn alert_check(State(st): State<Shared>, Path(id): Path<String>, actor: MaybeActor) -> ApiResult {
    let actor = actor.required()?;
    if !alerts::list_alerts(&st, &actor, None).await?.iter().any(|a| a["id"].as_str() == Some(id.as_str())) {
        return Ok(raw_not_found("Alerte introuvable."));
    }
    Ok(json(&alerts::check_alert(&st, &id, true).await?))
}

/// `GET /api/public/files/:id/:file`: a picture or a PDF a channel shows by its address.
async fn channel_file(State(st): State<Shared>, Path((id, file)): Path<(String, String)>) -> ApiResult {
    let token = file.strip_suffix(".png").or_else(|| file.strip_suffix(".pdf")).unwrap_or(&file);
    let Some((mime, data)) = channels::read_file(&st, &id, token).await? else {
        return Ok(raw_not_found("Fichier introuvable ou expiré."));
    };
    let mut res = Response::new(Body::from(data));
    *res.status_mut() = StatusCode::OK;
    if let Ok(v) = HeaderValue::from_str(&mime) {
        res.headers_mut().insert(header::CONTENT_TYPE, v);
    }
    res.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("private, max-age=86400"));
    Ok(res)
}

// ── Partage ─────────────────────────────────────────────────────────────────

fn link_fields() -> Vec<(&'static str, Schema)> {
    vec![
        ("audience", enumeration(&["public", "members"])),
        ("groups", array(string()).optional()),
        ("can_embed", boolean().optional()),
        ("locked_parameters", record(string(), any()).optional()),
    ]
}

static LINK_INPUT: LazyLock<Schema> = LazyLock::new(|| {
    let mut fields = vec![("item_kind", enumeration(&["question", "dashboard"])), ("item_id", string())];
    fields.extend(link_fields());
    object(fields)
});
static LINK_PATCH: LazyLock<Schema> = LazyLock::new(|| object(link_fields()).partial());

fn public_run_fields() -> Vec<(&'static str, Schema)> {
    vec![
        ("values", record(string(), any()).optional()),
        ("parameters", record(string(), any()).optional()),
        ("stale", boolean().optional()),
    ]
}

static PUBLIC_RUN: LazyLock<Schema> = LazyLock::new(|| object(public_run_fields()));
static EMBED_RUN: LazyLock<Schema> = LazyLock::new(|| object(public_run_fields()).extend(vec![("token", string()), ("card", string().optional())]));

#[derive(Deserialize)]
pub struct EmbedQuery {
    token: String,
}

impl Input for EmbedQuery {
    fn schema() -> &'static Schema {
        static S: LazyLock<Schema> = LazyLock::new(|| object(vec![("token", string())]));
        &S
    }
}

async fn links_list(State(st): State<Shared>, Path((kind, id)): Path<(String, String)>, actor: MaybeActor) -> ApiResult {
    let actor = actor.required()?;
    Ok(json(&links::list_share_links(&st, &actor, &kind, &id).await?))
}

async fn link_create(State(st): State<Shared>, actor: MaybeActor, req: Request) -> ApiResult {
    let (body, actor) = read!(actor, req, LINK_INPUT);
    Ok(json(&links::create_share_link(&st, &actor, &body).await?))
}

async fn link_update(State(st): State<Shared>, Path(id): Path<String>, actor: MaybeActor, req: Request) -> ApiResult {
    let (body, actor) = read!(actor, req, LINK_PATCH);
    Ok(json(&links::update_share_link(&st, &actor, &id, &body).await?))
}

async fn link_revoke(State(st): State<Shared>, Path(id): Path<String>, actor: MaybeActor) -> ApiResult {
    let actor = actor.required()?;
    links::revoke_share_link(&st, &actor, &id).await?;
    Ok(ok())
}

async fn shared(State(st): State<Shared>, Path(token): Path<String>, viewer: MaybeActor) -> ApiResult {
    Ok(json(&links::shared_content(&st, &token, viewer.0.as_ref()).await?))
}

fn object_of(body: &Value, key: &str) -> Map<String, Value> {
    body.get(key).and_then(Value::as_object).cloned().unwrap_or_default()
}

fn stale(body: &Value) -> bool {
    body.get("stale").and_then(Value::as_bool) == Some(true)
}

/// `{ ...input.parameters, ...locked }` as a run reads it.
fn question_run(input: &Value, locked: &Map<String, Value>) -> QuestionRun {
    let mut values = object_of(input, "parameters");
    for (k, v) in locked {
        values.insert(k.clone(), v.clone());
    }
    QuestionRun { parameters: engine::values_of(&values), origin: Some("share"), stale: stale(input), ..Default::default() }
}

async fn shared_card_run(State(st): State<Shared>, Path((token, card)): Path<(String, String)>, viewer: MaybeActor, req: Request) -> ApiResult {
    let body = body!(req, PUBLIC_RUN);
    let link = links::open_share_link(&st, &token, viewer.0.as_ref()).await?;
    if link.kind != "dashboard" {
        return Err(AppError::new("NOT_FOUND", "Carte introuvable."));
    }
    let opts = CardRun { origin: Some("share"), locked: link.locked.clone(), stale: stale(&body), ..Default::default() };
    answer(engine::run_card(&st, &link.actor, &link.item_id, &card, &object_of(&body, "values"), opts).await)
}

async fn shared_question_run(State(st): State<Shared>, Path(token): Path<String>, viewer: MaybeActor, req: Request) -> ApiResult {
    let body = body!(req, PUBLIC_RUN);
    let link = links::open_share_link(&st, &token, viewer.0.as_ref()).await?;
    if link.kind != "question" {
        return Err(AppError::new("NOT_FOUND", "Question introuvable."));
    }
    let opts = question_run(&body, &link.locked);
    answer(engine::run_question(&st, &link.actor, &link.item_id, opts).await)
}

/// A claim's resource, when JavaScript would take it (`claims.resource.dashboard`).
fn resource(claims: &Map<String, Value>, kind: &str) -> Result<Option<String>, AppError> {
    let r = match claims.get("resource") {
        None | Some(Value::Null) => return Err(eodia_base::error::internal(format!("TypeError: Cannot read properties of undefined (reading '{kind}')"))),
        Some(r) => r,
    };
    Ok(match r.get(kind) {
        None | Some(Value::Null) | Some(Value::Bool(false)) => None,
        Some(Value::String(s)) if s.is_empty() => None,
        Some(Value::Number(n)) if n.as_f64() == Some(0.0) => None,
        Some(v) => Some(js_string(v)),
    })
}

/// `GET /api/public/embed?token=`: the content a signed embed shows.
async fn embed(State(st): State<Shared>, ValidQuery(q): ValidQuery<EmbedQuery>) -> ApiResult {
    let opened = links::open_embed(&st, &q.token).await?;
    if let Some(d) = resource(&opened.claims, "dashboard")? {
        let locked: HashSet<String> = object_of(&Value::Object(opened.claims.clone()), "params").keys().cloned().collect();
        let d = eodia_content::get_dashboard(&st, &opened.actor, &d).await?;
        let d = links::with_questions(&st, &opened.actor, d).await;
        return Ok(json(&json!({ "dashboard": links::for_viewing(d, &locked) })));
    }
    if let Some(qid) = resource(&opened.claims, "question")? {
        let q = eodia_content::get_question(&st, &opened.actor, &qid).await?;
        return Ok(json(&json!({ "question": { "id": q["id"], "name": q["name"], "description": q["description"], "visualization": q["visualization"] } })));
    }
    Err(AppError::new("NOT_FOUND", "Ressource absente du jeton."))
}

/// `POST /api/public/embed/run`: a card or a question of a signed embed.
async fn embed_run(State(st): State<Shared>, req: Request) -> ApiResult {
    let body = body!(req, EMBED_RUN);
    let token = body["token"].as_str().unwrap_or("").to_string();
    let opened = links::open_embed(&st, &token).await?;
    let locked = object_of(&Value::Object(opened.claims.clone()), "params");
    let dashboard = resource(&opened.claims, "dashboard")?;
    let card = body.get("card").and_then(Value::as_str).filter(|c| !c.is_empty());
    if let (Some(d), Some(card)) = (dashboard, card) {
        let opts = CardRun { origin: Some("share"), locked, stale: stale(&body), ..Default::default() };
        return answer(engine::run_card(&st, &opened.actor, &d, card, &object_of(&body, "values"), opts).await);
    }
    if let Some(q) = resource(&opened.claims, "question")? {
        let opts = question_run(&body, &locked);
        return answer(engine::run_question(&st, &opened.actor, &q, opts).await);
    }
    Err(AppError::new("NOT_FOUND", "Ressource absente du jeton."))
}

/// Les routes `/api/…` natives de ce domaine.
pub fn routes() -> axum::Router<Shared> {
    axum::Router::new()
        .route("/api/v1/delivery", get(capabilities))
        .route("/api/v1/subscriptions", get(subscriptions_list).post(subscription_create))
        .route("/api/v1/subscriptions/{id}", put(subscription_update).delete(subscription_delete))
        .route("/api/v1/subscriptions/{id}/send", post(subscription_send))
        .route("/api/v1/alerts", get(alerts_list).post(alert_create))
        .route("/api/v1/alerts/{id}", put(alert_update).delete(alert_delete))
        .route("/api/v1/alerts/{id}/check", post(alert_check))
        .route("/api/public/files/{id}/{file}", get(channel_file))
        .route("/api/v1/share-links", post(link_create))
        .route("/api/v1/share-links/{id}", patch(link_update).delete(link_revoke))
        .route("/api/v1/share-links/{kind}/{id}", get(links_list))
        .route("/api/public/links/{token}", get(shared))
        .route("/api/public/links/{token}/run", post(shared_question_run))
        .route("/api/public/links/{token}/cards/{card}/run", post(shared_card_run))
        .route("/api/public/embed", get(embed))
        .route("/api/public/embed/run", post(embed_run))
}

fn tick_due(last: &Mutex<Option<Instant>>, every_secs: u64) -> bool {
    let mut last = last.lock().unwrap();
    if last.is_some_and(|t| t.elapsed().as_secs() < every_secs) {
        return false;
    }
    *last = Some(Instant::now());
    true
}

/// Subscriptions and alerts whose time has come, every minute; old deliveries and channel
/// pictures purged every six hours (`housekeeping` in `packages/core/src/index.ts`).
async fn housekeeping(st: Shared) {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    static LAST_PURGE: Mutex<Option<Instant>> = Mutex::new(None);
    if !tick_due(&LAST, 60) {
        return;
    }
    let _ = subscriptions::schedule_due_subscriptions(&st).await;
    let _ = alerts::schedule_due_alerts(&st).await;
    if tick_due(&LAST_PURGE, 6 * 3600) {
        let _ = alerts::purge_deliveries(&st).await;
    }
}

/// Les jobs de ce domaine et ses tâches périodiques (voir `eodia_base::jobs`).
pub fn jobs() -> Jobs {
    Jobs::new()
        .handle("deliver_subscription", |st, payload, _progress, _stop| async move {
            let id = payload.get("id").map(js_string).unwrap_or_else(|| "undefined".into());
            let only_to = payload.get("only_to").and_then(Value::as_str).map(String::from);
            subscriptions::deliver_subscription(&st, &id, only_to.as_deref()).await.map_err(|e| e.message)
        })
        .handle("check_alert", |st, payload, _progress, _stop| async move {
            let id = payload.get("id").map(js_string).unwrap_or_else(|| "undefined".into());
            let force = payload.get("force").and_then(Value::as_bool) == Some(true);
            alerts::check_alert(&st, &id, force).await.map_err(|e| e.message)
        })
        .every_tick("abonnements et alertes", housekeeping)
}
