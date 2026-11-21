//! L'état de l'instance (`admin.ts`) : journal d'audit, état de Trino et du cache, réglage du
//! cache, secrets d'intégration signée (`sharing/links.ts`).

use crate::util::{id_of, query_map, read, s};
use axum::extract::{Path, Request, State};
use axum::http::Uri;
use eodia_base::actor::{require_admin, require_instance_admin};
use eodia_base::audit::{audit, Audited};
use eodia_base::cache::{cache_clear, cache_stats};
use eodia_base::crypto::{encrypt, random_token};
use eodia_base::decide::is_instance_admin;
use eodia_base::http::{json, ok};
use eodia_base::{db, params, Actor, ApiResult, AppError, MaybeActor, Shared};
use eodia_contracts::zod::{boolean, number, object, string, Schema};
use serde_json::{json, Map, Value};
use std::sync::LazyLock;
use std::time::Duration;

static CACHE_SETTING: LazyLock<Schema> = LazyLock::new(|| object(vec![("ttl", number().int().min(0.0).max(31_536_000.0)), ("adaptive", boolean())]));
static EMBED_INPUT: LazyLock<Schema> = LazyLock::new(|| object(vec![("name", string().min(1).max(120)), ("group", string())]));

/// A number as JavaScript writes it: `60`, not `60.0`.
fn js_number(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 9.0e15 {
        Value::from(n as i64)
    } else {
        Value::from(n)
    }
}

/// `listAudit`: the hundred latest lines, before an id, of an action prefix, of a person, of a
/// space (everything, for an administrator of the instance).
pub async fn list_audit(st: &Shared, actor: &Actor, q: &Map<String, Value>) -> Result<Vec<db::Row>, AppError> {
    let all = is_instance_admin(&*st.snapshot().await?, &actor.user_id);
    let text = |k: &str| q.get(k).and_then(Value::as_str).filter(|v| !v.is_empty());
    let mut wh: Vec<String> = vec![];
    let mut p = vec![];
    // `Number(q.before)`: NaN and 0 set no bound.
    if let Some(before) = text("before").and_then(|b| b.trim().parse::<f64>().ok()).filter(|b| *b != 0.0 && !b.is_nan()) {
        p.push(db::p(&js_number(before)));
        wh.push(format!("a.id < ${}", p.len()));
    }
    if let Some(action) = text("action") {
        p.push(db::p(&format!("{action}%")));
        wh.push(format!("a.action LIKE ${}", p.len()));
    }
    if let Some(who) = text("actor") {
        p.push(db::p(who));
        wh.push(format!("a.actor_id = ${}", p.len()));
    }
    if !all {
        p.push(db::p(&actor.workspace_id));
        wh.push(format!("a.workspace_id = ${}", p.len()));
    }
    p.push(db::p(&100));
    let sql = format!(
        "SELECT a.id, a.at, a.action, a.target_kind, a.target_id, a.details, a.ip,
                u.id AS actor_id, u.name AS actor_name, u.email AS actor_email
         FROM audit_log a LEFT JOIN app_user u ON u.id = a.actor_id
         {} ORDER BY a.id DESC LIMIT ${}",
        if wh.is_empty() { String::new() } else { format!("WHERE {}", wh.join(" AND ")) },
        p.len()
    );
    let c = st.db().await?;
    db::many(&c, &sql, &p).await
}

/// `engine.info()`: whether the coordinator answers, and its version.
async fn trino_info(st: &Shared) -> Map<String, Value> {
    let mut out = Map::new();
    let res = st.https.get(format!("{}/v1/info", st.cfg.trino_url)).timeout(Duration::from_secs(3)).send().await;
    let failed = |e: &reqwest::Error| {
        if e.is_timeout() {
            "The operation was aborted due to timeout".to_string()
        } else {
            "fetch failed".to_string()
        }
    };
    match res {
        Ok(r) => {
            let okay = r.status().is_success();
            match r.json::<Value>().await {
                Ok(body) => {
                    let starting = body.get("starting").cloned();
                    out.insert("up".into(), Value::Bool(okay && starting != Some(Value::Bool(true))));
                    if let Some(v) = body.pointer("/nodeVersion/version").filter(|v| !v.is_null()) {
                        out.insert("version".into(), v.clone());
                    }
                    if let Some(s) = starting.filter(|v| !v.is_null()) {
                        out.insert("starting".into(), s);
                    }
                }
                Err(e) => {
                    out.insert("up".into(), Value::Bool(false));
                    out.insert("error".into(), Value::from(if e.is_decode() { "Unexpected end of JSON input".to_string() } else { failed(&e) }));
                }
            }
        }
        Err(e) => {
            out.insert("up".into(), Value::Bool(false));
            out.insert("error".into(), Value::from(failed(&e)));
        }
    }
    out
}

/// `getSetting(core, key, fallback)`.
pub async fn get_setting(st: &Shared, key: &str, fallback: Value) -> Result<Value, AppError> {
    let c = st.db().await?;
    Ok(db::one(&c, "SELECT value FROM instance_setting WHERE key = $1", &params![key])
        .await?
        .and_then(|r| r.get("value").cloned())
        .filter(|v| !v.is_null())
        .unwrap_or(fallback))
}

/// `putSetting`: an instance setting stored, and audited.
pub async fn put_setting(st: &Shared, actor: &Actor, key: &str, value: &Value) -> Result<(), AppError> {
    let c = st.db().await?;
    db::exec(
        &c,
        "INSERT INTO instance_setting (key, value, updated_at) VALUES ($1, $2, now()) ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value, updated_at = now()",
        &params![key, value],
    )
    .await?;
    drop(c);
    audit(st, Some(&Audited::from(actor)), "setting.update", Some(("setting", Some(key))), Value::Null).await;
    Ok(())
}

async fn audit_log(State(st): State<Shared>, actor: Actor, uri: Uri) -> ApiResult {
    require_admin(&st, &actor).await?;
    Ok(json(&list_audit(&st, &actor, &query_map(&uri)).await?))
}

async fn status(State(st): State<Shared>, actor: Actor) -> ApiResult {
    require_admin(&st, &actor).await?;
    let fallback = json!({ "ttl": js_number(st.cfg.default_cache_ttl), "adaptive": false });
    let (trino, stats, setting, catalogs) = tokio::join!(trino_info(&st), cache_stats(&st), get_setting(&st, "cache", fallback), async {
        match eodia_base::trino::service(st.clone(), "SHOW CATALOGS").await {
            Ok(r) => r
                .data
                .iter()
                .map(|row| match row.first() {
                    Some(Value::String(s)) => Value::from(s.clone()),
                    Some(v) => Value::from(v.to_string()),
                    None => Value::from("undefined"),
                })
                .collect::<Vec<_>>(),
            Err(_) => vec![],
        }
    });
    let mut trino = trino;
    trino.insert("url".into(), Value::from(st.cfg.trino_url.clone()));
    trino.insert("catalogs".into(), Value::from(catalogs));
    let mut cache = stats?.unwrap_or_default();
    if let Value::Object(m) = setting? {
        cache.extend(m);
    }
    let ai = &st.cfg.ai;
    Ok(json(&json!({
        "trino": trino,
        "cache": cache,
        "ai": {
            "provider": ai.provider.as_str(),
            "model": ai.model,
            "configured": ai.api_key.as_deref().is_some_and(|k| !k.is_empty()),
            "quota": js_number(ai.hourly_quota),
        },
        "oidc": st.cfg.oidc.is_some(),
        "smtp": st.cfg.smtp.is_some(),
    })))
}

async fn cache_setting(State(st): State<Shared>, actor: MaybeActor, req: Request) -> ApiResult {
    let (input, actor) = read!(actor, req, CACHE_SETTING);
    require_instance_admin(&st, &actor).await?;
    put_setting(&st, &actor, "cache", &input).await?;
    Ok(ok())
}

async fn cache_clear_route(State(st): State<Shared>, actor: Actor) -> ApiResult {
    require_instance_admin(&st, &actor).await?;
    Ok(json(&json!({ "removed": cache_clear(&st).await? })))
}

// ── Intégration signée ──────────────────────────────────────────────────────

/// `listEmbedSecrets`: the secrets of the space, each signing embeds read with one group's rights.
pub async fn list_embed_secrets(st: &Shared, actor: &Actor) -> Result<Vec<db::Row>, AppError> {
    let c = st.db().await?;
    db::many(
        &c,
        "SELECT e.id, e.name, e.group_id AS group, g.name AS group_name, e.created_at FROM embed_secret e JOIN user_group g ON g.id = e.group_id
         WHERE e.revoked_at IS NULL AND g.workspace_id = $1 ORDER BY e.created_at",
        &params![actor.workspace_id],
    )
    .await
}

/// `createEmbedSecret`: `(id, secret)`, the secret shown only once.
pub async fn create_embed_secret(st: &Shared, actor: &Actor, name: &str, group: &str) -> Result<(Value, String), AppError> {
    eodia_content::folders::assert_group_here(st, actor, group).await?;
    let secret = random_token(32);
    let c = st.db().await?;
    let row = db::one(
        &c,
        "INSERT INTO embed_secret (name, secret, group_id, created_by) VALUES ($1, $2, $3, $4) RETURNING id",
        &[db::p(name.trim()), db::Param::Bytes(encrypt(&st.cfg.secret_key, &secret)), db::p(group), db::p(&actor.user_id)],
    )
    .await?;
    drop(c);
    let id = id_of(row);
    audit(st, Some(&Audited::from(actor)), "embed_secret.create", Some(("embed_secret", id.as_str())), json!({ "group": group })).await;
    Ok((id, secret))
}

/// `revokeEmbedSecret`.
pub async fn revoke_embed_secret(st: &Shared, actor: &Actor, id: &str) -> Result<(), AppError> {
    let c = st.db().await?;
    db::exec(
        &c,
        "UPDATE embed_secret SET revoked_at = now() WHERE id = $1 AND group_id IN (SELECT id FROM user_group WHERE workspace_id = $2)",
        &params![id, actor.workspace_id],
    )
    .await?;
    drop(c);
    audit(st, Some(&Audited::from(actor)), "embed_secret.revoke", Some(("embed_secret", Some(id))), Value::Null).await;
    Ok(())
}

async fn embed_secrets(State(st): State<Shared>, actor: Actor) -> ApiResult {
    require_admin(&st, &actor).await?;
    Ok(json(&list_embed_secrets(&st, &actor).await?))
}

async fn embed_secret_create(State(st): State<Shared>, actor: MaybeActor, req: Request) -> ApiResult {
    let (input, actor) = read!(actor, req, EMBED_INPUT);
    require_admin(&st, &actor).await?;
    let (id, secret) = create_embed_secret(&st, &actor, s(&input, "name").unwrap_or_default(), s(&input, "group").unwrap_or_default()).await?;
    Ok(json(&json!({ "id": id, "secret": secret })))
}

async fn embed_secret_revoke(State(st): State<Shared>, Path(id): Path<String>, actor: Actor) -> ApiResult {
    require_admin(&st, &actor).await?;
    revoke_embed_secret(&st, &actor, &id).await?;
    Ok(ok())
}

/// The routes of this module.
pub(crate) fn routes() -> axum::Router<Shared> {
    use axum::routing::{delete, get, post, put};
    axum::Router::new()
        .route("/api/v1/admin/audit", get(audit_log))
        .route("/api/v1/admin/status", get(status))
        .route("/api/v1/admin/settings/cache", put(cache_setting))
        .route("/api/v1/admin/cache/clear", post(cache_clear_route))
        .route("/api/v1/admin/embed-secrets", get(embed_secrets).post(embed_secret_create))
        .route("/api/v1/admin/embed-secrets/{id}", delete(embed_secret_revoke))
}
