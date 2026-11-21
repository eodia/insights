//! Le cache de résultats, comme `packages/core/src/query/cache.ts` : clé = sha256(empreinte des
//! droits + limite + SQL compilé), pour que deux personnes aux droits différents ne partagent
//! jamais une entrée. Un LRU en mémoire devant la table `result_cache` du catalogue (partagée
//! avec Node, les répliques et le worker de préchauffage). Dans le socle parce que trois lots
//! s'en servent : `query` (lecture, écriture), `sources` et `admin` (vidage, statistiques).
//!
//! Passé sa durée, une entrée reste gardée `CACHE_STALE_TTL` secondes : servie, marquée `stale`,
//! à qui l'accepte (un tableau de bord qui s'ouvre), le temps que la requête soit relancée.

use crate::db;
use crate::error::AppError;
use crate::params;
use crate::state::Shared;
use chrono::{TimeZone, Utc};
use indexmap::IndexMap;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::sync::Mutex;

const MAX_ENTRY_BYTES: usize = 5_000_000;
const LRU_ENTRIES: usize = 200;

#[derive(Clone)]
struct Entry {
    result: Map<String, Value>,
    /// Milliseconds since the epoch.
    expires: f64,
    at: f64,
}

/// The in-memory LRU (`st.ext::<Lru>()`), most recent last.
#[derive(Default)]
pub struct Lru(Mutex<IndexMap<String, Entry>>);

fn now_ms() -> f64 {
    Utc::now().timestamp_millis() as f64
}

fn iso(ms: f64) -> String {
    Utc.timestamp_millis_opt(ms as i64).single().unwrap_or_default().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn ms_of(v: &Value) -> f64 {
    v.as_str().and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok()).map(|t| t.timestamp_millis() as f64).unwrap_or(0.0)
}

/// `cacheKey(sql, fingerprint, limit)`.
pub fn cache_key(sql: &str, fingerprint: &str, limit: u64) -> String {
    let digest = Sha256::digest(format!("{fingerprint}\u{0}{limit}\u{0}{sql}").as_bytes());
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

fn served(e: &Entry, now: f64) -> Value {
    let mut out = e.result.clone();
    out.remove("stale");
    out.insert("cached_at".into(), Value::String(iso(e.at)));
    if e.expires <= now {
        out.insert("stale".into(), Value::Bool(true));
    }
    Value::Object(out)
}

fn remember(st: &Shared, key: &str, entry: Entry) {
    let lru = st.ext::<Lru>();
    let mut map = lru.0.lock().unwrap();
    map.shift_remove(key);
    map.insert(key.to_string(), entry);
    while map.len() > LRU_ENTRIES {
        map.shift_remove_index(0);
    }
}

/// A cached result (with `cached_at`, and `stale` when past its duration by at most
/// `stale_seconds`; 0: only a fresh one).
pub async fn cache_get(st: &Shared, key: &str, stale_seconds: f64) -> Result<Option<Value>, AppError> {
    let now = now_ms();
    let mem = {
        let lru = st.ext::<Lru>();
        let mut map = lru.0.lock().unwrap();
        let mem = map.get(key).cloned();
        if let Some(e) = &mem {
            if e.expires > now {
                let e = map.shift_remove(key).unwrap();
                map.insert(key.to_string(), e.clone());
                return Ok(Some(served(&e, now)));
            }
        }
        mem
    };
    // Past its duration here, another replica may have stored a newer one.
    let c = st.db().await?;
    let row = db::one(
        &c,
        "SELECT payload, created_at, expires_at FROM result_cache WHERE key = $1 AND expires_at > now() - make_interval(secs => $2)",
        &params![key, stale_seconds],
    )
    .await?;
    let Some(row) = row else {
        return Ok(mem.filter(|e| e.expires + stale_seconds * 1000.0 > now).map(|e| served(&e, now)));
    };
    let entry = Entry {
        result: row.get("payload").and_then(Value::as_object).cloned().unwrap_or_default(),
        expires: ms_of(&row["expires_at"]),
        at: ms_of(&row["created_at"]),
    };
    remember(st, key, entry.clone());
    Ok(Some(served(&entry, now)))
}

/// How long a result is kept: `ttl` seconds, or `adaptive` (`None`), proportional to how long it
/// took — 10 s kept longer than 50 ms, as Metabase does.
pub fn ttl_seconds(ttl: Option<f64>, duration_ms: f64) -> f64 {
    match ttl {
        Some(t) => t,
        None => (duration_ms / 10.0).round().clamp(60.0, 86_400.0),
    }
}

/// Stores a result (`cachePut`); a failure to store is not one of the query.
pub async fn cache_put(st: &Shared, key: &str, result: &Map<String, Value>, ttl: Option<f64>) {
    let duration = result.get("duration_ms").and_then(Value::as_f64).unwrap_or(0.0);
    let seconds = ttl_seconds(ttl, duration);
    if seconds <= 0.0 {
        return;
    }
    let payload = Value::Object(result.clone()).to_string();
    // JS measures UTF-16 units; close enough to the byte cap it guards.
    let length = payload.encode_utf16().count();
    if length > MAX_ENTRY_BYTES {
        return;
    }
    let now = now_ms();
    let expires = now + seconds * 1000.0;
    remember(st, key, Entry { result: result.clone(), expires, at: now });
    if let Ok(c) = st.db().await {
        let _ = db::exec(
            &c,
            "INSERT INTO result_cache (key, payload, bytes, duration_ms, expires_at) VALUES ($1, $2, $3, $4, to_timestamp($5 / 1000.0))
             ON CONFLICT (key) DO UPDATE SET payload = EXCLUDED.payload, bytes = EXCLUDED.bytes, duration_ms = EXCLUDED.duration_ms,
               created_at = now(), expires_at = EXCLUDED.expires_at",
            &params![key, payload, length, duration, expires],
        )
        .await;
    }
}

/// Empties the cache — after a permission change, or on demand (`cacheClear`).
pub async fn cache_clear(st: &Shared) -> Result<u64, AppError> {
    st.ext::<Lru>().0.lock().unwrap().clear();
    let c = st.db().await?;
    db::exec(&c, "DELETE FROM result_cache", &[]).await
}

/// Drops what is past its duration and past the time a stale result is still shown.
pub async fn cache_purge_expired(st: &Shared) -> Result<(), AppError> {
    let keep = st.cfg.cache_stale_ttl;
    let now = now_ms();
    st.ext::<Lru>().0.lock().unwrap().retain(|_, e| e.expires + keep * 1000.0 >= now);
    let c = st.db().await?;
    db::exec(&c, "DELETE FROM result_cache WHERE expires_at < now() - make_interval(secs => $1)", &params![keep]).await?;
    Ok(())
}

/// `{entries, bytes}` of what is still fresh (`cacheStats`).
pub async fn cache_stats(st: &Shared) -> Result<Option<db::Row>, AppError> {
    let c = st.db().await?;
    db::one(&c, "SELECT count(*)::int AS entries, coalesce(sum(bytes), 0)::bigint AS bytes FROM result_cache WHERE expires_at > now()", &[]).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn keys_and_durations_as_node() {
        // createHash('sha256').update(`fp\u0000100\u0000select 1`).digest('hex')
        assert_eq!(cache_key("select 1", "fp", 100), "7d854a2f3f8e235e7c7690e70ea6457ef141a450563ed72723c937507fb07a67");
        assert_eq!(cache_key("a", "b", 1).len(), 64);
        assert_ne!(cache_key("a", "b", 1), cache_key("a", "c", 1));
        assert_eq!(ttl_seconds(None, 50.0), 60.0);
        assert_eq!(ttl_seconds(None, 10_000.0), 1000.0);
        assert_eq!(ttl_seconds(None, 1e9), 86_400.0);
        assert_eq!(ttl_seconds(Some(0.0), 10_000.0), 0.0);
    }

    #[tokio::test]
    async fn stores_serves_and_clears() {
        let Some(app) = crate::testing::test_app(axum::Router::new()).await else { return };
        let st = app.st.clone();
        let key = cache_key(&format!("select {}", std::process::id()), "test", 1);
        let result = json!({ "columns": [], "rows": [[1]], "truncated": false, "duration_ms": 5, "stale": true });
        cache_put(&st, &key, result.as_object().unwrap(), Some(60.0)).await;
        let got = cache_get(&st, &key, 0.0).await.unwrap().unwrap();
        assert_eq!(got["rows"], json!([[1]]));
        assert!(got.get("stale").is_none() && got["cached_at"].is_string(), "{got}");
        // From the catalogue once the memory is gone, as another replica would read it.
        st.ext::<Lru>().0.lock().unwrap().clear();
        assert_eq!(cache_get(&st, &key, 0.0).await.unwrap().unwrap()["rows"], json!([[1]]));
        let c = st.db().await.unwrap();
        db::exec(&c, "DELETE FROM result_cache WHERE key = $1", &params![key]).await.unwrap();
        st.ext::<Lru>().0.lock().unwrap().clear();
        assert!(cache_get(&st, &key, 0.0).await.unwrap().is_none());
    }
}
