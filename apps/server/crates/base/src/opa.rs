//! L'endpoint qui imite OPA (`packages/core/src/access/opa.ts`) : Trino envoie chaque question
//! d'autorisation (`{ input: … }`) et attend `{ result: … }`. Les réponses viennent de `decide`.

use crate::decide::*;
use crate::rows::kind_of_trino_type;
use crate::snapshot::{table_key, ColumnAccess, DataAccess, SnapTable, Snapshot};
use serde_json::{json, Value};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

/// Operations a person may perform: Trino is read-only for people.
const READ_OPERATIONS: [&str; 13] = [
    "ExecuteQuery",
    "AccessCatalog",
    "ShowSchemas",
    "ShowTables",
    "ShowColumns",
    "ShowFunctions",
    "ShowCreateTable",
    "ShowCreateSchema",
    "SelectFromColumns",
    "ExecuteFunction",
    "ExecuteTableFunction",
    "SetCatalogSessionProperty",
    "SetSystemSessionProperty",
];
const SYSTEM_CATALOG: &str = "system";
const INFO_SCHEMA: &str = "information_schema";

// ── Identities Trino asked about that are neither the service nor a person ──────────────────

struct Unknown {
    user: String,
    catalogs: Vec<String>,
    at: u128,
}
const UNKNOWN_KEPT_MS: u128 = 24 * 3_600_000;

fn unknown() -> &'static Mutex<Vec<Unknown>> {
    static U: OnceLock<Mutex<Vec<Unknown>>> = OnceLock::new();
    U.get_or_init(|| Mutex::new(Vec::new()))
}

fn now_ms() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)
}

fn note_unknown(user: &str, catalog: Option<&str>) {
    let now = now_ms();
    let mut list = unknown().lock().unwrap();
    list.retain(|v| now.saturating_sub(v.at) <= UNKNOWN_KEPT_MS);
    let pos = list.iter().position(|e| e.user == user);
    if pos.is_none() && list.len() >= 50 {
        return;
    }
    let mut entry = match pos {
        Some(i) => list.remove(i),
        None => Unknown { user: user.to_string(), catalogs: vec![], at: now },
    };
    entry.at = now;
    if let Some(c) = catalog.filter(|c| !c.is_empty()) {
        if !entry.catalogs.iter().any(|x| x == c) {
            entry.catalogs.push(c.to_string());
        }
    }
    // Re-inserted last, as `Map.set` keeps it in place: the order is the time's, not the map's.
    match pos {
        Some(i) => list.insert(i, entry),
        None => list.push(entry),
    }
}

/// The unknown identities refused lately, those that tried `catalog` (all, without one).
pub fn refused_identities(catalog: Option<&str>) -> Vec<String> {
    refused_entries(catalog).into_iter().map(|(user, _)| user).collect()
}

/// `refusedIdentities` with when each was last refused (milliseconds since the epoch), latest first.
pub fn refused_entries(catalog: Option<&str>) -> Vec<(String, u128)> {
    let list = unknown().lock().unwrap();
    let mut out: Vec<&Unknown> = list
        .iter()
        .filter(|e| catalog.is_none_or(|c| c.is_empty() || e.catalogs.iter().any(|x| x == c) || e.catalogs.is_empty()))
        .collect();
    out.sort_by_key(|e| std::cmp::Reverse(e.at));
    out.into_iter().map(|e| (e.user.clone(), e.at)).collect()
}

// ── Reading the input as JavaScript would ───────────────────────────────────────────────────

/// `a?.b?.c` for a string: `None` when absent or not a string.
fn s<'a>(v: Option<&'a Value>, path: &[&str]) -> Option<&'a str> {
    let mut cur = v?;
    for k in path {
        cur = cur.get(k)?;
    }
    cur.as_str()
}

/// A JS truthy string: present and non-empty.
fn truthy(v: Option<&str>) -> Option<&str> {
    v.filter(|x| !x.is_empty())
}

fn catalog_of(r: Option<&Value>) -> Option<&str> {
    s(r, &["catalog", "name"])
        .or_else(|| s(r, &["schema", "catalogName"]))
        .or_else(|| s(r, &["table", "catalogName"]))
        .or_else(|| s(r, &["column", "catalogName"]))
        .or_else(|| s(r, &["function", "catalogName"]))
}

fn columns_of(t: Option<&Value>) -> Option<Vec<&str>> {
    t?.get("columns")?.as_array().map(|a| a.iter().map(|c| c.as_str().unwrap_or("")).collect())
}

pub struct OpaDecider<'a> {
    snap: &'a Snapshot,
    service_user: &'a str,
}

impl<'a> OpaDecider<'a> {
    pub fn new(snap: &'a Snapshot, service_user: &'a str) -> Self {
        Self { snap, service_user }
    }

    fn identity<'i>(&self, input: &'i Value) -> Option<&'i str> {
        s(Some(input), &["context", "identity", "user"])
    }

    fn is_service(&self, input: &Value) -> bool {
        self.identity(input) == Some(self.service_user)
    }

    fn user_id<'i>(&self, input: &'i Value) -> Option<&'i str> {
        truthy(self.identity(input)).filter(|u| user_of(self.snap, u).is_some())
    }

    fn view_owner<'i>(&self, input: &'i Value) -> Option<&'i str> {
        let u = truthy(self.identity(input))?;
        if self.is_service(input) || user_of(self.snap, u).is_some() {
            return None;
        }
        self.snap.datasources.values().any(|d| d.view_owners.contains(u)).then_some(u)
    }

    fn owner_reads(&self, owner: &str, catalog: Option<&str>) -> bool {
        let Some(catalog) = truthy(catalog) else { return false };
        if catalog == SYSTEM_CATALOG {
            return true;
        }
        self.snap
            .by_catalog
            .get(catalog)
            .and_then(|id| self.snap.datasources.get(id))
            .is_some_and(|d| d.view_owners.contains(owner))
    }

    fn owner_allow(&self, owner: &str, op: &str, r: Option<&Value>) -> bool {
        match op {
            "AccessCatalog" | "ShowSchemas" => self.owner_reads(owner, s(r, &["catalog", "name"])),
            "ShowTables" | "ShowCreateSchema" => self.owner_reads(owner, s(r, &["schema", "catalogName"])),
            "ShowColumns" | "ShowCreateTable" | "SelectFromColumns" | "CreateViewWithSelectFromColumns" => {
                self.owner_reads(owner, s(r, &["table", "catalogName"]))
            }
            "ExecuteFunction" | "ExecuteTableFunction" => {
                let f = r.and_then(|r| r.get("function"));
                if s(f, &["schemaName"]) == Some("system") && s(f, &["functionName"]) == Some("query") {
                    return false;
                }
                let catalog = f.and_then(|f| f.get("catalogName"));
                catalog.is_none() || s(f, &["catalogName"]) == Some(SYSTEM_CATALOG) || self.owner_reads(owner, s(f, &["catalogName"]))
            }
            _ => false,
        }
    }

    fn table(&self, t: Option<&Value>) -> Option<&'a SnapTable> {
        let c = truthy(s(t, &["catalogName"]))?;
        let sc = truthy(s(t, &["schemaName"]))?;
        let n = truthy(s(t, &["tableName"]))?;
        self.snap.table_by_name.get(&table_key(c, sc, n)).and_then(|id| self.snap.tables.get(id))
    }

    fn ds_of(&self, catalog: &str) -> Option<&'a str> {
        self.snap.by_catalog.get(catalog).map(String::as_str)
    }

    fn catalog_ok(&self, user: &str, catalog: Option<&str>) -> bool {
        let Some(catalog) = truthy(catalog) else { return false };
        if catalog == SYSTEM_CATALOG {
            return true;
        }
        self.ds_of(catalog).is_some_and(|ds| datasource_visible(self.snap, user, ds))
    }

    fn schema_ok(&self, user: &str, catalog: Option<&str>, schema: Option<&str>) -> bool {
        let (Some(catalog), Some(schema)) = (truthy(catalog), truthy(schema)) else { return false };
        if catalog == SYSTEM_CATALOG {
            return true;
        }
        if !self.catalog_ok(user, Some(catalog)) {
            return false;
        }
        if schema == INFO_SCHEMA {
            return true;
        }
        self.ds_of(catalog).is_some_and(|ds| schema_visible(self.snap, user, ds, schema))
    }

    fn table_ok(&self, user: &str, t: Option<&Value>) -> bool {
        let (Some(c), Some(sc), Some(_)) =
            (truthy(s(t, &["catalogName"])), truthy(s(t, &["schemaName"])), truthy(s(t, &["tableName"])))
        else {
            return false;
        };
        if c == SYSTEM_CATALOG {
            return true;
        }
        if !self.catalog_ok(user, Some(c)) {
            return false;
        }
        if sc == INFO_SCHEMA {
            return true;
        }
        let Some(ds) = self.ds_of(c) else { return false };
        // A delegated source's tables are known by name to the host, synchronised here or not.
        let name = truthy(s(t, &["tableName"]));
        if let Some(sees) = delegated_sees(self.snap, user, ds, sc, name, None) {
            return sees;
        }
        let known = self.table(t);
        table_access(self.snap, user, ds, sc, known.map(|k| k.id.as_str())).access != DataAccess::None
    }

    fn column_ok(&self, user: &str, t: Option<&Value>, column: &str) -> bool {
        if !self.table_ok(user, t) {
            return false;
        }
        let sc = truthy(s(t, &["schemaName"]));
        let ds = truthy(s(t, &["catalogName"])).and_then(|c| self.ds_of(c));
        if let (Some(ds), Some(sc)) = (ds, sc) {
            if sc != INFO_SCHEMA && self.snap.datasources.get(ds).is_some_and(|d| d.delegated) {
                let name = truthy(s(t, &["tableName"]));
                return delegated_sees(self.snap, user, ds, sc, name, Some(column)) == Some(true);
            }
        }
        let Some(known) = self.table(t) else { return true };
        column_access(self.snap, user, known, column).access != ColumnAccess::Hidden
    }

    /// `opa.policy.uri`: one yes or no.
    pub fn allow(&self, input: &Value) -> bool {
        if self.is_service(input) {
            return true;
        }
        let action = input.get("action");
        let op = s(action, &["operation"]).unwrap_or("");
        let r = action.and_then(|a| a.get("resource"));
        if let Some(owner) = self.view_owner(input) {
            return self.owner_allow(owner, op, r);
        }
        let Some(user) = self.user_id(input) else {
            if let Some(name) = truthy(self.identity(input)) {
                note_unknown(name, catalog_of(r));
            }
            return false;
        };
        match op {
            "ExecuteQuery" => true,
            "ViewQueryOwnedBy" | "KillQueryOwnedBy" => s(r, &["user", "user"]) == Some(user),
            "AccessCatalog" | "ShowSchemas" => self.catalog_ok(user, s(r, &["catalog", "name"])),
            "ShowTables" | "ShowCreateSchema" => {
                self.schema_ok(user, s(r, &["schema", "catalogName"]), s(r, &["schema", "schemaName"]))
            }
            "ShowColumns" | "ShowCreateTable" => self.table_ok(user, r.and_then(|r| r.get("table"))),
            "SelectFromColumns" => {
                let t = r.and_then(|r| r.get("table")).filter(|t| !t.is_null());
                if t.is_none() || !self.table_ok(user, t) {
                    return false;
                }
                columns_of(t).unwrap_or_default().iter().all(|c| self.column_ok(user, t, c))
            }
            "ExecuteFunction" | "ExecuteTableFunction" => {
                let f = r.and_then(|r| r.get("function"));
                let catalog = s(f, &["catalogName"]);
                if let Some(c) = truthy(catalog) {
                    if c != SYSTEM_CATALOG && s(f, &["schemaName"]) == Some("system") && s(f, &["functionName"]) == Some("query") {
                        return self.ds_of(c).is_some_and(|ds| native_allowed(self.snap, user, ds));
                    }
                }
                f.and_then(|f| f.get("catalogName")).is_none() || catalog == Some(SYSTEM_CATALOG) || self.catalog_ok(user, catalog)
            }
            _ => READ_OPERATIONS.contains(&op) && op.starts_with("Set"),
        }
    }

    /// `opa.policy.batched-uri`: the indexes of what the person may see.
    pub fn batch(&self, input: &Value) -> Vec<usize> {
        let action = input.get("action");
        let resources: &[Value] = action
            .and_then(|a| a.get("filterResources"))
            .and_then(|r| r.as_array())
            .map(|v| v.as_slice())
            .unwrap_or(&[]);
        let op = s(action, &["operation"]).unwrap_or("");
        let first_table = resources.first().and_then(|r| r.get("table"));
        if self.is_service(input) {
            if op == "FilterColumns" && resources.len() == 1 {
                return (0..columns_of(first_table).map(|c| c.len()).unwrap_or(0)).collect();
            }
            return (0..resources.len()).collect();
        }
        if let Some(owner) = self.view_owner(input) {
            if op == "FilterColumns" && resources.len() == 1 {
                if let Some(cols) = columns_of(first_table) {
                    return if self.owner_reads(owner, s(first_table, &["catalogName"])) { (0..cols.len()).collect() } else { vec![] };
                }
            }
            return resources
                .iter()
                .enumerate()
                .filter(|(_, r)| op.starts_with("Filter") && op != "FilterViewQueryOwnedBy" && self.owner_reads(owner, catalog_of(Some(r))))
                .map(|(i, _)| i)
                .collect();
        }
        let Some(user) = self.user_id(input) else {
            if let Some(name) = truthy(self.identity(input)) {
                note_unknown(name, catalog_of(resources.first()));
            }
            return vec![];
        };
        if op == "FilterColumns" && resources.len() == 1 {
            if let Some(cols) = columns_of(first_table) {
                return cols.iter().enumerate().filter(|(_, c)| self.column_ok(user, first_table, c)).map(|(i, _)| i).collect();
            }
        }
        let mut out = vec![];
        for (i, r) in resources.iter().enumerate() {
            let r = Some(r);
            let t = r.and_then(|r| r.get("table"));
            let ok = match op {
                "FilterCatalogs" => self.catalog_ok(user, s(r, &["catalog", "name"])),
                "FilterSchemas" => self.schema_ok(user, s(r, &["schema", "catalogName"]), s(r, &["schema", "schemaName"])),
                "FilterTables" => self.table_ok(user, t),
                "FilterColumns" => match columns_of(t) {
                    Some(cols) => cols.iter().all(|c| self.column_ok(user, t, c)),
                    None => self.table_ok(user, t),
                },
                "FilterViewQueryOwnedBy" => s(r, &["user", "user"]) == Some(user),
                "FilterFunctions" => true,
                _ => false,
            };
            if ok {
                out.push(i);
            }
        }
        out
    }

    /// `opa.policy.row-filters-uri`: the conditions Trino adds to every read of a table.
    pub fn row_filters(&self, input: &Value) -> Vec<Value> {
        if self.is_service(input) || self.view_owner(input).is_some() {
            return vec![];
        }
        let Some(user) = self.user_id(input) else { return vec![json!({ "expression": "FALSE" })] };
        let Some(known) = self.table(input.get("action").and_then(|a| a.get("resource")).and_then(|r| r.get("table"))) else {
            return vec![];
        };
        match row_filter(self.snap, user, known) {
            None => vec![],
            Some(f) => vec![json!({ "expression": f })],
        }
    }

    /// `opa.policy.batch-column-masking-uri`: the masked columns and what replaces them.
    pub fn column_masks(&self, input: &Value) -> Vec<Value> {
        if self.is_service(input) || self.view_owner(input).is_some() {
            return vec![];
        }
        let user = self.user_id(input);
        let resources = input
            .get("action")
            .and_then(|a| a.get("filterResources"))
            .and_then(|r| r.as_array())
            .map(|v| v.as_slice())
            .unwrap_or(&[]);
        let mut out = vec![];
        for (index, r) in resources.iter().enumerate() {
            let c = r.get("column");
            let Some(name) = truthy(s(c, &["columnName"])) else { continue };
            let (Some(known), Some(user)) = (self.table(c), user) else { continue };
            let decision = column_access(self.snap, user, known, name);
            if decision.access != ColumnAccess::Masked {
                continue;
            }
            let ty = s(c, &["columnType"])
                .map(String::from)
                .or_else(|| known.columns.get(&name.to_lowercase()).map(|k| k.data_type.clone()))
                .unwrap_or_else(|| "varchar".into());
            let expression = decision.mask.unwrap_or_else(|| default_mask(name, &ty));
            out.push(json!({ "index": index, "viewExpression": { "expression": expression } }));
        }
        out
    }
}

/// What a masked column shows by default: its end hidden for a text, NULL otherwise.
fn default_mask(column: &str, ty: &str) -> String {
    if kind_of_trino_type(ty) == "text" {
        let col = format!("\"{}\"", column.replace('"', "\"\""));
        return format!(
            "CAST(CASE WHEN {col} IS NULL THEN NULL WHEN length({col}) <= 3 THEN '•••' ELSE substr({col}, 1, 2) || '•••' END AS {ty})"
        );
    }
    format!("CAST(NULL AS {ty})")
}

/// `delegatedPersonOf`: the person (application user id) whose rights at the host a question
/// needs — one about a delegated catalog, asked for a person —, to fetch before deciding.
pub fn delegated_person_of(snap: &Snapshot, body: &[u8]) -> Option<String> {
    let body = serde_json::from_slice::<Value>(body).ok()?;
    let input = &body["input"];
    let who = input.pointer("/context/identity/user").and_then(Value::as_str)?;
    let at = who.find('@').filter(|&at| at > 0)?;
    let action = &input["action"];
    let filters = action.get("filterResources").and_then(Value::as_array).cloned().unwrap_or_default();
    let asks = std::iter::once(action.get("resource")).chain(filters.iter().map(Some)).any(|r| {
        catalog_of(r)
            .and_then(|c| snap.by_catalog.get(c))
            .and_then(|ds| snap.datasources.get(ds))
            .is_some_and(|d| d.delegated)
    });
    asks.then(|| who[..at].to_string())
}

/// `POST /internal/opa/:secret/:kind`, as Node answers it.
pub fn answer(snap: &Snapshot, service_user: &str, kind: &str, body: &[u8]) -> Value {
    let body: Value = serde_json::from_slice(body).unwrap_or_else(|_| json!({}));
    let input = match body.get("input") {
        Some(v) if !v.is_null() => v.clone(),
        _ => json!({}),
    };
    let d = OpaDecider::new(snap, service_user);
    match kind {
        "allow" => json!({ "result": d.allow(&input) }),
        "batch" => json!({ "result": d.batch(&input) }),
        "row-filters" => json!({ "result": d.row_filters(&input) }),
        "column-masks" => json!({ "result": d.column_masks(&input) }),
        _ => json!({ "result": false }),
    }
}

/// The tests of `packages/core/test/unit/decide.test.ts`, one for one.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot::*;
    use indexmap::{IndexMap, IndexSet};
    use std::collections::{HashMap, HashSet};
    use std::sync::Arc;

    fn table() -> SnapTable {
        let col = |id: &str, name: &str, t: &str| (name.to_string(), SnapColumn { id: id.into(), name: name.into(), data_type: t.into() });
        SnapTable {
            id: "t-clients".into(),
            datasource: "ds".into(),
            schema: "public".into(),
            name: "clients".into(),
            columns: HashMap::from([col("c-region", "region", "varchar"), col("c-email", "email", "varchar"), col("c-ca", "ca", "decimal(12,2)")]),
        }
    }

    fn in_(user: &str) -> String {
        format!("{user}@w1")
    }
    fn in2(user: &str) -> String {
        format!("{user}@w2")
    }

    fn source(shared: &[&str]) -> SnapDatasource {
        let mut workspaces = HashSet::from(["w1".to_string()]);
        workspaces.extend(shared.iter().map(|s| s.to_string()));
        SnapDatasource {
            id: "ds".into(),
            catalog: "boutique".into(),
            engine: "postgresql".into(),
            native_sql: true,
            schemas: None,
            view_owners: HashSet::new(),
            internal: false,
            workspace: "w1".into(),
            workspaces,
            basedb: false,
            delegated: false,
        }
    }

    fn user(id: &str, email: &str, name: &str, active: bool, groups: &[&str], attrs: &[(&str, &str)]) -> (String, SnapUser) {
        (
            id.into(),
            SnapUser {
                id: id.into(),
                email: email.into(),
                name: name.into(),
                active,
                home: None,
                groups: groups.iter().map(|g| g.to_string()).collect::<IndexSet<_>>(),
                attributes: attrs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
                workspace: None,
            },
        )
    }

    fn perm(access: DataAccess) -> SnapDataPermission {
        SnapDataPermission { datasource: "ds".into(), schema: None, table: None, access }
    }

    fn snapshot_with(ds: SnapDatasource, edit: impl FnOnce(&mut Snapshot)) -> Snapshot {
        let t = table();
        let members = |list: &[(&str, &str)]| list.iter().map(|(w, r)| (w.to_string(), r.to_string())).collect::<IndexMap<_, _>>();
        let mut s = Snapshot {
            admin_group: "g-admin".into(),
            users: HashMap::from([
                user("admin", "a@x", "A", true, &["g-admin"], &[]),
                user("anna", "anna@x", "Anna", true, &["g-region"], &[("region", "Bretagne")]),
                user("bob", "b@x", "Bob", true, &["g-region", "g-direction"], &[("region", "Normandie")]),
                user("nora", "n@x", "Nora", true, &["g-region"], &[]),
                user("off", "o@x", "Off", false, &["g-admin"], &[]),
                user("carl", "c@x", "Carl", true, &["g-care"], &[]),
            ]),
            workspaces: IndexMap::from([
                ("w1".to_string(), SnapWorkspace { id: "w1".into(), all_group: "g-all".into(), archived: false }),
                ("w2".to_string(), SnapWorkspace { id: "w2".into(), all_group: "g-all2".into(), archived: false }),
            ]),
            members: HashMap::from([
                ("anna".to_string(), members(&[("w1", "member")])),
                ("bob".to_string(), members(&[("w1", "member"), ("w2", "member")])),
                ("nora".to_string(), members(&[("w1", "member")])),
                ("carl".to_string(), members(&[("w2", "member")])),
            ]),
            group_workspace: HashMap::from([
                ("g-admin".to_string(), None),
                ("g-all".to_string(), Some("w1".to_string())),
                ("g-region".to_string(), Some("w1".to_string())),
                ("g-direction".to_string(), Some("w1".to_string())),
                ("g-all2".to_string(), Some("w2".to_string())),
                ("g-care".to_string(), Some("w2".to_string())),
            ]),
            principals: Default::default(),
            rights: HashMap::new(),
            by_catalog: HashMap::from([("boutique".to_string(), "ds".to_string())]),
            datasources: IndexMap::from([("ds".to_string(), ds)]),
            table_by_name: HashMap::from([("boutique.public.clients".to_string(), t.id.clone())]),
            tables: HashMap::from([(t.id.clone(), t)]),
            data_permissions: HashMap::from([
                ("g-all".to_string(), vec![perm(DataAccess::None)]),
                ("g-region".to_string(), vec![perm(DataAccess::Restricted)]),
                ("g-direction".to_string(), vec![perm(DataAccess::Read)]),
                ("g-all2".to_string(), vec![perm(DataAccess::Read)]),
            ]),
            query_permissions: HashMap::from([
                ("g-region".to_string(), HashMap::from([("ds".to_string(), QueryLevel::Sql)])),
                ("g-direction".to_string(), HashMap::from([("ds".to_string(), QueryLevel::Native)])),
                ("g-all2".to_string(), HashMap::from([("ds".to_string(), QueryLevel::Sql)])),
            ]),
            column_rules: HashMap::from([(
                "g-region".to_string(),
                HashMap::from([("c-email".to_string(), ColumnRule { access: ColumnAccess::Masked, mask: None })]),
            )]),
            row_policies: HashMap::from([(
                "g-region".to_string(),
                HashMap::from([(
                    "t-clients".to_string(),
                    SnapRowPolicy {
                        any: false,
                        conditions: vec![RowCondition { column: "region".into(), op: "eq".into(), values: vec![json!("{{user.region}}")] }],
                    },
                )]),
            )]),
            delegated_reach: ReachLookup::default(),
        };
        edit(&mut s);
        s
    }

    fn snapshot() -> Snapshot {
        snapshot_with(source(&[]), |_| {})
    }

    fn access(s: &Snapshot, who: &str, schema: &str, table: Option<&str>) -> DataAccess {
        table_access(s, who, "ds", schema, table).access
    }

    fn ctx(user: &str, action: Value) -> Value {
        json!({ "context": { "identity": { "user": user } }, "action": action })
    }

    fn table_res() -> Value {
        json!({ "catalogName": "boutique", "schemaName": "public", "tableName": "clients" })
    }

    fn with_columns(cols: &[&str]) -> Value {
        let mut t = table_res();
        t["columns"] = json!(cols);
        t
    }

    // ── decide ──────────────────────────────────────────────────────────────────────────────

    #[test]
    fn lets_admins_read_everything_and_nobody_inactive_read_anything() {
        let snap = snapshot();
        assert_eq!(access(&snap, &in_("admin"), "public", Some("t-clients")), DataAccess::Read);
        assert_eq!(access(&snap, &in_("off"), "public", Some("t-clients")), DataAccess::None);
    }

    #[test]
    fn applies_a_restricted_groups_rules() {
        let snap = snapshot();
        let t = table();
        assert_eq!(
            table_access(&snap, &in_("anna"), "ds", "public", Some("t-clients")),
            TableDecision { access: DataAccess::Restricted, restricted_by: vec!["g-region".into()] }
        );
        assert_eq!(row_filter(&snap, &in_("anna"), &t).as_deref(), Some("(\"region\" = 'Bretagne')"));
        assert_eq!(column_access(&snap, &in_("anna"), &t, "email").access, ColumnAccess::Masked);
        assert_eq!(column_access(&snap, &in_("anna"), &t, "ca").access, ColumnAccess::Read);
    }

    #[test]
    fn lets_read_win_over_restricted_across_groups() {
        let snap = snapshot();
        let t = table();
        assert_eq!(access(&snap, &in_("bob"), "public", Some("t-clients")), DataAccess::Read);
        assert_eq!(row_filter(&snap, &in_("bob"), &t), None);
        assert_eq!(column_access(&snap, &in_("bob"), &t, "email").access, ColumnAccess::Read);
    }

    #[test]
    fn closes_on_a_missing_attribute() {
        assert_eq!(row_filter(&snapshot(), &in_("nora"), &table()).as_deref(), Some("(FALSE)"));
    }

    #[test]
    fn takes_the_most_precise_permission_of_a_group() {
        let s = snapshot_with(source(&[]), |s| {
            s.data_permissions = HashMap::from([(
                "g-all".to_string(),
                vec![perm(DataAccess::Read), SnapDataPermission { datasource: "ds".into(), schema: None, table: Some("t-clients".into()), access: DataAccess::None }],
            )]);
        });
        assert_eq!(access(&s, &in_("anna"), "public", Some("t-clients")), DataAccess::None);
        assert_eq!(access(&s, &in_("anna"), "public", Some("other")), DataAccess::Read);
    }

    #[test]
    fn reserves_native_sql_to_people_without_restriction() {
        let snap = snapshot();
        assert_eq!(query_level(&snap, &in_("anna"), "ds"), QueryLevel::Sql);
        assert!(!native_allowed(&snap, &in_("anna"), "ds"));
        assert!(native_allowed(&snap, &in_("bob"), "ds"));
    }

    // ── a source kept to some schemas ───────────────────────────────────────────────────────

    fn kept() -> Snapshot {
        let mut ds = source(&[]);
        ds.engine = "mysql".into();
        ds.schemas = Some(HashSet::from(["public".to_string()]));
        snapshot_with(ds, |_| {})
    }

    #[test]
    fn lets_no_one_admins_included_read_another_schema() {
        let snap = kept();
        let opa = OpaDecider::new(&snap, "eodia-service");
        assert_eq!(access(&snap, &in_("admin"), "public", Some("t-clients")), DataAccess::Read);
        assert_eq!(access(&snap, &in_("admin"), "Autre", None), DataAccess::None);
        assert_eq!(access(&snap, &in_("bob"), "autre", None), DataAccess::None);
        let schemas = json!({ "operation": "FilterSchemas", "filterResources": [{ "schema": { "catalogName": "boutique", "schemaName": "public" } }, { "schema": { "catalogName": "boutique", "schemaName": "autre" } }] });
        assert_eq!(opa.batch(&ctx(&in_("admin"), schemas)), vec![0]);
        let select = json!({ "operation": "SelectFromColumns", "resource": { "table": { "catalogName": "boutique", "schemaName": "autre", "tableName": "t", "columns": ["a"] } } });
        assert!(!opa.allow(&ctx(&in_("bob"), select)));
    }

    #[test]
    fn refuses_native_sql_which_would_reach_the_other_databases() {
        let snap = kept();
        assert!(!native_allowed(&snap, &in_("admin"), "ds"));
        assert!(!native_allowed(&snap, &in_("bob"), "ds"));
    }

    // ── owners of views ─────────────────────────────────────────────────────────────────────

    fn listing(internal: bool) -> Snapshot {
        let mut ds = source(&[]);
        ds.view_owners = HashSet::from(["ggv_owner".to_string()]);
        ds.internal = internal;
        snapshot_with(ds, |_| {})
    }

    #[test]
    fn lets_a_listed_owner_read_the_catalogs_that_list_it_and_nothing_else() {
        let snap = listing(false);
        let opa = OpaDecider::new(&snap, "eodia-service");
        let o = |a: Value| ctx("ggv_owner", a);
        assert!(opa.allow(&o(json!({ "operation": "AccessCatalog", "resource": { "catalog": { "name": "boutique" } } }))));
        assert!(opa.allow(&o(json!({ "operation": "SelectFromColumns", "resource": { "table": with_columns(&["email"]) } }))));
        assert!(opa.allow(&o(json!({ "operation": "CreateViewWithSelectFromColumns", "resource": { "table": with_columns(&["email"]) } }))));
        assert!(!opa.allow(&o(json!({ "operation": "CreateView", "resource": { "table": table_res() } }))));
        assert!(!opa.allow(&o(json!({ "operation": "AccessCatalog", "resource": { "catalog": { "name": "support" } } }))));
        assert!(!opa.allow(&o(json!({ "operation": "InsertIntoTable", "resource": { "table": table_res() } }))));
        assert!(opa.row_filters(&o(json!({ "operation": "GetRowFilters", "resource": { "table": table_res() } }))).is_empty());
        let tables = json!({ "operation": "FilterTables", "filterResources": [{ "table": table_res() }, { "table": { "catalogName": "support", "schemaName": "public", "tableName": "tickets" } }] });
        assert_eq!(opa.batch(&o(tables)), vec![0]);
    }

    #[test]
    fn never_lets_the_owners_name_run_a_query_nor_native_sql() {
        let snap = listing(false);
        let opa = OpaDecider::new(&snap, "eodia-service");
        assert!(!opa.allow(&ctx("ggv_owner", json!({ "operation": "ExecuteQuery" }))));
        let f = json!({ "operation": "ExecuteTableFunction", "resource": { "function": { "catalogName": "boutique", "schemaName": "system", "functionName": "query" } } });
        assert!(!opa.allow(&ctx("ggv_owner", f)));
    }

    #[test]
    fn refuses_an_identity_no_source_lists_and_remembers_it_to_be_allowed() {
        let snap = listing(false);
        let opa = OpaDecider::new(&snap, "eodia-service");
        assert!(!opa.allow(&ctx("someone_else", json!({ "operation": "AccessCatalog", "resource": { "catalog": { "name": "boutique" } } }))));
        assert!(refused_identities(Some("boutique")).contains(&"someone_else".to_string()));
    }

    // ── technical catalogs ──────────────────────────────────────────────────────────────────

    #[test]
    fn is_read_by_no_person_directly_an_administrator_neither() {
        let snap = listing(true);
        let opa = OpaDecider::new(&snap, "eodia-service");
        assert_eq!(access(&snap, &in_("admin"), "public", Some("t-clients")), DataAccess::None);
        assert_eq!(access(&snap, &in_("bob"), "public", Some("t-clients")), DataAccess::None);
        assert!(!opa.allow(&ctx(&in_("admin"), json!({ "operation": "AccessCatalog", "resource": { "catalog": { "name": "boutique" } } }))));
        let f = json!({ "operation": "FilterCatalogs", "filterResources": [{ "catalog": { "name": "boutique" } }] });
        assert!(opa.batch(&ctx(&in_("admin"), f)).is_empty());
        assert!(!native_allowed(&snap, &in_("admin"), "ds"));
    }

    #[test]
    fn is_read_by_the_views_of_the_source_depending_on_it_under_their_owners_name() {
        let snap = listing(true);
        let opa = OpaDecider::new(&snap, "eodia-service");
        assert!(opa.allow(&ctx("ggv_owner", json!({ "operation": "SelectFromColumns", "resource": { "table": with_columns(&["region"]) } }))));
        assert!(!opa.allow(&ctx("ggv_owner", json!({ "operation": "ExecuteQuery" }))));
    }

    // ── spaces ──────────────────────────────────────────────────────────────────────────────

    #[test]
    fn reads_nothing_outside_a_space() {
        let snap = snapshot();
        assert_eq!(access(&snap, "bob", "public", Some("t-clients")), DataAccess::None);
        assert_eq!(query_level(&snap, "bob", "ds"), QueryLevel::None);
    }

    #[test]
    fn keeps_a_source_closed_to_a_space_it_is_not_shared_with() {
        let snap = snapshot();
        assert_eq!(access(&snap, &in2("carl"), "public", Some("t-clients")), DataAccess::None);
        assert_eq!(access(&snap, &in2("admin"), "public", Some("t-clients")), DataAccess::None);
        assert_eq!(query_level(&snap, &in2("admin"), "ds"), QueryLevel::None);
        assert!(!native_allowed(&snap, &in2("admin"), "ds"));
    }

    #[test]
    fn opens_a_shared_source_to_the_receiving_space() {
        let snap = snapshot_with(source(&["w2"]), |_| {});
        assert_eq!(access(&snap, &in2("carl"), "public", Some("t-clients")), DataAccess::Read);
        assert_eq!(query_level(&snap, &in2("carl"), "ds"), QueryLevel::Sql);
    }

    #[test]
    fn counts_only_the_groups_of_the_space_acted_in() {
        let snap = snapshot_with(source(&["w2"]), |_| {});
        assert_eq!(query_level(&snap, &in_("bob"), "ds"), QueryLevel::Native);
        assert_eq!(query_level(&snap, &in2("bob"), "ds"), QueryLevel::Sql);
        let groups: Vec<String> = user_of(&snap, &in2("bob")).unwrap().groups.iter().cloned().collect();
        assert_eq!(groups, vec!["g-all2".to_string()]);
    }

    #[test]
    fn lets_nobody_act_in_a_space_they_are_not_a_member_of_except_instance_admins() {
        let snap = snapshot();
        assert!(user_of(&snap, &in2("anna")).is_none());
        assert!(is_admin(&snap, &in2("admin")));
        assert!(!is_admin(&snap, &in_("bob")));
    }

    #[test]
    fn administers_a_space_by_its_role_there() {
        let snap = snapshot_with(source(&[]), |s| {
            s.members = HashMap::from([("carl".to_string(), IndexMap::from([("w2".to_string(), "admin".to_string())]))]);
        });
        assert!(is_admin(&snap, &in2("carl")));
        assert_eq!(access(&snap, &in2("carl"), "public", Some("t-clients")), DataAccess::None);
    }

    // ── OPA endpoint ────────────────────────────────────────────────────────────────────────

    #[test]
    fn allows_the_service_everything_an_unknown_user_nothing() {
        let snap = snapshot();
        let opa = OpaDecider::new(&snap, "eodia-service");
        assert!(opa.allow(&ctx("eodia-service", json!({ "operation": "CreateCatalog" }))));
        assert!(!opa.allow(&ctx("mallory", json!({ "operation": "ExecuteQuery" }))));
        assert!(!opa.allow(&ctx(&in_("mallory"), json!({ "operation": "ExecuteQuery" }))));
    }

    #[test]
    fn keeps_people_read_only() {
        let snap = snapshot();
        let opa = OpaDecider::new(&snap, "eodia-service");
        assert!(!opa.allow(&ctx(&in_("bob"), json!({ "operation": "InsertIntoTable", "resource": { "table": table_res() } }))));
        assert!(opa.allow(&ctx(&in_("bob"), json!({ "operation": "SelectFromColumns", "resource": { "table": with_columns(&["region"]) } }))));
    }

    #[test]
    fn serves_row_filters_and_column_masks() {
        let snap = snapshot();
        let opa = OpaDecider::new(&snap, "eodia-service");
        assert_eq!(
            opa.row_filters(&ctx(&in_("anna"), json!({ "operation": "GetRowFilters", "resource": { "table": table_res() } }))),
            vec![json!({ "expression": "(\"region\" = 'Bretagne')" })]
        );
        let mut email = table_res();
        email["columnName"] = json!("email");
        email["columnType"] = json!("varchar");
        let mut ca = table_res();
        ca["columnName"] = json!("ca");
        ca["columnType"] = json!("decimal(12,2)");
        let masks = opa.column_masks(&ctx(&in_("anna"), json!({ "operation": "GetColumnMask", "filterResources": [{ "column": email }, { "column": ca }] })));
        assert_eq!(masks.len(), 1);
        assert_eq!(masks[0]["index"], json!(0));
        assert_eq!(
            masks[0]["viewExpression"]["expression"],
            json!("CAST(CASE WHEN \"email\" IS NULL THEN NULL WHEN length(\"email\") <= 3 THEN '•••' ELSE substr(\"email\", 1, 2) || '•••' END AS varchar)")
        );
    }

    #[test]
    fn hides_a_catalog_nobody_granted() {
        let snap = snapshot();
        let opa = OpaDecider::new(&snap, "eodia-service");
        let f = json!({ "operation": "FilterCatalogs", "filterResources": [{ "catalog": { "name": "boutique" } }, { "catalog": { "name": "system" } }, { "catalog": { "name": "secret" } }] });
        assert_eq!(opa.batch(&ctx(&in_("nora"), f)), vec![0, 1]);
    }

    #[test]
    fn hides_the_catalog_of_another_space_from_its_administrator_too() {
        let snap = snapshot();
        let opa = OpaDecider::new(&snap, "eodia-service");
        let catalogs = json!({ "operation": "FilterCatalogs", "filterResources": [{ "catalog": { "name": "boutique" } }, { "catalog": { "name": "system" } }] });
        assert_eq!(opa.batch(&ctx(&in2("admin"), catalogs)), vec![1]);
        assert!(!opa.allow(&ctx(&in2("admin"), json!({ "operation": "SelectFromColumns", "resource": { "table": with_columns(&["region"]) } }))));
    }

    #[test]
    fn refuses_system_query_to_a_restricted_person() {
        let snap = snapshot();
        let opa = OpaDecider::new(&snap, "eodia-service");
        let f = json!({ "operation": "ExecuteTableFunction", "resource": { "function": { "catalogName": "boutique", "schemaName": "system", "functionName": "query" } } });
        assert!(!opa.allow(&ctx(&in_("anna"), f.clone())));
        assert!(opa.allow(&ctx(&in_("bob"), f)));
    }

    #[test]
    fn answers_like_node() {
        let snap = snapshot();
        assert_eq!(answer(&snap, "eodia-service", "allow", b"not json"), json!({ "result": false }));
        assert_eq!(answer(&snap, "eodia-service", "nope", b"{}"), json!({ "result": false }));
        let body = serde_json::to_vec(&json!({ "input": ctx(&in_("bob"), json!({ "operation": "ExecuteQuery" })) })).unwrap();
        assert_eq!(answer(&snap, "eodia-service", "allow", &body), json!({ "result": true }));
    }

    /// The host's source: anna and carl read `public.clients` (carl, from another space), nora has
    /// no identity at the host. The space's groups would decide otherwise: the host's rights stand.
    fn delegated_snapshot() -> Snapshot {
        let mut ds = source(&[]);
        ds.delegated = true;
        ds.native_sql = true;
        let reach = |cols: &[&str]| {
            let v = json!([{ "schema": "Public", "tables": { "Clients": cols } }]);
            Arc::new(crate::host::reach_of(Some(&v)))
        };
        let (anna, carl) = (reach(&["REGION", "email"]), reach(&["region", "email", "ca"]));
        snapshot_with(ds, move |s| {
            s.delegated_reach = ReachLookup::new(move |id| match id {
                "anna" => Some(anna.clone()),
                "carl" => Some(carl.clone()),
                _ => None,
            });
        })
    }

    #[test]
    fn lets_who_the_host_lets_read_its_source_from_any_space() {
        let snap = delegated_snapshot();
        assert!(datasource_visible(&snap, &in_("anna"), "ds"));
        assert!(datasource_visible(&snap, &in2("carl"), "ds"));
        assert_eq!(access(&snap, &in_("anna"), "public", Some("t-clients")), DataAccess::Read);
        assert_eq!(query_level(&snap, &in_("anna"), "ds"), QueryLevel::Sql);
        // No identity at the host — an administrator of insights neither.
        for who in [in_("nora"), in_("admin")] {
            assert!(!datasource_visible(&snap, &who, "ds"));
            assert_eq!(access(&snap, &who, "public", Some("t-clients")), DataAccess::None);
            assert_eq!(query_level(&snap, &who, "ds"), QueryLevel::None);
            let d = OpaDecider::new(&snap, "eodia-service");
            assert!(!d.allow(&ctx(&who, json!({ "operation": "AccessCatalog", "resource": { "catalog": { "name": "boutique" } } }))));
        }
        // Never native SQL, which would leave the person's role behind.
        assert!(!native_allowed(&snap, &in_("anna"), "ds"));
    }

    #[test]
    fn shows_the_schemas_tables_and_columns_the_host_lists_and_only_those() {
        let snap = delegated_snapshot();
        let t = table();
        assert!(schema_visible(&snap, &in_("anna"), "ds", "public"));
        assert!(!schema_visible(&snap, &in_("anna"), "ds", "compta"));
        assert_eq!(access(&snap, &in_("anna"), "compta", None), DataAccess::None);
        // An unknown table id is no table the host lists.
        assert_eq!(access(&snap, &in_("anna"), "public", Some("t-unknown")), DataAccess::None);
        assert_eq!(column_access(&snap, &in_("anna"), &t, "email").access, ColumnAccess::Read);
        assert_eq!(column_access(&snap, &in_("anna"), &t, "ca").access, ColumnAccess::Hidden);
        assert_eq!(column_access(&snap, &in2("carl"), &t, "ca").access, ColumnAccess::Read);
        let d = OpaDecider::new(&snap, "eodia-service");
        let schemas = json!({ "operation": "FilterSchemas", "filterResources": [
            { "schema": { "catalogName": "boutique", "schemaName": "public" } },
            { "schema": { "catalogName": "boutique", "schemaName": "compta" } },
        ] });
        assert_eq!(d.batch(&ctx(&in_("anna"), schemas)), vec![0]);
        // A table the host lists but not synchronised yet is still known by name.
        let mut other = table_res();
        other["tableName"] = json!("factures");
        let tables = json!({ "operation": "FilterTables", "filterResources": [{ "table": table_res() }, { "table": other }] });
        assert_eq!(d.batch(&ctx(&in_("anna"), tables)), vec![0]);
        let select = |cols: &[&str]| ctx(&in_("anna"), json!({ "operation": "SelectFromColumns", "resource": { "table": with_columns(cols) } }));
        assert!(d.allow(&select(&["region", "email"])));
        assert!(!d.allow(&select(&["email", "ca"])));
    }

    #[test]
    fn says_whose_rights_at_the_host_a_question_needs() {
        let snap = delegated_snapshot();
        let ask = |user: &str, action: Value| serde_json::to_vec(&json!({ "input": ctx(user, action) })).unwrap();
        let table = json!({ "operation": "SelectFromColumns", "resource": { "table": with_columns(&["email"]) } });
        assert_eq!(delegated_person_of(&snap, &ask(&in_("anna"), table.clone())), Some("anna".into()));
        assert_eq!(delegated_person_of(&snap, &ask("eodia-service", table)), None);
        let filter = json!({ "operation": "FilterCatalogs", "filterResources": [{ "catalog": { "name": "system" } }, { "catalog": { "name": "boutique" } }] });
        assert_eq!(delegated_person_of(&snap, &ask(&in_("anna"), filter)), Some("anna".into()));
        assert_eq!(delegated_person_of(&snap, &ask(&in_("anna"), json!({ "operation": "ExecuteQuery" }))), None);
        let plain = snapshot_with(source(&[]), |_| {});
        let catalog = json!({ "operation": "AccessCatalog", "resource": { "catalog": { "name": "boutique" } } });
        assert_eq!(delegated_person_of(&plain, &ask(&in_("anna"), catalog)), None);
        // Cached results are keyed by person once a statement reads the host's source.
        assert_ne!(access_fingerprint(&snap, &in_("anna"), true), access_fingerprint(&snap, &in_("anna"), false));
        assert!(crate::host::reads_delegated(&snap, "SELECT * FROM boutique.public.clients"));
        assert!(!crate::host::reads_delegated(&plain, "SELECT * FROM boutique.public.clients"));
    }

    #[test]
    fn fingerprints_access_as_node() {
        let snap = snapshot();
        // createHash('sha256').update(JSON.stringify(['g-all,g-region', [['region', 'Bretagne']], ''])).digest('hex').slice(0, 24)
        assert_eq!(crate::decide::access_fingerprint(&snap, &in_("anna"), false), "e4dee48e1054fcd1f2b6b872");
        assert_eq!(crate::decide::access_fingerprint(&snap, &in_("anna"), true), "d9bebd26b95836ad553f9682");
        assert_eq!(crate::decide::access_fingerprint(&snap, &in_("nobody"), false), "none");
        let cited = snapshot_with(source(&[]), |s| {
            s.row_policies.get_mut("g-region").unwrap().get_mut("t-clients").unwrap().conditions[0].values = vec![json!("{{ user.email }}")];
        });
        assert_eq!(crate::decide::access_fingerprint(&cited, &in_("anna"), false), "d9bebd26b95836ad553f9682");
    }
}
