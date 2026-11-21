//! Oracle, lu par Trino.
//!
//! node-oracledb tourne en mode « thin » (pur JS, sans client Oracle) ; le crate `oracle` exige
//! l'Instant Client (OCI), qu'on n'impose pas au serveur. Le dictionnaire (`ALL_*`) est donc lu
//! par le connecteur oracle de Trino, dans le catalogue de la source (`<catalogue>.sys.all_…`),
//! avec les mêmes requêtes, partie par partie, et les mêmes règles que le pilote Node. Le test de
//! connexion crée un catalogue temporaire, y liste les schémas, puis le retire : la version n'est
//! donnée que si `sys.product_component_version` est lisible.

use super::{system_schemas, IntrospectOptions, NativeColumn, NativeForeignKey, NativeIntrospection, NativePart, NativeTable};
use crate::catalogs::{drop_catalog, put_catalog, CatalogDefinition, Settings};
use crate::util::{js_num, js_str, trino_message};
use eodia_base::state::Shared;
use eodia_base::trino::{self, quote_ident, quote_string, Statement};
use indexmap::IndexMap;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// Past this many names, `IN (…)` would break Oracle's limit of 1,000: the exclusion list applies.
const ORACLE_MAX_OWNERS: usize = 900;

/// A catalog of its own, removed after use, for a source that has none yet (a test).
struct Temporary {
    st: Shared,
    name: String,
}

impl Temporary {
    async fn open(st: &Shared, settings: &Settings) -> Result<Self, String> {
        let hex: String = eodia_base::crypto::random_bytes::<6>().iter().map(|b| format!("{b:02x}")).collect();
        let name = format!("eodia_test_{hex}");
        let def = CatalogDefinition {
            catalog: name.clone(),
            engine: "oracle".into(),
            settings: settings.clone(),
            extra: IndexMap::new(),
            localhost_alias: st.cfg.trino_localhost_alias.clone(),
        };
        put_catalog(st, &def).await.map_err(|e| e.0)?;
        Ok(Self { st: st.clone(), name })
    }

    async fn close(self) {
        let _ = drop_catalog(&self.st, &self.name).await;
    }
}

async fn query(st: &Shared, sql: &str, timeout_ms: u64) -> Result<Vec<Vec<Value>>, String> {
    let user = st.cfg.trino_service_user.clone();
    let mut stmt = Statement::new(sql, &user);
    stmt.timeout_ms = timeout_ms;
    stmt.extra_credential = Some(vec![]);
    trino::run_statement(st.clone(), stmt).await.map(|r| r.data).map_err(|e| trino_message(&e, timeout_ms))
}

pub(super) async fn version(st: &Shared, settings: &Settings) -> Result<Option<String>, String> {
    let tmp = Temporary::open(st, settings).await?;
    let cat = quote_ident(&tmp.name);
    let out = async {
        // Listing the schemas opens a session: the connection, the user and the password are checked.
        query(st, &format!("SHOW SCHEMAS FROM {cat}"), super::TIMEOUT_MS).await?;
        let v = query(st, &format!("SELECT version_full, version FROM {cat}.sys.product_component_version WHERE lower(product) LIKE 'oracle%'"), super::TIMEOUT_MS)
            .await
            .ok()
            .and_then(|rows| rows.into_iter().next())
            .map(|r| js_str(r.first().filter(|v| !v.is_null()).or(r.get(1))))
            .filter(|v| !v.is_empty());
        Ok(Some(v.map(|v| format!("Oracle {v}")).unwrap_or_default()))
    }
    .await;
    tmp.close().await;
    out
}

fn cell(r: &[Value], i: usize) -> String {
    js_str(r.get(i))
}

fn key(r: &[Value]) -> String {
    format!("{}\u{0}{}\u{0}{}", cell(r, 0), cell(r, 1), cell(r, 2))
}

/// The five queries of the Node driver, on `<cat>.sys`, owners written as literals.
pub fn introspection_sql(cat: &str, schemas: &[String]) -> [(NativePart, String); 5] {
    let mut owners: Vec<String> = vec![];
    for x in schemas.iter().flat_map(|x| [x.clone(), x.to_uppercase()]) {
        if !owners.contains(&x) {
            owners.push(x);
        }
    }
    let exclude = system_schemas("oracle").iter().map(|x| format!("'{}'", x.to_uppercase())).collect::<Vec<_>>().join(",");
    let by_owner = !owners.is_empty() && owners.len() <= ORACLE_MAX_OWNERS;
    let owner_in = |col: &str| {
        if by_owner {
            format!("{col} IN ({})", owners.iter().map(|o| quote_string(o)).collect::<Vec<_>>().join(", "))
        } else {
            format!("{col} NOT IN ({exclude})")
        }
    };
    let c = quote_ident(cat);
    [
        (
            NativePart::Tables,
            format!(
                "SELECT t.owner AS s, t.table_name AS t, c.comments AS c, t.num_rows AS r FROM {c}.sys.all_tables t
      LEFT JOIN {c}.sys.all_tab_comments c ON c.owner = t.owner AND c.table_name = t.table_name WHERE {}",
                owner_in("t.owner")
            ),
        ),
        (
            NativePart::Columns,
            format!("SELECT owner AS s, table_name AS t, column_name AS n, data_type AS ty, nullable AS nu FROM {c}.sys.all_tab_columns WHERE {}", owner_in("owner")),
        ),
        (
            NativePart::Comments,
            format!("SELECT owner AS s, table_name AS t, column_name AS n, comments AS c FROM {c}.sys.all_col_comments WHERE comments IS NOT NULL AND {}", owner_in("owner")),
        ),
        (
            NativePart::Keys,
            format!(
                "SELECT kc.owner AS s, kc.table_name AS t, kc.column_name AS n FROM {c}.sys.all_constraints k
      JOIN {c}.sys.all_cons_columns kc ON kc.owner = k.owner AND kc.constraint_name = k.constraint_name
      WHERE k.constraint_type = 'P' AND {}",
                owner_in("k.owner")
            ),
        ),
        (
            NativePart::ForeignKeys,
            format!(
                "SELECT a.owner AS s, a.table_name AS t, a.column_name AS n, b.owner AS rs, b.table_name AS rt, b.column_name AS rc
      FROM {c}.sys.all_constraints k JOIN {c}.sys.all_cons_columns a ON a.owner = k.owner AND a.constraint_name = k.constraint_name
      JOIN {c}.sys.all_cons_columns b ON b.owner = k.r_owner AND b.constraint_name = k.r_constraint_name AND b.position = a.position
      WHERE k.constraint_type = 'R' AND {}",
                owner_in("k.owner")
            ),
        ),
    ]
}

pub(super) async fn introspect(st: &Shared, settings: &Settings, opts: &IntrospectOptions) -> Result<NativeIntrospection, String> {
    let timeout_ms = opts.timeout_ms.unwrap_or(120_000);
    let (catalog, tmp) = match opts.catalog.clone().filter(|c| !c.is_empty()) {
        Some(c) => (c, None),
        None => match Temporary::open(st, settings).await {
            Ok(t) => (t.name.clone(), Some(t)),
            Err(_) => return Err("Introspection Oracle impossible.".into()),
        },
    };
    let sqls = introspection_sql(&catalog, &opts.schemas);
    // Each part on its own, at once: one that runs past its delay loses only itself.
    let results = futures_util::future::join_all(sqls.iter().map(|(_, sql)| query(st, sql, timeout_ms))).await;
    if let Some(t) = tmp {
        t.close().await;
    }
    let mut missing = vec![];
    let mut parts: Vec<Vec<Vec<Value>>> = vec![];
    for ((part, _), res) in sqls.iter().zip(results) {
        match res {
            Ok(rows) => parts.push(rows),
            Err(_) => {
                missing.push(*part);
                parts.push(vec![]);
            }
        }
    }
    // Nothing at all: the database is the problem (unreachable, wrong password), the sync says so.
    if missing.len() == 5 {
        return Err("Introspection Oracle impossible.".into());
    }
    let mut it = parts.into_iter();
    let (tables, columns, comments, pks, fks) = (it.next().unwrap(), it.next().unwrap(), it.next().unwrap(), it.next().unwrap(), it.next().unwrap());
    let comment_of: HashMap<String, Value> = comments.iter().map(|r| (key(r), r.get(3).cloned().unwrap_or(Value::Null))).collect();
    let pk_set: HashSet<String> = pks.iter().map(|r| key(r)).collect();
    let opt = |v: Option<&Value>| match v {
        None | Some(Value::Null) => None,
        other => Some(js_str(other)),
    };
    Ok(NativeIntrospection {
        tables: tables
            .iter()
            .map(|r| NativeTable {
                schema: cell(r, 0),
                name: cell(r, 1),
                comment: opt(r.get(2)),
                row_estimate: match r.get(3) {
                    None | Some(Value::Null) => None,
                    Some(v) => Some(js_num(v)),
                },
            })
            .collect(),
        columns: columns
            .iter()
            .map(|r| NativeColumn {
                schema: cell(r, 0),
                table: cell(r, 1),
                name: cell(r, 2),
                comment: opt(comment_of.get(&key(r))),
                native_type: Some(cell(r, 3)),
                pk: pk_set.contains(&key(r)),
                nullable: r.get(4).and_then(Value::as_str) == Some("Y"),
            })
            .collect(),
        foreign_keys: fks
            .iter()
            .map(|r| NativeForeignKey { schema: cell(r, 0), table: cell(r, 1), column: cell(r, 2), ref_schema: cell(r, 3), ref_table: cell(r, 4), ref_column: cell(r, 5) })
            .collect(),
        missing: if missing.is_empty() { None } else { Some(missing) },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owners_as_written_and_in_capitals() {
        let sql = introspection_sql("ora", &["hr".into(), "HR".into(), "Sales".into()]);
        assert!(sql[1].1.contains("owner IN ('hr', 'HR', 'Sales', 'SALES')"), "{}", sql[1].1);
        assert!(sql[0].1.contains("\"ora\".sys.all_tables"));
        let none = introspection_sql("ora", &[]);
        assert!(none[3].1.contains("k.owner NOT IN ('SYS','SYSTEM',"));
    }
}
