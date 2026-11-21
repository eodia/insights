//! Le point de décision (`packages/core/src/access/decide.ts`), porté fonction par fonction :
//! des fonctions pures de l'instantané. Les règles ne s'inventent pas ici — elles suivent le
//! TypeScript, et les tests de `decide.test.ts` sont repris tels quels (`opa.rs`).
//!
//! - l'accès d'une personne est l'union de ceux de ses groupes ; pour un groupe, la permission
//!   la plus précise l'emporte (table, puis schéma, puis source) ;
//! - `read` l'emporte sur `restricted` : les règles de ligne et de colonne ne s'appliquent
//!   que si aucun groupe ne donne la lecture complète ;
//! - un attribut manquant ferme (aucune ligne), jamais n'ouvre.

use crate::rows::{row_policy_sql, union_of_policies};
use crate::snapshot::*;
use std::collections::HashSet;
use std::sync::Arc;

pub const ADMIN_RIGHTS: [&str; 3] = ["manage_sources", "manage_metadata", "manage_permissions"];

pub fn principal(user_id: &str, workspace_id: &str) -> String {
    format!("{user_id}@{workspace_id}")
}

/// Who acts: a person as the catalog knows them (no space, hence no data), or a person in a
/// space (`id@space`: the groups they have there, its « everyone » group, and the
/// administrators' group when they administer the space or the instance).
pub fn user_of(snap: &Snapshot, who: &str) -> Option<Arc<SnapUser>> {
    let Some(at) = who.find('@') else {
        return snap.users.get(who).filter(|u| u.active).map(|u| Arc::new(u.clone())).or_else(|| virtual_user(who).filter(|u| u.active));
    };
    if let Some(known) = snap.principals.lock().unwrap().get(who) {
        return known.clone();
    }
    let user_id = &who[..at];
    let workspace_id = &who[at + 1..];
    let base = snap.users.get(user_id);
    let space = snap.workspaces.get(workspace_id);
    let instance_admin = base.is_some_and(|b| b.groups.contains(&snap.admin_group));
    let role = snap.members.get(user_id).and_then(|m| m.get(workspace_id));
    let mut out = None;
    if let (Some(base), Some(space)) = (base, space) {
        if base.active && (role.is_some() || instance_admin) && (!space.archived || instance_admin) {
            let mut groups = indexmap::IndexSet::new();
            for g in &base.groups {
                if snap.group_workspace.get(g).and_then(|w| w.as_deref()) == Some(workspace_id) {
                    groups.insert(g.clone());
                }
            }
            if !space.all_group.is_empty() {
                groups.insert(space.all_group.clone());
            }
            if instance_admin || role.map(String::as_str) == Some("admin") {
                groups.insert(snap.admin_group.clone());
            }
            out = Some(Arc::new(SnapUser { groups, workspace: Some(workspace_id.to_string()), ..base.clone() }));
        }
    }
    snap.principals.lock().unwrap().insert(who.to_string(), out.clone());
    out
}

pub fn is_admin(snap: &Snapshot, who: &str) -> bool {
    user_of(snap, who).is_some_and(|u| u.groups.contains(&snap.admin_group))
}

pub fn is_instance_admin(snap: &Snapshot, user_id: &str) -> bool {
    snap.users.get(user_id).is_some_and(|u| u.active && u.groups.contains(&snap.admin_group))
}

fn reachable(snap: &Snapshot, u: &SnapUser, datasource: &str) -> bool {
    let Some(ds) = snap.datasources.get(datasource) else { return false };
    // A technical catalog is read only through the views that need it, under their owner's name.
    if ds.internal {
        return false;
    }
    // The host's source is read from every space: the host says by whom.
    if ds.delegated {
        return u.workspace.is_some();
    }
    u.workspace.as_ref().is_some_and(|w| ds.workspaces.contains(w))
}

/// What the host lets the identity read of a source it keeps (`delegatedReachOf`): `None` when the
/// source is not delegated (the instance's rules decide), `Some(None)` when nothing — no identity
/// there, the host unreachable, not fetched yet. An administrator of this instance gains nothing.
pub fn delegated_reach_of(snap: &Snapshot, who: &str, datasource: &str) -> Option<Option<Arc<DelegatedReach>>> {
    if !snap.datasources.get(datasource).is_some_and(|d| d.delegated) {
        return None;
    }
    let Some(u) = user_of(snap, who) else { return Some(None) };
    if !reachable(snap, &u, datasource) {
        return Some(None);
    }
    Some(snap.delegated_reach.get(&u.id))
}

/// Whether the host lets the identity see this schema, table or column of its source — by name,
/// synchronised or not; `None` when the source is not delegated (`delegatedSees`).
pub fn delegated_sees(snap: &Snapshot, who: &str, datasource: &str, schema: &str, table: Option<&str>, column: Option<&str>) -> Option<bool> {
    let reach = delegated_reach_of(snap, who, datasource)?;
    let Some(reach) = reach.filter(|_| exposed(snap, datasource, schema)) else { return Some(false) };
    let Some(tables) = reach.schemas.get(&schema.to_lowercase()) else { return Some(false) };
    let Some(table) = table.filter(|t| !t.is_empty()) else { return Some(true) };
    let Some(columns) = tables.get(&table.to_lowercase()) else { return Some(false) };
    Some(column.filter(|c| !c.is_empty()).is_none_or(|c| columns.contains(&c.to_lowercase())))
}

fn exposed(snap: &Snapshot, datasource: &str, schema: &str) -> bool {
    match snap.datasources.get(datasource).and_then(|d| d.schemas.as_ref()) {
        None => true,
        Some(only) => only.contains(&schema.to_lowercase()),
    }
}

pub fn rights_of(snap: &Snapshot, who: &str) -> HashSet<String> {
    let Some(u) = user_of(snap, who) else { return HashSet::new() };
    if u.groups.contains(&snap.admin_group) {
        return ADMIN_RIGHTS.iter().map(|s| s.to_string()).collect();
    }
    let mut out = HashSet::new();
    for g in &u.groups {
        if let Some(r) = snap.rights.get(g) {
            out.extend(r.iter().cloned());
        }
    }
    out
}

fn group_access(snap: &Snapshot, group: &str, datasource: &str, schema: Option<&str>, table: Option<&str>) -> DataAccess {
    let perms: Vec<&SnapDataPermission> = snap
        .data_permissions
        .get(group)
        .map(|v| v.iter().filter(|p| p.datasource == datasource).collect())
        .unwrap_or_default();
    if let Some(table) = table.filter(|t| !t.is_empty()) {
        if let Some(t) = perms.iter().find(|p| p.table.as_deref() == Some(table)) {
            return t.access;
        }
    }
    if let Some(schema) = schema {
        let lower = schema.to_lowercase();
        if let Some(s) = perms
            .iter()
            .find(|p| p.table.is_none() && p.schema.as_ref().is_some_and(|s| s.to_lowercase() == lower))
        {
            return s.access;
        }
    }
    perms
        .iter()
        .find(|p| p.table.is_none() && p.schema.is_none())
        .map(|p| p.access)
        .unwrap_or(DataAccess::None)
}

#[derive(Debug, Clone, PartialEq)]
pub struct TableDecision {
    pub access: DataAccess,
    /// The groups through which the access is `restricted` — whose rules apply.
    pub restricted_by: Vec<String>,
}

pub fn table_access(snap: &Snapshot, who: &str, datasource: &str, schema: &str, table: Option<&str>) -> TableDecision {
    let none = TableDecision { access: DataAccess::None, restricted_by: vec![] };
    let Some(u) = user_of(snap, who) else { return none };
    if !reachable(snap, &u, datasource) || !exposed(snap, datasource, schema) {
        return none;
    }
    // An unknown table id is no table the host lists; the host's rights are read whole: its
    // columns and rows are kept by the database itself.
    let name = table.map(|t| snap.tables.get(t).map_or("\u{0}", |t| t.name.as_str()));
    if let Some(sees) = delegated_sees(snap, who, datasource, schema, name, None) {
        let access = if sees { DataAccess::Read } else { DataAccess::None };
        return TableDecision { access, restricted_by: vec![] };
    }
    if u.groups.contains(&snap.admin_group) {
        return TableDecision { access: DataAccess::Read, restricted_by: vec![] };
    }
    let mut access = DataAccess::None;
    let mut restricted_by = vec![];
    for g in &u.groups {
        let a = group_access(snap, g, datasource, Some(schema), table);
        access = access.max(a);
        if a == DataAccess::Restricted {
            restricted_by.push(g.clone());
        }
    }
    let restricted_by = if access == DataAccess::Restricted { restricted_by } else { vec![] };
    TableDecision { access, restricted_by }
}

pub fn datasource_visible(snap: &Snapshot, who: &str, datasource: &str) -> bool {
    let Some(u) = user_of(snap, who) else { return false };
    if !reachable(snap, &u, datasource) {
        return false;
    }
    if let Some(reach) = delegated_reach_of(snap, who, datasource) {
        return reach.is_some_and(|r| r.schemas.keys().any(|s| exposed(snap, datasource, s)));
    }
    if u.groups.contains(&snap.admin_group) {
        return true;
    }
    u.groups.iter().any(|g| {
        snap.data_permissions
            .get(g)
            .is_some_and(|ps| ps.iter().any(|p| p.datasource == datasource && p.access != DataAccess::None))
    })
}

pub fn schema_visible(snap: &Snapshot, who: &str, datasource: &str, schema: &str) -> bool {
    let Some(u) = user_of(snap, who) else { return false };
    if !reachable(snap, &u, datasource) || !exposed(snap, datasource, schema) {
        return false;
    }
    if let Some(sees) = delegated_sees(snap, who, datasource, schema, None, None) {
        return sees;
    }
    if u.groups.contains(&snap.admin_group) {
        return true;
    }
    if table_access(snap, who, datasource, schema, None).access != DataAccess::None {
        return true;
    }
    // A table granted on its own makes its schema visible.
    let lower = schema.to_lowercase();
    for g in &u.groups {
        for p in snap.data_permissions.get(g).map(|v| v.as_slice()).unwrap_or(&[]) {
            let Some(table) = &p.table else { continue };
            if p.datasource != datasource || p.access == DataAccess::None {
                continue;
            }
            if snap.tables.get(table).is_some_and(|t| t.schema.to_lowercase() == lower) {
                return true;
            }
        }
    }
    false
}

#[derive(Debug, Clone, PartialEq)]
pub struct ColumnDecision {
    pub access: ColumnAccess,
    pub mask: Option<String>,
}

pub fn column_access(snap: &Snapshot, who: &str, table: &SnapTable, column: &str) -> ColumnDecision {
    if let Some(sees) = delegated_sees(snap, who, &table.datasource, &table.schema, Some(&table.name), Some(column)) {
        let access = if sees { ColumnAccess::Read } else { ColumnAccess::Hidden };
        return ColumnDecision { access, mask: None };
    }
    let decision = table_access(snap, who, &table.datasource, &table.schema, Some(&table.id));
    match decision.access {
        DataAccess::None => return ColumnDecision { access: ColumnAccess::Hidden, mask: None },
        DataAccess::Read => return ColumnDecision { access: ColumnAccess::Read, mask: None },
        DataAccess::Restricted => {}
    }
    let Some(col) = table.columns.get(&column.to_lowercase()) else {
        return ColumnDecision { access: ColumnAccess::Read, mask: None };
    };
    let mut access = ColumnAccess::Hidden;
    let mut mask: Option<String> = None;
    for g in &decision.restricted_by {
        let rule = snap
            .column_rules
            .get(g)
            .and_then(|m| m.get(&col.id))
            .cloned()
            .unwrap_or(ColumnRule { access: ColumnAccess::Read, mask: None });
        if rule.access == ColumnAccess::Masked && access != ColumnAccess::Read && mask.is_none() {
            mask = rule.mask.clone();
        }
        access = access.max(rule.access);
    }
    ColumnDecision { access, mask: if access == ColumnAccess::Masked { mask } else { None } }
}

/// The SQL condition Trino adds to every read of the table, or `None` for none.
pub fn row_filter(snap: &Snapshot, who: &str, table: &SnapTable) -> Option<String> {
    let decision = table_access(snap, who, &table.datasource, &table.schema, Some(&table.id));
    if decision.access != DataAccess::Restricted {
        return None;
    }
    let Some(u) = user_of(snap, who) else { return Some("FALSE".into()) };
    let mut attributes = u.attributes.clone();
    attributes.insert("id".into(), u.id.clone());
    attributes.insert("email".into(), u.email.clone());
    attributes.insert("name".into(), u.name.clone());
    let type_of = |name: &str| table.columns.get(&name.to_lowercase()).map(|c| c.data_type.clone());
    let mut parts = vec![];
    for g in &decision.restricted_by {
        // A restricted group without a rule on this table lets every row through.
        let policy = snap.row_policies.get(g).and_then(|m| m.get(&table.id))?;
        // A rule that no longer compiles (a column gone) closes rather than opens.
        parts.push(row_policy_sql(policy, &type_of, &attributes).unwrap_or_else(|_| "FALSE".into()));
    }
    Some(union_of_policies(&parts))
}

pub fn query_level(snap: &Snapshot, who: &str, datasource: &str) -> QueryLevel {
    let Some(u) = user_of(snap, who) else { return QueryLevel::None };
    if !reachable(snap, &u, datasource) {
        return QueryLevel::None;
    }
    // On a delegated source, SQL through Trino — never native: it would leave the person's role behind.
    if let Some(reach) = delegated_reach_of(snap, who, datasource) {
        return if reach.is_some() { QueryLevel::Sql } else { QueryLevel::None };
    }
    if u.groups.contains(&snap.admin_group) {
        return QueryLevel::Native;
    }
    let mut level = QueryLevel::None;
    for g in &u.groups {
        if let Some(l) = snap.query_permissions.get(g).and_then(|m| m.get(datasource)) {
            level = level.max(*l);
        }
    }
    level
}

/// Native SQL escapes Trino's row and column rules: only for people who read the whole source
/// without any restriction, on a source that allows it.
pub fn native_allowed(snap: &Snapshot, who: &str, datasource: &str) -> bool {
    let Some(ds) = snap.datasources.get(datasource) else { return false };
    if !ds.native_sql || ds.schemas.is_some() || ds.delegated {
        return false;
    }
    if query_level(snap, who, datasource) != QueryLevel::Native {
        return false;
    }
    if is_admin(snap, who) {
        return true;
    }
    if table_access(snap, who, datasource, "", None).access != DataAccess::Read {
        return false;
    }
    let Some(u) = user_of(snap, who) else { return true };
    for g in &u.groups {
        for p in snap.data_permissions.get(g).map(|v| v.as_slice()).unwrap_or(&[]) {
            if p.datasource != datasource || (p.schema.is_none() && p.table.is_none()) || p.access == DataAccess::Read {
                continue;
            }
            let schema = match &p.table {
                Some(t) => snap.tables.get(t).map(|t| t.schema.clone()).unwrap_or_default(),
                None => p.schema.clone().unwrap_or_default(),
            };
            if table_access(snap, who, datasource, &schema, p.table.as_deref()).access != DataAccess::Read {
                return false;
            }
        }
    }
    true
}

pub fn can_query(snap: &Snapshot, who: &str, datasource: &str, min: QueryLevel) -> bool {
    query_level(snap, who, datasource) >= min
}

/// `accessFingerprint`: what decides what a person sees (groups, attributes, and their own
/// identity when a row rule cites it, or `person`) — two people who share it share cached results.
pub fn access_fingerprint(snap: &Snapshot, who: &str, person: bool) -> String {
    use std::sync::OnceLock;
    static SELF: OnceLock<regex::Regex> = OnceLock::new();
    let Some(u) = user_of(snap, who) else { return "none".into() };
    let mut groups: Vec<&String> = u.groups.iter().collect();
    groups.sort();
    let groups = groups.iter().map(|g| g.as_str()).collect::<Vec<_>>().join(",");
    let mut attrs: Vec<(&String, &String)> = u.attributes.iter().collect();
    // `localeCompare`: case folded first, lower case before upper case.
    attrs.sort_by(|(a, _), (b, _)| {
        a.to_lowercase().cmp(&b.to_lowercase()).then_with(|| b.cmp(a))
    });
    let re = SELF.get_or_init(|| regex::Regex::new(r"\{\{\s*user\.(id|email|name)\s*\}\}").unwrap());
    let cites_self = person
        || u.groups.iter().any(|g| {
            snap.row_policies.get(g).is_some_and(|ps| {
                ps.values().any(|p| p.conditions.iter().any(|c| c.values.iter().any(|v| v.as_str().is_some_and(|s| re.is_match(s)))))
            })
        });
    let attrs: Vec<serde_json::Value> = attrs.iter().map(|(k, v)| serde_json::json!([k, v])).collect();
    let text = serde_json::json!([groups, attrs, if cites_self { u.id.as_str() } else { "" }]).to_string();
    let mut hex = crate::crypto::sha256_hex(&text);
    hex.truncate(24);
    hex
}
