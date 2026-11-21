//! L'instantané des permissions (`packages/core/src/access/snapshot.ts`) : tout ce que les
//! décisions lisent, chargé en mémoire en une fois, rechargé au plus tard toutes les 30 s — et
//! dès qu'une écriture a pu changer des droits.

use deadpool_postgres::Pool;
use indexmap::{IndexMap, IndexSet};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Mutex as AsyncMutex;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum DataAccess {
    None,
    Restricted,
    Read,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ColumnAccess {
    Hidden,
    Masked,
    Read,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum QueryLevel {
    None,
    Builder,
    Sql,
    Native,
}

impl DataAccess {
    pub fn parse(s: &str) -> Self {
        match s {
            "read" => Self::Read,
            "restricted" => Self::Restricted,
            _ => Self::None,
        }
    }
}
impl ColumnAccess {
    pub fn parse(s: &str) -> Self {
        match s {
            "read" => Self::Read,
            "masked" => Self::Masked,
            _ => Self::Hidden,
        }
    }
}
impl QueryLevel {
    pub fn parse(s: &str) -> Self {
        match s {
            "builder" => Self::Builder,
            "sql" => Self::Sql,
            "native" => Self::Native,
            _ => Self::None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Builder => "builder",
            Self::Sql => "sql",
            Self::Native => "native",
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct SnapUser {
    pub id: String,
    pub email: String,
    pub name: String,
    pub active: bool,
    pub home: Option<String>,
    /// In insertion order, as a JS `Set`: the order decides which mask applies first.
    pub groups: IndexSet<String>,
    pub attributes: HashMap<String, String>,
    pub workspace: Option<String>,
}

#[derive(Clone, Debug)]
pub struct SnapWorkspace {
    pub id: String,
    pub all_group: String,
    pub archived: bool,
}

#[derive(Clone, Debug)]
pub struct SnapDatasource {
    pub id: String,
    pub catalog: String,
    pub engine: String,
    pub native_sql: bool,
    pub schemas: Option<HashSet<String>>,
    pub view_owners: HashSet<String>,
    pub internal: bool,
    pub workspace: String,
    pub workspaces: HashSet<String>,
    /// basedb's bases (`options.basedb`), the former name of `delegated`: kept for the crates
    /// that read it; decisions read `delegated`.
    pub basedb: bool,
    /// Kept by the host application (`options.delegated`, `host/source.ts`): read from every
    /// space, by whom the host lets read it and nobody else — its rights, not this instance's
    /// groups, decide.
    pub delegated: bool,
}

/// What the host lets a person read (`host.rs`): schema → table → columns, lower-cased.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DelegatedReach {
    pub schemas: IndexMap<String, IndexMap<String, HashSet<String>>>,
}

type ReachFn = dyn Fn(&str) -> Option<Arc<DelegatedReach>> + Send + Sync;

/// `snap.delegatedReach`: a person's reach at the host, by application user id, as known now.
#[derive(Clone, Default)]
pub struct ReachLookup(pub Option<Arc<ReachFn>>);

impl ReachLookup {
    pub fn new(f: impl Fn(&str) -> Option<Arc<DelegatedReach>> + Send + Sync + 'static) -> Self {
        Self(Some(Arc::new(f)))
    }
    pub fn get(&self, user_id: &str) -> Option<Arc<DelegatedReach>> {
        self.0.as_ref().and_then(|f| f(user_id))
    }
}

impl std::fmt::Debug for ReachLookup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_some() { "ReachLookup(host)" } else { "ReachLookup(none)" })
    }
}

#[derive(Clone, Debug)]
pub struct SnapColumn {
    pub id: String,
    pub name: String,
    pub data_type: String,
}

#[derive(Clone, Debug)]
pub struct SnapTable {
    pub id: String,
    pub datasource: String,
    pub schema: String,
    pub name: String,
    pub columns: HashMap<String, SnapColumn>,
}

#[derive(Clone, Debug)]
pub struct SnapDataPermission {
    pub datasource: String,
    pub schema: Option<String>,
    pub table: Option<String>,
    pub access: DataAccess,
}

#[derive(Clone, Debug)]
pub struct RowCondition {
    pub column: String,
    pub op: String,
    pub values: Vec<Value>,
}

#[derive(Clone, Debug)]
pub struct SnapRowPolicy {
    pub any: bool,
    pub conditions: Vec<RowCondition>,
}

#[derive(Clone, Debug)]
pub struct ColumnRule {
    pub access: ColumnAccess,
    pub mask: Option<String>,
}

#[derive(Debug, Default)]
pub struct Snapshot {
    pub admin_group: String,
    pub users: HashMap<String, SnapUser>,
    pub workspaces: IndexMap<String, SnapWorkspace>,
    /// Person → space → role, in row order.
    pub members: HashMap<String, IndexMap<String, String>>,
    pub group_workspace: HashMap<String, Option<String>>,
    /// The identities `person@space` already worked out (`userOf`).
    pub principals: Mutex<HashMap<String, Option<Arc<SnapUser>>>>,
    pub rights: HashMap<String, HashSet<String>>,
    pub datasources: IndexMap<String, SnapDatasource>,
    /// Catalog → source id.
    pub by_catalog: HashMap<String, String>,
    pub tables: HashMap<String, SnapTable>,
    /// `catalog.schema.table`, lower-cased → table id.
    pub table_by_name: HashMap<String, String>,
    pub data_permissions: HashMap<String, Vec<SnapDataPermission>>,
    pub query_permissions: HashMap<String, HashMap<String, QueryLevel>>,
    pub column_rules: HashMap<String, HashMap<String, ColumnRule>>,
    pub row_policies: HashMap<String, HashMap<String, SnapRowPolicy>>,
    /// The people's reach at the host (`delegatedReach`), read live: none without a host.
    pub delegated_reach: ReachLookup,
}

pub fn table_key(catalog: &str, schema: &str, table: &str) -> String {
    format!("{catalog}.{schema}.{table}").to_lowercase()
}

// ── Visiteurs d'une intégration signée (`core.registerVirtualUser`) ─────────────

type VirtualUsers = Mutex<HashMap<String, (Arc<SnapUser>, Instant)>>;
static VIRTUAL_USERS: std::sync::LazyLock<VirtualUsers> = std::sync::LazyLock::new(Default::default);

/// A person the catalogue does not know (an embed's visitor), known by [`crate::decide::user_of`]
/// for `ttl`: their groups and attributes are the signed token's.
pub fn register_virtual_user(user: SnapUser, ttl: Duration) {
    let now = Instant::now();
    let mut map = VIRTUAL_USERS.lock().unwrap();
    map.retain(|_, (_, until)| *until > now);
    map.insert(user.id.clone(), (Arc::new(user), now + ttl));
}

/// A visitor registered and not expired.
pub fn virtual_user(id: &str) -> Option<Arc<SnapUser>> {
    let map = VIRTUAL_USERS.lock().unwrap();
    map.get(id).filter(|(_, until)| *until > Instant::now()).map(|(u, _)| u.clone())
}

/// `sourceSchemas` of `@eodia/contracts`: a MySQL source kept to its « Base de données ».
pub fn source_schemas(engine: &str, config: &Value) -> Option<HashSet<String>> {
    if engine != "mysql" {
        return None;
    }
    let raw = match config.get("database") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
    };
    let set: HashSet<String> = raw.split(',').map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty()).collect();
    if set.is_empty() {
        None
    } else {
        Some(set)
    }
}

fn str_list(v: Option<&Value>) -> Vec<String> {
    v.and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
        .unwrap_or_default()
}

pub async fn load_snapshot(pool: &Pool) -> Result<Snapshot, String> {
    let client = pool.get().await.map_err(|e| e.to_string())?;
    let q = |sql: &'static str| {
        let client = &client;
        async move { client.query(sql, &[]).await.map_err(|e| e.to_string()) }
    };
    // One connection, pipelined: tokio-postgres sends the 15 statements without waiting.
    let (groups, users, members, attributes, rights, sources, tables, columns, data, query, cols, rows, spaces, roles, shares) = tokio::try_join!(
        q("SELECT id::text, kind, workspace_id::text FROM user_group"),
        q("SELECT id::text, email::text, name, active, workspace_id::text FROM app_user"),
        q("SELECT group_id::text, user_id::text FROM group_member"),
        q("SELECT user_id::text, key, value FROM user_attribute"),
        q("SELECT group_id::text, right_name::text FROM admin_right"),
        q("SELECT id::text, catalog, engine::text, config::jsonb, options::jsonb, workspace_id::text FROM datasource"),
        q("SELECT id::text, datasource_id::text, schema_name, name FROM db_table WHERE status = 'active'"),
        q("SELECT c.id::text, c.table_id::text, c.name, c.data_type FROM db_column c JOIN db_table t ON t.id = c.table_id WHERE c.status = 'active' AND t.status = 'active'"),
        q("SELECT group_id::text, datasource_id::text, schema_name, table_id::text, access::text FROM data_permission"),
        q("SELECT group_id::text, datasource_id::text, level::text FROM query_permission"),
        q("SELECT group_id::text, column_id::text, access::text, mask FROM column_permission"),
        q("SELECT group_id::text, table_id::text, match::text, conditions::jsonb FROM row_policy"),
        q("SELECT id::text, archived FROM workspace"),
        q("SELECT workspace_id::text, user_id::text, role::text FROM workspace_member"),
        q("SELECT datasource_id::text, workspace_id::text FROM datasource_share"),
    )?;

    let mut s = Snapshot::default();
    let group_rows: Vec<(String, String, Option<String>)> = groups.iter().map(|r| (r.get(0), r.get(1), r.get(2))).collect();
    s.admin_group = group_rows.iter().find(|g| g.1 == "admin").map(|g| g.0.clone()).unwrap_or_default();
    for (id, _, ws) in &group_rows {
        s.group_workspace.insert(id.clone(), ws.clone());
    }
    for r in &spaces {
        let id: String = r.get(0);
        let all = group_rows.iter().find(|g| g.1 == "all" && g.2.as_deref() == Some(id.as_str()));
        s.workspaces.insert(id.clone(), SnapWorkspace { id, all_group: all.map(|g| g.0.clone()).unwrap_or_default(), archived: r.get(1) });
    }
    for r in &roles {
        s.members.entry(r.get::<_, String>(1)).or_default().insert(r.get(0), r.get(2));
    }

    let mut member_of: HashMap<String, IndexSet<String>> = HashMap::new();
    for r in &members {
        member_of.entry(r.get::<_, String>(1)).or_default().insert(r.get(0));
    }
    let mut attrs_of: HashMap<String, HashMap<String, String>> = HashMap::new();
    for r in &attributes {
        attrs_of.entry(r.get::<_, String>(0)).or_default().insert(r.get(1), r.get(2));
    }
    for r in &users {
        let id: String = r.get(0);
        s.users.insert(
            id.clone(),
            SnapUser {
                email: r.get(1),
                name: r.get(2),
                active: r.get(3),
                home: r.get(4),
                groups: member_of.remove(&id).unwrap_or_default(),
                attributes: attrs_of.remove(&id).unwrap_or_default(),
                workspace: None,
                id,
            },
        );
    }

    let mut shared_with: HashMap<String, Vec<String>> = HashMap::new();
    for r in &shares {
        shared_with.entry(r.get::<_, String>(0)).or_default().push(r.get(1));
    }
    let mut dependencies: Vec<(Vec<String>, Vec<String>)> = Vec::new();
    for r in &sources {
        let id: String = r.get(0);
        let engine: String = r.get(2);
        let config: Option<Value> = r.get(3);
        let options: Option<Value> = r.get(4);
        let options = options.unwrap_or(Value::Null);
        let workspace: Option<String> = r.get(5);
        let workspace = workspace.unwrap_or_default();
        let mut workspaces: HashSet<String> = HashSet::from([workspace.clone()]);
        workspaces.extend(shared_with.get(&id).cloned().unwrap_or_default());
        let owners = str_list(options.get("view_owners"));
        dependencies.push((str_list(options.get("dependencies")), owners.clone()));
        let d = SnapDatasource {
            catalog: r.get(1),
            native_sql: options.get("native_sql") != Some(&Value::Bool(false)),
            schemas: source_schemas(&engine, config.as_ref().unwrap_or(&Value::Null)),
            view_owners: owners.into_iter().collect(),
            internal: options.get("internal") == Some(&Value::Bool(true)),
            basedb: options.get("basedb") == Some(&Value::Bool(true)),
            delegated: options.get("delegated") == Some(&Value::Bool(true)),
            engine,
            workspace,
            workspaces,
            id: id.clone(),
        };
        s.by_catalog.insert(d.catalog.clone(), id.clone());
        s.datasources.insert(id, d);
    }
    // The owners a source allows read its technical catalogs too: its views go through them.
    for (deps, owners) in dependencies {
        for dep in deps {
            if let Some(target) = s.datasources.get_mut(&dep) {
                if target.internal {
                    target.view_owners.extend(owners.iter().cloned());
                }
            }
        }
    }

    let mut cols_of: HashMap<String, HashMap<String, SnapColumn>> = HashMap::new();
    for r in &columns {
        let name: String = r.get(2);
        cols_of
            .entry(r.get::<_, String>(1))
            .or_default()
            .insert(name.to_lowercase(), SnapColumn { id: r.get(0), name, data_type: r.get(3) });
    }
    for r in &tables {
        let id: String = r.get(0);
        let datasource: String = r.get(1);
        let Some(ds) = s.datasources.get(&datasource) else { continue };
        let schema: String = r.get(2);
        let name: String = r.get(3);
        s.table_by_name.insert(table_key(&ds.catalog, &schema, &name), id.clone());
        let columns = cols_of.remove(&id).unwrap_or_default();
        s.tables.insert(id.clone(), SnapTable { id, datasource, schema, name, columns });
    }

    for r in &rights {
        s.rights.entry(r.get::<_, String>(0)).or_default().insert(r.get(1));
    }
    for r in &data {
        let access: String = r.get(4);
        s.data_permissions.entry(r.get::<_, String>(0)).or_default().push(SnapDataPermission {
            datasource: r.get(1),
            schema: r.get(2),
            table: r.get(3),
            access: DataAccess::parse(&access),
        });
    }
    for r in &query {
        let level: String = r.get(2);
        s.query_permissions.entry(r.get::<_, String>(0)).or_default().insert(r.get(1), QueryLevel::parse(&level));
    }
    for r in &cols {
        let access: String = r.get(2);
        s.column_rules
            .entry(r.get::<_, String>(0))
            .or_default()
            .insert(r.get(1), ColumnRule { access: ColumnAccess::parse(&access), mask: r.get(3) });
    }
    for r in &rows {
        let m: String = r.get(2);
        let conditions: Option<Value> = r.get(3);
        let conditions = conditions
            .and_then(|c| c.as_array().cloned())
            .unwrap_or_default()
            .into_iter()
            .map(|c| RowCondition {
                column: c.get("column").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                op: c.get("op").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                values: c.get("values").and_then(|x| x.as_array()).cloned().unwrap_or_default(),
            })
            .collect();
        s.row_policies
            .entry(r.get::<_, String>(0))
            .or_default()
            .insert(r.get(1), SnapRowPolicy { any: m == "any", conditions });
    }
    Ok(s)
}

/// Holds the current snapshot; a reload is coalesced when several requests need one at once.
pub struct AccessCache {
    pool: Pool,
    max_age: Duration,
    current: std::sync::RwLock<Option<(Arc<Snapshot>, Instant)>>,
    stale: std::sync::atomic::AtomicBool,
    loading: AsyncMutex<()>,
    reach: std::sync::OnceLock<ReachLookup>,
}

impl AccessCache {
    pub fn new(pool: Pool) -> Self {
        Self {
            pool,
            max_age: Duration::from_secs(30),
            current: std::sync::RwLock::new(None),
            stale: std::sync::atomic::AtomicBool::new(true),
            loading: AsyncMutex::new(()),
            reach: std::sync::OnceLock::new(),
        }
    }

    /// The people's reach at the host, given to every snapshot loaded from now on (once).
    pub fn set_reach(&self, reach: ReachLookup) {
        let _ = self.reach.set(reach);
        self.invalidate();
    }

    pub fn invalidate(&self) {
        self.stale.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    fn fresh(&self) -> Option<Arc<Snapshot>> {
        if self.stale.load(std::sync::atomic::Ordering::SeqCst) {
            return None;
        }
        let guard = self.current.read().unwrap();
        guard.as_ref().filter(|(_, at)| at.elapsed() < self.max_age).map(|(s, _)| s.clone())
    }

    pub async fn get(&self) -> Result<Arc<Snapshot>, String> {
        if let Some(s) = self.fresh() {
            return Ok(s);
        }
        let _one = self.loading.lock().await;
        if let Some(s) = self.fresh() {
            return Ok(s);
        }
        self.stale.store(false, std::sync::atomic::Ordering::SeqCst);
        match load_snapshot(&self.pool).await {
            Ok(mut s) => {
                s.delegated_reach = self.reach.get().cloned().unwrap_or_default();
                let s = Arc::new(s);
                *self.current.write().unwrap() = Some((s.clone(), Instant::now()));
                Ok(s)
            }
            Err(e) => {
                self.stale.store(true, std::sync::atomic::Ordering::SeqCst);
                Err(e)
            }
        }
    }
}
