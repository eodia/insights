//! L'état partagé du serveur : configuration, catalogue PostgreSQL, instantané des droits,
//! clients HTTP (Trino et l'API Node en clair, HTTPS sortant avec les racines du magasin
//! Windows), exécutions en cours, et un emplacement par crate de domaine ([`AppState::ext`])
//! pour qu'un lot garde son propre état sans modifier le socle.

use crate::actor::Actor;
use crate::config::Config;
use crate::error::{internal, AppError};
use crate::host::{host_rights, ReaderCache};
use crate::snapshot::{AccessCache, ReachLookup, Snapshot};
use deadpool_postgres::{Manager, ManagerConfig, Pool, RecyclingMethod};
use futures_util::future::BoxFuture;
use hyper_util::client::legacy::{connect::HttpConnector, Client};
use hyper_util::rt::TokioExecutor;
use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tokio_postgres::NoTls;
use tokio_util::sync::CancellationToken;

pub type HttpClient = Client<HttpConnector, axum::body::Body>;

/// An execution the interface may cancel (`/api/v1/query/cancel`), as `core.running`.
pub struct Running {
    pub cancel: CancellationToken,
    pub query_id: Arc<Mutex<Option<String>>>,
}

/// basedb's rights of a person (`core.basedb`, `basedb/reader.ts`), plugged in by the crate that
/// ports them. Without it, every decision about a basedb base refuses (`decide.rs`, fail-closed).
pub trait BasedbRights: Send + Sync {
    /// `core.basedbRights(actor)`: their rights known before any decision — waits 2 s at most.
    fn ensure<'a>(&'a self, actor: &'a Actor) -> BoxFuture<'a, ()>;
    /// Asked again next time (a new basedb person, a new sign-in).
    fn forget(&self, user_id: &str);
    /// `engine.credentialsFor`: the extra credentials a person's statement carries.
    fn credentials<'a>(&'a self, user: &'a str, sql: &'a str) -> BoxFuture<'a, Option<Vec<(String, String)>>>;
    /// `refreshBasedbSourceSoon`: basedb's bases brought up to date, in the background.
    fn refresh_source_soon(&self) {}
}

pub struct AppState {
    pub cfg: Config,
    pub pool: Pool,
    pub cache: AccessCache,
    /// Plain HTTP/1 client: Trino, the Node API.
    pub http: HttpClient,
    /// HTTPS client (rustls, roots of the system store — the corporate proxy's included).
    pub https: reqwest::Client,
    /// Keyed `userId:executionId`.
    pub running: Mutex<HashMap<String, Running>>,
    ext: Mutex<HashMap<TypeId, Arc<dyn Any + Send + Sync>>>,
    basedb: OnceLock<Arc<dyn BasedbRights>>,
    /// The people's rights on the host's source, when it says where to ask (`HOST_ACCESS_URL`).
    pub delegated: Option<Arc<ReaderCache>>,
}

pub type Shared = Arc<AppState>;

/// The catalog's pool, as `Db`: `search_path` on the schema, 16 connections.
pub fn pool(cfg: &Config) -> Result<Pool, String> {
    let mut pg: tokio_postgres::Config = cfg.database_url.parse().map_err(|e| format!("DATABASE_URL invalide : {e}"))?;
    pg.options(format!("-c search_path={},public", cfg.database_schema));
    pg.application_name("eodia-server");
    pg.connect_timeout(Duration::from_secs(10));
    let manager = Manager::from_config(pg, NoTls, ManagerConfig { recycling_method: RecyclingMethod::Fast });
    Pool::builder(manager).max_size(16).build().map_err(|e| e.to_string())
}

pub fn http_client() -> HttpClient {
    let mut connector = HttpConnector::new();
    connector.set_nodelay(true);
    connector.set_keepalive(Some(Duration::from_secs(60)));
    Client::builder(TokioExecutor::new()).pool_idle_timeout(Duration::from_secs(30)).build(connector)
}

pub fn https_client() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent("eodia-insights")
        .connect_timeout(Duration::from_secs(15))
        .build()
        .expect("client HTTPS")
}

impl AppState {
    pub fn new(cfg: Config) -> Result<Shared, String> {
        let db = pool(&cfg)?;
        let https = https_client();
        let cache = AccessCache::new(db.clone());
        let delegated = cfg.host_app.clone().filter(|h| h.access_url.is_some()).map(|h| host_rights(db.clone(), https.clone(), h));
        if let Some(rights) = delegated.clone() {
            cache.set_reach(ReachLookup::new(move |id| rights.peek(id).flatten().map(|g| g.reach.clone())));
        }
        Ok(Arc::new(AppState {
            cache,
            pool: db,
            http: http_client(),
            https,
            delegated,
            running: Mutex::new(HashMap::new()),
            ext: Mutex::new(HashMap::new()),
            basedb: OnceLock::new(),
            cfg,
        }))
    }

    /// A catalog connection from the pool.
    pub async fn db(&self) -> Result<deadpool_postgres::Object, AppError> {
        self.pool.get().await.map_err(internal)
    }

    /// `core.snapshot()`: the permission snapshot, reloaded when stale.
    pub async fn snapshot(&self) -> Result<Arc<Snapshot>, AppError> {
        self.cache.get().await.map_err(internal)
    }

    /// `core.changed()`: after any change of users, groups, sources, structure or permissions.
    pub fn changed(&self) {
        self.cache.invalidate();
    }

    /// The state a crate keeps for itself, made on first use: `st.ext::<MyState>()`.
    pub fn ext<T: Default + Send + Sync + 'static>(&self) -> Arc<T> {
        let mut map = self.ext.lock().unwrap();
        let entry = map.entry(TypeId::of::<T>()).or_insert_with(|| Arc::new(T::default()) as Arc<dyn Any + Send + Sync>);
        entry.clone().downcast::<T>().expect("ext")
    }

    /// Plugs basedb's rights in (once).
    pub fn set_basedb_rights(&self, rights: Arc<dyn BasedbRights>) -> bool {
        self.basedb.set(rights).is_ok()
    }

    pub fn basedb_rights(&self) -> Option<&Arc<dyn BasedbRights>> {
        self.basedb.get()
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Counter(Mutex<u32>);

    #[tokio::test]
    async fn keeps_one_ext_per_type() {
        let cfg = crate::config::load_from(|_| None, None);
        let st = AppState::new(cfg).unwrap();
        *st.ext::<Counter>().0.lock().unwrap() += 1;
        *st.ext::<Counter>().0.lock().unwrap() += 1;
        assert_eq!(*st.ext::<Counter>().0.lock().unwrap(), 2);
    }
}
