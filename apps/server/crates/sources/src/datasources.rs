//! Sources : une connexion chiffrée en catalogue, un catalogue Trino créé à chaud
//! (`packages/core/src/sources/datasources.ts`). L'application est la source de vérité ; Trino
//! reste sans état.

use crate::catalogs::{self, CatalogDefinition, CatalogError, Settings};
use crate::drivers::{self, TestResult};
use crate::util::{exec, js_str, js_trim, locale_compare, many, obj, one, strings, text, trino_internal, truthy, txt, val};
use eodia_base::audit::{audit, Audited};
use eodia_base::db::{self, p, Param, Row};
use eodia_base::error::{invalid, not_found};
use eodia_base::jobs::{enqueue, stop_job, Enqueue};
use eodia_base::{params, Actor, AppError, AppState, Shared};
use eodia_contracts::constants::ENGINE_SPECS;
use indexmap::IndexMap;
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::HashSet;
use std::sync::LazyLock;

const SELECT: &str = "
  SELECT d.*, w.name AS workspace_name,
    (SELECT count(*) FROM db_schema s WHERE s.datasource_id = d.id AND s.status = 'active')::int AS schemas,
    (SELECT count(*) FROM db_table t WHERE t.datasource_id = d.id AND t.status = 'active')::int AS tables,
    (SELECT count(*) FROM db_column c JOIN db_table t ON t.id = c.table_id WHERE t.datasource_id = d.id AND c.status = 'active')::int AS columns,
    (SELECT coalesce(jsonb_agg(jsonb_build_object('id', sw.id, 'name', sw.name) ORDER BY sw.name), '[]'::jsonb)
       FROM datasource_share sh JOIN workspace sw ON sw.id = sh.workspace_id WHERE sh.datasource_id = d.id) AS shared_with
  FROM datasource d JOIN workspace w ON w.id = d.workspace_id";

/// The sources a space reads: its own, those shared with it — and the host's, read from every space.
const IN_SPACE: &str = "(d.workspace_id = $1 OR EXISTS (SELECT 1 FROM datasource_share sh WHERE sh.datasource_id = d.id AND sh.workspace_id = $1)
  OR COALESCE((d.options->>'delegated')::boolean, false))";
/// A source shown as one: not a technical catalog.
const SHOWN: &str = "NOT COALESCE((d.options->>'internal')::boolean, false)";

const MANAGED: &str = "Source gérée par l'application hôte : elle se règle dans l'application hôte, pas ici.";
const NOT_FOUND: &str = "Source introuvable.";

fn options_of(r: &Row) -> Map<String, Value> {
    obj(r.get("options"))
}

/// A source as a space sees it: managed there if it is its own, read only if shared with it.
fn to_dto(r: &Row, workspace_id: &str) -> Value {
    let own = text(r, "workspace_id") == Some(workspace_id);
    let engine = txt(r, "engine");
    let config = val(r, "config");
    let mut options = val(r, "options");
    // Kept to some databases, a source takes no native SQL (`nativeAllowed`), whatever was saved.
    if eodia_base::snapshot::source_schemas(&engine, &config).is_some() {
        let mut o = obj(Some(&options));
        o.insert("native_sql".into(), Value::Bool(false));
        options = Value::Object(o);
    }
    json!({
        "id": val(r, "id"),
        "name": val(r, "name"),
        "engine": engine,
        "catalog": val(r, "catalog"),
        "description": val(r, "description"),
        "config": config,
        "secrets": val(r, "secret_keys"),
        "options": options,
        "sync": {
            "schedule": val(r, "schedule"),
            "status": val(r, "sync_status"),
            "last_at": val(r, "last_sync_at"),
            "error": val(r, "sync_error"),
        },
        "stats": { "schemas": val(r, "schemas"), "tables": val(r, "tables"), "columns": val(r, "columns") },
        "created_at": val(r, "created_at"),
        "workspace": { "id": val(r, "workspace_id"), "name": val(r, "workspace_name") },
        "shared": !own,
        "shared_with": if own { val(r, "shared_with") } else { json!([]) },
    })
}

/// The sources of the actor's space, and those shared with it.
pub async fn list_datasources(st: &AppState, actor: &Actor) -> Result<Vec<Value>, AppError> {
    let rows = many(st, &format!("{SELECT} WHERE {IN_SPACE} AND {SHOWN} ORDER BY d.name"), &params![actor.workspace_id]).await?;
    let snap = if rows.iter().any(|r| truthy(options_of(r).get("delegated"))) { Some(st.snapshot().await?) } else { None };
    Ok(rows
        .iter()
        .filter(|r| {
            !truthy(options_of(r).get("delegated"))
                || snap.as_ref().is_some_and(|s| delegated_listed(s, actor, text(r, "id").unwrap_or_default()))
        })
        .map(|r| to_dto(r, &actor.workspace_id))
        .collect())
}

/// A source the host keeps is listed to those it lets read some of it — and to those who manage
/// sources, to see it is there.
fn delegated_listed(snap: &eodia_base::snapshot::Snapshot, actor: &Actor, id: &str) -> bool {
    let who = actor.principal();
    eodia_base::decide::datasource_visible(snap, &who, id) || eodia_base::decide::rights_of(snap, &who).contains("manage_sources")
}

/// Throws when the host keeps the source: it is set through its API, never by hand.
pub async fn assert_not_managed(st: &AppState, id: &str) -> Result<(), AppError> {
    let managed = one(st, "SELECT 1 FROM datasource WHERE id = $1 AND COALESCE((options->>'delegated')::boolean, false)", &params![id]).await?;
    if managed.is_some() {
        return Err(AppError::new("FORBIDDEN", MANAGED));
    }
    Ok(())
}

pub async fn get_datasource(st: &AppState, actor: &Actor, id: &str) -> Result<Value, AppError> {
    let row = one(st, &format!("{SELECT} WHERE d.id = $2 AND {IN_SPACE}"), &params![actor.workspace_id, id]).await?;
    match row {
        Some(r) => Ok(to_dto(&r, &actor.workspace_id)),
        None => Err(crate::util::not_here(st, actor, id, NOT_FOUND).await),
    }
}

/// Throws unless the source is the actor's space's own: its connection, its sync, its metadata
/// and its shares are managed there — a space it is shared with only reads it.
pub async fn assert_own_source(st: &AppState, actor: &Actor, id: &str) -> Result<(), AppError> {
    let row = one(
        st,
        "SELECT d.workspace_id, w.name, COALESCE((d.options->>'delegated')::boolean, false) AS delegated
     FROM datasource d JOIN workspace w ON w.id = d.workspace_id WHERE d.id = $1",
        &params![id],
    )
    .await?
    .ok_or_else(|| not_found(Some(NOT_FOUND)))?;
    if text(&row, "workspace_id") == Some(actor.workspace_id.as_str()) {
        return Ok(());
    }
    if truthy(row.get("delegated")) {
        return Err(AppError::new("FORBIDDEN", MANAGED));
    }
    let shared = one(st, "SELECT 1 FROM datasource_share WHERE datasource_id = $1 AND workspace_id = $2", &params![id, actor.workspace_id]).await?;
    if shared.is_none() {
        return Err(crate::util::not_here(st, actor, id, NOT_FOUND).await);
    }
    Err(AppError::new("FORBIDDEN", format!("Cette source est partagée par l’espace « {} » : elle se gère là-bas.", txt(&row, "name"))))
}

fn fields(engine: &str) -> Vec<Value> {
    ENGINE_SPECS.get(engine).and_then(|s| s.get("fields")).and_then(Value::as_array).cloned().unwrap_or_default()
}

/// `fieldApplies`: a field shown only for some values of another.
pub fn field_applies(field: &Value, settings: &Map<String, Value>) -> bool {
    let Some(when) = field.get("when") else { return true };
    let v = js_str(settings.get(crate::util::s(when.get("key"))));
    strings(when.get("is")).contains(&v)
}

/// Splits a submitted configuration into what is stored in clear and what is encrypted.
pub fn split_config(engine: &str, config: &Map<String, Value>) -> (Settings, Map<String, Value>) {
    let mut plain = Map::new();
    let mut secrets = Map::new();
    for field in fields(engine) {
        let key = crate::util::s(field.get("key")).to_string();
        let Some(v) = config.get(&key) else { continue };
        if v.as_str() == Some("") || !field_applies(&field, config) {
            continue;
        }
        if truthy(field.get("secret")) {
            secrets.insert(key, Value::String(js_str(Some(v))));
        } else {
            let out = match crate::util::s(field.get("type")) {
                "number" => crate::util::num_json(crate::util::js_num(v)),
                "boolean" => Value::Bool(v.as_bool() == Some(true) || v.as_str() == Some("true")),
                _ => v.clone(),
            };
            plain.insert(key, out);
        }
    }
    (plain, secrets)
}

fn check_required(engine: &str, settings: &Settings) -> Result<(), AppError> {
    for field in fields(engine) {
        let v = settings.get(crate::util::s(field.get("key")));
        if truthy(field.get("required")) && field_applies(&field, settings) && (v.is_none() || v.and_then(Value::as_str) == Some("")) {
            return Err(invalid(format!("Le champ « {} » est obligatoire.", crate::util::s(field.get("label"))), None));
        }
    }
    Ok(())
}

fn merged(a: &Map<String, Value>, b: &Map<String, Value>) -> Settings {
    let mut out = a.clone();
    for (k, v) in b {
        out.insert(k.clone(), v.clone());
    }
    out
}

/// The decrypted secrets of a row (`JSON.parse(decrypt(…))`).
fn secrets_of(st: &AppState, r: &Row) -> Result<Map<String, Value>, AppError> {
    match crate::util::buffer(r.get("secret")) {
        None => Ok(Map::new()),
        Some(bytes) => {
            let text = eodia_base::crypto::decrypt(&st.cfg.secret_key, &bytes).ok_or_else(|| eodia_base::error::internal("Unsupported state or unable to authenticate data"))?;
            let v: Value = serde_json::from_str(&text).map_err(eodia_base::error::internal)?;
            Ok(obj(Some(&v)))
        }
    }
}

async fn settings_of(st: &AppState, id: &str) -> Result<(Row, Settings), AppError> {
    let row = one(st, &format!("{SELECT} WHERE d.id = $1"), &params![id]).await?.ok_or_else(|| not_found(Some(NOT_FOUND)))?;
    let secrets = secrets_of(st, &row)?;
    let settings = merged(&obj(row.get("config")), &secrets);
    Ok((row, settings))
}

/// The settings of a source, its secrets decrypted: what its driver connects with.
pub async fn datasource_settings(st: &AppState, id: &str) -> Result<Settings, AppError> {
    Ok(settings_of(st, id).await?.1)
}

/// `viewOwnersOf`: the view owners allowed to read a source, and the identities Trino refused
/// lately on it — or on its technical catalogs, read under its owners' names too.
pub async fn view_owners_of(st: &AppState, actor: &Actor, id: &str) -> Result<Value, AppError> {
    assert_own_source(st, actor, id).await?;
    let (row, _) = settings_of(st, id).await?;
    let options = options_of(&row);
    let owners = strings(options.get("view_owners"));
    let deps = strings(options.get("dependencies"));
    let deps = many(st, "SELECT catalog FROM datasource WHERE id = ANY($1)", &params![deps]).await?;
    let mut seen: IndexMap<String, String> = IndexMap::new();
    for catalog in std::iter::once(txt(&row, "catalog")).chain(deps.iter().map(|d| txt(d, "catalog"))) {
        for (user, at) in eodia_base::opa::refused_entries(Some(&catalog)) {
            let at = chrono::DateTime::from_timestamp_millis(at as i64)
                .map(|d| d.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string())
                .unwrap_or_default();
            if !owners.contains(&user) && seen.get(&user).is_none_or(|known| *known < at) {
                seen.insert(user, at);
            }
        }
    }
    let refused: Vec<Value> = seen.into_iter().map(|(user, at)| json!({ "user": user, "at": at })).collect();
    Ok(json!({ "owners": owners, "refused": refused }))
}

/// The catalog a source's row stands for in Trino.
pub fn catalog_definition(catalog: &str, engine: &str, options: &Map<String, Value>, settings: Settings) -> CatalogDefinition {
    let extra: IndexMap<String, String> = options
        .get("trino_properties")
        .and_then(Value::as_object)
        .map(|m| m.iter().map(|(k, v)| (k.clone(), js_str(Some(v)))).collect())
        .unwrap_or_default();
    CatalogDefinition { catalog: catalog.to_string(), engine: engine.to_string(), settings, extra, localhost_alias: None }
}

fn row_definition(r: &Row, settings: Settings) -> CatalogDefinition {
    catalog_definition(&txt(r, "catalog"), &txt(r, "engine"), &options_of(r), settings)
}

/// Trino's refusal of a catalog, saying what to fix when its message tells.
fn catalog_refused(def: &CatalogDefinition, err: &CatalogError) -> AppError {
    static UNUSED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"Configuration property '([^']+)' was not used").unwrap());
    static MISSING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"Invalid configuration property ([\w.-]+): must not be null").unwrap());
    let reason = &err.0;
    let connector = catalogs::connector_of(&def.engine, &def.settings);
    if let Some(m) = UNUSED.captures(reason) {
        return AppError::new(
            "CONNECTION_FAILED",
            format!("Le connecteur « {connector} » ne connaît pas la propriété « {} » : vérifiez le connecteur, ou retirez-la.", &m[1]),
        );
    }
    if let Some(m) = MISSING.captures(reason) {
        return AppError::new("CONNECTION_FAILED", format!("Le connecteur « {connector} » exige la propriété « {} ».", &m[1]));
    }
    AppError::new("CONNECTION_FAILED", format!("Trino refuse le catalogue : {reason}"))
}

/// Tests the connection with the native driver (and, through Trino, the catalog).
pub async fn test_datasource(st: &Shared, actor: &Actor, input: &Value, existing: Option<&str>) -> Result<TestResult, AppError> {
    let engine = crate::util::s(input.get("engine")).to_string();
    let config = obj(input.get("config"));
    let mut settings = config.clone();
    if let Some(id) = existing {
        assert_not_managed(st, id).await?;
        // Its saved secrets are tried only from its own space.
        assert_own_source(st, actor, id).await?;
        let (_, saved) = settings_of(st, id).await?;
        // Secrets left blank in the form keep their saved value.
        let filled: Map<String, Value> = config.into_iter().filter(|(_, v)| v.as_str() != Some("")).collect();
        settings = merged(&saved, &filled);
    }
    check_required(&engine, &settings)?;
    Ok(drivers::test_connection(st, &engine, &settings).await)
}

fn opt_str(v: Option<&Value>) -> Value {
    match v {
        Some(Value::String(s)) => Value::String(s.clone()),
        _ => Value::Null,
    }
}

fn secret_param(st: &AppState, secrets: &Map<String, Value>) -> Param {
    if secrets.is_empty() {
        p(&Value::Null)
    } else {
        Param::Bytes(eodia_base::crypto::encrypt(&st.cfg.secret_key, &Value::Object(secrets.clone()).to_string()))
    }
}

pub async fn create_datasource(st: &Shared, actor: &Actor, input: &Value) -> Result<Value, AppError> {
    let engine = crate::util::s(input.get("engine")).to_string();
    let (plain, secrets) = split_config(&engine, &obj(input.get("config")));
    let settings = merged(&plain, &secrets);
    check_required(&engine, &settings)?;
    let native = drivers::test_connection(st, &engine, &settings).await;
    if !native.ok {
        return Err(AppError::new("CONNECTION_FAILED", format!("Connexion impossible : {}", native.error.unwrap_or_default())));
    }

    let taken: HashSet<String> = many(st, "SELECT catalog FROM datasource", &[]).await?.iter().map(|r| txt(r, "catalog")).collect();
    let name = crate::util::s(input.get("name"));
    let catalog = match input.get("catalog").and_then(Value::as_str) {
        Some(c) => c.to_string(),
        None => catalogs::catalog_name_for(name, &taken),
    };
    if taken.contains(&catalog) {
        return Err(AppError::new("CONFLICT", format!("Le catalogue « {catalog} » existe déjà.")));
    }
    let mut options = Map::new();
    options.insert("native_sql".into(), Value::Bool(true));
    for (k, v) in obj(input.get("options")) {
        options.insert(k, v);
    }

    // The catalog first: a source Trino cannot open is not saved.
    let def = catalog_definition(&catalog, &engine, &options, settings);
    if let Err(e) = catalogs::put_catalog(st, &def).await {
        return Err(catalog_refused(&def, &e));
    }

    let keys: Vec<String> = secrets.keys().cloned().collect();
    let id = {
        let mut c = st.db().await?;
        let t = c.transaction().await.map_err(eodia_base::error::internal)?;
        let row = db::one(
            &t,
            "INSERT INTO datasource (name, engine, catalog, description, config, secret, secret_keys, options, schedule, created_by, workspace_id)
       VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11) RETURNING id",
            &[
                p(js_trim(name)),
                p(&engine),
                p(&catalog),
                p(&opt_str(input.get("description"))),
                p(&Value::Object(plain)),
                secret_param(st, &secrets),
                p(&keys),
                p(&Value::Object(options.clone())),
                p(input.get("schedule").and_then(Value::as_str).unwrap_or("hourly")),
                p(&actor.user_id),
                p(&actor.workspace_id),
            ],
        )
        .await?;
        let id = row.map(|r| txt(&r, "id")).unwrap_or_default();
        open_to_space(&t, &id, &actor.workspace_id).await?;
        t.commit().await.map_err(eodia_base::error::internal)?;
        id
    };
    st.changed();
    audit(st, Some(&Audited::from(actor)), "datasource.create", Some(("datasource", Some(&id))), json!({ "engine": engine, "catalog": catalog })).await;
    // A technical catalog has no structure to show: it is not synchronised.
    if !truthy(options.get("internal")) {
        request_sync(st, &id, Some(&actor.user_id), None).await?;
    }
    get_datasource(st, actor, &id).await
}

/// Every member of the space reads a source it gains and may write SQL on it, as in Metabase;
/// narrowed in Permissions.
async fn open_to_space<C: deadpool_postgres::GenericClient + Sync>(c: &C, datasource: &str, workspace: &str) -> Result<(), AppError> {
    db::exec(
        c,
        "INSERT INTO data_permission (group_id, datasource_id, access) SELECT id, $1, 'read' FROM user_group WHERE kind = 'all' AND workspace_id = $2
     ON CONFLICT DO NOTHING",
        &params![datasource, workspace],
    )
    .await?;
    db::exec(
        c,
        "INSERT INTO query_permission (group_id, datasource_id, level) SELECT id, $1, 'sql' FROM user_group WHERE kind = 'all' AND workspace_id = $2
     ON CONFLICT DO NOTHING",
        &params![datasource, workspace],
    )
    .await?;
    Ok(())
}

fn unique(items: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = HashSet::new();
    items.into_iter().filter(|x| seen.insert(x.clone())).collect()
}

/// The spaces a source is shared with, read only — set whole by its own space. A space that
/// gains it opens it to its members (Permissions narrow it there); one that loses it loses every
/// right its groups had on it.
pub async fn share_datasource(st: &Shared, actor: &Actor, id: &str, workspaces: &[String]) -> Result<Value, AppError> {
    assert_not_managed(st, id).await?;
    let row = one(st, "SELECT workspace_id FROM datasource WHERE id = $1", &params![id]).await?;
    let owner = match row {
        Some(r) if text(&r, "workspace_id") == Some(actor.workspace_id.as_str()) => txt(&r, "workspace_id"),
        _ => return Err(crate::util::not_here(st, actor, id, NOT_FOUND).await),
    };
    let wanted: Vec<String> = unique(workspaces.iter().cloned()).into_iter().filter(|w| *w != owner).collect();
    let known = many(st, "SELECT id FROM workspace WHERE id = ANY($1) AND NOT archived", &params![wanted]).await?;
    if known.len() != wanted.len() {
        return Err(not_found(Some("Espace introuvable.")));
    }
    {
        let mut c = st.db().await?;
        let t = c.transaction().await.map_err(eodia_base::error::internal)?;
        let before: Vec<String> =
            db::many(&t, "SELECT workspace_id FROM datasource_share WHERE datasource_id = $1", &params![id]).await?.iter().map(|r| txt(r, "workspace_id")).collect();
        let groups = "SELECT id FROM user_group WHERE workspace_id = $2";
        for w in before.iter().filter(|w| !wanted.contains(w)) {
            db::exec(&t, "DELETE FROM datasource_share WHERE datasource_id = $1 AND workspace_id = $2", &params![id, w]).await?;
            db::exec(&t, &format!("DELETE FROM data_permission WHERE datasource_id = $1 AND group_id IN ({groups})"), &params![id, w]).await?;
            db::exec(&t, &format!("DELETE FROM query_permission WHERE datasource_id = $1 AND group_id IN ({groups})"), &params![id, w]).await?;
            db::exec(
                &t,
                &format!("DELETE FROM row_policy WHERE table_id IN (SELECT id FROM db_table WHERE datasource_id = $1) AND group_id IN ({groups})"),
                &params![id, w],
            )
            .await?;
            db::exec(
                &t,
                &format!(
                    "DELETE FROM column_permission WHERE column_id IN (SELECT c.id FROM db_column c JOIN db_table t ON t.id = c.table_id WHERE t.datasource_id = $1)
           AND group_id IN ({groups})"
                ),
                &params![id, w],
            )
            .await?;
        }
        for w in wanted.iter().filter(|w| !before.contains(w)) {
            db::exec(&t, "INSERT INTO datasource_share (datasource_id, workspace_id, created_by) VALUES ($1, $2, $3)", &params![id, w, actor.user_id]).await?;
            open_to_space(&t, id, w).await?;
        }
        t.commit().await.map_err(eodia_base::error::internal)?;
    }
    st.changed();
    // A space that lost the source must not read it from the cache either.
    eodia_base::cache::cache_clear(st).await?;
    audit(st, Some(&Audited::from(actor)), "datasource.share", Some(("datasource", Some(id))), json!({ "workspaces": wanted })).await;
    get_datasource(st, actor, id).await
}

pub async fn update_datasource(st: &Shared, actor: &Actor, id: &str, input: &Value) -> Result<Value, AppError> {
    assert_not_managed(st, id).await?;
    assert_own_source(st, actor, id).await?;
    let (row, saved) = settings_of(st, id).await?;
    let engine = crate::util::s(input.get("engine")).to_string();
    if engine != txt(&row, "engine") {
        return Err(invalid("Le moteur d'une source ne change pas : créez-en une autre.", None));
    }
    let (plain, secrets) = split_config(&engine, &obj(input.get("config")));
    let saved_secrets: Map<String, Value> = strings(row.get("secret_keys")).into_iter().map(|k| (k.clone(), Value::String(js_str(saved.get(&k))))).collect();
    let all_secrets = merged(&saved_secrets, &secrets);
    let settings = merged(&plain, &all_secrets);
    check_required(&engine, &settings)?;
    let native = drivers::test_connection(st, &engine, &settings).await;
    if !native.ok {
        return Err(AppError::new("CONNECTION_FAILED", format!("Connexion impossible : {}", native.error.unwrap_or_default())));
    }
    let options = merged(&options_of(&row), &obj(input.get("options")));
    let def = catalog_definition(&txt(&row, "catalog"), &txt(&row, "engine"), &options, settings);
    if let Err(e) = catalogs::put_catalog(st, &def).await {
        // `putCatalog` dropped the catalog before Trino refused the new one: the saved one comes back.
        let _ = catalogs::put_catalog(st, &row_definition(&row, saved)).await;
        return Err(catalog_refused(&def, &e));
    }
    let keys: Vec<String> = all_secrets.keys().cloned().collect();
    exec(
        st,
        "UPDATE datasource SET name = $2, description = $3, config = $4, secret = $5, secret_keys = $6, options = $7,
       schedule = $8, updated_at = now() WHERE id = $1",
        &[
            p(id),
            p(js_trim(crate::util::s(input.get("name")))),
            p(&opt_str(input.get("description"))),
            p(&Value::Object(plain)),
            secret_param(st, &all_secrets),
            p(&keys),
            p(&Value::Object(options)),
            p(&input.get("schedule").and_then(Value::as_str).map(String::from).unwrap_or_else(|| txt(&row, "schedule"))),
        ],
    )
    .await?;
    st.changed();
    audit(st, Some(&Audited::from(actor)), "datasource.update", Some(("datasource", Some(id))), json!({})).await;
    get_datasource(st, actor, id).await
}

fn drop_later(st: &Shared, catalog: String) {
    let st = st.clone();
    // Trino can take a while to unload a catalog: the person does not wait for it.
    tokio::spawn(async move {
        let _ = catalogs::drop_catalog(&st, &catalog).await;
    });
}

pub async fn delete_datasource(st: &Shared, actor: &Actor, id: &str) -> Result<(), AppError> {
    assert_not_managed(st, id).await?;
    assert_own_source(st, actor, id).await?;
    let (row, _) = settings_of(st, id).await?;
    exec(st, "DELETE FROM datasource WHERE id = $1", &params![id]).await?;
    drop_later(st, txt(&row, "catalog"));
    // No source cites it any more; its technical catalogs no other source uses go with it.
    unlink_everywhere(st, id).await?;
    for dep in strings(options_of(&row).get("dependencies")) {
        if dependents(st, &dep).await?.is_empty() {
            let gone = one(st, "DELETE FROM datasource WHERE id = $1 AND COALESCE((options->>'internal')::boolean, false) RETURNING catalog", &params![dep]).await?;
            if let Some(g) = gone {
                drop_later(st, txt(&g, "catalog"));
            }
        }
    }
    st.changed();
    audit(st, Some(&Audited::from(actor)), "datasource.delete", Some(("datasource", Some(id))), json!({ "name": val(&row, "name") })).await;
    Ok(())
}

// ── Catalogues techniques ───────────────────────────────────────────────────

/// The sources that cite `dep` among their technical catalogs.
async fn dependents(st: &AppState, dep: &str) -> Result<Vec<Row>, AppError> {
    many(st, "SELECT id, name FROM datasource WHERE options->'dependencies' ? $1 ORDER BY name", &params![dep]).await
}

async fn unlink_everywhere(st: &AppState, dep: &str) -> Result<(), AppError> {
    exec(
        st,
        "UPDATE datasource SET options = jsonb_set(options, '{dependencies}', (options->'dependencies') - $1) WHERE options->'dependencies' ? $1",
        &params![dep],
    )
    .await?;
    Ok(())
}

async fn set_links(st: &AppState, main_id: &str, ids: Vec<String>) -> Result<(), AppError> {
    exec(
        st,
        "UPDATE datasource SET options = jsonb_set(options, '{dependencies}', $2::jsonb), updated_at = now() WHERE id = $1",
        &params![main_id, Value::from(unique(ids)).to_string()],
    )
    .await?;
    Ok(())
}

/// A source shown as one, of the actor's space: what technical catalogs hang from.
async fn main_source(st: &AppState, actor: &Actor, id: &str) -> Result<Row, AppError> {
    assert_not_managed(st, id).await?;
    assert_own_source(st, actor, id).await?;
    let (row, _) = settings_of(st, id).await?;
    if truthy(options_of(&row).get("internal")) {
        return Err(invalid("Un catalogue technique ne dépend pas d’un autre : choisissez la source qui le cite.", None));
    }
    Ok(row)
}

/// The technical catalogs a source depends on, and the space's others, free to attach: shared
/// catalogs are declared once and cited by several sources.
pub async fn list_dependencies(st: &AppState, actor: &Actor, main_id: &str) -> Result<Value, AppError> {
    let main = main_source(st, actor, main_id).await?;
    let linked: HashSet<String> = strings(options_of(&main).get("dependencies")).into_iter().collect();
    let rows = many(
        st,
        "SELECT id, name, catalog, engine FROM datasource WHERE workspace_id = $1 AND COALESCE((options->>'internal')::boolean, false) ORDER BY name",
        &params![actor.workspace_id],
    )
    .await?;
    let mut out = Vec::new();
    for r in rows {
        let id = txt(&r, "id");
        let shared: Vec<Value> = dependents(st, &id).await?.iter().filter(|d| text(d, "id") != Some(main_id)).map(|d| val(d, "name")).collect();
        let mut o = r.clone();
        o.insert("shared_with".into(), Value::Array(shared));
        out.push((linked.contains(&id), Value::Object(o)));
    }
    Ok(json!({
        "dependencies": out.iter().filter(|(l, _)| *l).map(|(_, v)| v.clone()).collect::<Vec<_>>(),
        "available": out.iter().filter(|(l, _)| !*l).map(|(_, v)| v.clone()).collect::<Vec<_>>(),
    }))
}

/// The technical catalogs a source cites: those detached and cited by no other source are deleted.
pub async fn set_dependencies(st: &Shared, actor: &Actor, main_id: &str, ids: &[String]) -> Result<(), AppError> {
    let main = main_source(st, actor, main_id).await?;
    let ok = many(
        st,
        "SELECT id FROM datasource WHERE id = ANY($1) AND workspace_id = $2 AND COALESCE((options->>'internal')::boolean, false)",
        &params![ids, actor.workspace_id],
    )
    .await?;
    if ok.len() != ids.iter().collect::<HashSet<_>>().len() {
        return Err(invalid("Seul un catalogue technique de cet espace peut être cité.", None));
    }
    set_links(st, main_id, ids.to_vec()).await?;
    for dropped in strings(options_of(&main).get("dependencies")).into_iter().filter(|d| !ids.contains(d)) {
        if dependents(st, &dropped).await?.is_empty() {
            Box::pin(delete_datasource(st, actor, &dropped)).await?;
        }
    }
    st.changed();
    audit(st, Some(&Audited::from(actor)), "datasource.dependencies", Some(("datasource", Some(main_id))), json!({ "ids": ids })).await;
    Ok(())
}

/// A new technical catalog, cited by `main_id`: created in Trino, never synchronised.
pub async fn create_dependency(st: &Shared, actor: &Actor, main_id: &str, input: &Value) -> Result<Value, AppError> {
    let main = main_source(st, actor, main_id).await?;
    if !truthy(input.get("catalog")) {
        return Err(invalid("Nommez le catalogue comme les vues le citent.", None));
    }
    // `internal` is not an input a request may set: only here is a source made technical.
    let mut options = obj(input.get("options"));
    options.insert("native_sql".into(), Value::Bool(false));
    options.insert("internal".into(), Value::Bool(true));
    let mut i = obj(Some(input));
    i.insert("schedule".into(), json!("manual"));
    i.insert("options".into(), Value::Object(options));
    let ds = create_datasource(st, actor, &Value::Object(i)).await?;
    let mut ids = strings(options_of(&main).get("dependencies"));
    ids.push(js_str(ds.get("id")));
    set_links(st, main_id, ids).await?;
    st.changed();
    Ok(ds)
}

/// A source becomes a technical catalog of `main_id` — a catalog of raw tables added as a source
/// to make views work: it leaves the lists, its structure is no longer synchronised, and no one
/// reads it directly any more.
pub async fn make_dependency(st: &Shared, actor: &Actor, id: &str, main_id: &str) -> Result<(), AppError> {
    if id == main_id {
        return Err(invalid("Une source ne dépend pas d’elle-même.", None));
    }
    let main = main_source(st, actor, main_id).await?;
    assert_not_managed(st, id).await?;
    assert_own_source(st, actor, id).await?;
    let (row, _) = settings_of(st, id).await?;
    let ro = options_of(&row);
    if !strings(ro.get("dependencies")).is_empty() {
        return Err(invalid("Cette source cite elle-même des catalogues techniques : elle reste une source.", None));
    }
    let mut options = ro.clone();
    options.insert("internal".into(), Value::Bool(true));
    options.insert("native_sql".into(), Value::Bool(false));
    exec(st, "UPDATE datasource SET options = $2, schedule = 'manual', updated_at = now() WHERE id = $1", &params![id, Value::Object(options)]).await?;
    let mo = options_of(&main);
    let mut ids = strings(mo.get("dependencies"));
    ids.push(id.to_string());
    set_links(st, main_id, ids).await?;
    // The owners it allowed go on the source citing it: they read it, and that source's catalog.
    let main_owners = strings(mo.get("view_owners"));
    let owners = unique(main_owners.iter().cloned().chain(strings(ro.get("view_owners"))));
    if owners.len() != main_owners.len() {
        exec(st, "UPDATE datasource SET options = jsonb_set(options, '{view_owners}', $2::jsonb) WHERE id = $1", &params![main_id, Value::from(owners).to_string()])
            .await?;
    }
    st.changed();
    audit(st, Some(&Audited::from(actor)), "datasource.internal", Some(("datasource", Some(id))), json!({ "main": main_id })).await;
    Ok(())
}

/// A technical catalog shown as a source again: no source cites it any more, it is synchronised.
pub async fn make_visible(st: &Shared, actor: &Actor, id: &str) -> Result<(), AppError> {
    assert_not_managed(st, id).await?;
    assert_own_source(st, actor, id).await?;
    let (row, _) = settings_of(st, id).await?;
    let mut options = options_of(&row);
    options.shift_remove("internal");
    exec(st, "UPDATE datasource SET options = $2, schedule = 'daily', updated_at = now() WHERE id = $1", &params![id, Value::Object(options)]).await?;
    unlink_everywhere(st, id).await?;
    st.changed();
    audit(st, Some(&Audited::from(actor)), "datasource.visible", Some(("datasource", Some(id))), json!({})).await;
    request_sync(st, id, Some(&actor.user_id), None).await?;
    Ok(())
}

pub const ALL_PASSES: [&str; 3] = ["schema", "fingerprint", "values"];

/// Queues the source's sync (`passes`: all three by default); its job id.
pub async fn request_sync(st: &Shared, id: &str, user_id: Option<&str>, passes: Option<&[String]>) -> Result<String, AppError> {
    let row = one(
        st,
        "SELECT COALESCE((options->>'internal')::boolean, false) AS internal, COALESCE((options->>'delegated')::boolean, false) AS delegated FROM datasource WHERE id = $1",
        &params![id],
    )
    .await?;
    if row.as_ref().is_some_and(|r| truthy(r.get("internal"))) {
        return Err(invalid("Un catalogue technique ne se synchronise pas : seule la source qui le cite est explorée.", None));
    }
    let passes: Vec<String> = passes.map(<[String]>::to_vec).unwrap_or_else(|| ALL_PASSES.iter().map(|s| s.to_string()).collect());
    // The host's: its structure only — its service role reads no data, and values kept here would leak.
    let wanted: Vec<String> = if row.as_ref().is_some_and(|r| truthy(r.get("delegated"))) { passes.into_iter().filter(|p| p == "schema").collect() } else { passes };
    if wanted.is_empty() {
        return Err(invalid("La source de l'application hôte ne se synchronise que pour sa structure.", None));
    }
    exec(st, "UPDATE datasource SET sync_status = 'queued' WHERE id = $1 AND sync_status <> 'running'", &params![id]).await?;
    enqueue(
        st,
        "sync",
        &json!({ "datasource": id, "passes": wanted }),
        Enqueue { dedupe: Some(format!("sync:{id}")), created_by: user_id.map(String::from), run_after: None },
    )
    .await
}

/// The schemas of a source as Trino lists them under the administrator's own rights: which are
/// shown, how they are named, how many tables each brought.
pub async fn list_source_schemas(st: &Shared, actor: &Actor, id: &str) -> Result<Vec<Value>, AppError> {
    assert_own_source(st, actor, id).await?;
    let (row, _) = settings_of(st, id).await?;
    let sql = format!("SHOW SCHEMAS FROM \"{}\"", txt(&row, "catalog").replace('"', "\"\""));
    let res = crate::util::run_as(st, &sql, &actor.principal(), 60_000).await.map_err(|e| trino_internal(&e, 60_000))?;
    let counts: std::collections::HashMap<String, Value> = many(
        st,
        "SELECT schema_name, count(*)::int AS n FROM db_table WHERE datasource_id = $1 AND status = 'active' GROUP BY 1",
        &params![id],
    )
    .await?
    .iter()
    .map(|r| (txt(r, "schema_name").to_lowercase(), val(r, "n")))
    .collect();
    let o = options_of(&row);
    let chosen: Option<HashSet<String>> = {
        let s = strings(o.get("schemas"));
        (!s.is_empty()).then(|| s.iter().map(|x| x.to_lowercase()).collect())
    };
    let labels = obj(o.get("schema_labels"));
    let engine = txt(&row, "engine");
    let config = val(&row, "config");
    let mut out: Vec<(bool, String, Value)> = res
        .data
        .iter()
        .map(|r| crate::util::js_string(r.first().unwrap_or(&Value::Null)))
        .filter(|name| name.to_lowercase() != "information_schema")
        .map(|name| {
            let system = drivers::is_system_schema(&engine, &name, Some(&config));
            let shown = !system && chosen.as_ref().is_none_or(|c| c.contains(&name.to_lowercase()));
            let v = json!({
                "name": name,
                "system": system,
                "shown": shown,
                "label": labels.get(&name).cloned().unwrap_or(Value::Null),
                "tables": counts.get(&name.to_lowercase()).cloned().unwrap_or(json!(0)),
            });
            (system, name, v)
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| locale_compare(&a.1, &b.1)));
    Ok(out.into_iter().map(|x| x.2).collect())
}

/// Keeps a source to some schemas, and names them: the next sync leaves the others out. Every
/// schema chosen is every schema: then none is singled out.
pub async fn set_source_schemas(st: &Shared, actor: &Actor, id: &str, input: &Value) -> Result<String, AppError> {
    assert_not_managed(st, id).await?;
    let all = list_source_schemas(st, actor, id).await?;
    let open: Vec<String> = all.iter().filter(|s| s["system"] != json!(true)).map(|s| js_str(s.get("name"))).collect();
    let wanted: HashSet<String> = strings(input.get("schemas")).iter().map(|s| s.to_lowercase()).collect();
    let schemas: Vec<String> = open.iter().filter(|s| wanted.contains(&s.to_lowercase())).cloned().collect();
    if schemas.is_empty() {
        return Err(invalid("Gardez au moins un schéma.", None));
    }
    let labels: Map<String, Value> = obj(input.get("labels"))
        .into_iter()
        .map(|(k, v)| (k, js_trim(crate::util::s(Some(&v))).to_string()))
        .filter(|(_, v)| !v.is_empty())
        .map(|(k, v)| (k, Value::String(v)))
        .collect();
    let (row, _) = settings_of(st, id).await?;
    let mut options = options_of(&row);
    let kept = if schemas.len() == open.len() { Vec::new() } else { schemas };
    options.insert("schemas".into(), json!(kept));
    options.insert("schema_labels".into(), Value::Object(labels));
    exec(st, "UPDATE datasource SET options = $2, updated_at = now() WHERE id = $1", &params![id, Value::Object(options)]).await?;
    st.changed();
    audit(st, Some(&Audited::from(actor)), "datasource.schemas", Some(("datasource", Some(id))), json!({ "schemas": kept })).await;
    // The schemas left out go now, those added come in: the structure follows at once.
    request_sync(st, id, Some(&actor.user_id), Some(&["schema".to_string()])).await
}

pub async fn set_view_owners(st: &AppState, actor: &Actor, id: &str, owners: &[String]) -> Result<(), AppError> {
    assert_not_managed(st, id).await?;
    assert_own_source(st, actor, id).await?;
    let (row, _) = settings_of(st, id).await?;
    let clean = unique(owners.iter().map(|o| js_trim(o).to_string()).filter(|o| !o.is_empty()));
    let mut options = options_of(&row);
    options.insert("view_owners".into(), json!(clean));
    exec(st, "UPDATE datasource SET options = $2, updated_at = now() WHERE id = $1", &params![id, Value::Object(options)]).await?;
    st.changed();
    audit(st, Some(&Audited::from(actor)), "datasource.view_owners", Some(("datasource", Some(id))), json!({ "owners": clean })).await;
    Ok(())
}

/// Stops the source's sync, queued or running — stuck on a huge table, say: its Trino queries are
/// cancelled, and the source is free to be synchronised again by hand. A status left « running »
/// by a process that died is released the same way.
pub async fn stop_sync(st: &Shared, actor: &Actor, id: &str) -> Result<(), AppError> {
    assert_own_source(st, actor, id).await?;
    let job = one(st, "SELECT id::text FROM job WHERE dedupe_key = $1 AND status IN ('queued', 'running')", &params![format!("sync:{id}")]).await?;
    let who = one(st, "SELECT name FROM app_user WHERE id = $1", &params![actor.user_id]).await?;
    let name = who.as_ref().and_then(|w| text(w, "name").map(String::from)).unwrap_or_else(|| "un administrateur".into());
    let reason = format!("Synchronisation arrêtée par {name}.");
    if let Some(j) = job {
        stop_job(st, &txt(&j, "id"), &reason).await?;
    }
    exec(st, "UPDATE datasource SET sync_status = 'failed', sync_error = $2 WHERE id = $1 AND sync_status IN ('queued', 'running')", &params![id, reason]).await?;
    st.changed();
    audit(st, Some(&Audited::from(actor)), "datasource.sync_stop", Some(("datasource", Some(id))), json!({})).await;
    Ok(())
}

/// What `ensure_catalogs` did: the catalogs recreated, and those Trino refused (with why).
#[derive(Debug, Clone, Default)]
pub struct Ensured {
    pub created: Vec<String>,
    pub failed: Vec<(String, String)>,
}

/// Recreates in Trino every catalog it lacks — at start, and when a statement finds one missing.
pub async fn ensure_catalogs(st: &Shared) -> Result<Ensured, AppError> {
    let rows = many(st, SELECT, &[]).await?;
    let mut defs = Vec::new();
    for row in &rows {
        let secrets = secrets_of(st, row)?;
        defs.push(row_definition(row, merged(&obj(row.get("config")), &secrets)));
    }
    let (created, failed) = catalogs::ensure_catalog_defs(st, &defs).await.map_err(|e| eodia_base::error::internal(e.0))?;
    Ok(Ensured { created, failed })
}

/// Sources whose scheduled sync is due.
pub async fn schedule_due_syncs(st: &Shared) -> Result<(), AppError> {
    let due = many(
        st,
        "SELECT id FROM datasource WHERE sync_status NOT IN ('queued', 'running') AND NOT COALESCE((options->>'internal')::boolean, false) AND (
       last_sync_at IS NULL AND sync_status = 'never'
       OR schedule = 'hourly' AND last_sync_at < now() - interval '1 hour'
       OR schedule = 'daily' AND last_sync_at < now() - interval '1 day')",
        &[],
    )
    .await?;
    for d in due {
        request_sync(st, &txt(&d, "id"), None, None).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_a_configuration() {
        let config = json!({ "host": "h", "port": "5432", "database": "", "user": "u", "password": "p", "ssl": "true", "other": 1 });
        let (plain, secrets) = split_config("postgresql", config.as_object().unwrap());
        assert_eq!(Value::Object(plain), json!({ "host": "h", "port": 5432, "user": "u", "ssl": true }));
        assert_eq!(Value::Object(secrets), json!({ "password": "p" }));
        // Fields shown only for another choice are left out.
        let ice = json!({ "catalog_type": "rest", "metastore_uri": "thrift://x", "rest_uri": "https://r", "s3_region": "us-east-1" });
        let (plain, _) = split_config("iceberg", ice.as_object().unwrap());
        assert_eq!(Value::Object(plain), json!({ "catalog_type": "rest", "rest_uri": "https://r", "s3_region": "us-east-1" }));
    }

    #[test]
    fn requires_what_applies() {
        let s = json!({ "host": "h", "port": 1, "database": "d" });
        let err = check_required("postgresql", s.as_object().unwrap()).unwrap_err();
        assert_eq!(err.message, "Le champ « Utilisateur » est obligatoire.");
        let ice = json!({ "catalog_type": "glue", "s3_region": "x" });
        let err = check_required("iceberg", ice.as_object().unwrap()).unwrap_err();
        assert_eq!(err.message, "Le champ « Région Glue » est obligatoire.");
    }

    #[test]
    fn words_a_refused_catalog() {
        let def = catalog_definition("c", "postgresql", &Map::new(), Map::new());
        let e = catalog_refused(&def, &CatalogError("Configuration property 'foo.bar' was not used".into()));
        assert_eq!(e.message, "Le connecteur « postgresql » ne connaît pas la propriété « foo.bar » : vérifiez le connecteur, ou retirez-la.");
        let e = catalog_refused(&def, &CatalogError("Invalid configuration property connection-url: must not be null".into()));
        assert_eq!(e.message, "Le connecteur « postgresql » exige la propriété « connection-url ».");
        let e = catalog_refused(&def, &CatalogError("boom".into()));
        assert_eq!((e.code, e.message.as_str()), ("CONNECTION_FAILED", "Trino refuse le catalogue : boom"));
    }
}
