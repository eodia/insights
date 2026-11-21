//! Les vues Trino d'une source : listées, enregistrées depuis l'éditeur SQL, retirées — avec ce
//! qui les lit (`packages/core/src/sources/views.ts`).
//!
//! Trino reste en lecture seule pour les personnes. Une vue est d'abord vérifiée sous le nom de
//! la personne — son SELECT analysé avec ses droits —, puis créée par le service, toujours
//! `SECURITY INVOKER` : qui la lit lit les tables dessous avec ses propres droits.

use crate::datasources::{assert_own_source, request_sync};
use crate::util::{self, js_str, locale_compare, run_as, run_service, strings, text, truthy, txt};
use chrono::{DateTime, Local, NaiveDateTime, SecondsFormat, TimeZone, Utc};
use eodia_base::audit::{audit, Audited};
use eodia_base::decide::is_admin;
use eodia_base::error::{internal, invalid, not_found};
use eodia_base::jobs::{enqueue, Enqueue, Progress};
use eodia_base::trino::{quote_ident as quote, quote_string as literal, TrinoError};
use eodia_base::{params, Actor, AppError, Shared};
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;
use tokio_util::sync::CancellationToken;

struct SourceRow {
    catalog: String,
    options: Map<String, Value>,
}

async fn source_of(st: &Shared, actor: &Actor, id: &str) -> Result<SourceRow, AppError> {
    assert_own_source(st, actor, id).await?;
    let Some(row) = util::one(st, "SELECT id, catalog, options FROM datasource WHERE id = $1", &params![id]).await? else {
        return Err(not_found(Some("Source introuvable.")));
    };
    let options = util::obj(row.get("options"));
    if truthy(options.get("internal")) {
        return Err(invalid("Un catalogue technique ne garde pas de vues : seule la source qui le cite en a.", None));
    }
    Ok(SourceRow { catalog: txt(&row, "catalog"), options })
}

/// A schema the source shows: a view elsewhere would be made where no one sees it.
fn assert_shown_schema(row: &SourceRow, schema: &str) -> Result<(), AppError> {
    let chosen = strings(row.options.get("schemas"));
    if schema.to_lowercase() == "information_schema" {
        return Err(invalid("Ce schéma est celui de Trino : choisissez-en un de la source.", None));
    }
    if !chosen.is_empty() && !chosen.iter().any(|s| s.to_lowercase() == schema.to_lowercase()) {
        return Err(invalid(format!("Le schéma « {schema} » n’est pas exposé par cette source."), None));
    }
    Ok(())
}

fn view_key(schema: &str, name: &str) -> String {
    format!("{schema}.{name}").to_lowercase()
}

/// A Trino timestamp as text (`2026-11-03 19:47:22.347 UTC`) in ISO form; `None` when none.
fn instant(value: Option<&Value>) -> Option<String> {
    let v = value?;
    if v.is_null() || v.as_str() == Some("") {
        return None;
    }
    static ZONE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r" (UTC|Z)$").unwrap());
    let text = js_str(Some(v));
    let text = util::js_trim(&text).replacen(' ', "T", 1);
    let text = ZONE.replace(&text, "Z").to_string();
    let at: DateTime<Utc> = match DateTime::parse_from_rfc3339(&text) {
        Ok(t) => t.with_timezone(&Utc),
        Err(_) => {
            let naive = NaiveDateTime::parse_from_str(&text, "%Y-%m-%dT%H:%M:%S%.f").ok()?;
            Local.from_local_datetime(&naive).earliest()?.with_timezone(&Utc)
        }
    };
    Some(at.to_rfc3339_opts(SecondsFormat::Millis, true))
}

#[derive(Clone)]
struct Materialized {
    schema: String,
    name: String,
    definition: String,
    freshness: Value,
    fresh_at: Option<String>,
}

/// The materialized views of a catalog, as Trino's metadata lists them — none for most connectors.
async fn materialized_of(st: &Shared, catalog: &str) -> Vec<Materialized> {
    let sql = format!(
        "SELECT schema_name, name, definition, freshness, CAST(last_fresh_time AS varchar) FROM system.metadata.materialized_views WHERE catalog_name = {}",
        literal(catalog)
    );
    let Ok(res) = run_service(st, &sql, 60_000).await else { return vec![] };
    let views: Vec<Materialized> = res
        .data
        .iter()
        .map(|r| Materialized {
            schema: util::js_string(&r[0]),
            name: util::js_string(&r[1]),
            definition: js_str(r.get(2)),
            freshness: match r.get(3) {
                None | Some(Value::Null) => Value::Null,
                Some(x) => Value::String(js_str(Some(x))),
            },
            fresh_at: instant(r.get(4)),
        })
        .collect();
    // Iceberg leaves `last_fresh_time` empty: the last snapshot of the view's storage says when.
    futures_util::future::join_all(views.into_iter().map(|v| async move {
        if v.fresh_at.is_some() {
            return v;
        }
        let sql = format!(
            "SELECT CAST(max(committed_at) AS varchar) FROM {}.{}.{}",
            quote(catalog),
            quote(&v.schema),
            quote(&format!("{}$snapshots", v.name))
        );
        let last = match run_service(st, &sql, 30_000).await {
            Ok(r) => instant(r.data.first().and_then(|row| row.first())),
            Err(_) => None,
        };
        Materialized { fresh_at: last, ..v }
    }))
    .await
}

fn trino_err(e: TrinoError, timeout: u64) -> AppError {
    util::trino_internal(&e, timeout)
}

/// The views of the source's catalog, in the schemas it shows — the materialized ones too.
pub async fn list_views(st: &Shared, actor: &Actor, id: &str) -> Result<Vec<Value>, AppError> {
    let row = source_of(st, actor, id).await?;
    let sql = format!("SELECT table_schema, table_name, view_definition FROM {}.information_schema.views ORDER BY 1, 2", quote(&row.catalog));
    let (res, materialized) = tokio::join!(run_service(st, &sql, 60_000), materialized_of(st, &row.catalog));
    let res = res.map_err(|e| trino_err(e, 60_000))?;
    let chosen = strings(row.options.get("schemas"));
    let chosen: Option<HashSet<String>> = if chosen.is_empty() { None } else { Some(chosen.iter().map(|s| s.to_lowercase()).collect()) };
    let tables = util::many(st, "SELECT id, schema_name, name FROM db_table WHERE datasource_id = $1 AND status = 'active'", &params![id]).await?;
    let mut table_of: HashMap<String, String> = HashMap::new();
    for t in &tables {
        table_of.insert(view_key(&txt(t, "schema_name"), &txt(t, "name")), txt(t, "id"));
    }
    let refresh = util::obj(row.options.get("view_refresh"));
    let mvs: HashSet<String> = materialized.iter().map(|m| view_key(&m.schema, &m.name)).collect();
    let mut out: Vec<(String, String, Map<String, Value>)> = vec![];
    for r in &res.data {
        let (schema, name) = (util::js_string(&r[0]), util::js_string(&r[1]));
        // Trino may list a materialized view among the views too: it shows once, as what it is.
        if mvs.contains(&view_key(&schema, &name)) {
            continue;
        }
        let mut v = Map::new();
        v.insert("schema".into(), json!(schema));
        v.insert("name".into(), json!(name));
        v.insert("definition".into(), json!(js_str(r.get(2))));
        v.insert("materialized".into(), json!(false));
        v.insert("fresh_at".into(), Value::Null);
        v.insert("freshness".into(), Value::Null);
        v.insert("refresh_hours".into(), Value::Null);
        out.push((schema, name, v));
    }
    for m in &materialized {
        let mut v = Map::new();
        v.insert("schema".into(), json!(m.schema));
        v.insert("name".into(), json!(m.name));
        v.insert("definition".into(), json!(m.definition));
        v.insert("freshness".into(), m.freshness.clone());
        v.insert("fresh_at".into(), json!(m.fresh_at));
        v.insert("materialized".into(), json!(true));
        v.insert("refresh_hours".into(), refresh.get(&view_key(&m.schema, &m.name)).cloned().unwrap_or(Value::Null));
        out.push((m.schema.clone(), m.name.clone(), v));
    }
    let mut kept: Vec<(String, String, Map<String, Value>)> = out
        .into_iter()
        .filter(|(schema, _, _)| schema.to_lowercase() != "information_schema" && chosen.as_ref().is_none_or(|c| c.contains(&schema.to_lowercase())))
        .map(|(schema, name, mut v)| {
            v.insert("table".into(), table_of.get(&view_key(&schema, &name)).map(|t| json!(t)).unwrap_or(Value::Null));
            (schema, name, v)
        })
        .collect();
    kept.sort_by(|a, b| locale_compare(&a.0, &b.0).then_with(|| locale_compare(&a.1, &b.1)));
    Ok(kept.into_iter().map(|(_, _, v)| Value::Object(v)).collect())
}

/// Keeps when a materialized view refreshes by itself — or forgets it, refreshed by hand.
async fn set_refresh(st: &Shared, id: &str, schema: &str, name: &str, hours: Option<&Value>) -> Result<(), AppError> {
    let row = util::one(st, "SELECT options FROM datasource WHERE id = $1", &params![id]).await?;
    let mut next = row.map(|r| util::obj(util::obj(r.get("options")).get("view_refresh"))).unwrap_or_default();
    match hours.filter(|h| truthy(Some(h))) {
        Some(h) => {
            next.insert(view_key(schema, name), h.clone());
        }
        None => {
            next.shift_remove(&view_key(schema, name));
        }
    }
    util::exec(
        st,
        "UPDATE datasource SET options = jsonb_set(COALESCE(options, '{}'::jsonb), '{view_refresh}', $2::jsonb), updated_at = now() WHERE id = $1",
        &params![id, Value::Object(next)],
    )
    .await?;
    Ok(())
}

/// A statement that only reads: a query, nothing that writes or runs a procedure.
fn assert_query(sql: &str) -> Result<String, AppError> {
    static TRAILING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r";\s*$").unwrap());
    static COMMENTS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)--[^\n]*|/\*.*?\*/").unwrap());
    static QUERY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(select|with|values|table|\()").unwrap());
    let body = TRAILING.replace(util::js_trim(sql), "").to_string();
    let bare = COMMENTS.replace_all(&body, " ").to_string();
    if !QUERY.is_match(util::js_trim(&bare)) {
        return Err(invalid("Une vue enregistre une requête : un SELECT (ou WITH …).", None));
    }
    if body.contains("{{") || body.contains("[[") {
        return Err(invalid(
            "Une vue ne garde pas de variables {{…}} : remplacez-les par des valeurs, ou filtrez sur la vue ensuite.",
            None,
        ));
    }
    if body.contains(';') {
        return Err(invalid("Une seule requête par vue.", None));
    }
    Ok(body)
}

async fn is_materialized(st: &Shared, catalog: &str, schema: &str, name: &str) -> bool {
    materialized_of(st, catalog).await.iter().any(|m| view_key(&m.schema, &m.name) == view_key(schema, name))
}

/// Saves a view: its SELECT analysed under the person's identity, then created by the service,
/// `SECURITY INVOKER`. The source is synchronised again.
pub async fn save_view(st: &Shared, actor: &Actor, id: &str, input: &Value) -> Result<Value, AppError> {
    let row = source_of(st, actor, id).await?;
    let schema = js_str(input.get("schema"));
    let name = js_str(input.get("name"));
    let materialized = truthy(input.get("materialized"));
    let replace = truthy(input.get("replace"));
    assert_shown_schema(&row, &schema)?;
    let body = assert_query(&js_str(input.get("sql")))?;
    // A materialized view keeps a result computed once, by the service: only who sees every row
    // may make one.
    if materialized && !is_admin(&*st.snapshot().await?, &actor.principal()) {
        return Err(AppError::new(
            "FORBIDDEN",
            "Une vue matérialisée garde un résultat déjà calculé, que ses lecteurs voient quels que soient leurs droits : seul un administrateur de l’espace en crée.",
        ));
    }
    // Under the person's own name: every table and column read is checked by Trino's decision point.
    run_as(st, &format!("EXPLAIN (TYPE VALIDATE) {body}"), &actor.principal(), 60_000).await.map_err(|e| trino_err(e, 60_000))?;
    let target = format!("{}.{}.{}", quote(&row.catalog), quote(&schema), quote(&name));
    let there = run_service(
        st,
        &format!(
            "SELECT 1 FROM {}.information_schema.tables WHERE table_schema = {} AND table_name = {}",
            quote(&row.catalog),
            literal(&schema),
            literal(&name.to_lowercase())
        ),
        60_000,
    )
    .await
    .map_err(|e| trino_err(e, 60_000))?;
    if !there.data.is_empty() && !replace {
        return Err(AppError::new("CONFLICT", format!("« {schema}.{name} » existe déjà : remplacez-la, ou choisissez un autre nom.")));
    }
    // A view become materialized, or the reverse, is removed first: Trino replaces only its own kind.
    if !there.data.is_empty() {
        let was = is_materialized(st, &row.catalog, &schema, &name).await;
        if was != materialized {
            let drop = format!("DROP {}VIEW {target}", if was { "MATERIALIZED " } else { "" });
            run_service(st, &drop, 120_000).await.map_err(|e| trino_err(e, 120_000))?;
        }
    }
    let create = if materialized {
        format!("CREATE OR REPLACE MATERIALIZED VIEW {target} AS\n{body}")
    } else {
        format!("CREATE OR REPLACE VIEW {target} SECURITY INVOKER AS\n{body}")
    };
    if let Err(e) = run_service(st, &create, 120_000).await {
        static UNSUPPORTED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)not supported|does not support").unwrap());
        let message = util::trino_message(&e, 120_000);
        if UNSUPPORTED.is_match(&message) {
            return Err(invalid(
                if materialized {
                    "Ce catalogue ne sait pas garder de vues matérialisées : il faut un catalogue Iceberg sur un métastore Hive, Glue ou Nessie (ni REST, ni JDBC)."
                } else {
                    "Ce connecteur ne sait pas garder de vues (une base PostgreSQL ou MySQL branchée, par exemple) : choisissez une source Iceberg, Hive ou Delta."
                },
                None,
            ));
        }
        return Err(internal(message));
    }
    let hours = if materialized { input.get("refresh_hours") } else { None };
    set_refresh(st, id, &schema, &name, hours).await?;
    audit(
        st,
        Some(&Audited::from(actor)),
        if replace { "view.replace" } else { "view.create" },
        Some(("datasource", Some(id))),
        json!({ "view": format!("{schema}.{name}"), "materialized": materialized }),
    )
    .await;
    // Its result is computed now, in the background: a heavy query is why it is materialized.
    if materialized {
        enqueue(
            st,
            "refresh_view",
            &json!({ "datasource": id, "schema": schema, "name": name }),
            Enqueue { dedupe: Some(format!("refresh_view:{id}:{}", view_key(&schema, &name))), created_by: Some(actor.user_id.clone()), run_after: None },
        )
        .await?;
    }
    Ok(json!({ "job": request_sync(st, id, Some(&actor.user_id), None).await? }))
}

/// Computes a materialized view's result again — now, in the background.
pub async fn refresh_view(st: &Shared, actor: &Actor, id: &str, schema: &str, name: &str) -> Result<Value, AppError> {
    let row = source_of(st, actor, id).await?;
    if !is_materialized(st, &row.catalog, schema, name).await {
        return Err(not_found(Some("Vue matérialisée introuvable.")));
    }
    audit(st, Some(&Audited::from(actor)), "view.refresh", Some(("datasource", Some(id))), json!({ "view": format!("{schema}.{name}") })).await;
    let job = enqueue(
        st,
        "refresh_view",
        &json!({ "datasource": id, "schema": schema, "name": name }),
        Enqueue { dedupe: Some(format!("refresh_view:{id}:{}", view_key(schema, name))), created_by: Some(actor.user_id.clone()), run_after: None },
    )
    .await?;
    Ok(json!({ "job": job }))
}

/// Every so many hours, or by hand: when a materialized view computes its result again.
pub async fn set_view_refresh(st: &Shared, actor: &Actor, id: &str, schema: &str, name: &str, hours: &Value) -> Result<(), AppError> {
    let row = source_of(st, actor, id).await?;
    if !is_materialized(st, &row.catalog, schema, name).await {
        return Err(not_found(Some("Vue matérialisée introuvable.")));
    }
    set_refresh(st, id, schema, name, Some(hours)).await?;
    audit(
        st,
        Some(&Audited::from(actor)),
        "view.refresh_schedule",
        Some(("datasource", Some(id))),
        json!({ "view": format!("{schema}.{name}"), "hours": hours }),
    )
    .await;
    Ok(())
}

/// The job `refresh_view`: `REFRESH MATERIALIZED VIEW`, by the service — up to an hour.
pub async fn refresh_view_job(st: Shared, payload: Value, _progress: Progress, _stop: CancellationToken) -> Result<Value, String> {
    let id = js_str(payload.get("datasource"));
    let row = util::one(&st, "SELECT catalog FROM datasource WHERE id = $1", &params![id]).await.map_err(|e| e.message)?;
    let Some(row) = row else { return Err("Source introuvable.".into()) };
    let (schema, name) = (js_str(payload.get("schema")), js_str(payload.get("name")));
    let view = format!("{}.{}.{}", quote(&txt(&row, "catalog")), quote(&schema), quote(&name));
    run_service(&st, &format!("REFRESH MATERIALIZED VIEW {view}"), 3_600_000).await.map_err(|e| util::trino_message(&e, 3_600_000))?;
    Ok(json!({ "refreshed": format!("{schema}.{name}") }))
}

/// What the worker checks now and then: the materialized views whose time to refresh has come.
pub async fn refresh_due_views(st: &Shared) -> Result<(), AppError> {
    let sources = util::many(
        st,
        "SELECT id, catalog, options->'view_refresh' AS view_refresh FROM datasource WHERE options->'view_refresh' IS NOT NULL AND options->'view_refresh' <> '{}'::jsonb",
        &[],
    )
    .await?;
    for s in &sources {
        let id = txt(s, "id");
        let plan = util::obj(s.get("view_refresh"));
        for v in materialized_of(st, &txt(s, "catalog")).await {
            let key = view_key(&v.schema, &v.name);
            let Some(hours) = plan.get(&key).filter(|h| truthy(Some(h))) else { continue };
            let hours = util::js_num(hours);
            let age = match v.fresh_at.as_deref().and_then(|t| DateTime::parse_from_rfc3339(t).ok()) {
                Some(t) => (Utc::now() - t.with_timezone(&Utc)).num_milliseconds() as f64,
                None => f64::INFINITY,
            };
            if age < hours * 3_600_000.0 {
                continue;
            }
            enqueue(
                st,
                "refresh_view",
                &json!({ "datasource": id, "schema": v.schema, "name": v.name }),
                Enqueue { dedupe: Some(format!("refresh_view:{id}:{key}")), ..Default::default() },
            )
            .await?;
        }
    }
    Ok(())
}

/// `catalogue.schéma.vue`, quoted or not, as SQL may cite it (a PostgreSQL regex).
fn cited(catalog: &str, schema: &str, name: &str) -> String {
    static SPECIAL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[.*+?^${}()|\[\]\\]").unwrap());
    let part = |p: &str| format!("\"?{}\"?", SPECIAL.replace_all(p, r"\$0"));
    [catalog, schema, name].iter().map(|p| part(p)).collect::<Vec<_>>().join(r"\s*\.\s*")
}

/// What reads a view: the questions built on its table, the SQL that cites it, the dashboards
/// showing either — those of the person's space by name, the others counted.
pub async fn view_impact(st: &Shared, actor: &Actor, id: &str, schema: &str, name: &str) -> Result<Value, AppError> {
    let row = source_of(st, actor, id).await?;
    let table = util::one(
        st,
        "SELECT id FROM db_table WHERE datasource_id = $1 AND lower(schema_name) = lower($2) AND lower(name) = lower($3)",
        &params![id, schema, name],
    )
    .await?;
    let table_id: Option<String> = table.map(|t| txt(&t, "id"));
    let pattern = cited(&row.catalog, schema, name);
    let questions = util::many(
        st,
        "SELECT id, name, type, workspace_id FROM question
      WHERE NOT archived AND (($1::text IS NOT NULL AND query::text LIKE '%' || $1 || '%') OR (kind <> 'builder' AND query->>'sql' ~* $2))
      ORDER BY name",
        &params![table_id, pattern],
    )
    .await?;
    let ids: Vec<String> = questions.iter().map(|q| txt(q, "id")).collect();
    let dashboards = util::many(
        st,
        "SELECT id, name, workspace_id FROM dashboard
      WHERE NOT archived AND (
        EXISTS (SELECT 1 FROM jsonb_array_elements(cards) c WHERE c->>'question' = ANY($1::text[]))
        OR ($2::text IS NOT NULL AND cards::text LIKE '%' || $2 || '%')
        OR cards::text ~* $3
      )
      ORDER BY name",
        &params![ids, table_id, pattern],
    )
    .await?;
    let mine = |r: &&eodia_base::db::Row| text(r, "workspace_id") == Some(actor.workspace_id.as_str());
    let my_questions: Vec<Value> =
        questions.iter().filter(mine).map(|q| json!({ "id": txt(q, "id"), "name": txt(q, "name"), "type": util::val(q, "type") })).collect();
    let my_dashboards: Vec<Value> = dashboards.iter().filter(mine).map(|d| json!({ "id": txt(d, "id"), "name": txt(d, "name") })).collect();
    let elsewhere = questions.len() + dashboards.len() - my_questions.len() - my_dashboards.len();
    Ok(json!({ "questions": my_questions, "dashboards": my_dashboards, "elsewhere": elsewhere }))
}

/// Removes a view from the catalog; its table leaves insights at the sync that follows.
pub async fn drop_view(st: &Shared, actor: &Actor, id: &str, schema: &str, name: &str) -> Result<Value, AppError> {
    let row = source_of(st, actor, id).await?;
    assert_shown_schema(&row, schema)?;
    let materialized = is_materialized(st, &row.catalog, schema, name).await;
    if !materialized {
        let sql = format!(
            "SELECT 1 FROM {}.information_schema.views WHERE table_schema = {} AND table_name = {}",
            quote(&row.catalog),
            literal(schema),
            literal(name)
        );
        let views = run_service(st, &sql, 60_000).await.map_err(|e| trino_err(e, 60_000))?;
        if views.data.is_empty() {
            return Err(not_found(Some("Vue introuvable.")));
        }
    }
    let drop = format!("DROP {}VIEW {}.{}.{}", if materialized { "MATERIALIZED " } else { "" }, quote(&row.catalog), quote(schema), quote(name));
    run_service(st, &drop, 120_000).await.map_err(|e| trino_err(e, 120_000))?;
    set_refresh(st, id, schema, name, None).await?;
    audit(st, Some(&Audited::from(actor)), "view.drop", Some(("datasource", Some(id))), json!({ "view": format!("{schema}.{name}") })).await;
    Ok(json!({ "job": request_sync(st, id, Some(&actor.user_id), None).await? }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_trino_instants() {
        assert_eq!(instant(Some(&json!("2026-11-03 19:47:22.347 UTC"))).as_deref(), Some("2026-11-03T19:47:22.347Z"));
        assert_eq!(instant(Some(&json!(""))), None);
        assert_eq!(instant(Some(&Value::Null)), None);
        assert_eq!(instant(Some(&json!("hier"))), None);
    }

    #[test]
    fn keeps_only_queries() {
        assert_eq!(assert_query("  -- vue\nSELECT 1 ;  ").unwrap(), "-- vue\nSELECT 1 ");
        assert_eq!(assert_query("/* x */ with a as (select 1) select * from a").unwrap(), "/* x */ with a as (select 1) select * from a");
        assert_eq!(assert_query("DELETE FROM t").unwrap_err().message, "Une vue enregistre une requête : un SELECT (ou WITH …).");
        assert!(assert_query("SELECT {{x}}").unwrap_err().message.starts_with("Une vue ne garde pas"));
        assert_eq!(assert_query("SELECT 1; SELECT 2").unwrap_err().message, "Une seule requête par vue.");
    }

    #[test]
    fn cites_a_view_quoted_or_not() {
        let re = Regex::new(&format!("(?i){}", cited("boutique", "public", "v.x"))).unwrap();
        assert!(re.is_match(r#"select * from "boutique"."public"."v.x""#));
        assert!(re.is_match("select * from BOUTIQUE . public . v.x"));
        assert!(!re.is_match("select * from boutique.public.vax"));
    }
}
