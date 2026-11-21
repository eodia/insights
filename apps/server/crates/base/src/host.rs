//! L'application hôte (`HOST_SSO_SECRET`, `packages/core/src/host/*`, `auth/host.ts`) :
//!
//! - connexion de ses personnes (jeton HS256 court, `iss=HOST_SSO_ISSUER`, `aud=insights`) :
//!   session ([`host_login`]) ou jeton d'appel ([`actor_from_host`]) ;
//! - accès délégué : sur la source qu'elle tient (`options.delegated`), ses droits décident. Pour
//!   chaque personne, elle donne un rôle de lecture (porté en « extra credentials » par chacune de
//!   ses requêtes Trino) et ce qu'il lit — schémas, tables, colonnes ([`ReaderCache`]) ;
//! - l'appel de service qui pose cette source ([`is_host_service_token`], `PUT /api/v1/host/source`,
//!   porté par le crate sources).

use crate::actor::{Actor, Via};
use crate::audit::{audit, Audited};
use crate::basedb::{verify_at, verify_payload_at, Claims};
use crate::config::{Config, HostApp};
use crate::crypto::{b64url, hmac_sha256};
use crate::db;
use crate::error::AppError;
use crate::params;
use crate::snapshot::{DelegatedReach, Snapshot};
use crate::state::AppState;
use crate::users::{create_user, open_session, NewUser};
use crate::workspaces::workspace_for;
use deadpool_postgres::Pool;
use futures_util::future::{BoxFuture, FutureExt, Shared};
use indexmap::IndexMap;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const PROVIDER: &str = "host";
const SELF: &str = "insights";

fn now_s() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

fn now_ms() -> f64 {
    now_s() * 1000.0
}

// ── Rights on the host's source ───────────────────────────────────────────────

/// A person's rights at the host: their reader role, and what it reads (`ReaderGrant`).
#[derive(Debug, Clone, PartialEq)]
pub struct ReaderGrant {
    pub user: String,
    pub password: String,
    pub reach: Arc<DelegatedReach>,
}

/// The names a delegated catalog takes its per-statement credentials by.
pub const DELEGATED_USER: &str = "delegated_user";
pub const DELEGATED_PASSWORD: &str = "delegated_password";

/// What a person's statements carry in `X-Trino-Extra-Credential` (`readerCredentials`).
pub fn reader_credentials(grant: &ReaderGrant) -> Vec<(String, String)> {
    vec![(DELEGATED_USER.into(), grant.user.clone()), (DELEGATED_PASSWORD.into(), grant.password.clone())]
}

fn js_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "null".into(),
        Value::Number(n) => n.as_f64().map(crate::jsnum::js_to_string).unwrap_or_else(|| n.to_string()),
        Value::Bool(b) => b.to_string(),
        Value::Array(a) => a.iter().map(|x| if x.is_null() { String::new() } else { js_string(x) }).collect::<Vec<_>>().join(","),
        Value::Object(_) => "[object Object]".into(),
    }
}

/// `reachOf`: the host's list as decisions read it — lower-cased names, as Trino gives them.
pub fn reach_of(schemas: Option<&Value>) -> DelegatedReach {
    let mut out: IndexMap<String, IndexMap<String, HashSet<String>>> = IndexMap::new();
    for entry in schemas.and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]) {
        let Some(schema) = entry.get("schema").and_then(Value::as_str).filter(|s| !s.is_empty()) else { continue };
        let key = schema.to_lowercase();
        let mut tables = out.get(&key).cloned().unwrap_or_default();
        if let Some(listed) = entry.get("tables").and_then(Value::as_object) {
            for (table, columns) in listed {
                let columns = columns.as_array().map(Vec::as_slice).unwrap_or(&[]);
                tables.insert(table.to_lowercase(), columns.iter().map(|c| js_string(c).to_lowercase()).collect());
            }
        }
        out.insert(key, tables);
    }
    DelegatedReach { schemas: out }
}

/// `grantOf`: the host's answer for a person, whose `user` and `password` are strings.
pub fn grant_of(res: &Value) -> Option<ReaderGrant> {
    Some(ReaderGrant {
        user: res.get("user")?.as_str()?.to_string(),
        password: res.get("password")?.as_str()?.to_string(),
        reach: Arc::new(reach_of(res.get("schemas"))),
    })
}

/// `Math.max(10, Number(ttl_seconds) || 300)`, in milliseconds.
pub fn ttl_ms_of(ttl: Option<&Value>) -> f64 {
    let n = match ttl {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Value::String(s)) => {
            let t = s.trim();
            if t.is_empty() { 0.0 } else { t.parse::<f64>().unwrap_or(f64::NAN) }
        }
        Some(Value::Bool(b)) => f64::from(u8::from(*b)),
        Some(Value::Null) => 0.0,
        _ => f64::NAN,
    };
    let n = if n.is_nan() || n == 0.0 { 300.0 } else { n };
    n.max(10.0) * 1000.0
}

/// What a fetch gave: the rights (or none), and how long they hold.
pub struct ReaderLoad {
    pub grant: Option<ReaderGrant>,
    pub ttl_ms: f64,
}

pub type Loader = Arc<dyn Fn(String) -> BoxFuture<'static, Result<ReaderLoad, String>> + Send + Sync>;
type Fetch = Shared<BoxFuture<'static, Option<Arc<ReaderGrant>>>>;

struct Entry {
    grant: Option<Arc<ReaderGrant>>,
    until: f64,
}

#[derive(Default)]
struct Kept {
    entries: IndexMap<String, Entry>,
    inflight: HashMap<String, Fetch>,
}

pub struct ReaderCacheOptions {
    pub now: Arc<dyn Fn() -> f64 + Send + Sync>,
    /// How long an expired grant still serves while a new one is fetched.
    pub grace_ms: f64,
    /// How long a failed fetch (the host unreachable) leaves the person without the source.
    pub failure_ttl_ms: f64,
    pub max_entries: usize,
}

impl Default for ReaderCacheOptions {
    fn default() -> Self {
        Self { now: Arc::new(now_ms), grace_ms: 60_000.0, failure_ttl_ms: 30_000.0, max_entries: 5_000 }
    }
}

/// The people's rights at the host, by application user id (`ReaderCache`).
pub struct ReaderCache {
    load: Loader,
    opts: ReaderCacheOptions,
    kept: Mutex<Kept>,
}

impl ReaderCache {
    pub fn new(load: Loader, opts: ReaderCacheOptions) -> Arc<Self> {
        Arc::new(Self { load, opts, kept: Mutex::new(Kept::default()) })
    }

    /// What is known now, without waiting: `None` when nothing is (fetch it with `get`).
    pub fn peek(&self, user_id: &str) -> Option<Option<Arc<ReaderGrant>>> {
        let kept = self.kept.lock().unwrap();
        let e = kept.entries.get(user_id)?;
        let limit = if e.grant.is_some() { e.until + self.opts.grace_ms } else { e.until };
        ((self.opts.now)() < limit).then(|| e.grant.clone())
    }

    /// The person's rights: kept ones while they hold, else fetched (one fetch at a time per
    /// person). The fetch goes on even when nobody waits for it.
    pub fn get(self: &Arc<Self>, user_id: &str) -> BoxFuture<'static, Option<Arc<ReaderGrant>>> {
        let mut kept = self.kept.lock().unwrap();
        let now = (self.opts.now)();
        if let Some(e) = kept.entries.get(user_id) {
            if now < e.until {
                let g = e.grant.clone();
                return async move { g }.boxed();
            }
            if e.grant.is_some() && now < e.until + self.opts.grace_ms {
                let g = e.grant.clone();
                // Spawned: it runs on, whether or not anyone waits for it.
                drop(self.fetch(&mut kept, user_id));
                return async move { g }.boxed();
            }
        }
        self.fetch(&mut kept, user_id).boxed()
    }

    /// Forgets one person's rights (a new identity, say) — or everyone's.
    pub fn forget(&self, user_id: Option<&str>) {
        let mut kept = self.kept.lock().unwrap();
        match user_id {
            None => kept.entries.clear(),
            Some(id) => {
                kept.entries.shift_remove(id);
            }
        }
    }

    fn fetch(self: &Arc<Self>, kept: &mut Kept, user_id: &str) -> Fetch {
        if let Some(running) = kept.inflight.get(user_id) {
            return running.clone();
        }
        let me = self.clone();
        let id = user_id.to_string();
        // Spawned while `kept` is locked: the task cannot clear its own entry before it is made.
        let task = tokio::spawn(async move {
            let loaded = (me.load)(id.clone()).await;
            let mut kept = me.kept.lock().unwrap();
            let grant = match loaded {
                Ok(l) => me.keep(&mut kept, &id, l.grant.map(Arc::new), l.ttl_ms),
                Err(err) => {
                    println!("[eodia] application hôte : droits de {id} non lus ({err})");
                    me.keep(&mut kept, &id, None, me.opts.failure_ttl_ms)
                }
            };
            kept.inflight.remove(&id);
            grant
        });
        let shared = async move { task.await.ok().flatten() }.boxed().shared();
        kept.inflight.insert(user_id.to_string(), shared.clone());
        shared
    }

    fn keep(&self, kept: &mut Kept, user_id: &str, grant: Option<Arc<ReaderGrant>>, ttl_ms: f64) -> Option<Arc<ReaderGrant>> {
        let now = (self.opts.now)();
        if !kept.entries.contains_key(user_id) && kept.entries.len() >= self.opts.max_entries {
            let grace = self.opts.grace_ms;
            kept.entries.retain(|_, v| v.until + grace >= now);
            if kept.entries.len() >= self.opts.max_entries {
                kept.entries.shift_remove_index(0);
            }
        }
        let until = now + ttl_ms.max(0.0);
        match kept.entries.get_mut(user_id) {
            Some(e) => *e = Entry { grant: grant.clone(), until },
            None => {
                kept.entries.insert(user_id.to_string(), Entry { grant: grant.clone(), until });
            }
        }
        grant
    }
}

/// `mentionsCatalog`: whether a statement cites the catalog — `catalog.schema.table`,
/// `"catalog"."schema"…` — hence reads its source.
pub fn mentions_catalog(sql: &str, catalog: &str) -> bool {
    let name = regex::escape(catalog);
    // JavaScript's `\w`: ASCII only.
    regex::Regex::new(&format!(r#"(?i)(^|[^0-9A-Za-z_"])("{name}"|{name})\s*\."#)).is_ok_and(|re| re.is_match(sql))
}

/// `readsDelegated`: whether a statement reads a delegated source.
pub fn reads_delegated(snap: &Snapshot, sql: &str) -> bool {
    snap.datasources.values().any(|ds| ds.delegated && mentions_catalog(sql, &ds.catalog))
}

// ── Talking to the host ──────────────────────────────────────────────────────

/// `hostToken`: a token for one call to the host — short-lived, naming who it is for.
pub fn host_token(host: &HostApp, sub: &str, now: f64) -> String {
    let iat = now.floor() as i64;
    let h = b64url(br#"{"alg":"HS256","typ":"JWT"}"#);
    let payload = json!({ "iss": SELF, "aud": host.issuer, "sub": sub, "iat": iat, "exp": iat + 60 });
    let p = b64url(payload.to_string().as_bytes());
    let s = b64url(&hmac_sha256(&host.secret, format!("{h}.{p}").as_bytes()));
    format!("{h}.{p}.{s}")
}

/// `fetchAccess`: a person's reader role and reach, asked of the host by their identity there;
/// `None` when it does not know them (or no longer).
pub async fn fetch_access(client: &reqwest::Client, host: &HostApp, subject: &str) -> Result<Option<Value>, String> {
    let url = host.access_url.as_deref().ok_or("HOST_ACCESS_URL non défini.")?;
    let res = client
        .post(url)
        .header("authorization", format!("Bearer {}", host_token(host, subject, now_s())))
        .header("accept", "application/json")
        .timeout(Duration::from_secs(5))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    let status = res.status().as_u16();
    if status == 404 {
        return Ok(None);
    }
    if !(200..300).contains(&status) {
        return Err(format!("l'application hôte a répondu {status} pour les droits de lecture."));
    }
    let body: Value = res.json().await.map_err(|e| e.to_string())?;
    if !body.get("user").is_some_and(Value::is_string) || !body.get("password").is_some_and(Value::is_string) {
        return Err("Réponse de l'application hôte illisible (droits de lecture).".into());
    }
    Ok(Some(body))
}

/// `isHostServiceToken`: whether a bearer is the host calling as its service, for its source.
pub fn is_host_service_token(host: &HostApp, token: &str) -> bool {
    is_host_service_token_at(host, token, now_s())
}

pub fn is_host_service_token_at(host: &HostApp, token: &str, now: f64) -> bool {
    verify_payload_at(&host.secret, &host.issuer, token, now, 5.0 * 60.0)
        .is_some_and(|p| p.get("scope").and_then(Value::as_str) == Some("source"))
}

/// `hostRights`: the cache of people's rights, asked of the host by their identity there.
pub fn host_rights(pool: Pool, client: reqwest::Client, host: HostApp) -> Arc<ReaderCache> {
    let host = Arc::new(host);
    let load: Loader = Arc::new(move |user_id: String| {
        let (pool, client, host) = (pool.clone(), client.clone(), host.clone());
        async move {
            let c = pool.get().await.map_err(|e| e.to_string())?;
            let row = db::one(&c, "SELECT subject FROM auth_identity WHERE provider = 'host' AND user_id = $1 LIMIT 1", &params![user_id])
                .await
                .map_err(|e| e.message)?;
            drop(c);
            // Unknown to the host: asked again a minute later (they may sign in from it meanwhile).
            let Some(subject) = row.and_then(|r| r.get("subject").map(js_string)) else {
                return Ok(ReaderLoad { grant: None, ttl_ms: 60_000.0 });
            };
            let Some(res) = fetch_access(&client, &host, &subject).await? else {
                return Ok(ReaderLoad { grant: None, ttl_ms: 60_000.0 });
            };
            Ok(ReaderLoad { grant: grant_of(&res), ttl_ms: ttl_ms_of(res.get("ttl_seconds")) })
        }
        .boxed()
    });
    ReaderCache::new(load, ReaderCacheOptions::default())
}

/// `personOf`: the person an identity Trino is told is (`userId@workspaceId`); `None` for any other.
pub fn person_of(identity: &str) -> Option<&str> {
    static UUID: OnceLock<regex::Regex> = OnceLock::new();
    let re = UUID.get_or_init(|| regex::Regex::new(r"(?i)^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$").unwrap());
    let at = identity.find('@').filter(|&at| at > 0)?;
    let id = &identity[..at];
    re.is_match(id).then_some(id)
}

/// `engine.credentialsFor`: each statement of a person carries their reader role — a delegated
/// catalog reads with it. Asked of the host when not known and the statement reads its source.
pub async fn credentials_for(st: &AppState, user: &str, sql: &str) -> Option<Vec<(String, String)>> {
    let rights = st.delegated.as_ref()?;
    let user_id = person_of(user)?;
    let mut grant = rights.peek(user_id);
    if grant.is_none() {
        let snap = st.snapshot().await.ok()?;
        if reads_delegated(&snap, sql) {
            grant = Some(rights.get(user_id).await);
        }
    }
    grant.flatten().map(|g| reader_credentials(&g))
}

/// `core.delegatedRights`: the person's rights at the host known before deciding for them — from
/// memory, mostly; the host slow or down holds no one more than 2 s (its source then stays hidden
/// a moment, their other sources are read as ever).
pub async fn delegated_rights(st: &AppState, actor: &Actor) {
    let Some(rights) = st.delegated.as_ref() else { return };
    if actor.data_user.is_some() {
        return;
    }
    let known = rights.peek(&actor.user_id).is_some();
    let pending = rights.get(&actor.user_id);
    if known {
        return;
    }
    let _ = tokio::time::timeout(Duration::from_millis(2_000), pending).await;
}

// ── People signed in by the host ──────────────────────────────────────────────

/// `isHostToken`: a JWT, and this instance trusts a host application — worth verifying.
pub fn is_host_token(cfg: &Config, token: &str) -> bool {
    cfg.host_app.is_some() && token.starts_with("eyJ") && token.split('.').count() == 3
}

fn verify(cfg: &Config, token: &str) -> Option<Claims> {
    let host = cfg.host_app.as_ref()?;
    verify_at(&host.secret, &host.issuer, token, now_s())
}

fn id_in(row: Option<db::Row>, key: &str) -> Option<String> {
    row.and_then(|r| r.get(key).and_then(Value::as_str).map(String::from))
}

/// `userFor`: the person the host names — found by their identity there, else their address,
/// else created.
pub async fn user_for(st: &AppState, claims: &Claims) -> Result<String, AppError> {
    let c = st.db().await?;
    let mut user_id = id_in(
        db::one(&c, "SELECT user_id FROM auth_identity WHERE provider = $1 AND subject = $2", &params![PROVIDER, claims.sub]).await?,
        "user_id",
    );
    if user_id.is_none() {
        let mut id = id_in(db::one(&c, "SELECT id FROM app_user WHERE email = $1", &params![claims.email]).await?, "id");
        if id.is_none() {
            let made = create_user(st, &NewUser { email: claims.email.clone(), name: claims.name.clone(), ..Default::default() }).await?;
            audit(st, Some(&Audited::person(&made, None)), "user.create_host", Some(("user", Some(&made))), json!({})).await;
            id = Some(made);
        }
        let id = id.unwrap_or_default();
        db::exec(
            &c,
            "INSERT INTO auth_identity (user_id, provider, subject, claims) VALUES ($1, $2, $3, $4) ON CONFLICT (provider, subject) DO NOTHING",
            &params![id, PROVIDER, claims.sub, json!({ "email": claims.email, "name": claims.name })],
        )
        .await?;
        // Known to the host now: their rights there are asked for again.
        if let Some(rights) = &st.delegated {
            rights.forget(Some(&id));
        }
        st.changed();
        user_id = Some(id);
    }
    let user_id = user_id.unwrap_or_default();
    let active = db::one(&c, "SELECT active FROM app_user WHERE id = $1", &params![user_id]).await?;
    if active.and_then(|r| r.get("active").and_then(Value::as_bool)) != Some(true) {
        return Err(AppError::new("FORBIDDEN", "Votre compte est désactivé."));
    }
    Ok(user_id)
}

/// `hostLogin`: a session opened from the host's signed link; `None` when the token does not hold.
pub async fn host_login(st: &AppState, token: &str, ip: Option<String>, user_agent: Option<&str>) -> Result<Option<String>, AppError> {
    let Some(claims) = verify(&st.cfg, token) else { return Ok(None) };
    let user_id = user_for(st, &claims).await?;
    let session = open_session(st, &user_id, ip.as_deref(), user_agent).await?;
    audit(st, Some(&Audited::person(&user_id, ip)), "auth.login_host", Some(("user", Some(&user_id))), json!({})).await;
    // Signed in from the host: their rights there are read afresh.
    if let Some(rights) = &st.delegated {
        rights.forget(Some(&user_id));
    }
    Ok(Some(session))
}

/// `actorFromHost`: the person the host calls for, as a bearer on the API and MCP.
pub async fn actor_from_host(st: &AppState, token: &str, ip: Option<String>) -> Result<Option<Actor>, AppError> {
    let Some(claims) = verify(&st.cfg, token) else { return Ok(None) };
    let user_id = user_for(st, &claims).await?;
    let snap = st.snapshot().await?;
    let workspace_id = workspace_for(&snap, &user_id, None);
    let mut actor = Actor::new(user_id, workspace_id, Via::Token);
    actor.surfaces = Some(vec!["rest".into(), "mcp".into()]);
    actor.ip = ip;
    Ok(Some(actor))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

    fn grant(user: &str) -> ReaderLoad {
        ReaderLoad { grant: Some(ReaderGrant { user: user.into(), password: "p".into(), reach: Arc::default() }), ttl_ms: 60_000.0 }
    }

    struct Setup {
        cache: Arc<ReaderCache>,
        calls: Arc<AtomicUsize>,
        clock: Arc<AtomicU64>,
    }

    impl Setup {
        fn advance(&self, ms: u64) {
            self.clock.fetch_add(ms, Ordering::SeqCst);
        }
    }

    fn setup(load: impl Fn(usize) -> Result<ReaderLoad, String> + Send + Sync + 'static) -> Setup {
        let calls = Arc::new(AtomicUsize::new(0));
        let clock = Arc::new(AtomicU64::new(1_000_000));
        let (c, k) = (calls.clone(), clock.clone());
        let load = Arc::new(load);
        let loader: Loader = Arc::new(move |_id| {
            let n = c.fetch_add(1, Ordering::SeqCst) + 1;
            let load = load.clone();
            async move {
                tokio::task::yield_now().await;
                load(n)
            }
            .boxed()
        });
        let opts = ReaderCacheOptions {
            now: Arc::new(move || k.load(Ordering::SeqCst) as f64),
            grace_ms: 10_000.0,
            failure_ttl_ms: 5_000.0,
            max_entries: 5_000,
        };
        Setup { cache: ReaderCache::new(loader, opts), calls, clock }
    }

    async fn settle(cache: &ReaderCache, user: &str, want: &str) {
        for _ in 0..100 {
            if cache.peek(user).flatten().is_some_and(|g| g.user == want) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("jamais {want}");
    }

    #[tokio::test]
    async fn keeps_rights_for_their_ttl_serves_them_a_grace_then_fetches_again() {
        let s = setup(|n| Ok(grant(&format!("r{n}"))));
        assert!(s.cache.peek("u").is_none());
        assert_eq!(s.cache.get("u").await.unwrap().user, "r1");
        s.advance(59_000);
        assert_eq!(s.cache.get("u").await.unwrap().user, "r1");
        assert_eq!(s.calls.load(Ordering::SeqCst), 1);
        // Expired, within the grace: the kept rights answer while new ones are fetched.
        s.advance(2_000);
        assert_eq!(s.cache.get("u").await.unwrap().user, "r1");
        settle(&s.cache, "u", "r2").await;
        // Past ttl and grace: nothing known, fetched again.
        s.advance(75_000);
        assert!(s.cache.peek("u").is_none());
        assert_eq!(s.cache.get("u").await.unwrap().user, "r3");
    }

    #[tokio::test]
    async fn asks_the_host_once_for_simultaneous_questions() {
        let s = setup(|_| Ok(grant("r")));
        let (a, b, c) = tokio::join!(s.cache.get("u"), s.cache.get("u"), s.cache.get("u"));
        assert!(a.is_some() && b.is_some() && c.is_some());
        assert_eq!(s.calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn leaves_the_person_without_the_source_a_moment_when_the_host_fails() {
        let fail = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let f = fail.clone();
        let s = setup(move |_| if f.load(Ordering::SeqCst) { Err("down".into()) } else { Ok(grant("r")) });
        assert!(s.cache.get("u").await.is_none());
        assert_eq!(s.cache.peek("u"), Some(None));
        fail.store(false, Ordering::SeqCst);
        s.advance(4_000);
        assert!(s.cache.get("u").await.is_none());
        s.advance(2_000);
        assert_eq!(s.cache.get("u").await.unwrap().user, "r");
        assert_eq!(s.calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn forgets_one_person_on_demand() {
        let s = setup(|_| Ok(grant("r")));
        s.cache.get("u").await;
        s.cache.forget(Some("u"));
        assert!(s.cache.peek("u").is_none());
        s.cache.get("u").await;
        assert_eq!(s.calls.load(Ordering::SeqCst), 2);
        let _ = &s.clock;
    }

    #[test]
    fn reads_the_hosts_list_lower_cased() {
        let reach = reach_of(Some(&json!([
            { "schema": "Atelier", "tables": { "Clients": ["ID", "nom"] } },
            { "label": "sans schéma" },
            { "schema": "atelier", "tables": { "Factures": null } },
        ])));
        let atelier = &reach.schemas["atelier"];
        assert_eq!(reach.schemas.len(), 1);
        assert_eq!(atelier["clients"], HashSet::from(["id".to_string(), "nom".to_string()]));
        assert!(atelier["factures"].is_empty());
        assert_eq!(ttl_ms_of(None), 300_000.0);
        assert_eq!(ttl_ms_of(Some(&json!(3))), 10_000.0);
        assert_eq!(ttl_ms_of(Some(&json!("120"))), 120_000.0);
    }

    #[test]
    fn tells_the_statements_that_cite_a_catalog() {
        assert!(mentions_catalog("SELECT * FROM erp.atelier.clients", "erp"));
        assert!(mentions_catalog(r#"select * from "ERP"."atelier".clients"#, "erp"));
        assert!(!mentions_catalog("SELECT erp_total FROM boutique.public.erp", "erp"));
        assert!(!mentions_catalog("SELECT 1 FROM x.myerp.t", "erp"));
    }

    #[test]
    fn reads_the_person_out_of_a_trino_identity() {
        let id = "0b8f8c52-5f7e-4c2b-9d6e-0a1b2c3d4e5f";
        assert_eq!(person_of(&format!("{id}@1c8f8c52-5f7e-4c2b-9d6e-0a1b2c3d4e5f")), Some(id));
        assert_eq!(person_of("eodia-service"), None);
        assert_eq!(person_of("embed-abc"), None);
    }

    #[test]
    fn signs_and_checks_the_hosts_tokens() {
        let host = HostApp { secret: b"0123456789abcdef0123456789abcdef".to_vec(), issuer: "basedb".into(), access_url: None, public_url: None };
        let now = 1_700_000_000.0;
        let t = host_token(&host, "s-1", now);
        let back = verify_payload_at(&host.secret, SELF, &t, now, 60.0);
        // Ours are for the host (`aud=basedb`): this instance would not take them for its own.
        assert!(back.is_none());
        let sign = |payload: Value| {
            let h = b64url(br#"{"alg":"HS256"}"#);
            let p = b64url(payload.to_string().as_bytes());
            format!("{h}.{p}.{}", b64url(&hmac_sha256(&host.secret, format!("{h}.{p}").as_bytes())))
        };
        let service = json!({ "iss": "basedb", "aud": "insights", "scope": "source", "iat": now - 5.0, "exp": now + 60.0 });
        assert!(is_host_service_token_at(&host, &sign(service.clone()), now));
        assert!(!is_host_service_token_at(&host, &sign(service.clone()), now + 6.0 * 60.0));
        let mut other = service;
        other["scope"] = json!("login");
        assert!(!is_host_service_token_at(&host, &sign(other), now));
    }
}
