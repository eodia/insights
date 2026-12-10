//! Les routes HTTP du contenu (`apps/api/src/routes/content.ts`, hors exécution) : mêmes
//! chemins, mêmes statuts, même ordre de vérification — l'entrée validée avant l'identité.

use crate::{comments, folders, home, items, map_layers, notifications, themes, versions, views};
use axum::extract::{Path, Request, State};
use axum::http::Uri;
use axum::routing::{get, post, put};
use axum::Router;
use eodia_base::extract::check;
use eodia_base::http::{json, ok};
use eodia_base::{Actor, AppError, MaybeActor, Shared, ValidJson};
use eodia_contracts::schemas::{
    ANNOTATION_INPUT, CARD_COMMENT_INPUT, DASHBOARD_INPUT, DASHBOARD_PASTE, FOLDER_INPUT, HOME_LAYOUT, QUESTION_INPUT, SAVED_VIEW_INPUT, SHARE_INPUT,
    THEME_INPUT,
};
use eodia_contracts::zod::{any, array, boolean, enumeration, object, string, Schema};
use serde_json::{json, Map, Value};
use std::sync::LazyLock;

type ApiResult = Result<axum::response::Response, AppError>;

static CARD_MOVE: LazyLock<Schema> =
    LazyLock::new(|| object(vec![("dashboard", string().min(1).max(64)), ("tab", string().max(60).nullable().optional())]));
static SNIPPET_INPUT: LazyLock<Schema> = LazyLock::new(|| {
    object(vec![
        ("name", string().min(1).max(80)),
        ("description", string().max(500).nullable().optional()),
        ("content", string().min(1).max(50_000)),
    ])
});
static NOTIFICATIONS_READ: LazyLock<Schema> = LazyLock::new(|| object(vec![("ids", array(string().uuid()).max(200).optional())]));
static HOME_LAYOUT_PUT: LazyLock<Schema> = LazyLock::new(|| object(vec![("layout", HOME_LAYOUT.clone().nullable())]));
static BOOKMARK_ORDER: LazyLock<Schema> = LazyLock::new(|| object(vec![("ids", array(string().uuid()).max(500))]));
static BOOKMARK: LazyLock<Schema> = LazyLock::new(|| {
    object(vec![
        ("kind", enumeration(&["question", "model", "metric", "dashboard", "folder"])),
        ("id", string()),
        ("on", boolean()),
    ])
});
static FOLDER_PATCH: LazyLock<Schema> = LazyLock::new(|| FOLDER_INPUT.clone().partial().extend(vec![("archived", boolean().optional())]));
static QUESTION_PATCH: LazyLock<Schema> = LazyLock::new(|| QUESTION_INPUT.clone().partial().extend(vec![("archived", boolean().optional())]));
static DASHBOARD_PATCH: LazyLock<Schema> = LazyLock::new(|| {
    DASHBOARD_INPUT.clone().partial().extend(vec![
        ("archived", boolean().optional()),
        ("status", enumeration(&["draft", "in_progress", "validated"]).nullable().optional()),
    ])
});
static COPY: LazyLock<Schema> = LazyLock::new(|| object(vec![("folder", string().nullable().optional())]));
static THEME_PATCH: LazyLock<Schema> = LazyLock::new(|| THEME_INPUT.clone().partial());
static MAP_LAYER_INPUT: LazyLock<Schema> = LazyLock::new(|| {
    object(vec![
        ("name", string().trim().min(1).max(120)),
        ("source", enumeration(&["departements", "geojson"]).optional()),
        ("name_property", string().max(120).optional()),
        ("code_property", string().max(120).optional()),
        (
            "zones",
            array(object(vec![
                ("id", string().min(1).max(64)),
                ("name", string().trim().min(1).max(120)),
                ("code", string().max(40).optional()),
                ("aliases", array(string().max(120)).max(30).optional()),
                ("departements", array(string().max(3)).max(110).optional()),
            ]))
            .max(500)
            .optional(),
        ),
        ("shape", any()),
    ])
});
static SEARCH_QUERY: LazyLock<Schema> =
    LazyLock::new(|| object(vec![("q", string().max(200)), ("kind", enumeration(&["question", "model", "metric", "dashboard"]).optional())]));

/// The body validated, then the caller — as Node validates before it asks who calls.
async fn body_and_actor(actor: MaybeActor, req: Request, schema: &Schema) -> Result<(Value, Actor), Box<ApiResult>> {
    let body = match ValidJson::read(req, schema).await {
        Ok(v) => v,
        Err(refusal) => return Err(Box::new(Ok(refusal))),
    };
    match actor.required() {
        Ok(a) => Ok((body, a)),
        Err(e) => Err(Box::new(Err(e))),
    }
}

macro_rules! read {
    ($actor:expr, $req:expr, $schema:expr) => {
        match body_and_actor($actor, $req, &$schema).await {
            Ok(x) => x,
            Err(r) => return *r,
        }
    };
}

/// The query string as Hono reads it: every value a string, the first one when repeated.
fn query_map(uri: &Uri) -> Map<String, Value> {
    let mut map = Map::new();
    for pair in uri.query().unwrap_or("").split('&').filter(|s| !s.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let dec = |s: &str| eodia_base::http::percent_decode(&s.replace('+', " ")).unwrap_or_else(|| s.to_string());
        map.entry(dec(k)).or_insert_with(|| Value::String(dec(v)));
    }
    map
}

// ── Snippets ────────────────────────────────────────────────────────────────

async fn snippets(State(st): State<Shared>, actor: Actor) -> ApiResult {
    Ok(json(&home::list_snippets(&st, &actor).await?))
}

async fn snippet_create(State(st): State<Shared>, actor: MaybeActor, req: Request) -> ApiResult {
    let (body, actor) = read!(actor, req, SNIPPET_INPUT);
    Ok(json(&home::save_snippet(&st, &actor, &body, None).await?))
}

async fn snippet_update(State(st): State<Shared>, Path(id): Path<String>, actor: MaybeActor, req: Request) -> ApiResult {
    let (body, actor) = read!(actor, req, SNIPPET_INPUT);
    Ok(json(&home::save_snippet(&st, &actor, &body, Some(&id)).await?))
}

async fn snippet_delete(State(st): State<Shared>, Path(id): Path<String>, actor: Actor) -> ApiResult {
    home::delete_snippet(&st, &actor, &id).await?;
    Ok(ok())
}

// ── Accueil, recherche, favoris ─────────────────────────────────────────────

async fn home_items(State(st): State<Shared>, actor: Actor) -> ApiResult {
    Ok(json(&folders::home_items(&st, &actor).await?))
}

async fn home_layout(State(st): State<Shared>, actor: Actor) -> ApiResult {
    Ok(json(&json!({ "layout": home::get_home_layout(&st, &actor).await? })))
}

async fn home_layout_put(State(st): State<Shared>, actor: MaybeActor, req: Request) -> ApiResult {
    let (body, actor) = read!(actor, req, HOME_LAYOUT_PUT);
    Ok(json(&json!({ "layout": home::save_home_layout(&st, &actor, &body["layout"]).await? })))
}

async fn search(State(st): State<Shared>, actor: MaybeActor, uri: Uri) -> ApiResult {
    let q = query_map(&uri);
    if let Err(refusal) = check(&SEARCH_QUERY, &Value::Object(q.clone())) {
        return Ok(refusal);
    }
    let actor = actor.required()?;
    let kind = q.get("kind").and_then(Value::as_str).filter(|k| !k.is_empty());
    let text = q.get("q").and_then(Value::as_str).unwrap_or("");
    // A kind is asked for by the pickers, which list every one of that kind and filter there.
    Ok(json(&folders::search(&st, &actor, text, if kind.is_some() { 1000 } else { 30 }, kind).await?))
}

async fn bookmark(State(st): State<Shared>, actor: MaybeActor, req: Request) -> ApiResult {
    let (b, actor) = read!(actor, req, BOOKMARK);
    folders::set_bookmark(&st, &actor, b["kind"].as_str().unwrap_or_default(), b["id"].as_str().unwrap_or_default(), b["on"] == true).await?;
    Ok(ok())
}

async fn bookmark_order(State(st): State<Shared>, actor: MaybeActor, req: Request) -> ApiResult {
    let (b, actor) = read!(actor, req, BOOKMARK_ORDER);
    folders::order_bookmarks(&st, &actor, b["ids"].as_array().map(Vec::as_slice).unwrap_or(&[])).await?;
    Ok(ok())
}

// ── Dossiers ────────────────────────────────────────────────────────────────

async fn folder_list(State(st): State<Shared>, actor: Actor) -> ApiResult {
    Ok(json(&folders::list_folders(&st, &actor).await?))
}

async fn folder_create(State(st): State<Shared>, actor: MaybeActor, req: Request) -> ApiResult {
    let (body, actor) = read!(actor, req, FOLDER_INPUT);
    Ok(json(&folders::create_folder(&st, &actor, &body).await?))
}

async fn folder_get(State(st): State<Shared>, Path(id): Path<String>, actor: Actor) -> ApiResult {
    Ok(json(&folders::get_folder(&st, &actor, &id).await?))
}

async fn folder_patch(State(st): State<Shared>, Path(id): Path<String>, actor: MaybeActor, req: Request) -> ApiResult {
    let (body, actor) = read!(actor, req, FOLDER_PATCH);
    Ok(json(&folders::update_folder(&st, &actor, &id, &body).await?))
}

async fn folder_contents(State(st): State<Shared>, Path(id): Path<String>, actor: Actor) -> ApiResult {
    Ok(json(&folders::folder_contents(&st, &actor, &id).await?))
}

async fn folder_delete(State(st): State<Shared>, Path(id): Path<String>, actor: MaybeActor, uri: Uri) -> ApiResult {
    let q = query_map(&uri);
    let mode = q.get("mode").and_then(Value::as_str).unwrap_or("");
    if mode != "move" && mode != "delete" {
        return Err(AppError::new("INVALID_INPUT", "Précisez mode=move ou mode=delete."));
    }
    let actor = actor.required()?;
    folders::delete_folder(&st, &actor, &id, mode).await?;
    Ok(ok())
}

async fn folder_items(State(st): State<Shared>, Path(id): Path<String>, actor: Actor) -> ApiResult {
    Ok(json(&folders::folder_items(&st, &actor, if id == "root" { None } else { Some(&id) }).await?))
}

// ── Thèmes ──────────────────────────────────────────────────────────────────

async fn theme_list(State(st): State<Shared>, actor: Actor) -> ApiResult {
    Ok(json(&themes::list_themes(&st, &actor).await?))
}

async fn theme_get(State(st): State<Shared>, Path(id): Path<String>, actor: Actor) -> ApiResult {
    Ok(json(&themes::get_theme(&st, &actor.workspace_id, &id).await?))
}

async fn theme_create(State(st): State<Shared>, actor: MaybeActor, req: Request) -> ApiResult {
    let (body, actor) = read!(actor, req, THEME_INPUT);
    Ok(json(&themes::create_theme(&st, &actor, &body).await?))
}

async fn theme_patch(State(st): State<Shared>, Path(id): Path<String>, actor: MaybeActor, req: Request) -> ApiResult {
    let (body, actor) = read!(actor, req, THEME_PATCH);
    Ok(json(&themes::update_theme(&st, &actor, &id, &body).await?))
}

async fn theme_delete(State(st): State<Shared>, Path(id): Path<String>, actor: Actor) -> ApiResult {
    themes::delete_theme(&st, &actor, &id).await?;
    Ok(ok())
}

// ── Découpages de cartes ────────────────────────────────────────────────────

/// A path's id, refused as missing when it is not a uuid (PostgreSQL would refuse it worse).
fn layer_id(id: &str) -> Result<&str, AppError> {
    let hex = |s: &str| s.chars().all(|c| c.is_ascii_hexdigit());
    let parts: Vec<&str> = id.split('-').collect();
    let lens = [8, 4, 4, 4, 12];
    if parts.len() == 5 && parts.iter().zip(lens).all(|(p, n)| p.len() == n && hex(p)) {
        Ok(id)
    } else {
        Err(eodia_base::error::not_found(Some("Découpage introuvable.")))
    }
}

async fn map_layer_list(State(st): State<Shared>, actor: Actor) -> ApiResult {
    Ok(json(&map_layers::list_layers(&st, &actor).await?))
}

async fn map_layer_create(State(st): State<Shared>, actor: MaybeActor, req: Request) -> ApiResult {
    let (body, actor) = read!(actor, req, MAP_LAYER_INPUT);
    Ok(json(&map_layers::save_layer(&st, &actor, None, &body).await?))
}

async fn map_layer_put(State(st): State<Shared>, Path(id): Path<String>, actor: MaybeActor, req: Request) -> ApiResult {
    let (body, actor) = read!(actor, req, MAP_LAYER_INPUT);
    Ok(json(&map_layers::save_layer(&st, &actor, Some(layer_id(&id)?), &body).await?))
}

/// GET /api/v1/map-layers/:id/geojson: the layer as a plain GeoJSON, to copy or edit elsewhere.
async fn map_layer_geojson(State(st): State<Shared>, Path(id): Path<String>, actor: Actor) -> ApiResult {
    Ok(json(&map_layers::layer_geojson(&st, &actor, layer_id(&id)?).await?))
}

async fn map_layer_delete(State(st): State<Shared>, Path(id): Path<String>, actor: Actor) -> ApiResult {
    map_layers::delete_layer(&st, &actor, layer_id(&id)?).await?;
    Ok(ok())
}

/// GET /api/public/map-layers/:id: contours and names only, by an unguessable id — as a
/// dashboard shared by link or embedded draws them, without an account.
async fn map_layer_shape(State(st): State<Shared>, Path(id): Path<String>) -> ApiResult {
    Ok(json(&map_layers::layer_shape(&st, layer_id(&id)?).await?))
}

// ── Partages ────────────────────────────────────────────────────────────────

async fn share_list(State(st): State<Shared>, Path((kind, id)): Path<(String, String)>, actor: Actor) -> ApiResult {
    Ok(json(&folders::list_shares(&st, &actor, &kind, &id).await?))
}

async fn share_add(State(st): State<Shared>, actor: MaybeActor, req: Request) -> ApiResult {
    let (body, actor) = read!(actor, req, SHARE_INPUT);
    folders::share(&st, &actor, &body).await?;
    Ok(ok())
}

async fn share_remove(State(st): State<Shared>, Path(id): Path<String>, actor: Actor) -> ApiResult {
    folders::unshare(&st, &actor, &id).await?;
    Ok(ok())
}

// ── Questions, modèles, métriques ───────────────────────────────────────────

async fn models(State(st): State<Shared>, actor: Actor) -> ApiResult {
    Ok(json(&items::list_by_type(&st, &actor, "model").await?))
}

async fn metrics(State(st): State<Shared>, actor: Actor) -> ApiResult {
    Ok(json(&items::list_by_type(&st, &actor, "metric").await?))
}

async fn question_create(State(st): State<Shared>, actor: MaybeActor, req: Request) -> ApiResult {
    let (body, actor) = read!(actor, req, QUESTION_INPUT);
    Ok(json(&items::create_question(&st, &actor, &body).await?))
}

async fn question_get(State(st): State<Shared>, Path(id): Path<String>, actor: Actor) -> ApiResult {
    let q = items::get_question(&st, &actor, &id).await?;
    let (st2, kind, qid) = (st.clone(), q["type"].as_str().unwrap_or("question").to_string(), q["id"].as_str().unwrap_or_default().to_string());
    tokio::spawn(async move {
        let _ = folders::record_view(&st2, &actor, &kind, &qid).await;
    });
    Ok(json(&q))
}

async fn question_patch(State(st): State<Shared>, Path(id): Path<String>, actor: MaybeActor, req: Request) -> ApiResult {
    let (body, actor) = read!(actor, req, QUESTION_PATCH);
    Ok(json(&items::update_question(&st, &actor, &id, &body).await?))
}

async fn question_delete(State(st): State<Shared>, Path(id): Path<String>, actor: Actor) -> ApiResult {
    items::delete_question(&st, &actor, &id).await?;
    Ok(ok())
}

async fn question_duplicate(State(st): State<Shared>, Path(id): Path<String>, actor: MaybeActor, req: Request) -> ApiResult {
    let (body, actor) = read!(actor, req, COPY);
    Ok(json(&items::duplicate_question(&st, &actor, &id, body.get("folder")).await?))
}

async fn question_annotations(State(st): State<Shared>, Path(id): Path<String>, actor: Actor) -> ApiResult {
    Ok(json(&comments::question_annotations(&st, &actor, &id).await?))
}

// ── Tableaux de bord ────────────────────────────────────────────────────────

async fn dashboard_create(State(st): State<Shared>, actor: MaybeActor, req: Request) -> ApiResult {
    let (body, actor) = read!(actor, req, DASHBOARD_INPUT);
    Ok(json(&items::create_dashboard(&st, &actor, &body).await?))
}

async fn dashboard_get(State(st): State<Shared>, Path(id): Path<String>, actor: Actor) -> ApiResult {
    let d = items::get_dashboard(&st, &actor, &id).await?;
    let (st2, did) = (st.clone(), d["id"].as_str().unwrap_or_default().to_string());
    tokio::spawn(async move {
        let _ = folders::record_view(&st2, &actor, "dashboard", &did).await;
    });
    Ok(json(&d))
}

async fn dashboard_patch(State(st): State<Shared>, Path(id): Path<String>, actor: MaybeActor, req: Request) -> ApiResult {
    let (body, actor) = read!(actor, req, DASHBOARD_PATCH);
    Ok(json(&items::update_dashboard(&st, &actor, &id, &body, None).await?))
}

async fn dashboard_delete(State(st): State<Shared>, Path(id): Path<String>, actor: Actor) -> ApiResult {
    items::delete_dashboard(&st, &actor, &id).await?;
    Ok(ok())
}

async fn dashboard_duplicate(State(st): State<Shared>, Path(id): Path<String>, actor: MaybeActor, req: Request) -> ApiResult {
    let (body, actor) = read!(actor, req, COPY);
    Ok(json(&items::duplicate_dashboard(&st, &actor, &id, body.get("folder")).await?))
}

async fn dashboard_export(State(st): State<Shared>, Path(id): Path<String>, actor: Actor) -> ApiResult {
    Ok(json(&items::export_dashboard(&st, &actor, &id).await?))
}

async fn dashboard_import(State(st): State<Shared>, actor: MaybeActor, req: Request) -> ApiResult {
    let (body, actor) = read!(actor, req, DASHBOARD_PASTE);
    Ok(json(&items::import_dashboard(&st, &actor, &body).await?))
}

async fn card_move(State(st): State<Shared>, Path((id, card)): Path<(String, String)>, actor: MaybeActor, req: Request) -> ApiResult {
    let (body, actor) = read!(actor, req, CARD_MOVE);
    let to = body["dashboard"].as_str().unwrap_or_default();
    Ok(json(&items::move_card(&st, &actor, &id, &card, to, body.get("tab").and_then(Value::as_str)).await?))
}

async fn comment_list(State(st): State<Shared>, Path(id): Path<String>, actor: Actor) -> ApiResult {
    Ok(json(&comments::list_card_comments(&st, &actor, &id).await?))
}

async fn comment_add(State(st): State<Shared>, Path(id): Path<String>, actor: MaybeActor, req: Request) -> ApiResult {
    let (body, actor) = read!(actor, req, CARD_COMMENT_INPUT);
    let card = body["card"].as_str().unwrap_or_default();
    comments::add_card_comment(&st, &actor, &id, card, body["body"].as_str().unwrap_or_default()).await?;
    Ok(ok())
}

async fn comment_delete(State(st): State<Shared>, Path((id, comment)): Path<(String, String)>, actor: Actor) -> ApiResult {
    comments::delete_card_comment(&st, &actor, &id, &comment).await?;
    Ok(ok())
}

async fn version_list(State(st): State<Shared>, Path(id): Path<String>, actor: Actor) -> ApiResult {
    Ok(json(&versions::list_dashboard_versions(&st, &actor, &id).await?))
}

async fn version_restore(State(st): State<Shared>, Path((id, version)): Path<(String, String)>, actor: Actor) -> ApiResult {
    Ok(json(&versions::restore_dashboard_version(&st, &actor, &id, &version).await?))
}

async fn dashboard_annotations(State(st): State<Shared>, Path(id): Path<String>, actor: Actor) -> ApiResult {
    Ok(json(&comments::dashboard_annotations(&st, &actor, &id).await?))
}

async fn view_list(State(st): State<Shared>, Path(id): Path<String>, actor: Actor) -> ApiResult {
    Ok(json(&views::list_dashboard_views(&st, &actor, &id).await?))
}

async fn view_create(State(st): State<Shared>, Path(id): Path<String>, actor: MaybeActor, req: Request) -> ApiResult {
    let (body, actor) = read!(actor, req, SAVED_VIEW_INPUT);
    Ok(json(&views::save_dashboard_view(&st, &actor, &id, &body, None).await?))
}

async fn view_update(State(st): State<Shared>, Path((id, view)): Path<(String, String)>, actor: MaybeActor, req: Request) -> ApiResult {
    let (body, actor) = read!(actor, req, SAVED_VIEW_INPUT);
    Ok(json(&views::save_dashboard_view(&st, &actor, &id, &body, Some(&view)).await?))
}

async fn view_delete(State(st): State<Shared>, Path((id, view)): Path<(String, String)>, actor: Actor) -> ApiResult {
    views::delete_dashboard_view(&st, &actor, &id, &view).await?;
    Ok(ok())
}

// ── Notifications, annotations ──────────────────────────────────────────────

async fn notification_list(State(st): State<Shared>, actor: Actor) -> ApiResult {
    Ok(json(&notifications::list_notifications(&st, &actor).await?))
}

async fn notification_read(State(st): State<Shared>, actor: MaybeActor, req: Request) -> ApiResult {
    let (body, actor) = read!(actor, req, NOTIFICATIONS_READ);
    notifications::read_notifications(&st, &actor, body.get("ids").and_then(Value::as_array).map(Vec::as_slice)).await?;
    Ok(ok())
}

async fn annotation_add(State(st): State<Shared>, actor: MaybeActor, req: Request) -> ApiResult {
    let (body, actor) = read!(actor, req, ANNOTATION_INPUT);
    comments::add_annotation(&st, &actor, &body).await?;
    Ok(ok())
}

async fn annotation_delete(State(st): State<Shared>, Path(id): Path<String>, actor: Actor) -> ApiResult {
    comments::delete_annotation(&st, &actor, &id).await?;
    Ok(ok())
}

/// Les routes `/api/…` natives du contenu.
pub fn router() -> Router<Shared> {
    Router::new()
        .route("/api/v1/snippets", get(snippets).post(snippet_create))
        .route("/api/v1/snippets/{id}", put(snippet_update).delete(snippet_delete))
        .route("/api/v1/home", get(home_items))
        .route("/api/v1/home/layout", get(home_layout).put(home_layout_put))
        .route("/api/v1/search", get(search))
        .route("/api/v1/bookmarks", post(bookmark))
        .route("/api/v1/bookmarks/order", post(bookmark_order))
        .route("/api/v1/folders", get(folder_list).post(folder_create))
        .route("/api/v1/folders/{id}", get(folder_get).patch(folder_patch).delete(folder_delete))
        .route("/api/v1/folders/{id}/contents", get(folder_contents))
        .route("/api/v1/folders/{id}/items", get(folder_items))
        .route("/api/v1/themes", get(theme_list).post(theme_create))
        .route("/api/v1/themes/{id}", get(theme_get).patch(theme_patch).delete(theme_delete))
        .route("/api/v1/map-layers", get(map_layer_list).post(map_layer_create))
        .route("/api/v1/map-layers/{id}", put(map_layer_put).delete(map_layer_delete))
        .route("/api/v1/map-layers/{id}/geojson", get(map_layer_geojson))
        .route("/api/public/map-layers/{id}", get(map_layer_shape))
        .route("/api/v1/shares", post(share_add))
                // `{id}` here is the item's kind: matchit wants one name per position (`/shares/{id}` below).
        .route("/api/v1/shares/{id}/{item}", get(share_list))
        .route("/api/v1/shares/{id}", axum::routing::delete(share_remove))
        .route("/api/v1/models", get(models))
        .route("/api/v1/metrics", get(metrics))
        .route("/api/v1/questions", post(question_create))
        .route("/api/v1/questions/{id}", get(question_get).patch(question_patch).delete(question_delete))
        .route("/api/v1/questions/{id}/duplicate", post(question_duplicate))
        .route("/api/v1/questions/{id}/annotations", get(question_annotations))
        .route("/api/v1/dashboards", post(dashboard_create))
        .route("/api/v1/dashboards/import", post(dashboard_import))
        .route("/api/v1/dashboards/{id}", get(dashboard_get).patch(dashboard_patch).delete(dashboard_delete))
        .route("/api/v1/dashboards/{id}/duplicate", post(dashboard_duplicate))
        .route("/api/v1/dashboards/{id}/export", get(dashboard_export))
        .route("/api/v1/dashboards/{id}/cards/{card}/move", post(card_move))
        .route("/api/v1/dashboards/{id}/comments", get(comment_list).post(comment_add))
        .route("/api/v1/dashboards/{id}/comments/{comment}", axum::routing::delete(comment_delete))
        .route("/api/v1/dashboards/{id}/versions", get(version_list))
        .route("/api/v1/dashboards/{id}/versions/{version}/restore", post(version_restore))
        .route("/api/v1/dashboards/{id}/annotations", get(dashboard_annotations))
        .route("/api/v1/dashboards/{id}/views", get(view_list).post(view_create))
        .route("/api/v1/dashboards/{id}/views/{view}", put(view_update).delete(view_delete))
        .route("/api/v1/notifications", get(notification_list))
        .route("/api/v1/notifications/read", post(notification_read))
        .route("/api/v1/annotations", post(annotation_add))
        .route("/api/v1/annotations/{id}", axum::routing::delete(annotation_delete))
}
