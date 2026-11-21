//! « Synchroniser le schéma de la base de données », en trois passes comme Metabase
//! (`packages/core/src/sources/sync.ts`) :
//! 1. schéma — Trino (`information_schema`) plus le pilote natif (clés, commentaires, volumes),
//!    avec un diff : les nouveautés s'ajoutent, les disparitions sont marquées « retirée » sans
//!    perdre leurs métadonnées, les changements de type sont signalés ;
//! 2. empreinte — cardinalité, nulls, min/max sur un échantillon ; pré-devine le type sémantique ;
//! 3. valeurs — les valeurs distinctes des colonnes catégorielles.
//!
//! Plus les lectures en direct des valeurs d'une colonne, sous l'identité du lecteur.

use crate::datasources::datasource_settings;
use crate::drivers::{self, IntrospectOptions, NativeIntrospection, NativePart, ALL_NATIVE_PARTS};
use crate::semantic::{default_format, guess_semantic, keeps_values, Fp};
use crate::util::{self, humanize, js_num, js_string, num_json, run_as, text, txt, val};
use eodia_base::db::{self, Row};
use eodia_base::jobs::{Progress, STOPPED};
use eodia_base::rows::kind_of_trino_type;
use eodia_base::trino::{self, quote_ident as q, quote_string, Statement, TrinoError, TrinoResult};
use eodia_base::{params, AppError, Shared};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;
use tokio_util::sync::CancellationToken;

const SAMPLE_ROWS: u64 = 10_000;
const MAX_VALUES: usize = 1000;
const MAX_FINGERPRINT_TABLES: i64 = 500;
/// Tables whose columns one query reads: Trino pushes the list down (past ~100, it reads the whole schema).
const COLUMN_BATCH: usize = 50;
/// Tables in a row past the delay after which the rest of their batch is skipped.
const SLOW_TABLES_IN_A_ROW: usize = 3;
/// Skipped items a report names.
const MAX_SKIPPED_ITEMS: usize = 50;

fn native_part_label(p: NativePart) -> &'static str {
    match p {
        NativePart::Tables => "commentaires et volumes des tables",
        NativePart::Columns => "types natifs",
        NativePart::Comments => "commentaires des colonnes",
        NativePart::Keys => "clés primaires",
        NativePart::ForeignKeys => "clés étrangères",
    }
}

fn lower(s: &str) -> String {
    s.to_lowercase()
}

/// A failure of the sync: its message, as `err.message`.
type Fail = String;

fn db_fail(e: AppError) -> Fail {
    e.message
}

struct Ds {
    id: String,
    catalog: String,
    engine: String,
    config: Value,
    options: Map<String, Value>,
}

/// What a sync could not read this time: named in its report, left as it was in the catalog.
#[derive(Default)]
struct Skipped {
    inner: Mutex<(u64, Vec<String>)>,
}

impl Skipped {
    fn add(&self, item: String) {
        let mut g = self.inner.lock().unwrap();
        g.0 += 1;
        if g.1.len() < MAX_SKIPPED_ITEMS {
            g.1.push(item);
        }
    }
}

/// A statement of the service, stopped with the sync.
async fn run(st: &Shared, sql: &str, stop: &CancellationToken) -> Result<TrinoResult, TrinoError> {
    let user = st.cfg.trino_service_user.clone();
    let mut s = Statement::new(sql, &user);
    s.timeout_ms = st.cfg.sync_query_timeout_ms;
    s.extra_credential = Some(vec![]);
    s.cancel = stop.clone();
    trino::run_statement(st.clone(), s).await
}

fn trino_fail(st: &Shared, e: &TrinoError) -> Fail {
    util::trino_message(e, st.cfg.sync_query_timeout_ms)
}

/// The job `sync` (`syncJob`).
/// Where a sync reports its steps: the job's row, or nowhere (a direct call).
pub enum Steps {
    Job(Progress),
    Quiet,
}

impl Steps {
    async fn step(&self, step: &str, done: u64, total: u64) -> Result<(), String> {
        match self {
            Steps::Job(p) => p.step(step, done, total).await,
            Steps::Quiet => Ok(()),
        }
    }
}

/// The job `sync`.
pub async fn sync_job(st: Shared, payload: Value, progress: Progress, stop: CancellationToken) -> Result<Value, String> {
    sync_source(st, payload, Steps::Job(progress), stop).await
}

/// Synchronises a source now (`{ datasource, passes? }`), outside the queue: its report.
pub async fn sync_source(st: Shared, payload: Value, progress: Steps, stop: CancellationToken) -> Result<Value, String> {
    let id = util::js_str(payload.get("datasource"));
    let mut passes: Vec<String> = match payload.get("passes") {
        Some(Value::Array(a)) => a.iter().map(|x| util::js_str(Some(x))).collect(),
        _ => vec!["schema".into(), "fingerprint".into(), "values".into()],
    };
    let row = util::one(&st, "SELECT id, catalog, engine, config, options FROM datasource WHERE id = $1", &params![id]).await.map_err(db_fail)?;
    let Some(r) = row else { return Ok(Value::Null) };
    let ds = Ds {
        id: txt(&r, "id"),
        catalog: txt(&r, "catalog"),
        engine: txt(&r, "engine"),
        config: val(&r, "config"),
        options: util::obj(r.get("options")),
    };
    // The host's source: its structure only (its service role reads no data).
    if util::truthy(ds.options.get("delegated")) {
        passes.retain(|p| p == "schema");
    }
    util::exec(&st, "UPDATE datasource SET sync_status = 'running', sync_error = NULL WHERE id = $1", &params![id]).await.map_err(db_fail)?;
    let skipped = Skipped::default();
    let outcome = async {
        let mut report = json!({
            "schemas": { "added": 0, "removed": 0 },
            "tables": { "added": 0, "removed": 0 },
            "columns": { "added": 0, "removed": 0, "retyped": 0 },
            "fingerprinted": 0,
            "values": 0,
        });
        if passes.iter().any(|p| p == "schema") {
            let part = schema_pass(&st, &ds, &progress, &stop, &skipped).await?;
            for (k, v) in part {
                report[k.as_str()] = v;
            }
        }
        st.changed();
        if passes.iter().any(|p| p == "fingerprint") {
            report["fingerprinted"] = json!(fingerprint_pass(&st, &ds, &progress, &stop, &skipped).await?);
        }
        if passes.iter().any(|p| p == "values") {
            report["values"] = json!(values_pass(&st, &ds, &progress, &stop, &skipped).await?);
        }
        util::exec(&st, "UPDATE datasource SET sync_status = 'ok', last_sync_at = now(), sync_error = NULL WHERE id = $1", &params![id])
            .await
            .map_err(db_fail)?;
        st.changed();
        let (count, items) = skipped.inner.lock().unwrap().clone();
        if count > 0 {
            report["skipped"] = json!({ "count": count, "items": items });
        }
        Ok::<Value, Fail>(report)
    }
    .await;
    match outcome {
        Ok(v) => Ok(v),
        Err(message) => {
            // Stopped: `stopSync` already said so on the source.
            if !stop.is_cancelled() {
                let _ = util::exec(
                    &st,
                    "UPDATE datasource SET sync_status = 'failed', last_sync_at = now(), sync_error = $2 WHERE id = $1",
                    &params![id, message],
                )
                .await;
            }
            Err(message)
        }
    }
}

/// Runs `f` on every item, `limit` at a time. The first failure stops the others from starting
/// and is returned once the running ones have ended; so is a stop.
async fn each_limit<T: Clone, F, Fut>(items: &[T], limit: usize, stop: &CancellationToken, f: F) -> Result<(), Fail>
where
    F: Fn(T) -> Fut,
    Fut: Future<Output = Result<(), Fail>>,
{
    let next = AtomicUsize::new(0);
    let failures: Mutex<Vec<Fail>> = Mutex::new(vec![]);
    let (next_ref, failures_ref, f) = (&next, &failures, &f);
    let lane = move || async move {
        let (next, failures) = (next_ref, failures_ref);
        loop {
            if !failures.lock().unwrap().is_empty() || stop.is_cancelled() {
                break;
            }
            let i = next.fetch_add(1, Ordering::SeqCst);
            let Some(item) = items.get(i) else { break };
            if let Err(e) = f(item.clone()).await {
                failures.lock().unwrap().push(e);
            }
        }
    };
    let lanes = limit.max(1).min(items.len());
    futures_util::future::join_all((0..lanes).map(|_| lane())).await;
    if let Some(e) = failures.into_inner().unwrap().into_iter().next() {
        return Err(e);
    }
    if stop.is_cancelled() {
        return Err(STOPPED.into());
    }
    Ok(())
}

// ── Passe 1 : schéma ─────────────────────────────────────────────────────────

struct TrinoColumn {
    table: String,
    name: String,
    position: f64,
    ty: String,
    nullable: bool,
}

fn table_key(schema: &str, name: &str) -> String {
    format!("{schema}\u{0}{name}")
}

/// Read schema by schema, then by batches of tables: a huge catalog is never read in one query,
/// and each batch is written in its own short transaction. What cannot be read is skipped and
/// kept as it was, instead of failing the sync or being marked removed.
async fn schema_pass(st: &Shared, ds: &Ds, progress: &Steps, stop: &CancellationToken, skipped: &Skipped) -> Result<Map<String, Value>, Fail> {
    progress.step("Lecture des schémas dans Trino", 0, 1).await?;
    let mut excluded: HashSet<String> = drivers::system_schemas(&ds.engine).iter().map(|s| lower(s)).collect();
    excluded.extend(util::strings(ds.options.get("excluded_schemas")).iter().map(|s| lower(s)));
    let no_config = Value::Object(Map::new());
    let only = eodia_base::snapshot::source_schemas(&ds.engine, if ds.config.is_null() { &no_config } else { &ds.config });
    // The schemas chosen in the source's settings — a database full of system schemas, say.
    let chosen = util::strings(ds.options.get("schemas"));
    let shown: Option<HashSet<String>> = if chosen.is_empty() { None } else { Some(chosen.iter().map(|s| lower(s)).collect()) };
    let res = run(st, &format!("SELECT schema_name FROM {}.information_schema.schemata WHERE schema_name <> 'information_schema'", q(&ds.catalog)), stop)
        .await
        .map_err(|e| trino_fail(st, &e))?;
    let mut schema_names: Vec<String> = vec![];
    for r in &res.data {
        let s = js_string(r.first().unwrap_or(&Value::Null));
        let l = lower(&s);
        let keep = !excluded.contains(&l)
            && !drivers::is_system_schema(&ds.engine, &s, Some(&ds.config))
            && only.as_ref().is_none_or(|o| o.contains(&l))
            && shown.as_ref().is_none_or(|o| o.contains(&l));
        if keep && !schema_names.contains(&s) {
            schema_names.push(s);
        }
    }

    // What each is for Trino: a table, a view, a materialized view.
    let mut kinds: HashMap<String, &'static str> = HashMap::new();
    match run(st, &format!("SELECT schema_name, name FROM system.metadata.materialized_views WHERE catalog_name = {}", quote_string(&ds.catalog)), stop).await {
        Ok(mvs) => {
            for r in &mvs.data {
                kinds.insert(lower(&format!("{}.{}", js_string(&r[0]), js_string(&r[1]))), "materialized_view");
            }
        }
        Err(e) => {
            // A connector without materialized views.
            if stop.is_cancelled() {
                return Err(trino_fail(st, &e));
            }
        }
    }

    // Keys, comments and volumes from the native driver, read while Trino lists the tables.
    let native_read = {
        let (st2, id, engine, catalog, schemas) = (st.clone(), ds.id.clone(), ds.engine.clone(), ds.catalog.clone(), schema_names.clone());
        let timeout = st.cfg.sync_query_timeout_ms;
        tokio::spawn(async move {
            let all_missing = || NativeIntrospection { missing: Some(ALL_NATIVE_PARTS.to_vec()), ..Default::default() };
            let Ok(settings) = datasource_settings(&st2, &id).await else { return all_missing() };
            let opts = IntrospectOptions { schemas, timeout_ms: Some(timeout), catalog: Some(catalog) };
            drivers::introspect(&st2, &engine, &settings, &opts).await.unwrap_or_else(|_| all_missing())
        })
    };

    // The tables of each schema: a schema that cannot be listed is skipped, not the whole sync.
    let mut tables_of: Vec<(String, Vec<String>)> = vec![];
    let mut skipped_schemas: HashSet<String> = HashSet::new();
    let mut first_error: Option<Fail> = None;
    for (i, schema) in schema_names.iter().enumerate() {
        progress.step(&format!("Tables de {schema}"), i as u64, schema_names.len() as u64).await?;
        let sql = format!("SELECT table_name, table_type FROM {}.information_schema.tables WHERE table_schema = {}", q(&ds.catalog), quote_string(schema));
        match run(st, &sql, stop).await {
            Ok(res) => {
                let mut names: Vec<String> = vec![];
                for r in &res.data {
                    let name = js_string(&r[0]);
                    let key = lower(&format!("{schema}.{name}"));
                    kinds.entry(key).or_insert(if r.get(1).and_then(Value::as_str) == Some("VIEW") { "view" } else { "table" });
                    if !names.contains(&name) {
                        names.push(name);
                    }
                }
                tables_of.push((schema.clone(), names));
            }
            Err(e) => {
                if stop.is_cancelled() {
                    return Err(trino_fail(st, &e));
                }
                if first_error.is_none() {
                    first_error = Some(trino_fail(st, &e));
                }
                skipped_schemas.insert(schema.clone());
                skipped.add(schema.clone());
            }
        }
    }
    // Nothing could be read: the source itself is the problem, the sync fails and says why.
    if !schema_names.is_empty() && skipped_schemas.len() == schema_names.len() {
        return Err(first_error.unwrap_or_default());
    }

    progress.step("Clés, commentaires et volumes (pilote natif)", 0, 1).await?;
    let native = native_read.await.unwrap_or_else(|_| NativeIntrospection { missing: Some(ALL_NATIVE_PARTS.to_vec()), ..Default::default() });
    if stop.is_cancelled() {
        return Err(STOPPED.into());
    }
    let missing_list: Vec<NativePart> = native.missing.clone().unwrap_or_default();
    let mut missing_seen: Vec<NativePart> = vec![];
    for p in &missing_list {
        if !missing_seen.contains(p) {
            missing_seen.push(*p);
        }
    }
    let missing: HashSet<NativePart> = missing_seen.iter().copied().collect();
    if !missing_seen.is_empty() {
        skipped.add(format!("pilote natif : {}", missing_seen.iter().map(|p| native_part_label(*p)).collect::<Vec<_>>().join(", ")));
    }
    // What the driver could not read keeps what the catalog knows of it.
    let keep_table_comments = missing.contains(&NativePart::Tables);
    let keep_column_comments = missing.contains(&NativePart::Columns) || missing.contains(&NativePart::Comments);
    let keys_known = !missing.contains(&NativePart::Keys);
    let native_table: HashMap<String, &drivers::NativeTable> = native.tables.iter().map(|t| (lower(&format!("{}.{}", t.schema, t.name)), t)).collect();
    let native_column: HashMap<String, &drivers::NativeColumn> =
        native.columns.iter().map(|c| (lower(&format!("{}.{}.{}", c.schema, c.table, c.name)), c)).collect();

    let known_schemas: HashSet<String> =
        util::many(st, "SELECT name FROM db_schema WHERE datasource_id = $1", &params![ds.id]).await.map_err(db_fail)?.iter().map(|r| txt(r, "name")).collect();
    let known_tables = util::many(st, "SELECT id, schema_name, name, status FROM db_table WHERE datasource_id = $1", &params![ds.id]).await.map_err(db_fail)?;
    let known_table_keys: HashSet<String> = known_tables.iter().map(|t| table_key(&txt(t, "schema_name"), &txt(t, "name"))).collect();

    let mut batches: Vec<(String, Vec<String>)> = vec![];
    for (schema, tables) in &tables_of {
        for chunk in tables.chunks(COLUMN_BATCH) {
            batches.push((schema.clone(), chunk.to_vec()));
        }
    }
    let total_tables: u64 = batches.iter().map(|b| b.1.len() as u64).sum();
    let seen_tables: Mutex<HashSet<String>> = Mutex::new(HashSet::new());
    let skipped_tables: Mutex<HashSet<String>> = Mutex::new(HashSet::new());
    let schemas_with_tables: Mutex<Vec<String>> = Mutex::new(vec![]);
    let tables_done = AtomicU64::new(0);
    let added_tables = AtomicU64::new(0);
    let counts = Mutex::new((0u64, 0u64, 0u64)); // columns added, removed, retyped

    each_limit(&batches, st.cfg.sync_concurrency, stop, |(schema, tables)| {
        let (schema, tables) = (schema.clone(), tables.clone());
        let (native_table, native_column, kinds) = (&native_table, &native_column, &kinds);
        let (seen_tables, skipped_tables, schemas_with_tables, tables_done, added_tables, counts, known_table_keys) =
            (&seen_tables, &skipped_tables, &schemas_with_tables, &tables_done, &added_tables, &counts, &known_table_keys);
        async move {
            progress.step(&format!("Structure de {schema}"), tables_done.load(Ordering::SeqCst), total_tables).await?;
            let columns = read_columns(st, ds, &schema, &tables, stop, |table: &str| {
                skipped_tables.lock().unwrap().insert(table_key(&schema, table));
                skipped.add(format!("{schema}.{table}"));
            })
            .await?;
            tables_done.fetch_add(tables.len() as u64, Ordering::SeqCst);
            let mut order: Vec<String> = vec![];
            for col in &columns {
                if !order.contains(&col.table) {
                    order.push(col.table.clone());
                }
            }
            if order.is_empty() {
                return Ok(());
            }
            let table_rows: Vec<Value> = order
                .iter()
                .map(|name| {
                    let key = lower(&format!("{schema}.{name}"));
                    let nt = native_table.get(&key);
                    json!({
                        "name": name,
                        "label": humanize(name),
                        "native_comment": nt.and_then(|t| t.comment.clone()),
                        "row_count": nt.and_then(|t| t.row_estimate).map(|n| num_json(js_round(n))),
                        "kind": kinds.get(&key).copied().unwrap_or("table"),
                    })
                })
                .collect();
            let mut c = st.db().await.map_err(db_fail)?;
            let tx = c.transaction().await.map_err(|e| e.to_string())?;
            let ids = db::many(
                &tx,
                "INSERT INTO db_table (datasource_id, schema_name, name, label, native_comment, row_count, kind, synced_at)
         SELECT $1::uuid, $2::text, x.name, x.label, x.native_comment, x.row_count, x.kind, now()
         FROM jsonb_to_recordset($3::jsonb) AS x(name text, label text, native_comment text, row_count bigint, kind text)
         ON CONFLICT (datasource_id, schema_name, name) DO UPDATE SET status = 'active',
           native_comment = CASE WHEN $4::boolean THEN db_table.native_comment ELSE EXCLUDED.native_comment END,
           row_count = coalesce(EXCLUDED.row_count, db_table.row_count), kind = EXCLUDED.kind, synced_at = now()
         RETURNING id, name",
                &params![ds.id, schema, Value::Array(table_rows.clone()), keep_table_comments],
            )
            .await
            .map_err(db_fail)?;
            let table_ids: HashMap<String, String> = ids.iter().map(|r| (txt(r, "name"), txt(r, "id"))).collect();
            let id_list: Vec<String> = ids.iter().map(|r| txt(r, "id")).collect();
            let known_cols: HashMap<String, String> =
                db::many(&tx, "SELECT table_id, name, data_type FROM db_column WHERE table_id = ANY($1::uuid[])", &params![id_list])
                    .await
                    .map_err(db_fail)?
                    .iter()
                    .map(|k| (format!("{}\u{0}{}", txt(k, "table_id"), txt(k, "name")), txt(k, "data_type")))
                    .collect();
            let mut col_rows: Vec<Value> = vec![];
            let mut seen_cols: HashSet<String> = HashSet::new();
            let (mut added, mut retyped) = (0u64, 0u64);
            for col in &columns {
                let Some(table_id) = table_ids.get(&col.table) else { continue };
                let key = format!("{table_id}\u{0}{}", col.name);
                if !seen_cols.insert(key.clone()) {
                    continue;
                }
                match known_cols.get(&key) {
                    None => added += 1,
                    Some(t) if *t != col.ty => retyped += 1,
                    _ => {}
                }
                let nc = native_column.get(&lower(&format!("{schema}.{}.{}", col.table, col.name)));
                let pk = if keys_known { nc.map(|c| c.pk) } else { None }
                    .unwrap_or(col.name == "_id" || (ds.engine != "postgresql" && col.name == "id"));
                col_rows.push(json!({
                    "table_id": table_id,
                    "name": col.name,
                    "position": num_json(col.position),
                    "data_type": col.ty,
                    "native_type": if keys_known { nc.and_then(|c| c.native_type.clone()) } else { None },
                    "label": humanize(&col.name),
                    "native_comment": nc.and_then(|c| c.comment.clone()),
                    "is_pk": pk,
                    "nullable": col.nullable,
                }));
            }
            let col_json = Value::Array(col_rows);
            db::exec(
                &tx,
                "INSERT INTO db_column (table_id, name, position, data_type, native_type, label, native_comment, is_pk, nullable)
         SELECT x.table_id, x.name, x.position, x.data_type, x.native_type, x.label, x.native_comment, x.is_pk, x.nullable
         FROM jsonb_to_recordset($1::jsonb) AS x(table_id uuid, name text, position int, data_type text, native_type text, label text,
           native_comment text, is_pk boolean, nullable boolean)
         ON CONFLICT (table_id, name) DO UPDATE SET status = 'active', position = EXCLUDED.position,
           type_changed_from = CASE WHEN db_column.data_type <> EXCLUDED.data_type THEN db_column.data_type ELSE db_column.type_changed_from END,
           data_type = EXCLUDED.data_type, native_type = coalesce(EXCLUDED.native_type, db_column.native_type),
           native_comment = CASE WHEN $2::boolean THEN db_column.native_comment ELSE EXCLUDED.native_comment END,
           is_pk = EXCLUDED.is_pk OR (db_column.is_pk AND EXCLUDED.native_type IS NULL),
           nullable = EXCLUDED.nullable, updated_at = now()",
                &params![col_json, keep_column_comments],
            )
            .await
            .map_err(db_fail)?;
            let removed = db::exec(
                &tx,
                "UPDATE db_column c SET status = 'removed' WHERE c.table_id = ANY($1::uuid[]) AND c.status = 'active'
           AND NOT EXISTS (SELECT 1 FROM jsonb_to_recordset($2::jsonb) AS x(table_id uuid, name text) WHERE x.table_id = c.table_id AND x.name = c.name)",
                &params![id_list, col_json],
            )
            .await
            .map_err(db_fail)?;
            tx.commit().await.map_err(|e| e.to_string())?;
            {
                let mut g = counts.lock().unwrap();
                g.0 += added;
                g.1 += removed;
                g.2 += retyped;
            }
            for t in &order {
                let k = table_key(&schema, t);
                if !known_table_keys.contains(&k) {
                    added_tables.fetch_add(1, Ordering::SeqCst);
                }
                seen_tables.lock().unwrap().insert(k);
            }
            let mut sw = schemas_with_tables.lock().unwrap();
            if !sw.contains(&schema) {
                sw.push(schema.clone());
            }
            Ok(())
        }
    })
    .await?;

    progress.step("Comparaison avec la structure connue", 0, 1).await?;
    let active_schemas = schemas_with_tables.into_inner().unwrap();
    let seen_tables = seen_tables.into_inner().unwrap();
    let skipped_tables = skipped_tables.into_inner().unwrap();
    let schemas_added = active_schemas.iter().filter(|s| !known_schemas.contains(*s)).count();
    let gone_tables: Vec<String> = known_tables
        .iter()
        .filter(|t| {
            let (schema, name) = (txt(t, "schema_name"), txt(t, "name"));
            text(t, "status") == Some("active")
                && !skipped_schemas.contains(&schema)
                && !seen_tables.contains(&table_key(&schema, &name))
                && !skipped_tables.contains(&table_key(&schema, &name))
        })
        .map(|t| txt(t, "id"))
        .collect();
    let mut kept: Vec<String> = active_schemas.clone();
    kept.extend(skipped_schemas.iter().cloned());
    let (schemas_removed, tables_removed) = {
        let mut c = st.db().await.map_err(db_fail)?;
        let tx = c.transaction().await.map_err(|e| e.to_string())?;
        db::exec(
            &tx,
            "INSERT INTO db_schema (datasource_id, name) SELECT $1::uuid, unnest($2::text[]) ON CONFLICT (datasource_id, name) DO UPDATE SET status = 'active'",
            &params![ds.id, active_schemas],
        )
        .await
        .map_err(db_fail)?;
        let sr = db::exec(
            &tx,
            "UPDATE db_schema SET status = 'removed' WHERE datasource_id = $1 AND status = 'active' AND NOT (name = ANY($2::text[]))",
            &params![ds.id, kept],
        )
        .await
        .map_err(db_fail)?;
        let tr = db::exec(&tx, "UPDATE db_table SET status = 'removed' WHERE id = ANY($1::uuid[]) AND status = 'active'", &params![gone_tables])
            .await
            .map_err(db_fail)?;
        tx.commit().await.map_err(|e| e.to_string())?;
        (sr, tr)
    };
    let (cols_added, cols_removed, cols_retyped) = counts.into_inner().unwrap();
    let mut report = Map::new();
    report.insert("schemas".into(), json!({ "added": schemas_added, "removed": schemas_removed }));
    report.insert("tables".into(), json!({ "added": added_tables.load(Ordering::SeqCst), "removed": tables_removed }));
    report.insert("columns".into(), json!({ "added": cols_added, "removed": cols_removed, "retyped": cols_retyped }));

    // Relations: declared foreign keys, or — for engines without — `client_id` → `clients.id`.
    // Foreign keys the driver could not read: the known relations stay, none is guessed over them.
    if missing.contains(&NativePart::ForeignKeys) {
        let known = util::one(
            st,
            "SELECT EXISTS (SELECT 1 FROM db_relation r JOIN db_column c ON c.id = r.from_column_id JOIN db_table t ON t.id = c.table_id
       WHERE t.datasource_id = $1) AS known",
            &params![ds.id],
        )
        .await
        .map_err(db_fail)?;
        if known.is_some_and(|r| r.get("known").and_then(Value::as_bool) == Some(true)) {
            return Ok(report);
        }
    }
    progress.step("Relations entre les tables", 0, 1).await?;
    let cols = util::many(
        st,
        "SELECT c.id, t.schema_name, t.name AS table_name, c.name, c.is_pk FROM db_column c JOIN db_table t ON t.id = c.table_id
         WHERE t.datasource_id = $1 AND c.status = 'active' AND t.status = 'active'",
        &params![ds.id],
    )
    .await
    .map_err(db_fail)?;
    let links = relations(&cols, &native);
    if !links.is_empty() {
        let (from, to): (Vec<String>, Vec<String>) = links.into_iter().unzip();
        util::exec(
            st,
            "INSERT INTO db_relation (from_column_id, to_column_id, origin) SELECT x.f, x.t, 'detected' FROM unnest($1::uuid[], $2::uuid[]) AS x(f, t)
       ON CONFLICT (from_column_id) DO UPDATE SET to_column_id = EXCLUDED.to_column_id WHERE db_relation.origin = 'detected'",
            &params![from, to],
        )
        .await
        .map_err(db_fail)?;
    }
    Ok(report)
}

/// `Math.round`: halves go up.
fn js_round(n: f64) -> f64 {
    (n + 0.5).floor()
}

/// The links found: declared foreign keys, or guessed from the names (`client_id` → `clients.id`).
fn relations(cols: &[Row], native: &NativeIntrospection) -> Vec<(String, String)> {
    // A homonym (by case) keeps the last row, at the place of the first, as a `Map`.
    let mut index: indexmap::IndexMap<String, &Row> = indexmap::IndexMap::new();
    for r in cols {
        index.insert(lower(&format!("{}.{}.{}", txt(r, "schema_name"), txt(r, "table_name"), txt(r, "name"))), r);
    }
    // One link per column, the last found winning.
    let mut links: indexmap::IndexMap<String, String> = indexmap::IndexMap::new();
    for fk in &native.foreign_keys {
        let from = index.get(&lower(&format!("{}.{}.{}", fk.schema, fk.table, fk.column)));
        let to = index.get(&lower(&format!("{}.{}.{}", fk.ref_schema, fk.ref_table, fk.ref_column)));
        if let (Some(f), Some(t)) = (from, to) {
            links.insert(txt(f, "id"), txt(t, "id"));
        }
    }
    if native.foreign_keys.is_empty() {
        let mut by_schema: HashMap<String, HashSet<String>> = HashMap::new();
        for v in index.values() {
            by_schema.entry(lower(&txt(v, "schema_name"))).or_default().insert(lower(&txt(v, "table_name")));
        }
        let empty = HashSet::new();
        for v in index.values() {
            let name = lower(&txt(v, "name"));
            let Some(base) = name.strip_suffix("_id").filter(|b| !b.is_empty()) else { continue };
            let ies = match base.strip_suffix('y') {
                Some(stem) => format!("{stem}ies"),
                None => base.to_string(),
            };
            let candidates = [base.to_string(), format!("{base}s"), format!("{base}x"), ies];
            let schema = txt(v, "schema_name");
            let tables = by_schema.get(&lower(&schema)).unwrap_or(&empty);
            let own = lower(&txt(v, "table_name"));
            let Some(target) = candidates.iter().find(|t| tables.contains(*t) && **t != own) else { continue };
            let to = index
                .get(&lower(&format!("{schema}.{target}.id")))
                .or_else(|| index.get(&lower(&format!("{schema}.{target}.{name}"))))
                .or_else(|| index.get(&lower(&format!("{schema}.{target}._id"))));
            if let Some(t) = to {
                links.insert(txt(v, "id"), txt(t, "id"));
            }
        }
    }
    links.into_iter().collect()
}

/// The columns of a batch of tables. A batch that fails is read again table by table, so that only
/// the culprit is skipped; after a few tables in a row past the delay, the rest of the batch is too.
async fn read_columns<S: Fn(&str)>(st: &Shared, ds: &Ds, schema: &str, tables: &[String], stop: &CancellationToken, skip: S) -> Result<Vec<TrinoColumn>, Fail> {
    let read = |names: Vec<String>| async move {
        let sql = format!(
            "SELECT table_name, column_name, ordinal_position, data_type, is_nullable FROM {}.information_schema.columns
         WHERE table_schema = {} AND table_name IN ({})",
            q(&ds.catalog),
            quote_string(schema),
            names.iter().map(|n| quote_string(n)).collect::<Vec<_>>().join(", ")
        );
        run(st, &sql, stop).await.map(|res| {
            res.data
                .iter()
                .map(|r| TrinoColumn {
                    table: js_string(&r[0]),
                    name: js_string(&r[1]),
                    position: js_num(&r[2]),
                    ty: js_string(&r[3]),
                    nullable: r.get(4).and_then(Value::as_str) != Some("NO"),
                })
                .collect::<Vec<_>>()
        })
    };
    match read(tables.to_vec()).await {
        Ok(cols) => return Ok(cols),
        Err(e) => {
            if stop.is_cancelled() {
                return Err(trino_fail(st, &e));
            }
            if tables.len() == 1 {
                skip(&tables[0]);
                return Ok(vec![]);
            }
        }
    }
    let mut out = vec![];
    let mut slow_in_a_row = 0;
    for table in tables {
        if slow_in_a_row >= SLOW_TABLES_IN_A_ROW {
            skip(table);
            continue;
        }
        match read(vec![table.clone()]).await {
            Ok(cols) => {
                out.extend(cols);
                slow_in_a_row = 0;
            }
            Err(e) => {
                if stop.is_cancelled() {
                    return Err(trino_fail(st, &e));
                }
                slow_in_a_row = if matches!(e, TrinoError::Timeout(_)) { slow_in_a_row + 1 } else { 0 };
                skip(table);
            }
        }
    }
    Ok(out)
}

// ── Passe 2 : empreinte ──────────────────────────────────────────────────────

async fn fingerprint_pass(st: &Shared, ds: &Ds, progress: &Steps, stop: &CancellationToken, skipped: &Skipped) -> Result<u64, Fail> {
    let tables = util::many(
        st,
        "SELECT id, schema_name, name FROM db_table WHERE datasource_id = $1 AND status = 'active' ORDER BY schema_name, name LIMIT $2",
        &params![ds.id, MAX_FINGERPRINT_TABLES],
    )
    .await
    .map_err(db_fail)?;
    let done = AtomicU64::new(0);
    let fingerprinted = AtomicU64::new(0);
    let total = tables.len() as u64;
    each_limit(&tables, st.cfg.sync_concurrency, stop, |t| {
        let (done, fingerprinted) = (&done, &fingerprinted);
        async move {
            let label = format!("{}.{}", txt(&t, "schema_name"), txt(&t, "name"));
            progress.step(&format!("Empreinte de {label}"), done.load(Ordering::SeqCst), total).await?;
            let out = match fingerprint_table(st, ds, &t, stop).await {
                Ok(true) => {
                    fingerprinted.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                }
                Ok(false) => Ok(()),
                // A table that cannot be read in time is skipped; a stopped sync is not.
                Err(e) if stop.is_cancelled() => Err(e),
                Err(_) => {
                    skipped.add(label);
                    Ok(())
                }
            };
            done.fetch_add(1, Ordering::SeqCst);
            out
        }
    })
    .await?;
    Ok(fingerprinted.load(Ordering::SeqCst))
}

/// `row[i] ?? null` as the fingerprint keeps a min or a max — a whole double as JS writes it (`1`,
/// not `1.0`).
fn raw(v: Option<&Value>) -> Value {
    match v {
        Some(Value::Number(n)) if n.is_f64() => num_json(n.as_f64().unwrap_or(f64::NAN)),
        Some(v) => v.clone(),
        None => Value::Null,
    }
}

async fn fingerprint_table(st: &Shared, ds: &Ds, t: &Row, stop: &CancellationToken) -> Result<bool, Fail> {
    let table_id = txt(t, "id");
    let columns = util::many(
        st,
        "SELECT c.id, c.name, c.data_type, c.is_pk, c.semantic_type, c.semantic_source, c.format,
            EXISTS (SELECT 1 FROM db_relation r WHERE r.from_column_id = c.id) AS fk
     FROM db_column c WHERE c.table_id = $1 AND c.status = 'active' ORDER BY c.position",
        &params![table_id],
    )
    .await
    .map_err(db_fail)?;
    if columns.is_empty() {
        return Ok(false);
    }
    let mut exprs: Vec<String> = vec!["count(*)".into()];
    for c in &columns {
        let col = q(&txt(c, "name"));
        let kind = kind_of_trino_type(&txt(c, "data_type"));
        exprs.push(format!("count({col})"));
        if kind == "json" || kind == "other" {
            exprs.extend(["NULL", "NULL", "NULL", "NULL", "NULL"].map(String::from));
            continue;
        }
        exprs.push(format!("approx_distinct({col})"));
        match kind {
            "number" => exprs.extend([
                format!("CAST(min({col}) AS double)"),
                format!("CAST(max({col}) AS double)"),
                format!("avg(CAST({col} AS double))"),
                "NULL".into(),
            ]),
            "date" | "datetime" | "time" => {
                exprs.extend([format!("CAST(min({col}) AS varchar)"), format!("CAST(max({col}) AS varchar)"), "NULL".into(), "NULL".into()])
            }
            "text" => exprs.extend(["NULL".into(), "NULL".into(), "NULL".into(), format!("avg(length(CAST({col} AS varchar)))")]),
            _ => exprs.extend(["NULL", "NULL", "NULL", "NULL"].map(String::from)),
        }
    }
    let from = format!("{}.{}.{}", q(&ds.catalog), q(&txt(t, "schema_name")), q(&txt(t, "name")));
    let sql = format!("SELECT {} FROM (SELECT * FROM {from} LIMIT {SAMPLE_ROWS})", exprs.join(", "));
    let res = run(st, &sql, stop).await.map_err(|e| trino_fail(st, &e))?;
    let Some(row) = res.data.first() else { return Ok(false) };
    let num_or_zero = |v: Option<&Value>| match v {
        None | Some(Value::Null) => 0.0,
        Some(x) => js_num(x),
    };
    let sample = num_or_zero(row.first());
    let mut updates: Vec<Value> = vec![];
    for (i, c) in columns.iter().enumerate() {
        let base = 1 + i * 6;
        let non_null = num_or_zero(row.get(base));
        let distinct = num_or_zero(row.get(base + 1));
        let opt_num = |v: Option<&Value>| match v {
            None | Some(Value::Null) => Value::Null,
            Some(x) => num_json(js_num(x)),
        };
        let fp = json!({
            "sample": num_json(sample),
            "nulls": num_json(sample - non_null),
            "distinct": num_json(distinct),
            "min": raw(row.get(base + 2)),
            "max": raw(row.get(base + 3)),
            "avg": opt_num(row.get(base + 4)),
            "avg_length": opt_num(row.get(base + 5)),
        });
        let name = txt(c, "name");
        let data_type = txt(c, "data_type");
        let guessing = text(c, "semantic_source") == Some("guess");
        let semantic: Value = if guessing {
            let pk = c.get("is_pk").and_then(Value::as_bool).unwrap_or(false);
            let fk = c.get("fk").and_then(Value::as_bool).unwrap_or(false);
            guess_semantic(&name, &data_type, pk, fk, Fp::of(&fp)).map(Value::from).unwrap_or(Value::Null)
        } else {
            val(c, "semantic_type")
        };
        let format = val(c, "format");
        // `Object.keys(c.format ?? {}).length === 0`.
        let empty_format = match &format {
            Value::Object(o) => o.is_empty(),
            Value::Array(a) => a.is_empty(),
            Value::String(s) => s.is_empty(),
            _ => true,
        };
        let format = if guessing && empty_format { default_format(semantic.as_str(), &name) } else { format };
        updates.push(json!({
            "id": txt(c, "id"),
            "fingerprint": fp,
            "semantic_type": semantic,
            "format": format,
            "has_values": keeps_values(kind_of_trino_type(&data_type), semantic.as_str(), Fp::of(&fp)),
        }));
    }
    let mut c = st.db().await.map_err(db_fail)?;
    let tx = c.transaction().await.map_err(|e| e.to_string())?;
    db::exec(
        &tx,
        "UPDATE db_column c SET fingerprint = x.fingerprint, semantic_type = x.semantic_type, format = x.format, has_values = x.has_values
       FROM jsonb_to_recordset($1::jsonb) AS x(id uuid, fingerprint jsonb, semantic_type text, format jsonb, has_values boolean)
       WHERE c.id = x.id",
        &params![Value::Array(updates)],
    )
    .await
    .map_err(db_fail)?;
    // A display column for the table, if none was chosen.
    db::exec(
        &tx,
        "UPDATE db_table SET display_column = (
         SELECT name FROM db_column WHERE table_id = $1 AND status = 'active' AND semantic_type IN ('entity_name', 'title')
         ORDER BY CASE semantic_type WHEN 'entity_name' THEN 0 ELSE 1 END, position LIMIT 1)
       WHERE id = $1 AND display_column IS NULL",
        &params![table_id],
    )
    .await
    .map_err(db_fail)?;
    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(true)
}

// ── Passe 3 : valeurs ────────────────────────────────────────────────────────

/// The exact distinct values, by a scan of the whole table. Several tables are read at once, the
/// columns of one table one after the other; after one of its columns ran past the delay, its
/// other columns wait for the next sync.
async fn values_pass(st: &Shared, ds: &Ds, progress: &Steps, stop: &CancellationToken, skipped: &Skipped) -> Result<u64, Fail> {
    let columns = util::many(
        st,
        "SELECT c.id, c.name, t.schema_name, t.name AS table_name, t.id AS table_id FROM db_column c JOIN db_table t ON t.id = c.table_id
     WHERE t.datasource_id = $1 AND t.status = 'active' AND c.status = 'active' AND c.has_values ORDER BY t.name, c.position",
        &params![ds.id],
    )
    .await
    .map_err(db_fail)?;
    let mut by_table: indexmap::IndexMap<String, Vec<Row>> = indexmap::IndexMap::new();
    for c in &columns {
        by_table.entry(txt(c, "table_id")).or_default().push(c.clone());
    }
    let groups: Vec<Vec<Row>> = by_table.into_values().collect();
    let total = columns.len() as u64;
    let done = AtomicU64::new(0);
    let read = AtomicU64::new(0);
    each_limit(&groups, st.cfg.sync_concurrency, stop, |table_columns| {
        let (done, read) = (&done, &read);
        async move {
            let mut slow = false;
            for c in &table_columns {
                let (id, name, schema, table) = (txt(c, "id"), txt(c, "name"), txt(c, "schema_name"), txt(c, "table_name"));
                if slow {
                    skipped.add(format!("{schema}.{table}.{name}"));
                    done.fetch_add(1, Ordering::SeqCst);
                    continue;
                }
                progress.step(&format!("Valeurs de {table}.{name}"), done.load(Ordering::SeqCst), total).await?;
                done.fetch_add(1, Ordering::SeqCst);
                let col = q(&name);
                let sql = format!(
                    "SELECT CAST({col} AS varchar), count(*) FROM {}.{}.{}
             WHERE {col} IS NOT NULL GROUP BY 1 ORDER BY 2 DESC LIMIT {}",
                    q(&ds.catalog),
                    q(&schema),
                    q(&table),
                    MAX_VALUES + 1
                );
                let rows = match run(st, &sql, stop).await {
                    Ok(r) => r.data,
                    Err(e) => {
                        if stop.is_cancelled() {
                            return Err(trino_fail(st, &e));
                        }
                        // Its known values stay as they were.
                        skipped.add(format!("{schema}.{table}.{name}"));
                        slow = matches!(e, TrinoError::Timeout(_));
                        continue;
                    }
                };
                read.fetch_add(1, Ordering::SeqCst);
                if rows.len() > MAX_VALUES {
                    util::exec(st, "UPDATE db_column SET has_values = false WHERE id = $1", &params![id]).await.map_err(db_fail)?;
                    continue;
                }
                let values: Vec<String> = rows.iter().map(|r| js_string(&r[0])).collect();
                let positions: Vec<usize> = (0..values.len()).collect();
                let counts: Vec<Value> = rows.iter().map(|r| num_json(js_num(r.get(1).unwrap_or(&Value::Null)))).collect();
                let mut cl = st.db().await.map_err(db_fail)?;
                let tx = cl.transaction().await.map_err(|e| e.to_string())?;
                if !values.is_empty() {
                    db::exec(
                        &tx,
                        "INSERT INTO column_value (column_id, value, position, count)
             SELECT $1::uuid, x.v, x.p, x.n FROM unnest($2::text[], $3::int[], $4::bigint[]) AS x(v, p, n)
             ON CONFLICT (column_id, value) DO UPDATE SET count = EXCLUDED.count",
                        &params![id, values, positions, counts],
                    )
                    .await
                    .map_err(db_fail)?;
                }
                // Values gone from the data leave, unless someone described them — except a value whose
                // characters were lost to a wrong encoding (U+FFFD): it can never match the data again.
                db::exec(
                    &tx,
                    "DELETE FROM column_value WHERE column_id = $1 AND NOT (value = ANY($2))
             AND ((label IS NULL AND color IS NULL AND icon IS NULL AND image_url IS NULL) OR strpos(value, chr(65533)) > 0)",
                    &params![id, values],
                )
                .await
                .map_err(db_fail)?;
                tx.commit().await.map_err(|e| e.to_string())?;
            }
            Ok(())
        }
    })
    .await?;
    Ok(read.load(Ordering::SeqCst))
}

// ── Lectures en direct, sous l'identité du lecteur ────────────────────────────

/// A filter of another column: the values chosen for it.
#[derive(Debug, Clone)]
pub struct ColumnFilter {
    pub column: String,
    pub values: Vec<String>,
}

/// The filters of a request body (`{ column, values }[]`).
pub fn filters_of(v: Option<&Value>) -> Vec<ColumnFilter> {
    v.and_then(Value::as_array)
        .map(|a| a.iter().map(|f| ColumnFilter { column: util::js_str(f.get("column")), values: util::strings(f.get("values")) }).collect())
        .unwrap_or_default()
}

/// Distinct values of a column straight from Trino, under the reader's rights (filter lists).
pub async fn live_values(st: &Shared, user: &str, column_id: &str, search: &str, limit: usize) -> Result<Vec<String>, AppError> {
    let Some(c) = util::one(
        st,
        "SELECT c.name, t.schema_name, t.name AS table_name, d.catalog FROM db_column c JOIN db_table t ON t.id = c.table_id
     JOIN datasource d ON d.id = t.datasource_id WHERE c.id = $1",
        &params![column_id],
    )
    .await?
    else {
        return Ok(vec![]);
    };
    let col = q(&txt(&c, "name"));
    let filter = if search.is_empty() {
        format!("WHERE {col} IS NOT NULL")
    } else {
        format!("WHERE strpos(lower(CAST({col} AS varchar)), lower({})) > 0", quote_string(search))
    };
    let sql = format!(
        "SELECT DISTINCT CAST({col} AS varchar) FROM {}.{}.{} {filter} ORDER BY 1 LIMIT {}",
        q(&txt(&c, "catalog")),
        q(&txt(&c, "schema_name")),
        q(&txt(&c, "table_name")),
        limit.min(500)
    );
    let res = run_as(st, &sql, user, 30_000).await.map_err(|e| util::trino_internal(&e, 30_000))?;
    Ok(res.data.iter().map(|r| js_string(&r[0])).collect())
}

struct Target {
    name: String,
    table_id: String,
    schema_name: String,
    table_name: String,
    catalog: String,
}

/// The target column and the `IN` conditions of the other filters on its table.
async fn scope_of(st: &Shared, column_id: &str, filters: &[ColumnFilter]) -> Result<Option<(Target, Vec<String>)>, AppError> {
    let mut ids = vec![column_id.to_string()];
    ids.extend(filters.iter().map(|f| f.column.clone()));
    let cols = util::many(
        st,
        "SELECT c.id, c.name, c.table_id, t.schema_name, t.name AS table_name, d.catalog FROM db_column c JOIN db_table t ON t.id = c.table_id
     JOIN datasource d ON d.id = t.datasource_id WHERE c.id = ANY($1)",
        &params![ids],
    )
    .await?;
    let Some(t) = cols.iter().find(|c| text(c, "id") == Some(column_id)) else { return Ok(None) };
    let target = Target {
        name: txt(t, "name"),
        table_id: txt(t, "table_id"),
        schema_name: txt(t, "schema_name"),
        table_name: txt(t, "table_name"),
        catalog: txt(t, "catalog"),
    };
    let mut scope = vec![];
    for f in filters {
        let Some(other) = cols.iter().find(|c| text(c, "id") == Some(f.column.as_str())) else { continue };
        // Only the filters on the same table narrow the list; the others say nothing about it.
        if txt(other, "table_id") != target.table_id || f.column == column_id || f.values.is_empty() {
            continue;
        }
        let list = f.values.iter().map(|v| quote_string(v)).collect::<Vec<_>>().join(", ");
        scope.push(format!("CAST({} AS varchar) IN ({list})", q(&txt(other, "name"))));
    }
    Ok(Some((target, scope)))
}

/// Values of a column restricted by the values chosen for other columns of the same table — a
/// dashboard's « ville » filter narrowed by its « pays ». Read live, under the reader's rights.
pub async fn linked_values(st: &Shared, user: &str, column_id: &str, filters: &[ColumnFilter], search: &str, limit: usize) -> Result<Vec<String>, AppError> {
    let Some((target, scope)) = scope_of(st, column_id, filters).await? else { return Ok(vec![]) };
    let col = q(&target.name);
    let mut cond = vec![format!("{col} IS NOT NULL")];
    cond.extend(scope);
    if !search.is_empty() {
        cond.push(format!("strpos(lower(CAST({col} AS varchar)), lower({})) > 0", quote_string(search)));
    }
    let sql = format!(
        "SELECT DISTINCT CAST({col} AS varchar) FROM {}.{}.{} WHERE {} ORDER BY 1 LIMIT {}",
        q(&target.catalog),
        q(&target.schema_name),
        q(&target.table_name),
        cond.join(" AND "),
        limit.min(1000)
    );
    let res = run_as(st, &sql, user, 30_000).await.map_err(|e| util::trino_internal(&e, 30_000))?;
    Ok(res.data.iter().map(|r| js_string(&r[0])).collect())
}

/// Every value of a column with two counts, read live under the reader's rights: its rows, and
/// its rows within the other filters' choices (`scoped`).
pub async fn scoped_values(st: &Shared, user: &str, column_id: &str, filters: &[ColumnFilter], search: &str, limit: usize) -> Result<Vec<Value>, AppError> {
    let Some((target, scope)) = scope_of(st, column_id, filters).await? else { return Ok(vec![]) };
    let col = q(&target.name);
    let mut cond = vec![format!("{col} IS NOT NULL")];
    if !search.is_empty() {
        cond.push(format!("strpos(lower(CAST({col} AS varchar)), lower({})) > 0", quote_string(search)));
    }
    let scoped = if scope.is_empty() { "count(*)".to_string() } else { format!("count_if({})", scope.join(" AND ")) };
    let sql = format!(
        "SELECT CAST({col} AS varchar), count(*), {scoped} FROM {}.{}.{}
     WHERE {} GROUP BY 1 ORDER BY 3 DESC, 2 DESC, 1 LIMIT {}",
        q(&target.catalog),
        q(&target.schema_name),
        q(&target.table_name),
        cond.join(" AND "),
        limit.clamp(1, 1000)
    );
    let res = run_as(st, &sql, user, 30_000).await.map_err(|e| util::trino_internal(&e, 30_000))?;
    let n = |v: Option<&Value>| {
        let x = js_num(v.unwrap_or(&Value::Null));
        if x.is_nan() {
            json!(0)
        } else {
            num_json(x)
        }
    };
    Ok(res.data.iter().map(|r| json!({ "value": js_string(&r[0]), "count": n(r.get(1)), "scoped": n(r.get(2)) })).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drivers::NativeForeignKey;

    fn col(id: &str, schema: &str, table: &str, name: &str) -> Row {
        json!({ "id": id, "schema_name": schema, "table_name": table, "name": name, "is_pk": false }).as_object().unwrap().clone()
    }

    #[test]
    fn guesses_links_from_names() {
        let cols = vec![
            col("1", "public", "orders", "id"),
            col("2", "public", "orders", "customer_id"),
            col("3", "public", "customers", "id"),
            col("4", "public", "orders", "category_id"),
            col("5", "public", "categories", "id"),
            col("6", "public", "orders", "order_id"),
        ];
        let links = relations(&cols, &NativeIntrospection::default());
        assert_eq!(links, vec![("2".to_string(), "3".to_string()), ("4".into(), "5".into())]);
    }

    #[test]
    fn declared_keys_win_over_names() {
        let cols = vec![col("1", "s", "a", "b_id"), col("2", "s", "b", "id"), col("3", "s", "c", "x")];
        let native = NativeIntrospection {
            foreign_keys: vec![NativeForeignKey {
                schema: "S".into(),
                table: "A".into(),
                column: "B_ID".into(),
                ref_schema: "s".into(),
                ref_table: "c".into(),
                ref_column: "x".into(),
            }],
            ..Default::default()
        };
        assert_eq!(relations(&cols, &native), vec![("1".to_string(), "3".to_string())]);
    }

    #[test]
    fn rounds_as_javascript() {
        assert_eq!((js_round(2.5), js_round(-2.5), js_round(1.4)), (3.0, -2.0, 1.0));
    }
}
