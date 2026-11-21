//! Groupes et permissions (`packages/core/src/admin/permissions.ts`, routes de `admin.ts`) : ceux
//! de l'espace où l'on agit. Toute écriture recharge l'instantané (l'OPA voit le changement à la
//! requête suivante) et vide le cache de résultats. Les décisions, elles, restent dans
//! `eodia_base::decide` : ce module n'écrit que les règles.

use crate::util::{changed, id_of, read, s, strings};
use axum::extract::{Path, Request, State};
use eodia_base::actor::{require_admin, require_right};
use eodia_base::audit::{audit, Audited};
use eodia_base::decide::is_instance_admin;
use eodia_base::error::{invalid, not_found};
use eodia_base::http::{json, ok};
use eodia_base::rows::row_policy_sql;
use eodia_base::snapshot::{RowCondition, SnapRowPolicy};
use eodia_base::{db, params, Actor, ApiResult, AppError, MaybeActor, Shared};
use eodia_contracts::constants::ADMIN_RIGHTS;
use eodia_contracts::schemas::{COLUMN_RULE, DATA_PERMISSION, FOLDER_PERMISSION, QUERY_PERMISSION, ROW_POLICY_INPUT};
use eodia_contracts::zod::{array, boolean, enumeration, object, string, Schema};
use regex::Regex;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::LazyLock;

static GROUP_INPUT: LazyLock<Schema> = LazyLock::new(|| object(vec![("name", string().min(1).max(120)), ("description", string().max(500).nullable().optional())]));
static MEMBERS: LazyLock<Schema> = LazyLock::new(|| object(vec![("users", array(string()).max(10_000))]));
static DATA_PERM: LazyLock<Schema> = LazyLock::new(|| DATA_PERMISSION.clone().extend(vec![("access", enumeration(&["none", "read", "restricted", "inherit"]))]));
static COLUMN_PERM: LazyLock<Schema> = LazyLock::new(|| COLUMN_RULE.clone().extend(vec![("access", enumeration(&["hidden", "masked", "read", "inherit"]))]));
static FOLDER_PERM: LazyLock<Schema> =
    LazyLock::new(|| FOLDER_PERMISSION.clone().extend(vec![("access", enumeration(&["none", "view", "edit", "manage", "inherit"]))]));
static QUERY_PERM: LazyLock<Schema> =
    LazyLock::new(|| QUERY_PERMISSION.clone().extend(vec![("level", enumeration(&["none", "builder", "sql", "native", "inherit"]))]));
static RIGHT_INPUT: LazyLock<Schema> = LazyLock::new(|| object(vec![("group", string()), ("right", enumeration(ADMIN_RIGHTS)), ("on", boolean())]));

static MASK_FORBIDDEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(;|--|/\*)").unwrap());
static ATTRIBUTE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{\{\s*user\.([A-Za-z_][A-Za-z0-9_]*)\s*\}\}").unwrap());

/// The sources the actor's space reads.
const SPACE_SOURCES: &str = "SELECT id FROM datasource WHERE workspace_id = $1 UNION SELECT datasource_id FROM datasource_share WHERE workspace_id = $1";

fn who(actor: &Actor) -> Audited {
    Audited::from(actor)
}

/// What a right names must belong to the actor's space (`assertInSpace`).
#[derive(Default)]
struct InSpace<'a> {
    group: Option<&'a str>,
    datasource: Option<&'a str>,
    table: Option<&'a str>,
    column: Option<&'a str>,
}

async fn assert_in_space(st: &Shared, actor: &Actor, what: InSpace<'_>) -> Result<(), AppError> {
    let c = st.db().await?;
    fn nonempty(v: Option<&str>) -> Option<&str> {
        v.filter(|s| !s.is_empty())
    }
    if let Some(group) = nonempty(what.group) {
        let g = db::one(&c, "SELECT kind, workspace_id FROM user_group WHERE id = $1", &params![group]).await?;
        if g.as_ref().and_then(|g| g.get("kind")).and_then(Value::as_str) == Some("admin") {
            return Err(invalid("Les administrateurs lisent toujours tout.", None));
        }
        if g.as_ref().and_then(|g| g.get("workspace_id")).and_then(Value::as_str) != Some(actor.workspace_id.as_str()) {
            return Err(not_found(Some("Groupe introuvable dans cet espace.")));
        }
    }
    let (ds, table, column) = (nonempty(what.datasource), nonempty(what.table), nonempty(what.column));
    if ds.is_none() && table.is_none() && column.is_none() {
        return Ok(());
    }
    let id_of_row = |r: Option<db::Row>| r.and_then(|r| r.get("id").and_then(Value::as_str).map(String::from));
    let datasource = match (ds, table, column) {
        (Some(d), _, _) => Some(d.to_string()),
        (None, Some(t), _) => id_of_row(db::one(&c, "SELECT datasource_id AS id FROM db_table WHERE id = $1", &params![t]).await?),
        (None, None, Some(col)) => id_of_row(
            db::one(&c, "SELECT t.datasource_id AS id FROM db_column c JOIN db_table t ON t.id = c.table_id WHERE c.id = $1", &params![col]).await?,
        ),
        _ => None,
    };
    let found = match datasource {
        Some(d) => db::one(&c, &format!("SELECT 1 FROM ({SPACE_SOURCES}) s WHERE s.id = $2"), &params![actor.workspace_id, d]).await?.is_some(),
        None => false,
    };
    if !found {
        return Err(not_found(Some("Source introuvable dans cet espace.")));
    }
    Ok(())
}

// ── Groupes ─────────────────────────────────────────────────────────────────

/// `listGroups`: the groups of the actor's space, after the instance's administrators.
pub async fn list_groups(st: &Shared, actor: &Actor) -> Result<Vec<db::Row>, AppError> {
    let c = st.db().await?;
    db::many(
        &c,
        "SELECT g.id, g.name, g.kind, g.description,
           CASE WHEN g.kind = 'all' THEN (SELECT count(*) FROM workspace_member wm JOIN app_user u ON u.id = wm.user_id WHERE wm.workspace_id = $1 AND u.active)
                ELSE (SELECT count(*) FROM group_member m JOIN app_user u ON u.id = m.user_id WHERE m.group_id = g.id AND u.active) END::int AS members
         FROM user_group g WHERE g.workspace_id = $1 OR g.kind = 'admin'
         ORDER BY CASE g.kind WHEN 'admin' THEN 0 WHEN 'all' THEN 1 ELSE 2 END, g.name",
        &params![actor.workspace_id],
    )
    .await
}

/// `saveGroup`: a new group of the space (`id: None`) or a custom one renamed.
pub async fn save_group(st: &Shared, actor: &Actor, id: Option<&str>, name: &str, description: Option<&str>) -> Result<String, AppError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(invalid("Le nom du groupe est obligatoire.", None));
    }
    let c = st.db().await?;
    let ws = actor.workspace_id.as_str();
    let res = match id {
        Some(id) => {
            c.query_opt(
                "UPDATE user_group SET name = $2, description = $3 WHERE id = $1::text::uuid AND kind = 'custom' AND workspace_id = $4::text::uuid RETURNING id::text",
                &[&id, &name, &description, &ws],
            )
            .await
        }
        None => {
            c.query_opt(
                "INSERT INTO user_group (name, description, workspace_id) VALUES ($1, $2, $3::text::uuid) RETURNING id::text",
                &[&name, &description, &ws],
            )
            .await
        }
    };
    let row = match res {
        Ok(r) => r,
        Err(e) if db::sql_state(&e) == Some("23505") => return Err(AppError::new("CONFLICT", "Un groupe porte déjà ce nom dans cet espace.")),
        Err(e) => return Err(e.into()),
    };
    drop(c);
    let Some(row) = row else { return Err(not_found(Some("Groupe introuvable (les groupes système ne se renomment pas)."))) };
    let gid: String = row.get(0);
    audit(st, Some(&who(actor)), if id.is_some() { "group.update" } else { "group.create" }, Some(("group", Some(&gid))), json!({ "name": name })).await;
    changed(st).await?;
    Ok(gid)
}

/// `deleteGroup`: custom groups only.
pub async fn delete_group(st: &Shared, actor: &Actor, id: &str) -> Result<(), AppError> {
    let c = st.db().await?;
    let n = db::exec(&c, "DELETE FROM user_group WHERE id = $1 AND kind = 'custom' AND workspace_id = $2", &params![id, actor.workspace_id]).await?;
    drop(c);
    if n == 0 {
        return Err(invalid("Les groupes système ne se suppriment pas.", None));
    }
    audit(st, Some(&who(actor)), "group.delete", Some(("group", Some(id))), json!({})).await;
    changed(st).await
}

async fn group_here(st: &Shared, actor: &Actor, id: &str) -> Result<String, AppError> {
    let c = st.db().await?;
    let g = db::one(&c, "SELECT kind, workspace_id FROM user_group WHERE id = $1", &params![id]).await?;
    let kind = g.as_ref().and_then(|g| g.get("kind")).and_then(Value::as_str).unwrap_or_default().to_string();
    let here = g.as_ref().and_then(|g| g.get("workspace_id")).and_then(Value::as_str) == Some(actor.workspace_id.as_str());
    if g.is_none() || (kind != "admin" && !here) {
        return Err(not_found(Some("Groupe introuvable.")));
    }
    Ok(kind)
}

/// `groupMembers`: for « everyone », the space's members; for the administrators, the instance's.
pub async fn group_members(st: &Shared, actor: &Actor, id: &str) -> Result<Vec<db::Row>, AppError> {
    let kind = group_here(st, actor, id).await?;
    let c = st.db().await?;
    db::many(
        &c,
        "SELECT u.id, u.name, u.email, u.color FROM app_user u
         WHERE u.active AND (
           ($2 = 'all' AND u.id IN (SELECT user_id FROM workspace_member WHERE workspace_id = $3))
           OR ($2 <> 'all' AND u.id IN (SELECT user_id FROM group_member WHERE group_id = $1)))
         ORDER BY u.name",
        &params![id, kind, actor.workspace_id],
    )
    .await
}

/// `setMembers`: a group's members replaced — members of the space only.
pub async fn set_members(st: &Shared, actor: &Actor, id: &str, users: &[String]) -> Result<(), AppError> {
    let kind = group_here(st, actor, id).await?;
    if kind == "all" {
        return Err(invalid("Chaque membre de l’espace fait partie de « Tous les membres ».", None));
    }
    if kind == "admin" {
        if !is_instance_admin(&*st.snapshot().await?, &actor.user_id) {
            return Err(AppError::new("FORBIDDEN", "Seuls les administrateurs de l’instance changent ce groupe."));
        }
        if !users.contains(&actor.user_id) {
            return Err(invalid("Vous ne pouvez pas vous retirer vous-même des administrateurs.", None));
        }
    }
    let mut client = st.db().await?;
    let c = client.transaction().await?;
    db::exec(&c, "DELETE FROM group_member WHERE group_id = $1", &params![id]).await?;
    for u in users {
        db::exec(
            &c,
            "INSERT INTO group_member (group_id, user_id)
             SELECT $1, $2 WHERE $3 OR EXISTS (SELECT 1 FROM workspace_member WHERE workspace_id = $4 AND user_id = $2)
             ON CONFLICT DO NOTHING",
            &params![id, u, kind == "admin", actor.workspace_id],
        )
        .await?;
    }
    c.commit().await?;
    drop(client);
    audit(st, Some(&who(actor)), "group.members", Some(("group", Some(id))), json!({ "count": users.len() })).await;
    changed(st).await
}

// ── Permissions ─────────────────────────────────────────────────────────────

/// `permissionsOverview`, folders and attribute names: what the Permissions screen shows.
pub async fn permissions_overview(st: &Shared, actor: &Actor) -> Result<Value, AppError> {
    let groups = "SELECT id FROM user_group WHERE workspace_id = $1";
    let c = st.db().await?;
    let p = params![actor.workspace_id];
    let sql = [
        format!(
            "SELECT group_id AS group, datasource_id AS datasource, schema_name AS schema, table_id AS table, access FROM data_permission
             WHERE group_id IN ({groups}) AND datasource_id IN ({SPACE_SOURCES})"
        ),
        format!(
            "SELECT group_id AS group, datasource_id AS datasource, level FROM query_permission
             WHERE group_id IN ({groups}) AND datasource_id IN ({SPACE_SOURCES})"
        ),
        format!("SELECT group_id AS group, column_id AS column, access, mask FROM column_permission WHERE group_id IN ({groups})"),
        format!("SELECT id, group_id AS group, table_id AS table, match, conditions, description FROM row_policy WHERE group_id IN ({groups})"),
        format!("SELECT group_id AS group, right_name AS right FROM admin_right WHERE group_id IN ({groups})"),
    ];
    let (data, query, columns, rows, rights) = tokio::try_join!(
        db::many(&c, &sql[0], &p),
        db::many(&c, &sql[1], &p),
        db::many(&c, &sql[2], &p),
        db::many(&c, &sql[3], &p),
        db::many(&c, &sql[4], &p),
    )?;
    let attributes: Vec<Value> =
        db::many(&c, "SELECT DISTINCT key FROM user_attribute ORDER BY key", &params![]).await?.into_iter().filter_map(|r| r.get("key").cloned()).collect();
    drop(c);
    let folders = eodia_content::folders::folder_permissions(st, actor).await?;
    Ok(json!({ "data": data, "query": query, "columns": columns, "rows": rows, "rights": rights, "folders": folders, "attributes": attributes }))
}

/// `setDataPermission`: a group's access to a source, a schema or a table (`inherit`: none set).
pub async fn set_data_permission(st: &Shared, actor: &Actor, input: &Value) -> Result<(), AppError> {
    let group = s(input, "group").unwrap_or_default();
    let datasource = s(input, "datasource").unwrap_or_default();
    let schema = input.get("schema").cloned().unwrap_or(Value::Null);
    let table = input.get("table").cloned().unwrap_or(Value::Null);
    let access = s(input, "access").unwrap_or_default();
    assert_in_space(st, actor, InSpace { group: Some(group), datasource: Some(datasource), ..Default::default() }).await?;
    let has_table = table.as_str().is_some_and(|t| !t.is_empty());
    let schema_kept = if has_table { Value::Null } else { schema.clone() };
    let mut client = st.db().await?;
    let c = client.transaction().await?;
    db::exec(
        &c,
        "DELETE FROM data_permission WHERE group_id = $1 AND datasource_id = $2 AND schema_name IS NOT DISTINCT FROM $3 AND table_id IS NOT DISTINCT FROM $4",
        &params![group, datasource, schema_kept, table],
    )
    .await?;
    if access != "inherit" {
        db::exec(
            &c,
            "INSERT INTO data_permission (group_id, datasource_id, schema_name, table_id, access) VALUES ($1, $2, $3, $4, $5)",
            &params![group, datasource, schema_kept, table, access],
        )
        .await?;
    }
    if access == "none" && schema.is_null() && table.is_null() {
        db::exec(
            &c,
            "DELETE FROM data_permission WHERE group_id = $1 AND datasource_id = $2 AND (schema_name IS NOT NULL OR table_id IS NOT NULL)",
            &params![group, datasource],
        )
        .await?;
        db::exec(&c, "UPDATE query_permission SET level = 'none' WHERE group_id = $1 AND datasource_id = $2", &params![group, datasource]).await?;
    }
    c.commit().await?;
    drop(client);
    audit(st, Some(&who(actor)), "permission.data", Some(("datasource", Some(datasource))), input.clone()).await;
    changed(st).await
}

/// `setQueryPermission`: a group's level of query on a source.
pub async fn set_query_permission(st: &Shared, actor: &Actor, input: &Value) -> Result<(), AppError> {
    let group = s(input, "group").unwrap_or_default();
    let datasource = s(input, "datasource").unwrap_or_default();
    let level = s(input, "level").unwrap_or_default();
    assert_in_space(st, actor, InSpace { group: Some(group), datasource: Some(datasource), ..Default::default() }).await?;
    let c = st.db().await?;
    if level == "inherit" {
        db::exec(&c, "DELETE FROM query_permission WHERE group_id = $1 AND datasource_id = $2", &params![group, datasource]).await?;
    } else {
        db::exec(
            &c,
            "INSERT INTO query_permission (group_id, datasource_id, level) VALUES ($1, $2, $3)
             ON CONFLICT (group_id, datasource_id) DO UPDATE SET level = EXCLUDED.level",
            &params![group, datasource, level],
        )
        .await?;
    }
    drop(c);
    audit(st, Some(&who(actor)), "permission.query", Some(("datasource", Some(datasource))), input.clone()).await;
    changed(st).await
}

/// `setColumnRule`: a column hidden or masked for a group (`read`, `inherit`: the rule removed).
pub async fn set_column_rule(st: &Shared, actor: &Actor, input: &Value) -> Result<(), AppError> {
    let group = s(input, "group").unwrap_or_default();
    let column = s(input, "column").unwrap_or_default();
    let access = s(input, "access").unwrap_or_default();
    assert_in_space(st, actor, InSpace { group: Some(group), column: Some(column), ..Default::default() }).await?;
    let c = st.db().await?;
    if access == "inherit" || access == "read" {
        db::exec(&c, "DELETE FROM column_permission WHERE group_id = $1 AND column_id = $2", &params![group, column]).await?;
    } else {
        let mask = s(input, "mask");
        if mask.is_some_and(|m| MASK_FORBIDDEN.is_match(m)) {
            return Err(invalid("Expression de masque invalide.", None));
        }
        db::exec(
            &c,
            "INSERT INTO column_permission (group_id, column_id, access, mask) VALUES ($1, $2, $3, $4)
             ON CONFLICT (group_id, column_id) DO UPDATE SET access = EXCLUDED.access, mask = EXCLUDED.mask",
            &params![group, column, access, mask],
        )
        .await?;
    }
    drop(c);
    audit(st, Some(&who(actor)), "permission.column", Some(("column", Some(column))), json!({ "group": group, "access": access })).await;
    changed(st).await
}

/// `saveRowPolicy`: a group's row rule on a table, compiled once (placeholder attributes) so a
/// rule that cannot compile is refused now.
pub async fn save_row_policy(st: &Shared, actor: &Actor, input: &Value) -> Result<Value, AppError> {
    let group = s(input, "group").unwrap_or_default();
    let table = s(input, "table").unwrap_or_default();
    assert_in_space(st, actor, InSpace { group: Some(group), table: Some(table), ..Default::default() }).await?;
    let c = st.db().await?;
    let cols = db::many(&c, "SELECT name, data_type FROM db_column WHERE table_id = $1 AND status = 'active'", &params![table]).await?;
    if cols.is_empty() {
        return Err(not_found(Some("Table introuvable.")));
    }
    let types: HashMap<String, String> = cols
        .iter()
        .filter_map(|r| Some((r.get("name")?.as_str()?.to_lowercase(), r.get("data_type").and_then(Value::as_str).unwrap_or_default().to_string())))
        .collect();
    let conditions: Vec<RowCondition> = input["conditions"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|c| RowCondition {
                    column: s(c, "column").unwrap_or_default().to_string(),
                    op: s(c, "op").unwrap_or_default().to_string(),
                    values: c.get("values").and_then(Value::as_array).cloned().unwrap_or_default(),
                })
                .collect()
        })
        .unwrap_or_default();
    // Any attribute reads "0" (`new Proxy({}, { get: () => '0' })`).
    let mut attributes = HashMap::new();
    for cond in &conditions {
        for v in cond.values.iter().filter_map(Value::as_str) {
            for cap in ATTRIBUTE.captures_iter(v) {
                attributes.insert(cap[1].to_string(), "0".to_string());
            }
        }
    }
    let policy = SnapRowPolicy { any: s(input, "match") == Some("any"), conditions };
    if let Err(e) = row_policy_sql(&policy, &|n: &str| types.get(&n.to_lowercase()).cloned(), &attributes) {
        return Err(invalid(e.0, None));
    }
    let description = input.get("description").cloned().unwrap_or(Value::Null);
    let row = db::one(
        &c,
        "INSERT INTO row_policy (group_id, table_id, match, conditions, description) VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (group_id, table_id) DO UPDATE SET match = EXCLUDED.match, conditions = EXCLUDED.conditions, description = EXCLUDED.description
         RETURNING id",
        &params![group, table, s(input, "match").unwrap_or_default(), input["conditions"], description],
    )
    .await?;
    drop(c);
    audit(st, Some(&who(actor)), "permission.rows", Some(("table", Some(table))), json!({ "group": group })).await;
    changed(st).await?;
    Ok(json!({
        "id": id_of(row),
        "group": group,
        "table": table,
        "match": input["match"],
        "conditions": input["conditions"],
        "description": description,
    }))
}

/// `deleteRowPolicy`.
pub async fn delete_row_policy(st: &Shared, actor: &Actor, id: &str) -> Result<(), AppError> {
    let c = st.db().await?;
    db::exec(&c, "DELETE FROM row_policy WHERE id = $1 AND group_id IN (SELECT id FROM user_group WHERE workspace_id = $2)", &params![id, actor.workspace_id]).await?;
    drop(c);
    audit(st, Some(&who(actor)), "permission.rows_delete", Some(("row_policy", Some(id))), json!({})).await;
    changed(st).await
}

/// `setAdminRight`: a right of administration given to (or taken from) a group.
pub async fn set_admin_right(st: &Shared, actor: &Actor, group: &str, right: &str, on: bool) -> Result<(), AppError> {
    assert_in_space(st, actor, InSpace { group: Some(group), ..Default::default() }).await?;
    let c = st.db().await?;
    if on {
        db::exec(&c, "INSERT INTO admin_right (group_id, right_name) VALUES ($1, $2) ON CONFLICT DO NOTHING", &params![group, right]).await?;
    } else {
        db::exec(&c, "DELETE FROM admin_right WHERE group_id = $1 AND right_name = $2", &params![group, right]).await?;
    }
    drop(c);
    audit(st, Some(&who(actor)), "permission.admin", Some(("group", Some(group))), json!({ "right": right, "on": on })).await;
    changed(st).await
}

// ── Routes ──────────────────────────────────────────────────────────────────

async fn groups(State(st): State<Shared>, actor: Actor) -> ApiResult {
    Ok(json(&list_groups(&st, &actor).await?))
}

async fn group_create(State(st): State<Shared>, actor: MaybeActor, req: Request) -> ApiResult {
    let (input, actor) = read!(actor, req, GROUP_INPUT);
    require_right(&st, &actor, "manage_permissions").await?;
    let id = save_group(&st, &actor, None, s(&input, "name").unwrap_or_default(), s(&input, "description")).await?;
    Ok(json(&json!({ "id": id })))
}

async fn group_update(State(st): State<Shared>, Path(id): Path<String>, actor: MaybeActor, req: Request) -> ApiResult {
    let (input, actor) = read!(actor, req, GROUP_INPUT);
    require_right(&st, &actor, "manage_permissions").await?;
    let id = save_group(&st, &actor, Some(&id), s(&input, "name").unwrap_or_default(), s(&input, "description")).await?;
    Ok(json(&json!({ "id": id })))
}

async fn group_delete(State(st): State<Shared>, Path(id): Path<String>, actor: Actor) -> ApiResult {
    require_right(&st, &actor, "manage_permissions").await?;
    delete_group(&st, &actor, &id).await?;
    Ok(ok())
}

async fn members(State(st): State<Shared>, Path(id): Path<String>, actor: Actor) -> ApiResult {
    require_right(&st, &actor, "manage_permissions").await?;
    Ok(json(&group_members(&st, &actor, &id).await?))
}

async fn members_put(State(st): State<Shared>, Path(id): Path<String>, actor: MaybeActor, req: Request) -> ApiResult {
    let (input, actor) = read!(actor, req, MEMBERS);
    require_right(&st, &actor, "manage_permissions").await?;
    set_members(&st, &actor, &id, &strings(&input["users"])).await?;
    Ok(ok())
}

async fn permissions(State(st): State<Shared>, actor: Actor) -> ApiResult {
    require_right(&st, &actor, "manage_permissions").await?;
    Ok(json(&permissions_overview(&st, &actor).await?))
}

async fn data_put(State(st): State<Shared>, actor: MaybeActor, req: Request) -> ApiResult {
    let (input, actor) = read!(actor, req, DATA_PERM);
    require_right(&st, &actor, "manage_permissions").await?;
    set_data_permission(&st, &actor, &input).await?;
    Ok(ok())
}

async fn query_put(State(st): State<Shared>, actor: MaybeActor, req: Request) -> ApiResult {
    let (input, actor) = read!(actor, req, QUERY_PERM);
    require_right(&st, &actor, "manage_permissions").await?;
    set_query_permission(&st, &actor, &input).await?;
    Ok(ok())
}

async fn column_put(State(st): State<Shared>, actor: MaybeActor, req: Request) -> ApiResult {
    let (input, actor) = read!(actor, req, COLUMN_PERM);
    require_right(&st, &actor, "manage_permissions").await?;
    set_column_rule(&st, &actor, &input).await?;
    Ok(ok())
}

async fn rows_put(State(st): State<Shared>, actor: MaybeActor, req: Request) -> ApiResult {
    let (input, actor) = read!(actor, req, ROW_POLICY_INPUT);
    require_right(&st, &actor, "manage_permissions").await?;
    Ok(json(&save_row_policy(&st, &actor, &input).await?))
}

async fn rows_delete(State(st): State<Shared>, Path(id): Path<String>, actor: Actor) -> ApiResult {
    require_right(&st, &actor, "manage_permissions").await?;
    delete_row_policy(&st, &actor, &id).await?;
    Ok(ok())
}

async fn folder_put(State(st): State<Shared>, actor: MaybeActor, req: Request) -> ApiResult {
    let (input, actor) = read!(actor, req, FOLDER_PERM);
    eodia_content::folders::set_folder_permission(
        &st,
        &actor,
        s(&input, "group").unwrap_or_default(),
        s(&input, "folder").unwrap_or_default(),
        s(&input, "access").unwrap_or_default(),
    )
    .await?;
    Ok(ok())
}

async fn admin_put(State(st): State<Shared>, actor: MaybeActor, req: Request) -> ApiResult {
    let (input, actor) = read!(actor, req, RIGHT_INPUT);
    require_admin(&st, &actor).await?;
    set_admin_right(&st, &actor, s(&input, "group").unwrap_or_default(), s(&input, "right").unwrap_or_default(), input["on"] == true).await?;
    Ok(ok())
}

/// The routes of this module.
pub(crate) fn routes() -> axum::Router<Shared> {
    use axum::routing::{delete, get, put};
    axum::Router::new()
        .route("/api/v1/admin/groups", get(groups).post(group_create))
        .route("/api/v1/admin/groups/{id}", put(group_update).delete(group_delete))
        .route("/api/v1/admin/groups/{id}/members", get(members).put(members_put))
        .route("/api/v1/permissions", get(permissions))
        .route("/api/v1/permissions/data", put(data_put))
        .route("/api/v1/permissions/query", put(query_put))
        .route("/api/v1/permissions/column", put(column_put))
        .route("/api/v1/permissions/rows", put(rows_put))
        .route("/api/v1/permissions/rows/{id}", delete(rows_delete))
        .route("/api/v1/permissions/folder", put(folder_put))
        .route("/api/v1/permissions/admin", put(admin_put))
}
