//! La structure synchronisée et ses métadonnées (`packages/core/src/sources/metadata.ts`) : ce
//! que l'écran « Structure » édite, ce que le builder, l'éditeur SQL et le copilote lisent. Chaque
//! lecture est filtrée par les droits du lecteur : une table refusée n'existe pas pour lui, une
//! colonne cachée non plus.

use crate::datasources::assert_own_source;
use crate::sync::{live_values, scoped_values, ColumnFilter};
use crate::util::{self, txt, val};
use eodia_base::audit::{audit, Audited};
use eodia_base::db::{self, p, Param, Row};
use eodia_base::decide::{column_access, table_access};
use eodia_base::error::not_found;
use eodia_base::snapshot::{ColumnAccess, DataAccess, Snapshot};
use eodia_base::trino::quote_ident as quote;
use eodia_base::{params, Actor, AppError, AppState};
use serde_json::{json, Map, Value};
use std::collections::HashMap;

fn table_dto(r: &Row, columns: Option<Vec<Value>>) -> Value {
    let mut o = Map::new();
    o.insert("id".into(), val(r, "id"));
    o.insert("datasource".into(), val(r, "datasource_id"));
    o.insert("schema".into(), val(r, "schema_name"));
    o.insert("name".into(), val(r, "name"));
    o.insert("qualified".into(), json!(format!("{}.{}.{}", quote(&txt(r, "catalog")), quote(&txt(r, "schema_name")), quote(&txt(r, "name")))));
    for k in ["label", "description", "native_comment", "visibility", "entity", "color", "icon", "display_column", "row_count"] {
        o.insert(k.into(), val(r, k));
    }
    o.insert("kind".into(), r.get("kind").filter(|k| !k.is_null()).cloned().unwrap_or(json!("table")));
    o.insert("status".into(), val(r, "status"));
    o.insert("synced_at".into(), val(r, "synced_at"));
    if let Some(columns) = columns {
        o.insert("columns".into(), Value::Array(columns));
    }
    Value::Object(o)
}

fn column_dto(r: &Row) -> Value {
    let fk = match r.get("fk_column").filter(|v| !v.is_null()) {
        Some(c) => json!({ "column": c, "table": val(r, "fk_table"), "name": val(r, "fk_name") }),
        None => Value::Null,
    };
    json!({
        "id": val(r, "id"),
        "table": val(r, "table_id"),
        "name": val(r, "name"),
        "position": val(r, "position"),
        "type": val(r, "data_type"),
        "native_type": val(r, "native_type"),
        "label": val(r, "label"),
        "description": val(r, "description"),
        "native_comment": val(r, "native_comment"),
        "visibility": val(r, "visibility"),
        "semantic": val(r, "semantic_type"),
        "format": r.get("format").filter(|f| !f.is_null()).cloned().unwrap_or_else(|| json!({})),
        "unit": val(r, "unit"),
        "pk": val(r, "is_pk"),
        "nullable": val(r, "nullable"),
        "fk": fk,
        "fingerprint": val(r, "fingerprint"),
        "has_values": val(r, "has_values"),
        "status": val(r, "status"),
        "type_changed_from": val(r, "type_changed_from"),
    })
}

const TABLE_SELECT: &str = "SELECT t.*, d.catalog FROM db_table t JOIN datasource d ON d.id = t.datasource_id";
const COLUMN_SELECT: &str = "
  SELECT c.*, r.to_column_id AS fk_column, tc.table_id AS fk_table, tc.name AS fk_name
  FROM db_column c
  LEFT JOIN db_relation r ON r.from_column_id = c.id
  LEFT JOIN db_column tc ON tc.id = r.to_column_id";

fn readable(snap: &Snapshot, who: &str, id: &str, datasource: &str, schema: &str) -> bool {
    table_access(snap, who, datasource, schema, Some(id)).access != DataAccess::None
}

/// The columns a person may cite: hidden ones removed, masked ones kept (they read a mask).
fn visible_columns(snap: &Snapshot, who: &str, table_id: &str, columns: Vec<Value>) -> Vec<Value> {
    let Some(t) = snap.tables.get(table_id) else { return columns };
    columns.into_iter().filter(|c| column_access(snap, who, t, &util::js_str(c.get("name"))).access != ColumnAccess::Hidden).collect()
}

#[derive(Default, Clone, Copy)]
pub struct ListTables<'a> {
    pub datasource: Option<&'a str>,
    pub include_removed: bool,
    pub with_columns: bool,
}

/// The tables a person may read, with their columns if asked.
pub async fn list_tables(st: &AppState, actor: &Actor, opts: ListTables<'_>) -> Result<Vec<Value>, AppError> {
    let snap = st.snapshot().await?;
    let who = actor.principal();
    let mut params: Vec<Param> = vec![];
    let mut wheres: Vec<String> = vec![];
    if let Some(ds) = opts.datasource.filter(|d| !d.is_empty()) {
        params.push(p(ds));
        wheres.push(format!("t.datasource_id = ${}", params.len()));
    }
    if !opts.include_removed {
        wheres.push("t.status = 'active'".into());
    }
    let sql = format!(
        "{TABLE_SELECT} {} ORDER BY t.schema_name, t.label",
        if wheres.is_empty() { String::new() } else { format!("WHERE {}", wheres.join(" AND ")) }
    );
    let rows: Vec<Row> = util::many(st, &sql, &params)
        .await?
        .into_iter()
        .filter(|t| readable(&snap, &who, &txt(t, "id"), &txt(t, "datasource_id"), &txt(t, "schema_name")))
        .collect();
    if !opts.with_columns {
        return Ok(rows.iter().map(|r| table_dto(r, None)).collect());
    }
    let ids: Vec<String> = rows.iter().map(|r| txt(r, "id")).collect();
    let cols = util::many(
        st,
        &format!(
            "{COLUMN_SELECT} WHERE c.table_id = ANY($1) {} ORDER BY c.position",
            if opts.include_removed { "" } else { "AND c.status = 'active'" }
        ),
        &params![ids],
    )
    .await?;
    let mut by_table: HashMap<String, Vec<Value>> = HashMap::new();
    for c in &cols {
        by_table.entry(txt(c, "table_id")).or_default().push(column_dto(c));
    }
    Ok(rows
        .iter()
        .map(|r| {
            let id = txt(r, "id");
            let columns = by_table.remove(&id).unwrap_or_default();
            table_dto(r, Some(visible_columns(&snap, &who, &id, columns)))
        })
        .collect())
}

/// A table with its columns — `NOT_FOUND` when the person may not read it.
pub async fn get_table(st: &AppState, actor: &Actor, id: &str, include_removed: bool) -> Result<Value, AppError> {
    let snap = st.snapshot().await?;
    let who = actor.principal();
    let row = util::one(st, &format!("{TABLE_SELECT} WHERE t.id = $1"), &params![id]).await?;
    let Some(row) = row.filter(|r| readable(&snap, &who, &txt(r, "id"), &txt(r, "datasource_id"), &txt(r, "schema_name"))) else {
        return Err(not_found(Some("Table introuvable.")));
    };
    let cols = util::many(
        st,
        &format!(
            "{COLUMN_SELECT} WHERE c.table_id = $1 {} ORDER BY c.status, c.position",
            if include_removed { "" } else { "AND c.status = 'active'" }
        ),
        &params![id],
    )
    .await?;
    Ok(table_dto(&row, Some(visible_columns(&snap, &who, id, cols.iter().map(column_dto).collect()))))
}

enum Describes<'a> {
    Table(&'a str),
    Column(&'a str),
}

/// The metadata of a source is written from its own space: one it is shared with reads its
/// descriptions but does not rewrite them.
async fn assert_describes(st: &AppState, actor: &Actor, by: Describes<'_>) -> Result<(), AppError> {
    let row = match by {
        Describes::Table(id) => util::one(st, "SELECT datasource_id FROM db_table WHERE id = $1", &params![id]).await?,
        Describes::Column(id) => {
            util::one(st, "SELECT t.datasource_id FROM db_column c JOIN db_table t ON t.id = c.table_id WHERE c.id = $1", &params![id]).await?
        }
    };
    let Some(row) = row else {
        return Err(not_found(Some(if matches!(by, Describes::Table(_)) { "Table introuvable." } else { "Colonne introuvable." })));
    };
    assert_own_source(st, actor, &txt(&row, "datasource_id")).await
}

const TABLE_FIELDS: [&str; 7] = ["label", "description", "visibility", "entity", "color", "icon", "display_column"];
const COLUMN_FIELDS: [&str; 5] = ["label", "description", "visibility", "format", "unit"];

/// A validated patch's fields, in their order — only those the table has (never cited otherwise).
fn fields_of<'a>(patch: &'a Value, allowed: &[&str]) -> Vec<(&'a str, &'a Value)> {
    patch.as_object().map(|m| m.iter().filter(|(k, _)| allowed.contains(&k.as_str())).map(|(k, v)| (k.as_str(), v)).collect()).unwrap_or_default()
}

/// Writes a table's metadata (a `TablePatch` already validated).
pub async fn patch_table(st: &AppState, actor: &Actor, id: &str, patch: &Value) -> Result<Value, AppError> {
    assert_describes(st, actor, Describes::Table(id)).await?;
    let fields = fields_of(patch, &TABLE_FIELDS);
    if !fields.is_empty() {
        let sets: Vec<String> = fields.iter().enumerate().map(|(i, (k, _))| format!("{k} = ${}", i + 2)).collect();
        let mut values = vec![p(id)];
        values.extend(fields.iter().map(|(_, v)| p(*v)));
        let n = util::exec(st, &format!("UPDATE db_table SET {}, updated_at = now() WHERE id = $1", sets.join(", ")), &values).await?;
        if n == 0 {
            return Err(not_found(Some("Table introuvable.")));
        }
        let names: Vec<&str> = fields.iter().map(|(k, _)| *k).collect();
        audit(st, Some(&Audited::from(actor)), "metadata.table", Some(("table", Some(id))), json!({ "fields": names })).await;
    }
    get_table(st, actor, id, true).await
}

/// Writes a column's metadata (a `ColumnPatch` already validated): its semantic type is then the
/// person's, and a key it points to replaces the detected one.
pub async fn patch_column(st: &AppState, actor: &Actor, id: &str, patch: &Value) -> Result<Value, AppError> {
    let fk = patch.get("fk");
    let semantic = patch.get("semantic");
    assert_describes(st, actor, Describes::Column(id)).await?;
    {
        let mut c = st.db().await?;
        let tx = c.transaction().await.map_err(eodia_base::error::internal)?;
        if db::one(&tx, "SELECT table_id FROM db_column WHERE id = $1", &params![id]).await?.is_none() {
            return Err(not_found(Some("Colonne introuvable.")));
        }
        let mut fields: Vec<(&str, Value)> = fields_of(patch, &COLUMN_FIELDS).into_iter().map(|(k, v)| (k, v.clone())).collect();
        if let Some(s) = semantic {
            fields.push(("semantic_type", s.clone()));
            fields.push(("semantic_source", json!("user")));
        }
        if !fields.is_empty() {
            let sets: Vec<String> = fields.iter().enumerate().map(|(i, (k, _))| format!("{k} = ${}", i + 2)).collect();
            let mut values = vec![p(id)];
            values.extend(fields.iter().map(|(_, v)| p(v)));
            db::exec(&tx, &format!("UPDATE db_column SET {}, updated_at = now() WHERE id = $1", sets.join(", ")), &values).await?;
        }
        match fk {
            None => {}
            Some(Value::Null) => {
                db::exec(&tx, "DELETE FROM db_relation WHERE from_column_id = $1", &params![id]).await?;
            }
            Some(fk) => {
                db::exec(
                    &tx,
                    "INSERT INTO db_relation (from_column_id, to_column_id, origin) VALUES ($1, $2, 'manual')
           ON CONFLICT (from_column_id) DO UPDATE SET to_column_id = EXCLUDED.to_column_id, origin = 'manual'",
                    &params![id, fk],
                )
                .await?;
                if semantic.is_none() {
                    db::exec(&tx, "UPDATE db_column SET semantic_type = 'fk', semantic_source = 'user' WHERE id = $1", &params![id]).await?;
                }
            }
        }
        tx.commit().await.map_err(eodia_base::error::internal)?;
    }
    let keys: Vec<&String> = patch.as_object().map(|m| m.keys().collect()).unwrap_or_default();
    audit(st, Some(&Audited::from(actor)), "metadata.column", Some(("column", Some(id))), json!({ "fields": keys })).await;
    let row = util::one(st, &format!("{COLUMN_SELECT} WHERE c.id = $1"), &params![id]).await?;
    Ok(row.map(|r| column_dto(&r)).unwrap_or(Value::Null))
}

// ── Valeurs ──────────────────────────────────────────────────────────────────

fn look_of(value: &str, look: Option<&Row>) -> Value {
    match look {
        Some(l) => json!({ "value": value, "label": val(l, "label"), "color": val(l, "color"), "icon": val(l, "icon"), "image_url": val(l, "image_url") }),
        None => json!({ "value": value }),
    }
}

/// A column's values for a filter list: those described in « Structure », or read live under the
/// reader's identity when they see only part of the rows, when none are kept, or for a search.
pub async fn column_values(st: &AppState, shared: &eodia_base::Shared, actor: &Actor, column_id: &str, search: &str) -> Result<Value, AppError> {
    let snap = st.snapshot().await?;
    let who = actor.principal();
    let Some(col) = util::one(
        st,
        "SELECT c.table_id, t.datasource_id, t.schema_name, c.name, c.has_values FROM db_column c JOIN db_table t ON t.id = c.table_id WHERE c.id = $1",
        &params![column_id],
    )
    .await?
    else {
        return Err(not_found(Some("Colonne introuvable.")));
    };
    let decision = table_access(&snap, &who, &txt(&col, "datasource_id"), &txt(&col, "schema_name"), Some(&txt(&col, "table_id")));
    if decision.access == DataAccess::None {
        return Err(not_found(Some("Colonne introuvable.")));
    }
    if let Some(t) = snap.tables.get(&txt(&col, "table_id")) {
        if column_access(&snap, &who, t, &txt(&col, "name")).access != ColumnAccess::Read {
            return Ok(json!({ "values": [], "complete": true }));
        }
    }
    let stored = util::many(
        st,
        "SELECT value, label, color, icon, image_url, count, position FROM column_value WHERE column_id = $1 ORDER BY position, value",
        &params![column_id],
    )
    .await?;
    if decision.access == DataAccess::Restricted || !util::truthy(col.get("has_values")) || !search.is_empty() {
        let mut looks: HashMap<String, &Row> = HashMap::new();
        for v in &stored {
            looks.insert(txt(v, "value"), v);
        }
        let live = live_values(shared, &who, column_id, search, 100).await.unwrap_or_default();
        let complete = live.len() < 100;
        let values: Vec<Value> = live.iter().map(|v| look_of(v, looks.get(v).copied())).collect();
        return Ok(json!({ "values": values, "complete": complete }));
    }
    // Described values the data no longer holds (no count while the others have one) are not offered.
    let counted = stored.iter().any(|v| v.get("count").is_some_and(|c| !c.is_null()));
    let values: Vec<Value> = stored
        .iter()
        .filter(|v| !counted || v.get("count").is_some_and(|c| !c.is_null()))
        .map(|v| {
            let mut o = v.clone();
            o.shift_remove("position");
            Value::Object(o)
        })
        .collect();
    Ok(json!({ "values": values, "complete": true }))
}

/// The values of a column for a dashboard filter, read live under the reader's identity, with
/// their looks and counts (`count`, and `scoped` within the other filters).
pub async fn scoped_column_values(
    st: &AppState,
    shared: &eodia_base::Shared,
    actor: &Actor,
    column_id: &str,
    filters: &[ColumnFilter],
    search: &str,
) -> Result<Value, AppError> {
    let snap = st.snapshot().await?;
    let Some(col) = util::one(
        st,
        "SELECT c.table_id, t.datasource_id, t.schema_name, c.name FROM db_column c JOIN db_table t ON t.id = c.table_id WHERE c.id = $1",
        &params![column_id],
    )
    .await?
    else {
        return Err(not_found(Some("Colonne introuvable.")));
    };
    let reader = actor.principal();
    if table_access(&snap, &reader, &txt(&col, "datasource_id"), &txt(&col, "schema_name"), Some(&txt(&col, "table_id"))).access == DataAccess::None {
        return Err(not_found(Some("Colonne introuvable.")));
    }
    if let Some(t) = snap.tables.get(&txt(&col, "table_id")) {
        if column_access(&snap, &reader, t, &txt(&col, "name")).access != ColumnAccess::Read {
            return Ok(json!({ "values": [], "complete": true }));
        }
    }
    let limit = 500;
    let live = scoped_values(shared, &reader, column_id, filters, search, limit).await?;
    let stored = util::many(st, "SELECT value, label, color, icon, image_url FROM column_value WHERE column_id = $1", &params![column_id]).await?;
    let mut looks: HashMap<String, &Row> = HashMap::new();
    for v in &stored {
        looks.insert(txt(v, "value"), v);
    }
    let complete = live.len() < limit;
    let values: Vec<Value> = live
        .into_iter()
        .map(|mut v| {
            let look = looks.get(&util::js_str(v.get("value"))).copied();
            if let (Some(o), Some(look)) = (v.as_object_mut(), look) {
                for k in ["label", "color", "icon", "image_url"] {
                    o.insert(k.into(), val(look, k));
                }
            }
            v
        })
        .collect();
    Ok(json!({ "values": values, "complete": complete }))
}

/// Describes a column's values: their labels, colours, icons and order.
pub async fn put_column_values(st: &AppState, actor: &Actor, column_id: &str, values: &[Value]) -> Result<(), AppError> {
    assert_describes(st, actor, Describes::Column(column_id)).await?;
    {
        let mut c = st.db().await?;
        let tx = c.transaction().await.map_err(eodia_base::error::internal)?;
        for (i, v) in values.iter().enumerate() {
            let or_null = |k: &str| v.get(k).cloned().unwrap_or(Value::Null);
            db::exec(
                &tx,
                "INSERT INTO column_value (column_id, value, label, color, icon, image_url, position) VALUES ($1, $2, $3, $4, $5, $6, $7)
         ON CONFLICT (column_id, value) DO UPDATE SET label = EXCLUDED.label, color = EXCLUDED.color, icon = EXCLUDED.icon,
           image_url = EXCLUDED.image_url, position = EXCLUDED.position",
                &params![column_id, or_null("value"), or_null("label"), or_null("color"), or_null("icon"), or_null("image_url"), i],
            )
            .await?;
        }
        tx.commit().await.map_err(eodia_base::error::internal)?;
    }
    audit(st, Some(&Audited::from(actor)), "metadata.values", Some(("column", Some(column_id))), json!({ "count": values.len() })).await;
    Ok(())
}

/// The looks of several columns' values at once: what a result needs to draw its badges.
pub async fn value_looks(st: &AppState, column_ids: &[String]) -> Result<Map<String, Value>, AppError> {
    let mut out = Map::new();
    if column_ids.is_empty() {
        return Ok(out);
    }
    let rows = util::many(
        st,
        "SELECT column_id, value, label, color, icon, image_url FROM column_value
     WHERE column_id = ANY($1) AND (label IS NOT NULL OR color IS NOT NULL OR icon IS NOT NULL OR image_url IS NOT NULL)",
        &params![column_ids],
    )
    .await?;
    for mut r in rows {
        let id = txt(&r, "column_id");
        r.shift_remove("column_id");
        if let Value::Array(list) = out.entry(id).or_insert_with(|| json!([])) {
            list.push(Value::Object(r));
        }
    }
    Ok(out)
}

// ── Relations ────────────────────────────────────────────────────────────────

/// The links between the tables of a source, both ends readable.
pub async fn list_relations(st: &AppState, actor: &Actor, datasource: &str) -> Result<Vec<Value>, AppError> {
    let snap = st.snapshot().await?;
    let who = actor.principal();
    let rows = util::many(
        st,
        "SELECT r.id, fc.table_id AS from_table, r.from_column_id AS from_column, tc.table_id AS to_table, r.to_column_id AS to_column, r.origin,
            ft.schema_name AS fs, tt.schema_name AS ts
     FROM db_relation r JOIN db_column fc ON fc.id = r.from_column_id JOIN db_column tc ON tc.id = r.to_column_id
     JOIN db_table ft ON ft.id = fc.table_id JOIN db_table tt ON tt.id = tc.table_id
     WHERE ft.datasource_id = $1 AND fc.status = 'active' AND tc.status = 'active'",
        &params![datasource],
    )
    .await?;
    Ok(rows
        .iter()
        .filter(|r| readable(&snap, &who, &txt(r, "from_table"), datasource, &txt(r, "fs")) && readable(&snap, &who, &txt(r, "to_table"), datasource, &txt(r, "ts")))
        .map(|r| {
            json!({
                "id": val(r, "id"),
                "from": { "table": val(r, "from_table"), "column": val(r, "from_column") },
                "to": { "table": val(r, "to_table"), "column": val(r, "to_column") },
                "origin": val(r, "origin"),
            })
        })
        .collect())
}

// ── Copier / coller en JSON ──────────────────────────────────────────────────

async fn column_config(st: &AppState, c: &Value) -> Result<Value, AppError> {
    let values = util::many(
        st,
        "SELECT value, label, color, icon, image_url FROM column_value WHERE column_id = $1
     AND (label IS NOT NULL OR color IS NOT NULL OR icon IS NOT NULL OR image_url IS NOT NULL) ORDER BY position",
        &params![util::js_str(c.get("id"))],
    )
    .await?;
    let mut o = Map::new();
    for (k, from) in [("label", "label"), ("description", "description"), ("visibility", "visibility"), ("semantic", "semantic"), ("format", "format"), ("unit", "unit")] {
        o.insert(k.into(), c.get(from).cloned().unwrap_or(Value::Null));
    }
    if !values.is_empty() {
        let list: Vec<Value> = values.into_iter().map(|v| Value::Object(v.into_iter().filter(|(_, x)| !x.is_null()).collect())).collect();
        o.insert("values".into(), Value::Array(list));
    }
    Ok(Value::Object(o))
}

/// A table's metadata, its columns' and their values', as JSON to paste elsewhere.
pub async fn export_table_config(st: &AppState, actor: &Actor, id: &str) -> Result<Value, AppError> {
    let t = get_table(st, actor, id, false).await?;
    let mut columns = Map::new();
    for c in t.get("columns").and_then(Value::as_array).into_iter().flatten() {
        columns.insert(util::js_str(c.get("name")), column_config(st, c).await?);
    }
    let mut table = Map::new();
    for k in TABLE_FIELDS {
        table.insert(k.into(), t.get(k).cloned().unwrap_or(Value::Null));
    }
    Ok(json!({ "kind": "eodia.table", "table": table, "columns": columns }))
}

/// A column's metadata and its values', as JSON.
pub async fn export_column_config(st: &AppState, actor: &Actor, id: &str) -> Result<Value, AppError> {
    let Some(row) = util::one(st, &format!("{COLUMN_SELECT} WHERE c.id = $1"), &params![id]).await? else {
        return Err(not_found(Some("Colonne introuvable.")));
    };
    get_table(st, actor, &txt(&row, "table_id"), false).await?;
    Ok(json!({ "kind": "eodia.column", "column": column_config(st, &column_dto(&row)).await? }))
}

fn without_values(v: Option<&Value>) -> (Value, Option<Vec<Value>>) {
    let mut o = v.and_then(Value::as_object).cloned().unwrap_or_default();
    let values = o.shift_remove("values");
    // `if (values)`: an array, even empty, is applied.
    let values = values.and_then(|v| v.as_array().cloned());
    (Value::Object(o), values)
}

/// Applies a pasted configuration; columns are matched by name, those absent are left alone.
pub async fn import_config(st: &AppState, actor: &Actor, table: Option<&str>, column: Option<&str>, config: &Value) -> Result<Value, AppError> {
    let kind = config.get("kind").and_then(Value::as_str);
    if let (Some("eodia.column"), Some(target)) = (kind, column) {
        let (patch, values) = without_values(config.get("column"));
        patch_column(st, actor, target, &patch).await?;
        if let Some(values) = values {
            put_column_values(st, actor, target, &values).await?;
        }
        return Ok(json!({ "applied": 1 }));
    }
    if let (Some("eodia.table"), Some(target)) = (kind, table) {
        let t = get_table(st, actor, target, false).await?;
        if let Some(patch) = config.get("table").filter(|v| util::truthy(Some(v))) {
            patch_table(st, actor, target, patch).await?;
        }
        let mut applied = 1;
        for c in t.get("columns").and_then(Value::as_array).into_iter().flatten() {
            let Some(conf) = config.get("columns").and_then(|cs| cs.get(util::js_str(c.get("name")))).filter(|v| util::truthy(Some(v))) else { continue };
            let (patch, values) = without_values(Some(conf));
            let id = util::js_str(c.get("id"));
            patch_column(st, actor, &id, &patch).await?;
            if let Some(values) = values {
                put_column_values(st, actor, &id, &values).await?;
            }
            applied += 1;
        }
        return Ok(json!({ "applied": applied }));
    }
    Err(AppError::new("INVALID_INPUT", "Configuration non reconnue : attendu un export de table ou de colonne eodia insights."))
}

// ── Arbre pour l'éditeur SQL et les sélecteurs ───────────────────────────────

/// Every readable table of every source, with its columns: the SQL editor's tree.
pub async fn schema_tree(st: &AppState, actor: &Actor) -> Result<Value, AppError> {
    let tables = list_tables(st, actor, ListTables { with_columns: true, ..Default::default() }).await?;
    let sources = util::many(st, "SELECT id, name, engine, catalog FROM datasource ORDER BY name", &[]).await?;
    let mut out = vec![];
    for d in sources {
        let id = txt(&d, "id");
        let list: Vec<Value> = tables
            .iter()
            .filter(|t| util::js_str(t.get("datasource")) == id && t.get("visibility").and_then(Value::as_str) != Some("hidden"))
            .map(|t| {
                let columns: Vec<Value> = t
                    .get("columns")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter(|c| c.get("visibility").and_then(Value::as_str) != Some("hidden"))
                    .map(|c| json!({ "name": c.get("name"), "type": c.get("type"), "label": c.get("label") }))
                    .collect();
                json!({ "id": t.get("id"), "schema": t.get("schema"), "name": t.get("name"), "label": t.get("label"), "kind": t.get("kind"), "columns": columns })
            })
            .collect();
        if list.is_empty() {
            continue;
        }
        let mut o = d;
        o.insert("tables".into(), Value::Array(list));
        out.push(Value::Object(o));
    }
    Ok(json!({ "datasources": out }))
}
