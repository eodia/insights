//! Questions, modèles, métriques et tableaux de bord (`content/items.ts`) : création, lecture,
//! modification, archivage, déplacement des cartes, export et import.

use crate::access::{content_index, question_access, Access, QUESTION_ROWS};
use crate::common::{arr, exec, js_len, js_trim, keys, many, one, person, present, text, truthy, val, without};
use crate::folders::{assert_item_access, items_where};
use crate::grid::{card_size, js_min, new_card_id, placed_after};
use crate::here::not_here;
use crate::themes::{check_theme, resolve_theme, ThemedDashboard};
use crate::versions::keep_version;
use eodia_base::audit::{audit, Audited};
use eodia_base::db::Row;
use eodia_base::error::{forbidden, invalid, not_found};
use eodia_base::jsnum::js_json_number;
use eodia_base::users::summary_of;
use eodia_base::workspaces::personal_folder;
use eodia_base::{params, Actor, AppError, AppState};
use eodia_contracts::constants::{dashboard_limits, DASHBOARD_COLUMNS, DASHBOARD_FORMAT};
use eodia_contracts::schemas::{DASHBOARD_IMPORT, DISPLAY_CONDITION};
use serde_json::{json, Map, Value};
use std::future::Future;
use std::pin::Pin;

type Fut<'a, T> = Pin<Box<dyn Future<Output = Result<T, AppError>> + Send + 'a>>;

/// An element's access, as its DTO gives it.
pub fn access_of(v: &Value) -> Access {
    Access::parse(v["access"].as_str().unwrap_or(""))
}

fn stringify(v: &Value) -> String {
    serde_json::to_string(v).unwrap_or_else(|_| "null".into())
}

fn or_null(v: Option<&Value>) -> Value {
    present(v).cloned().unwrap_or(Value::Null)
}

// ── Questions ───────────────────────────────────────────────────────────────

async fn question_dto(st: &AppState, r: &Row, access: Access) -> Result<Value, AppError> {
    let users = summary_of(st, &[text(r, "created_by"), text(r, "updated_by")]).await?;
    let dashboard = text(r, "dashboard_id");
    let dashboard_name = text(r, "dashboard_name").unwrap_or("");
    // A dashboard's question wears its dashboard's theme; another, its folder's.
    let theme = match dashboard {
        Some(d) => resolve_theme(st, text(r, "dashboard_folder"), Some(ThemedDashboard { id: d, name: dashboard_name, theme: text(r, "dashboard_theme") })).await?,
        None => resolve_theme(st, text(r, "folder_id"), None).await?,
    };
    let mut m = Map::new();
    m.insert("id".into(), val(r, "id"));
    m.insert("type".into(), val(r, "type"));
    m.insert("name".into(), val(r, "name"));
    m.insert("description".into(), val(r, "description"));
    m.insert("folder".into(), val(r, "folder_id"));
    m.insert("dashboard".into(), dashboard.map(|d| json!({ "id": d, "name": dashboard_name })).unwrap_or(Value::Null));
    m.insert("query".into(), val(r, "query"));
    m.insert("visualization".into(), val(r, "visualization"));
    m.insert("columns_meta".into(), val(r, "columns_meta"));
    m.insert("cache_ttl".into(), val(r, "cache_ttl"));
    m.insert("created_by".into(), person(&users, text(r, "created_by")));
    m.insert("updated_by".into(), person(&users, text(r, "updated_by")));
    m.insert("created_at".into(), val(r, "created_at"));
    m.insert("updated_at".into(), val(r, "updated_at"));
    m.insert("access".into(), Value::from(access.as_str()));
    m.insert("archived".into(), val(r, "archived"));
    m.insert("resolved_theme".into(), theme);
    Ok(Value::Object(m))
}

/// A question, model or metric the person may open (`getQuestion`).
pub async fn get_question(st: &AppState, actor: &Actor, id: &str) -> Result<Value, AppError> {
    let r = one(st, &format!("{QUESTION_ROWS} WHERE q.id = $1"), &params![id]).await?.ok_or_else(|| not_found(Some("Question introuvable.")))?;
    let idx = content_index(st, &actor.user_id, &actor.workspace_id).await?;
    let access = question_access(&idx, &r);
    if access == Access::None {
        return Err(not_here(st, actor, "question", id, Some("Question introuvable.")).await);
    }
    question_dto(st, &r, access).await
}

fn check_metric(input: &Value) -> Result<(), AppError> {
    if input["type"] != "metric" {
        return Ok(());
    }
    let q = &input["query"];
    if q["kind"] != "builder" {
        return Err(invalid("Une métrique se construit avec l’éditeur visuel.", None));
    }
    let aggs = arr(q.get("aggregations"));
    if aggs.len() != 1 || aggs[0]["fn"] == "metric" {
        return Err(invalid("Une métrique porte exactement une agrégation.", None));
    }
    if aggs[0]["fn"].as_str().unwrap_or("").starts_with("cum_") {
        return Err(invalid("Une métrique ne peut pas être cumulée.", None));
    }
    if !arr(q.get("joins")).is_empty() {
        return Err(invalid("Une métrique porte sur une seule table ou un seul modèle.", None));
    }
    Ok(())
}

async fn check_folder(st: &AppState, actor: &Actor, folder: Option<&Value>) -> Result<String, AppError> {
    let idx = content_index(st, &actor.user_id, &actor.workspace_id).await?;
    // Without a folder: the person's own, in the space they work in.
    let target = match present(folder) {
        Some(f) => f.as_str().unwrap_or_default().to_string(),
        None => {
            let c = st.db().await?;
            personal_folder(&c, &actor.user_id, &actor.workspace_id).await?
        }
    };
    if target.is_empty() {
        return Err(invalid("Choisissez un dossier.", None));
    }
    if !idx.folder(Some(&target)).at_least(Access::Edit) {
        return Err(forbidden(Some("Vous ne pouvez pas enregistrer dans ce dossier.")));
    }
    Ok(target)
}

/// The dashboard a question is created in: the person must be able to edit it.
async fn check_dashboard(st: &AppState, actor: &Actor, id: &str, r#type: Option<&str>) -> Result<Value, AppError> {
    if r#type.unwrap_or("question") != "question" {
        return Err(invalid("Un modèle ou une métrique se range dans un dossier.", None));
    }
    let d = get_dashboard(st, actor, id).await?;
    if !access_of(&d).at_least(Access::Edit) {
        return Err(forbidden(Some("Vous ne pouvez pas modifier ce tableau de bord.")));
    }
    Ok(d)
}

fn type_of(v: &Value) -> &str {
    present(v.get("type")).and_then(Value::as_str).unwrap_or("question")
}

/// Saves a question, a model or a metric (`QUESTION_INPUT`).
pub async fn create_question(st: &AppState, actor: &Actor, input: &Value) -> Result<Value, AppError> {
    check_metric(input)?;
    // A question created in a dashboard belongs to it, and sits in no folder.
    let dashboard = match input.get("dashboard").filter(|d| truthy(Some(d))).and_then(Value::as_str) {
        Some(d) => Some(check_dashboard(st, actor, d, present(input.get("type")).and_then(Value::as_str)).await?),
        None => None,
    };
    let folder = match dashboard {
        Some(_) => None,
        None => Some(check_folder(st, actor, input.get("folder")).await?),
    };
    let kind = type_of(input);
    let name = input["name"].as_str().unwrap_or_default();
    let row = one(
        st,
        "INSERT INTO question (folder_id, dashboard_id, type, kind, name, description, query, visualization, columns_meta, cache_ttl, created_by, updated_by, workspace_id)
     VALUES ($1, $11, $2, $3, $4, $5, $6, $7, $8, $9, $10, $10, $12) RETURNING id",
        &params![
            folder,
            kind,
            input["query"]["kind"],
            js_trim(name),
            or_null(input.get("description")),
            input["query"],
            input["visualization"],
            or_null(input.get("columns_meta")),
            or_null(input.get("cache_ttl")),
            actor.user_id,
            dashboard.as_ref().map(|d| d["id"].clone()).unwrap_or(Value::Null),
            actor.workspace_id
        ],
    )
    .await?;
    let id = row.as_ref().and_then(|r| text(r, "id")).unwrap_or_default().to_string();
    let mut details = json!({ "name": name });
    if let Some(d) = &dashboard {
        details["dashboard"] = d["id"].clone();
    }
    audit(st, Some(&Audited::from(actor)), &format!("{kind}.create"), Some((kind, Some(&id))), details).await;
    if let Some(d) = &dashboard {
        let cards = arr(d.get("cards"));
        let inline = if truthy(input.get("card")) {
            cards.iter().find(|c| c.get("id").is_some() && c.get("id") == input.get("card") && c["kind"] == "question" && !truthy(c.get("question")))
        } else {
            None
        };
        if let Some(inline) = inline {
            // The card keeps its place, size, tab and filters; its query and chart now live in the question.
            let mut kept = without(inline, &["query", "visualization", "title"]);
            kept.insert("question".into(), Value::from(id.as_str()));
            let kept = Value::Object(kept);
            let next: Vec<Value> = cards.iter().map(|c| if c.get("id") == inline.get("id") { kept.clone() } else { c.clone() }).collect();
            write_cards(st, actor, d["id"].as_str().unwrap_or_default(), &next).await?;
        } else {
            // Its card goes below the others, in the tab it was created from.
            let tabs = arr(d.get("tabs"));
            let wanted = input.get("tab").and_then(Value::as_str);
            let tab = match wanted.filter(|t| tabs.iter().any(|x| x["id"] == *t)) {
                Some(t) => Value::from(t),
                None => tabs.first().and_then(|t| present(t.get("id"))).cloned().unwrap_or(Value::Null),
            };
            let (w, h) = card_size("question", input["visualization"]["type"].as_str());
            let mut card = Map::new();
            card.insert("id".into(), Value::from(new_card_id()));
            card.insert("tab".into(), tab.clone());
            card.insert("kind".into(), Value::from("question"));
            card.insert("question".into(), Value::from(id.as_str()));
            card.insert("w".into(), js_json_number(js_min(w, DASHBOARD_COLUMNS as f64)));
            card.insert("h".into(), js_json_number(h));
            let placed = placed_after(cards, tab.as_str(), vec![card]).remove(0);
            let mut all = cards.to_vec();
            all.push(Value::Object(placed));
            exec(
                st,
                "UPDATE dashboard SET cards = $2, updated_by = $3, updated_at = now() WHERE id = $1",
                &params![d["id"], stringify(&Value::Array(all)), actor.user_id],
            )
            .await?;
        }
    }
    get_question(st, actor, &id).await
}

/// Changes a question (`QuestionPatch`): moves it into a dashboard, back to a folder, or edits it.
pub fn update_question<'a>(st: &'a AppState, actor: &'a Actor, id: &'a str, input: &'a Value) -> Fut<'a, Value> {
    Box::pin(async move {
        let current = get_question(st, actor, id).await?;
        if !access_of(&current).at_least(Access::Edit) {
            return Err(forbidden(Some("Vous ne pouvez pas modifier cette question.")));
        }
        let mut merged = current.as_object().cloned().unwrap_or_default();
        for (k, v) in input.as_object().into_iter().flatten() {
            merged.insert(k.clone(), v.clone());
        }
        merged.shift_remove("dashboard");
        let merged = Value::Object(merged);
        check_metric(&merged)?;
        let current_dashboard = current["dashboard"]["id"].as_str();
        // Moved into a dashboard: it belongs to it from now on, with its card.
        if let Some(target) = input.get("dashboard").filter(|d| truthy(Some(d))) {
            if target.as_str() != current_dashboard {
                let tab = present(input.get("tab")).and_then(Value::as_str);
                move_question_to_dashboard(st, actor, &current, target.as_str().unwrap_or_default(), tab).await?;
                let rest = Value::Object(without(input, &["dashboard", "tab", "folder"]));
                return if rest.as_object().is_some_and(|m| !m.is_empty()) { update_question(st, actor, id, &rest).await } else { get_question(st, actor, id).await };
            }
        }
        // A dashboard's question stays in it, until it is moved to a folder (`dashboard: null`).
        let leaves = !current["dashboard"].is_null() && input.get("dashboard").is_some_and(Value::is_null);
        let dashboard = if leaves { None } else { current_dashboard };
        if dashboard.is_some() && type_of(&merged) != "question" {
            return Err(invalid("Un modèle ou une métrique se range dans un dossier : déplacez d’abord la question.", None));
        }
        let folder = if dashboard.is_some() {
            Value::Null
        } else if leaves || input.get("folder").is_some_and(|f| *f != current["folder"]) {
            Value::from(check_folder(st, actor, input.get("folder")).await?)
        } else {
            current["folder"].clone()
        };
        exec(
            st,
            "UPDATE question SET folder_id = $2, type = $3, kind = $4, name = $5, description = $6, query = $7, visualization = $8,
       columns_meta = $9, cache_ttl = $10, archived = $11, updated_by = $12, dashboard_id = $13, updated_at = now() WHERE id = $1",
            &params![
                id,
                folder,
                type_of(&merged),
                merged["query"]["kind"],
                js_trim(merged["name"].as_str().unwrap_or_default()),
                or_null(merged.get("description")),
                merged["query"],
                merged["visualization"],
                or_null(merged.get("columns_meta")),
                or_null(merged.get("cache_ttl")),
                present(input.get("archived")).unwrap_or(&current["archived"]),
                actor.user_id,
                dashboard
            ],
        )
        .await?;
        let kind = type_of(&merged);
        audit(st, Some(&Audited::from(actor)), &format!("{kind}.update"), Some((kind, Some(id))), json!({ "fields": keys(input) })).await;
        get_question(st, actor, id).await
    })
}

/// The cards of a dashboard, rewritten as they are now.
async fn write_cards(st: &AppState, actor: &Actor, id: &str, cards: &[Value]) -> Result<(), AppError> {
    exec(
        st,
        "UPDATE dashboard SET cards = $2, updated_by = $3, updated_at = now() WHERE id = $1",
        &params![id, stringify(&Value::Array(cards.to_vec())), actor.user_id],
    )
    .await?;
    Ok(())
}

/// A card where a dashboard's cards end: in `tab` if it has it, else its first.
fn card_placed(tabs: &[Value], cards: &[Value], card: Map<String, Value>, tab: Option<&str>) -> Value {
    let r#where = match tab.filter(|t| tabs.iter().any(|x| x["id"] == *t)) {
        Some(t) => Value::from(t),
        None => tabs.first().and_then(|t| present(t.get("id"))).cloned().unwrap_or(Value::Null),
    };
    let mut item = card;
    item.insert("tab".into(), r#where.clone());
    Value::Object(placed_after(cards, r#where.as_str(), vec![item]).remove(0))
}

/// Gives a question to a dashboard: a question of another dashboard takes its cards along; one
/// from a folder must not be shown elsewhere — it would then depend on this dashboard's rights.
async fn move_question_to_dashboard(st: &AppState, actor: &Actor, q: &Value, dashboard_id: &str, tab: Option<&str>) -> Result<(), AppError> {
    let qid = q["id"].as_str().unwrap_or_default();
    let target = check_dashboard(st, actor, dashboard_id, q["type"].as_str()).await?;
    let target_id = target["id"].as_str().unwrap_or_default().to_string();
    let tabs = arr(target.get("tabs"));
    if let Some(from_id) = q["dashboard"]["id"].as_str() {
        let from = get_dashboard(st, actor, from_id).await?;
        if !access_of(&from).at_least(Access::Edit) {
            return Err(forbidden(Some("Vous ne pouvez pas modifier le tableau de bord où elle se trouve.")));
        }
        let from_cards = arr(from.get("cards"));
        let moving: Vec<Value> = from_cards.iter().filter(|c| c.get("question").is_some() && c["question"] == qid).cloned().collect();
        let staying: Vec<Value> = from_cards.iter().filter(|c| !(c.get("question").is_some() && c["question"] == qid)).cloned().collect();
        write_cards(st, actor, from["id"].as_str().unwrap_or_default(), &staying).await?;
        let mut cards = arr(target.get("cards")).to_vec();
        let list = if moving.is_empty() {
            let (w, h) = card_size("question", q["visualization"]["type"].as_str());
            vec![json!({ "id": new_card_id(), "kind": "question", "question": qid, "w": js_json_number(w), "h": js_json_number(h) })]
        } else {
            moving
        };
        for c in list {
            let rest = without(&c, &["x", "y", "tab", "mappings"]);
            let placed = card_placed(tabs, &cards, rest, tab);
            cards.push(placed);
        }
        write_cards(st, actor, &target_id, &cards).await?;
    } else {
        let elsewhere = one(
            st,
            "SELECT count(*)::int AS n FROM dashboard WHERE id <> $2 AND NOT archived AND position($1 IN cards::text) > 0",
            &params![qid, target_id],
        )
        .await?;
        let n = elsewhere.as_ref().and_then(|r| r.get("n")).and_then(Value::as_i64).unwrap_or(0);
        if n > 0 {
            return Err(AppError::new(
                "CONFLICT",
                format!("Elle figure sur {n} autre(s) tableau(x) de bord : retirez-l’en d’abord, ou ajoutez-la plutôt qu’elle ne déménage."),
            ));
        }
        let cards = arr(target.get("cards"));
        if !cards.iter().any(|c| c.get("question").is_some() && c["question"] == qid) {
            let (w, h) = card_size("question", q["visualization"]["type"].as_str());
            let card = json!({ "id": new_card_id(), "kind": "question", "question": qid, "w": js_json_number(js_min(w, DASHBOARD_COLUMNS as f64)), "h": js_json_number(h) });
            let placed = card_placed(tabs, cards, card.as_object().cloned().unwrap_or_default(), tab);
            let mut all = cards.to_vec();
            all.push(placed);
            write_cards(st, actor, &target_id, &all).await?;
        }
    }
    exec(
        st,
        "UPDATE question SET dashboard_id = $2, folder_id = NULL, archived = false, updated_by = $3, updated_at = now() WHERE id = $1",
        &params![qid, target_id, actor.user_id],
    )
    .await?;
    audit(st, Some(&Audited::from(actor)), "question.move", Some(("question", Some(qid))), json!({ "dashboard": target_id })).await;
    Ok(())
}

/// Moves a card to another tab or another dashboard. Its filters' ties stay only within the
/// same dashboard; a question of the dashboard it leaves goes with it.
pub async fn move_card(st: &AppState, actor: &Actor, from_id: &str, card_id: &str, to_id: &str, tab: Option<&str>) -> Result<Value, AppError> {
    let from = get_dashboard(st, actor, from_id).await?;
    if !access_of(&from).at_least(Access::Edit) {
        return Err(forbidden(Some("Vous ne pouvez pas modifier ce tableau de bord.")));
    }
    let from_cards = arr(from.get("cards"));
    let is_it = |c: &Value| c.get("id").and_then(Value::as_str) == Some(card_id);
    let card = from_cards.iter().find(|c| is_it(c)).ok_or_else(|| not_found(Some("Carte introuvable.")))?;
    let rest = without(card, &["x", "y", "tab"]);
    let from_key = from["id"].as_str().unwrap_or_default().to_string();
    if to_id == from_id {
        let others: Vec<Value> = from_cards.iter().filter(|c| !is_it(c)).cloned().collect();
        let placed = card_placed(arr(from.get("tabs")), &others, rest, tab);
        let mut all = others;
        all.push(placed);
        write_cards(st, actor, &from_key, &all).await?;
        audit(st, Some(&Audited::from(actor)), "dashboard.update", Some(("dashboard", Some(&from_key))), json!({ "moved": card_id, "tab": tab })).await;
        return get_dashboard(st, actor, &from_key).await;
    }
    let target = get_dashboard(st, actor, to_id).await?;
    if !access_of(&target).at_least(Access::Edit) {
        return Err(forbidden(Some("Vous ne pouvez pas modifier le tableau de bord visé.")));
    }
    let target_id = target["id"].as_str().unwrap_or_default().to_string();
    let moved = without(&Value::Object(rest), &["mappings"]);
    let remaining: Vec<Value> = from_cards.iter().filter(|c| !is_it(c)).cloned().collect();
    let target_cards = arr(target.get("cards"));
    let mut all = target_cards.to_vec();
    all.push(card_placed(arr(target.get("tabs")), target_cards, moved, tab));
    write_cards(st, actor, &target_id, &all).await?;
    write_cards(st, actor, &from_key, &remaining).await?;
    // The question of the dashboard it leaves follows it — unless another of its cards still shows it.
    if truthy(card.get("question")) && !remaining.iter().any(|c| c.get("question") == card.get("question")) {
        exec(
            st,
            "UPDATE question SET dashboard_id = $2, updated_at = now() WHERE id = $1 AND dashboard_id = $3",
            &params![card["question"], target_id, from_key],
        )
        .await?;
    }
    audit(
        st,
        Some(&Audited::from(actor)),
        "dashboard.card.move",
        Some(("dashboard", Some(&from_key))),
        json!({ "card": card_id, "to": target_id, "tab": tab }),
    )
    .await;
    get_dashboard(st, actor, &target_id).await
}

pub async fn delete_question(st: &AppState, actor: &Actor, id: &str) -> Result<(), AppError> {
    let q = get_question(st, actor, id).await?;
    if !access_of(&q).at_least(Access::Edit) {
        return Err(forbidden(None));
    }
    let used = one(
        st,
        "SELECT count(*)::int AS n FROM question WHERE id <> $1 AND NOT archived AND (query::text LIKE '%' || $1 || '%')",
        &params![id],
    )
    .await?;
    let n = used.as_ref().and_then(|r| r.get("n")).and_then(Value::as_i64).unwrap_or(0);
    if n > 0 {
        return Err(AppError::new("CONFLICT", format!("{n} question(s) s'appuient dessus : archivez-la plutôt.")));
    }
    exec(st, "DELETE FROM question WHERE id = $1", &params![id]).await?;
    let kind = q["type"].as_str().unwrap_or("question");
    audit(st, Some(&Audited::from(actor)), &format!("{kind}.delete"), Some((kind, Some(id))), json!({ "name": q["name"] })).await;
    Ok(())
}

/// Models and metrics the person can see — sources for the builder, context for the copilot.
pub async fn list_by_type(st: &AppState, actor: &Actor, r#type: &str) -> Result<Vec<Value>, AppError> {
    let idx = content_index(st, &actor.user_id, &actor.workspace_id).await?;
    items_where(st, actor, &idx, "kind = $1", params![r#type].to_vec()).await
}

/// A metric as the builder and the copilot use it: `{id, name, description, source,
/// aggregation, filters, time_dimension}` — `None` when it is not one, or out of reach.
pub async fn metric_definition(st: &AppState, actor: &Actor, id: &str) -> Option<Value> {
    let q = get_question(st, actor, id).await.ok()?;
    if q["type"] != "metric" || q["query"]["kind"] != "builder" {
        return None;
    }
    let agg = q["query"].get("aggregations").and_then(Value::as_array).and_then(|a| a.first()).filter(|a| !a.is_null())?.clone();
    let mut m = Map::new();
    m.insert("id".into(), q["id"].clone());
    m.insert("name".into(), q["name"].clone());
    m.insert("description".into(), q["description"].clone());
    m.insert("source".into(), q["query"]["source"].clone());
    m.insert("aggregation".into(), agg);
    m.insert("filters".into(), present(q["query"].get("filters")).cloned().unwrap_or_else(|| json!([])));
    if let Some(b) = q["query"].get("breakouts") {
        m.insert("time_dimension".into(), b.clone());
    }
    Some(Value::Object(m))
}

pub async fn duplicate_question(st: &AppState, actor: &Actor, id: &str, folder: Option<&Value>) -> Result<Value, AppError> {
    let q = get_question(st, actor, id).await?;
    let input = json!({
        "name": format!("{} (copie)", q["name"].as_str().unwrap_or_default()),
        "type": q["type"],
        "description": q["description"],
        "folder": present(folder).cloned().unwrap_or_else(|| q["folder"].clone()),
        "query": q["query"],
        "visualization": q["visualization"],
        "columns_meta": q["columns_meta"],
        "cache_ttl": q["cache_ttl"],
    });
    create_question(st, actor, &input).await
}

// ── Tableaux de bord ─────────────────────────────────────────────────────────

/// A dashboard the person may open (`getDashboard`).
pub async fn get_dashboard(st: &AppState, actor: &Actor, id: &str) -> Result<Value, AppError> {
    let r = one(st, "SELECT * FROM dashboard WHERE id = $1", &params![id]).await?.ok_or_else(|| not_found(Some("Tableau de bord introuvable.")))?;
    let idx = content_index(st, &actor.user_id, &actor.workspace_id).await?;
    let rid = text(&r, "id").unwrap_or_default();
    let access = idx.item("dashboard", rid, text(&r, "folder_id"), text(&r, "created_by"));
    if access == Access::None {
        return Err(not_here(st, actor, "dashboard", id, Some("Tableau de bord introuvable.")).await);
    }
    let users = summary_of(st, &[text(&r, "created_by"), text(&r, "status_by")]).await?;
    let theme = resolve_theme(
        st,
        text(&r, "folder_id"),
        Some(ThemedDashboard { id: rid, name: text(&r, "name").unwrap_or_default(), theme: text(&r, "theme_id") }),
    )
    .await?;
    let mut m = Map::new();
    m.insert("id".into(), val(&r, "id"));
    m.insert("name".into(), val(&r, "name"));
    m.insert("description".into(), val(&r, "description"));
    m.insert("folder".into(), val(&r, "folder_id"));
    m.insert("tabs".into(), val(&r, "tabs"));
    m.insert("cards".into(), val(&r, "cards"));
    m.insert("parameters".into(), val(&r, "parameters"));
    m.insert("auto_refresh".into(), val(&r, "auto_refresh"));
    m.insert("cache_ttl".into(), val(&r, "cache_ttl"));
    m.insert("preload".into(), val(&r, "preload"));
    m.insert("created_by".into(), person(&users, text(&r, "created_by")));
    m.insert("created_at".into(), val(&r, "created_at"));
    m.insert("updated_at".into(), val(&r, "updated_at"));
    m.insert("access".into(), Value::from(access.as_str()));
    m.insert("archived".into(), val(&r, "archived"));
    m.insert("theme".into(), val(&r, "theme_id"));
    m.insert("resolved_theme".into(), theme);
    m.insert("width".into(), Value::from(if text(&r, "width") == Some("a4") { "a4" } else { "full" }));
    m.insert("grid".into(), Value::from(if text(&r, "grid") == Some("fixed") { "fixed" } else { "packed" }));
    let status = match text(&r, "status") {
        Some(s) => json!({ "value": s, "by": person(&users, text(&r, "status_by")), "at": val(&r, "status_at") }),
        None => Value::Null,
    };
    m.insert("status".into(), status);
    Ok(Value::Object(m))
}

/// The cards of a dashboard (or of a home page) as they may be kept.
pub fn check_cards(cards: Option<&Value>) -> Result<(), AppError> {
    for card in arr(present(cards)) {
        if !card.get("id").is_some_and(Value::is_string) || !card.get("kind").is_some_and(Value::is_string) {
            return Err(invalid("Carte invalide.", None));
        }
        let len = match present(card.get("text")) {
            Some(Value::String(s)) => js_len(s),
            Some(Value::Array(a)) => a.len(),
            _ => 0,
        };
        if len > dashboard_limits::HTML as usize {
            return Err(invalid("Texte de carte trop long.", None));
        }
        if let Some(c) = card.get("condition") {
            if DISPLAY_CONDITION.parse(c).is_err() {
                return Err(invalid("Condition d’affichage invalide.", None));
            }
        }
    }
    check_groups(arr(present(cards)))
}

/// Groups of cards (`CardGroup`): named panes, each its own, nested without a loop nor too deep.
fn check_groups(cards: &[Value]) -> Result<(), AppError> {
    const PANES: usize = 12;
    const DEPTH: usize = 4;
    let bad = || invalid("Groupe de cartes invalide.", None);
    // The group each pane belongs to, by the pane's id.
    let mut owner: std::collections::HashMap<&str, &str> = std::collections::HashMap::new();
    for card in cards.iter().filter(|c| c["kind"] == "group") {
        let group = card.get("group").ok_or_else(bad)?;
        if !matches!(group.get("style").and_then(Value::as_str), Some("tabs" | "row")) {
            return Err(bad());
        }
        if group.get("vertical").is_some_and(|v| !v.is_boolean()) {
            return Err(bad());
        }
        let panes = group.get("panes").and_then(Value::as_array).ok_or_else(bad)?;
        if panes.is_empty() || panes.len() > PANES {
            return Err(bad());
        }
        for pane in panes {
            let id = pane.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()).ok_or_else(bad)?;
            if !pane.get("label").is_some_and(Value::is_string) {
                return Err(bad());
            }
            if let Some(c) = pane.get("condition") {
                if DISPLAY_CONDITION.parse(c).is_err() {
                    return Err(invalid("Condition d’affichage invalide.", None));
                }
            }
            let card_id = card["id"].as_str().unwrap_or_default();
            if owner.insert(id, card_id).is_some() {
                return Err(bad());
            }
        }
    }
    // Each group, climbed to the page: a loop, or more than `DEPTH` groups, is refused.
    let by_id: std::collections::HashMap<&str, &Value> = cards.iter().filter_map(|c| Some((c["id"].as_str()?, c))).collect();
    for card in cards {
        // A group counts as a level of its own.
        let mut depth = usize::from(card["kind"] == "group");
        let mut at = card.get("tab").and_then(Value::as_str).and_then(|t| owner.get(t)).copied();
        while let Some(group) = at {
            depth += 1;
            if depth > DEPTH || group == card["id"] {
                return Err(invalid("Groupes de cartes trop imbriqués.", None));
            }
            at = by_id.get(group).and_then(|g| g.get("tab")).and_then(Value::as_str).and_then(|t| owner.get(t)).copied();
        }
    }
    Ok(())
}

/// A dashboard as JSON, to paste elsewhere: its own questions written into the cards that show
/// them — the copy stands on its own —, a saved question of a folder kept by reference.
pub async fn export_dashboard(st: &AppState, actor: &Actor, id: &str) -> Result<Value, AppError> {
    let d = get_dashboard(st, actor, id).await?;
    let mut cards = vec![];
    for card in arr(d.get("cards")) {
        let question = card.get("question").filter(|q| truthy(Some(q)));
        let Some(qid) = question.filter(|_| card["kind"] == "question") else {
            cards.push(card.clone());
            continue;
        };
        let q = match qid.as_str() {
            Some(qid) => get_question(st, actor, qid).await.ok(),
            None => None,
        };
        match q {
            Some(q) if q["dashboard"].get("id").is_some_and(|i| *i == d["id"]) => {
                let mut rest = without(card, &["question"]);
                rest.insert("title".into(), if truthy(card.get("title")) { card["title"].clone() } else { q["name"].clone() });
                rest.insert("query".into(), q["query"].clone());
                rest.insert("visualization".into(), present(card.get("visualization")).cloned().unwrap_or_else(|| q["visualization"].clone()));
                cards.push(Value::Object(rest));
            }
            _ => cards.push(card.clone()),
        }
    }
    let tabs: Vec<Value> = arr(d.get("tabs"))
        .iter()
        .map(|t| {
            let mut m = Map::new();
            if let Some(v) = t.get("id") {
                m.insert("id".into(), v.clone());
            }
            if let Some(v) = t.get("label") {
                m.insert("label".into(), v.clone());
            }
            if truthy(t.get("condition")) {
                m.insert("condition".into(), t["condition"].clone());
            }
            Value::Object(m)
        })
        .collect();
    let mut out = Map::new();
    out.insert("format".into(), Value::from(DASHBOARD_FORMAT));
    out.insert("version".into(), Value::from(1));
    out.insert("name".into(), d["name"].clone());
    out.insert("description".into(), d["description"].clone());
    out.insert("tabs".into(), Value::Array(tabs));
    out.insert("cards".into(), Value::Array(cards));
    out.insert("parameters".into(), d["parameters"].clone());
    out.insert("auto_refresh".into(), or_null(d.get("auto_refresh")));
    out.insert("cache_ttl".into(), or_null(d.get("cache_ttl")));
    if d["width"] != "full" {
        out.insert("width".into(), d["width"].clone());
    }
    if d["grid"] == "fixed" {
        out.insert("grid".into(), d["grid"].clone());
    }
    Ok(Value::Object(out))
}

/// A dashboard pasted as JSON becomes a new one, in `folder` (`DASHBOARD_PASTE`).
pub async fn import_dashboard(st: &AppState, actor: &Actor, input: &Value) -> Result<Value, AppError> {
    let parsed = DASHBOARD_IMPORT
        .parse(input.get("dashboard").unwrap_or(&Value::Null))
        .map_err(|_| invalid("Ce JSON n’est pas un tableau de bord copié depuis eodia insights.", None))?;
    let mut dashboard = without(&parsed, &["format", "version"]);
    dashboard.insert("folder".into(), or_null(input.get("folder")));
    create_dashboard(st, actor, &Value::Object(dashboard)).await
}

/// Creates a dashboard (`DASHBOARD_INPUT`), and keeps it as its first version.
pub async fn create_dashboard(st: &AppState, actor: &Actor, input: &Value) -> Result<Value, AppError> {
    check_cards(input.get("cards"))?;
    let folder = check_folder(st, actor, input.get("folder")).await?;
    let list = |k: &str| stringify(&present(input.get(k)).cloned().unwrap_or_else(|| json!([])));
    let name = input["name"].as_str().unwrap_or_default();
    let row = one(
        st,
        "INSERT INTO dashboard (folder_id, name, description, tabs, cards, parameters, auto_refresh, cache_ttl, preload, created_by, updated_by, workspace_id, width, grid)
     VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $10, $11, $12, $13) RETURNING id",
        &params![
            folder,
            js_trim(name),
            or_null(input.get("description")),
            list("tabs"),
            list("cards"),
            list("parameters"),
            or_null(input.get("auto_refresh")),
            or_null(input.get("cache_ttl")),
            present(input.get("preload")).cloned().unwrap_or(Value::Bool(false)),
            actor.user_id,
            actor.workspace_id,
            present(input.get("width")).cloned().unwrap_or_else(|| Value::from("full")),
            present(input.get("grid")).cloned().unwrap_or_else(|| Value::from("packed"))
        ],
    )
    .await?;
    let id = row.as_ref().and_then(|r| text(r, "id")).unwrap_or_default().to_string();
    audit(st, Some(&Audited::from(actor)), "dashboard.create", Some(("dashboard", Some(&id))), json!({ "name": name })).await;
    let created = get_dashboard(st, actor, &id).await?;
    keep_version(st, actor, &created, Some("create")).await?;
    Ok(created)
}

/// Changes a dashboard (`DashboardPatch`), kept as a version unless merely archived or refreshed.
pub async fn update_dashboard(st: &AppState, actor: &Actor, id: &str, input: &Value, note: Option<&str>) -> Result<Value, AppError> {
    update_dashboard_fields(st, actor, id, input, note, keys(input)).await
}

/// `updateDashboard` where `fields` are the keys the caller named (some perhaps undefined).
pub(crate) async fn update_dashboard_fields(st: &AppState, actor: &Actor, id: &str, input: &Value, note: Option<&str>, fields: Vec<Value>) -> Result<Value, AppError> {
    let current = get_dashboard(st, actor, id).await?;
    if !access_of(&current).at_least(Access::Edit) {
        return Err(forbidden(Some("Vous ne pouvez pas modifier ce tableau de bord.")));
    }
    check_cards(input.get("cards"))?;
    let folder = match input.get("folder") {
        Some(f) if *f != current["folder"] => Value::from(check_folder(st, actor, Some(f)).await?),
        _ => current["folder"].clone(),
    };
    if input.get("theme").is_some() {
        check_theme(st, &actor.workspace_id, input.get("theme")).await?;
    }
    let either = |k: &str| present(input.get(k)).unwrap_or(&current[k]).clone();
    let defined = |k: &str| input.get(k).unwrap_or(&current[k]).clone();
    exec(
        st,
        "UPDATE dashboard SET folder_id = $2, name = $3, description = $4, tabs = $5, cards = $6, parameters = $7, auto_refresh = $8,
       cache_ttl = $9, preload = $10, archived = $11, updated_by = $12, theme_id = $13, width = $14, grid = $15, updated_at = now() WHERE id = $1",
        &params![
            id,
            folder,
            js_trim(either("name").as_str().unwrap_or_default()),
            defined("description"),
            stringify(&either("tabs")),
            stringify(&either("cards")),
            stringify(&either("parameters")),
            defined("auto_refresh"),
            defined("cache_ttl"),
            either("preload"),
            either("archived"),
            actor.user_id,
            input.get("theme").unwrap_or(&current["theme"]),
            either("width"),
            either("grid")
        ],
    )
    .await?;
    // A status changed is signed: who set it, and when (« Validé par Marc »).
    if let Some(status) = input.get("status") {
        if current["status"].get("value").unwrap_or(&Value::Null) != status {
            exec(
                st,
                "UPDATE dashboard SET status = $2, status_by = CASE WHEN $2::text IS NULL THEN NULL ELSE $3::uuid END,
       status_at = CASE WHEN $2::text IS NULL THEN NULL ELSE now() END WHERE id = $1",
                &params![id, status, actor.user_id],
            )
            .await?;
        }
    }
    // Its own questions follow its cards: one no card cites any more is archived, and comes back with it.
    if let Some(cards) = present(input.get("cards")) {
        exec(
            st,
            "UPDATE question SET archived = NOT (position(id::text IN $2) > 0) WHERE dashboard_id = $1",
            &params![id, stringify(cards)],
        )
        .await?;
    }
    let versioned = fields.iter().any(|k| k != "archived" && k != "auto_refresh" && k != "status");
    audit(st, Some(&Audited::from(actor)), "dashboard.update", Some(("dashboard", Some(id))), json!({ "fields": fields })).await;
    let saved = get_dashboard(st, actor, id).await?;
    // Its state kept as a version — but not for a mere archiving, or a refresh's period.
    if versioned {
        keep_version(st, actor, &saved, note).await?;
    }
    Ok(saved)
}

pub async fn duplicate_dashboard(st: &AppState, actor: &Actor, id: &str, folder: Option<&Value>) -> Result<Value, AppError> {
    let d = get_dashboard(st, actor, id).await?;
    let input = json!({
        "name": format!("{} (copie)", d["name"].as_str().unwrap_or_default()),
        "description": d["description"],
        "folder": present(folder).cloned().unwrap_or_else(|| d["folder"].clone()),
        "tabs": d["tabs"],
        "cards": d["cards"],
        "parameters": d["parameters"],
        "auto_refresh": d["auto_refresh"],
        "cache_ttl": d["cache_ttl"],
        "preload": d["preload"],
        "width": d["width"],
        "grid": d["grid"],
    });
    let copy = create_dashboard(st, actor, &input).await?;
    let copy_id = copy["id"].as_str().unwrap_or_default().to_string();
    // Its own questions are copied with it, and its cards point to the copies.
    let own = many(st, "SELECT id FROM question WHERE dashboard_id = $1 AND NOT archived", &params![id]).await?;
    if own.is_empty() {
        return Ok(copy);
    }
    let mut cards = stringify(&copy["cards"]);
    for q in &own {
        let qid = text(q, "id").unwrap_or_default();
        let row = one(
            st,
            "INSERT INTO question (folder_id, dashboard_id, type, kind, name, description, query, visualization, columns_meta, cache_ttl, created_by, updated_by, workspace_id)
       SELECT NULL, $2, type, kind, name, description, query, visualization, columns_meta, cache_ttl, $3, $3, $4 FROM question WHERE id = $1 RETURNING id",
            &params![qid, copy_id, actor.user_id, actor.workspace_id],
        )
        .await?;
        if let Some(new_id) = row.as_ref().and_then(|r| text(r, "id")) {
            cards = cards.replace(qid, new_id);
        }
    }
    exec(st, "UPDATE dashboard SET cards = $2 WHERE id = $1", &params![copy_id, cards]).await?;
    get_dashboard(st, actor, &copy_id).await
}

pub async fn delete_dashboard(st: &AppState, actor: &Actor, id: &str) -> Result<(), AppError> {
    assert_item_access(st, actor, "dashboard", id, Access::Edit).await?;
    exec(st, "DELETE FROM dashboard WHERE id = $1", &params![id]).await?;
    audit(st, Some(&Audited::from(actor)), "dashboard.delete", Some(("dashboard", Some(id))), json!({})).await;
    Ok(())
}

#[cfg(test)]
mod group_tests {
    use super::check_cards;
    use serde_json::json;

    fn group(id: &str, tab: Option<&str>, panes: &[&str]) -> serde_json::Value {
        let panes: Vec<_> = panes.iter().map(|p| json!({ "id": p, "label": p })).collect();
        json!({ "id": id, "kind": "group", "tab": tab, "x": 0, "y": 0, "w": 24, "h": 10, "group": { "style": "tabs", "panes": panes } })
    }

    #[test]
    fn groups_nest_without_loop_nor_excess() {
        let ok = json!([group("g1", None, &["p1", "p2"]), group("g2", Some("p1"), &["q1"]), { "id": "c", "kind": "text", "tab": "q1" }]);
        assert!(check_cards(Some(&ok)).is_ok());
        let looped = json!([group("g1", Some("q1"), &["p1"]), group("g2", Some("p1"), &["q1"])]);
        assert!(check_cards(Some(&looped)).is_err());
        let twice = json!([group("g1", None, &["p1"]), group("g2", None, &["p1"])]);
        assert!(check_cards(Some(&twice)).is_err());
        let deep = json!([
            group("g1", None, &["a"]), group("g2", Some("a"), &["b"]), group("g3", Some("b"), &["c"]),
            group("g4", Some("c"), &["d"]), { "id": "x", "kind": "text", "tab": "d" }
        ]);
        assert!(check_cards(Some(&deep)).is_ok());
        let deeper = json!([
            group("g1", None, &["a"]), group("g2", Some("a"), &["b"]), group("g3", Some("b"), &["c"]),
            group("g4", Some("c"), &["d"]), group("g5", Some("d"), &["e"])
        ]);
        assert!(check_cards(Some(&deeper)).is_err());
        let no_panes = json!([{ "id": "g", "kind": "group", "group": { "style": "row", "panes": [] } }]);
        assert!(check_cards(Some(&no_panes)).is_err());
        let column = |v: serde_json::Value| json!([{ "id": "g", "kind": "group", "group": { "style": "row", "vertical": v, "panes": [{ "id": "p", "label": "" }] } }]);
        assert!(check_cards(Some(&column(json!(true)))).is_ok());
        assert!(check_cards(Some(&column(json!("oui")))).is_err());
    }
}