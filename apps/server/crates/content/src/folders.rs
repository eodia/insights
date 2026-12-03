//! Dossiers (`content/folders.ts`) : arborescence, dossier personnel, droits, partages, favoris,
//! récents et recherche.

use crate::access::{content_index, question_access, Access, ContentIndex, QUESTION_ROWS};
use crate::common::{exec, js_trim, many, one, person, present, text, truthy, val};
use crate::here::not_here;
use crate::themes::{check_theme, resolve_theme};
use eodia_base::audit::{audit, Audited};
use eodia_base::db::{self, Param, Row};
use eodia_base::error::{forbidden, invalid, not_found};
use eodia_base::users::summary_of;
use eodia_base::{params, Actor, AppError, AppState};
use serde_json::{json, Map, Value};

fn dto(r: &Row, idx: &ContentIndex) -> Map<String, Value> {
    let id = text(r, "id");
    let mut m = Map::new();
    m.insert("id".into(), val(r, "id"));
    m.insert("parent".into(), val(r, "parent_id"));
    m.insert("name".into(), val(r, "name"));
    m.insert("description".into(), val(r, "description"));
    m.insert("color".into(), val(r, "color"));
    m.insert("icon".into(), val(r, "icon"));
    m.insert("personal".into(), val(r, "personal_owner_id"));
    m.insert("access".into(), Value::from(idx.folder(id).as_str()));
    m.insert("path".into(), Value::Array(idx.path(text(r, "parent_id"))));
    m.insert("theme".into(), val(r, "theme_id"));
    m
}

/// Every folder the person can open, with their access.
pub async fn list_folders(st: &AppState, actor: &Actor) -> Result<Vec<Value>, AppError> {
    let idx = content_index(st, &actor.user_id, &actor.workspace_id).await?;
    let rows = many(
        st,
        "SELECT * FROM folder WHERE NOT archived AND workspace_id = $1 ORDER BY personal_owner_id IS NOT NULL, name",
        &params![actor.workspace_id],
    )
    .await?;
    Ok(rows
        .iter()
        .filter(|r| idx.folder(text(r, "id")) != Access::None)
        // Other people's personal folders only under « Dossiers personnels » for admins.
        .filter(|r| text(r, "personal_owner_id").is_none_or(|p| p == actor.user_id) || idx.admin)
        .map(|r| Value::Object(dto(r, &idx)))
        .collect())
}

pub async fn get_folder(st: &AppState, actor: &Actor, id: &str) -> Result<Value, AppError> {
    let idx = content_index(st, &actor.user_id, &actor.workspace_id).await?;
    let row = one(st, "SELECT * FROM folder WHERE id = $1", &params![id]).await?;
    let Some(row) = row.filter(|_| idx.folder(Some(id)) != Access::None) else {
        return Err(not_here(st, actor, "folder", id, Some("Dossier introuvable.")).await);
    };
    let mut m = dto(&row, &idx);
    m.insert("resolved_theme".into(), resolve_theme(st, text(&row, "id"), None).await?);
    Ok(Value::Object(m))
}

pub async fn create_folder(st: &AppState, actor: &Actor, input: &Value) -> Result<Value, AppError> {
    let idx = content_index(st, &actor.user_id, &actor.workspace_id).await?;
    let parent = present(input.get("parent")).and_then(Value::as_str);
    let refused = match parent {
        None => !idx.admin,
        Some(p) => !idx.folder(Some(p)).at_least(Access::Edit),
    };
    if refused {
        return Err(forbidden(Some("Vous ne pouvez pas créer de dossier ici.")));
    }
    let name = input["name"].as_str().unwrap_or_default();
    let row = one(
        st,
        "INSERT INTO folder (parent_id, name, description, color, icon, created_by, workspace_id) VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING id",
        &params![
            parent,
            js_trim(name),
            present(input.get("description")),
            present(input.get("color")),
            present(input.get("icon")),
            actor.user_id,
            actor.workspace_id
        ],
    )
    .await?;
    let id = row.as_ref().and_then(|r| text(r, "id")).unwrap_or_default().to_string();
    // A new shared folder at the root: every member of the space may add to it, as Metabase's
    // root collection.
    if parent.is_none() {
        exec(
            st,
            "INSERT INTO folder_permission (group_id, folder_id, access) SELECT id, $1, 'edit' FROM user_group WHERE kind = 'all' AND workspace_id = $2",
            &params![id, actor.workspace_id],
        )
        .await?;
    }
    audit(st, Some(&Audited::from(actor)), "folder.create", Some(("folder", Some(&id))), json!({ "name": name })).await;
    get_folder(st, actor, &id).await
}

pub async fn update_folder(st: &AppState, actor: &Actor, id: &str, patch: &Value) -> Result<Value, AppError> {
    let idx = content_index(st, &actor.user_id, &actor.workspace_id).await?;
    let row = one(st, "SELECT * FROM folder WHERE id = $1", &params![id]).await?.ok_or_else(|| not_found(Some("Dossier introuvable.")))?;
    if !idx.folder(Some(id)).at_least(Access::Edit) {
        return Err(forbidden(None));
    }
    let parent = patch.get("parent");
    if text(&row, "personal_owner_id").is_some() && (parent.is_some() || truthy(patch.get("archived"))) {
        return Err(invalid("Un dossier personnel ne se déplace ni ne s’archive.", None));
    }
    if parent.is_some_and(Value::is_null) && text(&row, "parent_id").is_some() && !idx.admin {
        return Err(forbidden(Some("Seul un administrateur range un dossier à la racine.")));
    }
    if let Some(p) = parent.and_then(Value::as_str) {
        if !idx.folder(Some(p)).at_least(Access::Edit) {
            return Err(forbidden(Some("Vous ne pouvez pas déplacer le dossier ici.")));
        }
        if idx.path(Some(p)).iter().any(|f| f["id"] == id) || p == id {
            return Err(invalid("Un dossier ne peut pas se ranger dans lui-même.", None));
        }
    }
    if patch.get("theme").is_some() {
        check_theme(st, &actor.workspace_id, patch.get("theme")).await?;
    }
    let mut fields: Vec<(String, Value)> = vec![];
    for (k, v) in patch.as_object().into_iter().flatten() {
        if k != "parent" && k != "theme" && k != "parent_id" && k != "theme_id" {
            fields.push((k.clone(), v.clone()));
        }
    }
    if let Some(p) = parent {
        fields.push(("parent_id".into(), p.clone()));
    }
    if let Some(t) = patch.get("theme") {
        fields.push(("theme_id".into(), t.clone()));
    }
    if !fields.is_empty() {
        let set: Vec<String> = fields.iter().enumerate().map(|(i, (k, _))| format!("{k} = ${}", i + 2)).collect();
        let mut ps: Vec<Param> = vec![db::p(id)];
        ps.extend(fields.iter().map(|(_, v)| db::p(v)));
        exec(st, &format!("UPDATE folder SET {} WHERE id = $1", set.join(", ")), &ps).await?;
    }
    let names: Vec<&str> = fields.iter().map(|(k, _)| k.as_str()).collect();
    audit(st, Some(&Audited::from(actor)), "folder.update", Some(("folder", Some(id))), json!({ "fields": names })).await;
    get_folder(st, actor, id).await
}

/// The folder and every sub-folder under it, at any depth.
const SUBTREE: &str = "WITH RECURSIVE tree AS (
  SELECT id FROM folder WHERE id = $1
  UNION ALL SELECT f.id FROM folder f JOIN tree t ON f.parent_id = t.id
)";

/// What deleting the subtree takes: its dashboards, and its questions with those of its dashboards.
fn doomed() -> String {
    format!(
        "{SUBTREE},
doomed_dashboard AS (SELECT id FROM dashboard WHERE folder_id IN (SELECT id FROM tree)),
doomed_question AS (
  SELECT id FROM question
  WHERE folder_id IN (SELECT id FROM tree) OR dashboard_id IN (SELECT id FROM doomed_dashboard)
)"
    )
}

/// What a folder holds, sub-folders included — what its deletion would take, or hand to its parent.
pub async fn folder_contents(st: &AppState, actor: &Actor, id: &str) -> Result<Value, AppError> {
    let idx = content_index(st, &actor.user_id, &actor.workspace_id).await?;
    if idx.folder(Some(id)) == Access::None {
        return Err(not_found(Some("Dossier introuvable.")));
    }
    let row = one(
        st,
        &format!(
            "{}
     SELECT (SELECT count(*)::int - 1 FROM tree) AS folders,
            (SELECT count(*)::int FROM doomed_dashboard) AS dashboards,
            (SELECT count(*)::int FROM doomed_question) AS questions",
            doomed()
        ),
        &params![id],
    )
    .await?;
    Ok(row.map(Value::Object).unwrap_or_else(|| json!({ "folders": 0, "dashboards": 0, "questions": 0 })))
}

/// Deletes a folder. `move`: what it holds goes up to its parent. `delete`: everything under it
/// goes too; refused while a question left outside still relies on a model or a metric it holds.
pub async fn delete_folder(st: &AppState, actor: &Actor, id: &str, mode: &str) -> Result<(), AppError> {
    let idx = content_index(st, &actor.user_id, &actor.workspace_id).await?;
    let row = one(st, "SELECT * FROM folder WHERE id = $1", &params![id]).await?;
    let Some(row) = row.filter(|_| idx.folder(Some(id)) != Access::None) else {
        return Err(not_found(Some("Dossier introuvable.")));
    };
    if text(&row, "personal_owner_id").is_some() {
        return Err(invalid("Un dossier personnel ne se supprime pas.", None));
    }
    if !idx.folder(Some(id)).at_least(Access::Manage) {
        return Err(forbidden(Some("Il faut le droit de gestion sur le dossier pour le supprimer.")));
    }
    let parent = val(&row, "parent_id");
    if mode == "move" && parent.is_null() && !idx.admin {
        return Err(forbidden(Some("Seul un administrateur range des éléments à la racine.")));
    }
    let tree = many(st, &format!("{SUBTREE} SELECT id FROM tree"), &params![id]).await?;
    if mode == "delete" && tree.iter().any(|f| !idx.folder(text(f, "id")).at_least(Access::Edit)) {
        return Err(forbidden(Some("Un sous-dossier vous est fermé : il ne peut pas être supprimé avec le reste.")));
    }
    let mut c = st.db().await?;
    let t = c.transaction().await?;
    if mode == "move" {
        for table in ["question", "dashboard"] {
            db::exec(&t, &format!("UPDATE {table} SET folder_id = $2 WHERE folder_id = $1"), &params![id, parent]).await?;
        }
        db::exec(&t, "UPDATE folder SET parent_id = $2 WHERE parent_id = $1", &params![id, parent]).await?;
    } else {
        let relying = db::one(
            &t,
            &format!(
                "{}
         SELECT count(*)::int AS n FROM question o
         WHERE o.id NOT IN (SELECT id FROM doomed_question) AND NOT o.archived
           AND EXISTS (SELECT 1 FROM doomed_question d WHERE o.query::text LIKE '%' || d.id || '%')",
                doomed()
            ),
            &params![id],
        )
        .await?;
        let n = relying.as_ref().and_then(|r| r.get("n")).and_then(Value::as_i64).unwrap_or(0);
        if n > 0 {
            return Err(AppError::new(
                "CONFLICT",
                format!("{n} question(s) hors du dossier s'appuient sur un modèle ou une métrique qu'il contient : déplacez-les d'abord, ou reportez le contenu dans le dossier parent."),
            ));
        }
        db::exec(&t, &format!("{} DELETE FROM question WHERE id IN (SELECT id FROM doomed_question)", doomed()), &params![id]).await?;
        db::exec(&t, &format!("{} DELETE FROM dashboard WHERE id IN (SELECT id FROM doomed_dashboard)", doomed()), &params![id]).await?;
    }
    // Its sub-folders, if any are left, and its permissions go with it (ON DELETE CASCADE).
    db::exec(&t, "DELETE FROM folder WHERE id = $1", &params![id]).await?;
    t.commit().await?;
    audit(st, Some(&Audited::from(actor)), "folder.delete", Some(("folder", Some(id))), json!({ "name": val(&row, "name"), "mode": mode })).await;
    Ok(())
}

/// Questions, models, metrics, dashboards and sub-folders of a folder the person may see.
pub async fn folder_items(st: &AppState, actor: &Actor, folder_id: Option<&str>) -> Result<Value, AppError> {
    let idx = content_index(st, &actor.user_id, &actor.workspace_id).await?;
    if folder_id.is_some() && idx.folder(folder_id) == Access::None {
        return Err(not_found(Some("Dossier introuvable.")));
    }
    let rows = many(
        st,
        "SELECT * FROM folder WHERE NOT archived AND workspace_id = $3 AND parent_id IS NOT DISTINCT FROM $1
         AND (personal_owner_id IS NULL OR personal_owner_id = $2) ORDER BY name",
        &params![folder_id, actor.user_id, actor.workspace_id],
    )
    .await?;
    let folders: Vec<Value> = rows.iter().filter(|f| idx.folder(text(f, "id")) != Access::None).map(|f| Value::Object(dto(f, &idx))).collect();
    let items = items_where(st, actor, &idx, "folder_id IS NOT DISTINCT FROM $1", params![folder_id].to_vec()).await?;
    Ok(json!({ "folders": folders, "items": items }))
}

/// The items (questions, models, metrics outside dashboards, and dashboards) of the space the
/// person may see, matching `where` (whose parameters are `params`).
pub async fn items_where(st: &AppState, actor: &Actor, idx: &ContentIndex, r#where: &str, mut ps: Vec<Param>) -> Result<Vec<Value>, AppError> {
    let n = ps.len();
    let sql = format!(
        "SELECT * FROM (
       SELECT CASE type WHEN 'question' THEN 'question' ELSE type END AS kind, id, name, description, folder_id,
              visualization->>'type' AS viz, updated_at, updated_by, created_by, archived, workspace_id,
              NULL::text AS status, NULL::uuid AS status_by, NULL::timestamptz AS status_at
       FROM question WHERE dashboard_id IS NULL -- a dashboard's own questions live in it, not in a folder
       UNION ALL
       SELECT 'dashboard', id, name, description, folder_id, NULL, updated_at, updated_by, created_by, archived, workspace_id,
              status, status_by, status_at FROM dashboard
     ) i
     CROSS JOIN LATERAL (SELECT EXISTS (SELECT 1 FROM bookmark b WHERE b.user_id = ${} AND b.item_id = i.id) AS bookmarked) bm
     WHERE NOT archived AND workspace_id = ${} AND {where} ORDER BY name",
        n + 1,
        n + 2,
        r#where = r#where
    );
    ps.push(db::p(&actor.user_id));
    ps.push(db::p(&actor.workspace_id));
    let rows = many(st, &sql, &ps).await?;
    let visible: Vec<&Row> = rows
        .iter()
        .filter(|r| idx.item(text(r, "kind").unwrap_or_default(), text(r, "id").unwrap_or_default(), text(r, "folder_id"), text(r, "created_by")) != Access::None)
        .collect();
    let ids: Vec<Option<&str>> = visible.iter().flat_map(|r| [text(r, "updated_by"), text(r, "status_by")]).collect();
    let users = summary_of(st, &ids).await?;
    Ok(visible
        .iter()
        .map(|r| {
            let mut m = Map::new();
            m.insert("kind".into(), val(r, "kind"));
            m.insert("id".into(), val(r, "id"));
            m.insert("name".into(), val(r, "name"));
            m.insert("description".into(), val(r, "description"));
            m.insert("folder".into(), val(r, "folder_id"));
            if let Some(viz) = text(r, "viz").filter(|v| !v.is_empty()) {
                m.insert("viz".into(), Value::from(viz));
            }
            m.insert("updated_at".into(), val(r, "updated_at"));
            m.insert("updated_by".into(), person(&users, text(r, "updated_by")));
            m.insert("bookmarked".into(), val(r, "bookmarked"));
            if let Some(s) = text(r, "status") {
                m.insert("status".into(), json!({ "value": s, "by": person(&users, text(r, "status_by")), "at": val(r, "status_at") }));
            }
            Value::Object(m)
        })
        .collect())
}

// ── Droits de dossier et partages ────────────────────────────────────────────

/// The rights of the groups on the folders of the actor's space.
pub async fn folder_permissions(st: &AppState, actor: &Actor) -> Result<Vec<Row>, AppError> {
    many(
        st,
        "SELECT p.group_id AS group, p.folder_id AS folder, p.access FROM folder_permission p JOIN folder f ON f.id = p.folder_id
     WHERE f.workspace_id = $1",
        &params![actor.workspace_id],
    )
    .await
}

/// Sets a group's right on a folder (`access`: `view`, `edit`, `manage`, `none` or `inherit`).
pub async fn set_folder_permission(st: &AppState, actor: &Actor, group: &str, folder: &str, access: &str) -> Result<(), AppError> {
    let idx = content_index(st, &actor.user_id, &actor.workspace_id).await?;
    if !idx.folder(Some(folder)).at_least(Access::Manage) {
        return Err(forbidden(Some("Il faut le droit « Gestion » sur ce dossier.")));
    }
    assert_group_here(st, actor, group).await?;
    if access == "inherit" {
        exec(st, "DELETE FROM folder_permission WHERE group_id = $1 AND folder_id = $2", &params![group, folder]).await?;
    } else {
        exec(
            st,
            "INSERT INTO folder_permission (group_id, folder_id, access) VALUES ($1, $2, $3)
       ON CONFLICT (group_id, folder_id) DO UPDATE SET access = EXCLUDED.access",
            &params![group, folder, access],
        )
        .await?;
    }
    audit(st, Some(&Audited::from(actor)), "permission.folder", Some(("folder", Some(folder))), json!({ "group": group, "access": access })).await;
    Ok(())
}

pub async fn list_shares(st: &AppState, actor: &Actor, kind: &str, id: &str) -> Result<Vec<Row>, AppError> {
    assert_item_access(st, actor, kind, id, Access::View).await?;
    many(
        st,
        "SELECT s.id, s.principal_kind, s.principal_id, s.access, coalesce(u.name, g.name) AS name, u.email
     FROM item_share s LEFT JOIN app_user u ON s.principal_kind = 'user' AND u.id = s.principal_id
     LEFT JOIN user_group g ON s.principal_kind = 'group' AND g.id = s.principal_id
     WHERE s.item_kind = $1 AND s.item_id = $2 ORDER BY name",
        &params![kind, id],
    )
    .await
}

/// Shares an item (`SHARE_INPUT`).
pub async fn share(st: &AppState, actor: &Actor, input: &Value) -> Result<(), AppError> {
    let kind = input["item_kind"].as_str().unwrap_or_default();
    let item = input["item_id"].as_str().unwrap_or_default();
    assert_item_access(st, actor, kind, item, Access::Edit).await?;
    if input["principal_kind"] == "group" {
        assert_group_here(st, actor, input["principal_id"].as_str().unwrap_or_default()).await?;
    }
    exec(
        st,
        "INSERT INTO item_share (item_kind, item_id, principal_kind, principal_id, access, created_by) VALUES ($1, $2, $3, $4, $5, $6)
     ON CONFLICT (item_kind, item_id, principal_kind, principal_id) DO UPDATE SET access = EXCLUDED.access",
        &params![kind, item, input["principal_kind"], input["principal_id"], input["access"], actor.user_id],
    )
    .await?;
    audit(st, Some(&Audited::from(actor)), "share.add", Some((kind, Some(item))), json!({ "to": input["principal_id"], "access": input["access"] })).await;
    Ok(())
}

pub async fn unshare(st: &AppState, actor: &Actor, share_id: &str) -> Result<(), AppError> {
    let row = one(st, "SELECT item_kind, item_id FROM item_share WHERE id = $1", &params![share_id]).await?.ok_or_else(|| not_found(None))?;
    let kind = text(&row, "item_kind").unwrap_or_default();
    let item = text(&row, "item_id").unwrap_or_default();
    assert_item_access(st, actor, kind, item, Access::Edit).await?;
    exec(st, "DELETE FROM item_share WHERE id = $1", &params![share_id]).await?;
    audit(st, Some(&Audited::from(actor)), "share.remove", Some((kind, Some(item))), json!({})).await;
    Ok(())
}

/// A group of the actor's space — the only ones its rights and shares may name.
pub async fn assert_group_here(st: &AppState, actor: &Actor, group: &str) -> Result<(), AppError> {
    let row = one(st, "SELECT 1 FROM user_group WHERE id = $1 AND workspace_id = $2", &params![group, actor.workspace_id]).await?;
    if row.is_none() {
        return Err(not_found(Some("Groupe introuvable dans cet espace.")));
    }
    Ok(())
}

/// Fails unless the person has at least `min` on the item. Returns their access.
pub async fn assert_item_access(st: &AppState, actor: &Actor, kind: &str, id: &str, min: Access) -> Result<Access, AppError> {
    let idx = content_index(st, &actor.user_id, &actor.workspace_id).await?;
    let access = if kind == "folder" {
        idx.folder(Some(id))
    } else if kind == "dashboard" {
        let row = one(st, "SELECT folder_id, created_by FROM dashboard WHERE id = $1", &params![id]).await?.ok_or_else(|| not_found(None))?;
        idx.item(kind, id, text(&row, "folder_id"), text(&row, "created_by"))
    } else {
        let row = one(st, &format!("{QUESTION_ROWS} WHERE q.id = $1"), &params![id]).await?.ok_or_else(|| not_found(None))?;
        question_access(&idx, &row)
    };
    if access == Access::None {
        let k = if kind == "folder" || kind == "dashboard" { kind } else { "question" };
        return Err(not_here(st, actor, k, id, None).await);
    }
    if !access.at_least(min) {
        return Err(AppError::new(
            "FORBIDDEN",
            if min == Access::View { "Vous n'avez pas accès à cet élément." } else { "Vous ne pouvez pas modifier cet élément." },
        ));
    }
    Ok(access)
}

// ── Favoris, récents, recherche ──────────────────────────────────────────────

pub async fn set_bookmark(st: &AppState, actor: &Actor, kind: &str, id: &str, on: bool) -> Result<(), AppError> {
    if on {
        exec(st, "INSERT INTO bookmark (user_id, item_kind, item_id) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING", &params![actor.user_id, kind, id]).await?;
    } else {
        exec(st, "DELETE FROM bookmark WHERE user_id = $1 AND item_id = $2", &params![actor.user_id, id]).await?;
    }
    Ok(())
}

/// The person's favourites in the order they chose: those named take these places, in turn.
pub async fn order_bookmarks(st: &AppState, actor: &Actor, ids: &[Value]) -> Result<(), AppError> {
    exec(
        st,
        "UPDATE bookmark b SET position = o.n FROM unnest($2::uuid[]) WITH ORDINALITY AS o(id, n)
     WHERE b.user_id = $1 AND b.item_id = o.id",
        &params![actor.user_id, ids],
    )
    .await?;
    Ok(())
}

pub async fn record_view(st: &AppState, actor: &Actor, kind: &str, id: &str) -> Result<(), AppError> {
    exec(
        st,
        "INSERT INTO recent_view (user_id, item_kind, item_id) VALUES ($1, $2, $3)
     ON CONFLICT (user_id, item_kind, item_id) DO UPDATE SET viewed_at = now()",
        &params![actor.user_id, kind, id],
    )
    .await?;
    Ok(())
}

fn rank_by(items: &mut [Value], order: &[Row], missing: usize) {
    let rank: std::collections::HashMap<&str, usize> = order.iter().enumerate().filter_map(|(i, r)| text(r, "item_id").map(|id| (id, i))).collect();
    items.sort_by_key(|v| v["id"].as_str().and_then(|id| rank.get(id).copied()).unwrap_or(missing));
}

pub async fn home_items(st: &AppState, actor: &Actor) -> Result<Value, AppError> {
    let idx = content_index(st, &actor.user_id, &actor.workspace_id).await?;
    let mut recent = items_where(
        st,
        actor,
        &idx,
        "id IN (SELECT item_id FROM recent_view WHERE user_id = $1 ORDER BY viewed_at DESC LIMIT 12)",
        params![actor.user_id].to_vec(),
    )
    .await?;
    let order = many(st, "SELECT item_id FROM recent_view WHERE user_id = $1 ORDER BY viewed_at DESC LIMIT 12", &params![actor.user_id]).await?;
    rank_by(&mut recent, &order, 99);
    let mut bookmarks = items_where(st, actor, &idx, "id IN (SELECT item_id FROM bookmark WHERE user_id = $1)", params![actor.user_id].to_vec()).await?;
    // In the order the person gave them; the others after, as they were added.
    let placed = many(st, "SELECT item_id FROM bookmark WHERE user_id = $1 ORDER BY position NULLS LAST, created_at", &params![actor.user_id]).await?;
    rank_by(&mut bookmarks, &placed, 999);
    let mut latest = items_where(st, actor, &idx, "updated_at > now() - interval '60 days'", vec![]).await?;
    latest.sort_by(|a, b| b["updated_at"].as_str().unwrap_or_default().cmp(a["updated_at"].as_str().unwrap_or_default()));
    latest.truncate(8);
    Ok(json!({ "recent": recent, "bookmarks": bookmarks, "latest": latest }))
}

pub async fn search(st: &AppState, actor: &Actor, q: &str, limit: usize, kind: Option<&str>) -> Result<Value, AppError> {
    let idx = content_index(st, &actor.user_id, &actor.workspace_id).await?;
    let mut escaped = String::new();
    for ch in q.chars() {
        if matches!(ch, '\\' | '%' | '_') {
            escaped.push('\\');
        }
        escaped.push(ch);
    }
    let like = format!("%{escaped}%");
    let mut items = match kind {
        Some(k) => items_where(st, actor, &idx, "(name ILIKE $1 OR description ILIKE $1) AND kind = $2", params![like, k].to_vec()).await?,
        None => items_where(st, actor, &idx, "(name ILIKE $1 OR description ILIKE $1)", params![like].to_vec()).await?,
    };
    let rows = many(st, "SELECT * FROM folder WHERE NOT archived AND workspace_id = $2 AND name ILIKE $1 LIMIT 50", &params![like, actor.workspace_id]).await?;
    let mut folders: Vec<Value> = rows
        .iter()
        .filter(|f| idx.folder(text(f, "id")) != Access::None && text(f, "personal_owner_id").is_none_or(|p| p == actor.user_id))
        .map(|f| Value::Object(dto(f, &idx)))
        .collect();
    items.truncate(limit);
    folders.truncate(10);
    Ok(json!({ "items": items, "folders": folders }))
}
