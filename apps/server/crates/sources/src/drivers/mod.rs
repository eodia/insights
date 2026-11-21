//! Pilotes natifs (`packages/drivers`) — administration seulement : tester une connexion avant de
//! créer son catalogue Trino, et lire ce que Trino n'expose pas (clés primaires et étrangères,
//! commentaires, volumétrie estimée). Aucune requête d'utilisateur ne passe par ici.
//!
//! Oracle n'a pas de pilote natif ici : node-oracledb tourne en mode « thin » (pur JS), alors que
//! le crate `oracle` exige l'Instant Client. Son dictionnaire est lu par Trino, dans le catalogue
//! de la source (voir [`oracle`]).

mod mongo;
mod mssql;
mod mysql;
pub mod oracle;
mod pg;
mod snowflake;

use crate::catalogs::Settings;
use crate::util::{js_num, js_str};
use eodia_base::state::Shared;
use serde::Serialize;
use serde_json::Value;
use std::future::Future;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct NativeTable {
    pub schema: String,
    pub name: String,
    pub comment: Option<String>,
    pub row_estimate: Option<f64>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct NativeColumn {
    pub schema: String,
    pub table: String,
    pub name: String,
    pub comment: Option<String>,
    pub native_type: Option<String>,
    pub pk: bool,
    pub nullable: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct NativeForeignKey {
    pub schema: String,
    pub table: String,
    pub column: String,
    pub ref_schema: String,
    pub ref_table: String,
    pub ref_column: String,
}

/// What could not be read this time (too slow, say): what the catalog knows of it is kept.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq, Hash)]
pub enum NativePart {
    #[serde(rename = "tables")]
    Tables,
    #[serde(rename = "columns")]
    Columns,
    #[serde(rename = "comments")]
    Comments,
    #[serde(rename = "keys")]
    Keys,
    #[serde(rename = "foreignKeys")]
    ForeignKeys,
}

pub const ALL_NATIVE_PARTS: [NativePart; 5] = [NativePart::Tables, NativePart::Columns, NativePart::Comments, NativePart::Keys, NativePart::ForeignKeys];

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct NativeIntrospection {
    pub tables: Vec<NativeTable>,
    pub columns: Vec<NativeColumn>,
    pub foreign_keys: Vec<NativeForeignKey>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub missing: Option<Vec<NativePart>>,
}

#[derive(Debug, Clone, Default)]
pub struct IntrospectOptions {
    /// The schemas to read — those the sync keeps: a huge dictionary is not read whole.
    pub schemas: Vec<String>,
    /// How long each query may take.
    pub timeout_ms: Option<u64>,
    /// The source's Trino catalog: Oracle's dictionary is read through it.
    pub catalog: Option<String>,
}

/// `{ ok, version?, error?, ms }`, as the drivers' `TestResult`.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct TestResult {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub ms: u64,
}

pub(crate) const TIMEOUT_MS: u64 = 10_000;

pub(crate) fn s(st: &Settings, k: &str) -> String {
    js_str(st.get(k))
}

/// `v === true || v === 'true' || v === 1`.
pub(crate) fn b(st: &Settings, k: &str) -> bool {
    match st.get(k) {
        Some(Value::Bool(v)) => *v,
        Some(Value::String(v)) => v == "true",
        Some(Value::Number(n)) => n.as_f64() == Some(1.0),
        _ => false,
    }
}

/// `Number(v) > 0 ? Number(v) : d`.
pub(crate) fn n(st: &Settings, k: &str, d: u16) -> u16 {
    let v = match st.get(k) {
        None => f64::NAN,
        Some(v) => js_num(v),
    };
    if v.is_finite() && v > 0.0 && v <= f64::from(u16::MAX) {
        v as u16
    } else {
        d
    }
}

/// The schemas of an engine that hold its own machinery, never synchronised.
pub fn system_schemas(engine: &str) -> &'static [&'static str] {
    match engine {
        "postgresql" => &["pg_catalog", "information_schema", "pg_toast"],
        "mysql" => &["mysql", "information_schema", "performance_schema", "sys"],
        "sqlserver" => &[
            "sys",
            "information_schema",
            "guest",
            "db_owner",
            "db_accessadmin",
            "db_securityadmin",
            "db_ddladmin",
            "db_backupoperator",
            "db_datareader",
            "db_datawriter",
            "db_denydatareader",
            "db_denydatawriter",
        ],
        "oracle" => &[
            "sys",
            "system",
            "outln",
            "xdb",
            "mdsys",
            "ctxsys",
            "ordsys",
            "wmsys",
            "appqossys",
            "dbsnmp",
            "gsmadmin_internal",
            "lbacsys",
            "ojvmsys",
            "olapsys",
            "dvsys",
            "audsys",
            "dbsfwuser",
            "orddata",
            "ordplugins",
            "si_informtn_schema",
            "remote_scheduler_agent",
            "gsmuser",
            "gsmcatuser",
            "gsmrootuser",
            "dip",
            "xs$null",
            "anonymous",
            "sysbackup",
            "sysdg",
            "syskm",
            "sysrac",
            "sys$umf",
            "ggsys",
            "dgpdb_int",
            "dvf",
            "mddata",
            "spatial_csw_admin_usr",
            "spatial_wfs_admin_usr",
            "flows_files",
            "apex_public_user",
            "apex_rest_public_user",
            "apex_listener",
            "ords_metadata",
            "ords_public_user",
            "oracle_ocm",
            "xdbext",
            "xdbpm",
            "mgmt_view",
            "olapsys",
            "owbsys",
            "owbsys_audit",
        ],
        "snowflake" => &["information_schema"],
        "mongodb" => &["admin", "local", "config", "information_schema"],
        // Iceberg's own `system` schema lists the tables of the catalog (`iceberg_tables`).
        "iceberg" => &["information_schema", "system"],
        "trino" => &["information_schema"],
        _ => &[],
    }
}

/// A schema of the engine's own machinery. A Trino connector set by hand is read by what it is:
/// an Iceberg one has Iceberg's `system` schema too. Oracle's APEX ones carry a version.
pub fn is_system_schema(engine: &str, name: &str, config: Option<&Value>) -> bool {
    let n = name.to_lowercase();
    if engine == "trino" && js_str(config.and_then(|c| c.get("connector"))).to_lowercase() == "iceberg" && system_schemas("iceberg").contains(&n.as_str()) {
        return true;
    }
    if system_schemas(engine).contains(&n.as_str()) {
        return true;
    }
    engine == "oracle" && n.strip_prefix("apex_").is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit()))
}

/// Runs `fut` with the drivers' 10 s deadline, timed.
async fn timed<F>(fut: F) -> TestResult
where
    F: Future<Output = Result<Option<String>, String>>,
{
    let start = Instant::now();
    let out = tokio::time::timeout(Duration::from_millis(TIMEOUT_MS), fut).await;
    let ms = start.elapsed().as_millis() as u64;
    match out {
        Ok(Ok(version)) => TestResult { ok: true, version: version.filter(|v| !v.is_empty()), error: None, ms },
        Ok(Err(error)) => TestResult { ok: false, version: None, error: Some(error), ms },
        Err(_) => TestResult { ok: false, version: None, error: Some(format!("Délai dépassé ({} s).", TIMEOUT_MS / 1000)), ms },
    }
}

/// Opens a connection with the engine's own driver and reads its version.
pub async fn test_connection(st: &Shared, engine: &str, settings: &Settings) -> TestResult {
    match engine {
        "postgresql" => timed(pg::version(settings)).await,
        "mysql" => timed(mysql::version(settings)).await,
        "sqlserver" => timed(mssql::version(settings)).await,
        "oracle" => timed(oracle::version(st, settings)).await,
        "snowflake" => timed(snowflake::version(st, settings)).await,
        "mongodb" => timed(mongo::version(settings)).await,
        // Iceberg or a raw Trino connector has no native driver: the catalog creation is the test.
        _ => timed(async { Ok(None) }).await,
    }
}

/// What Trino does not tell: keys, comments, volumes. Empty for a bare Trino connector.
pub async fn introspect(st: &Shared, engine: &str, settings: &Settings, opts: &IntrospectOptions) -> Result<NativeIntrospection, String> {
    match engine {
        "postgresql" => pg::introspect(settings).await,
        "mysql" => mysql::introspect(settings).await,
        "sqlserver" => mssql::introspect(settings).await,
        "oracle" => oracle::introspect(st, settings, opts).await,
        "snowflake" => snowflake::introspect(st, settings).await,
        "mongodb" => mongo::introspect(settings).await,
        _ => Ok(NativeIntrospection::default()),
    }
}

/// `r.R === null ? null : Number(r.R)` for a value read as text or number.
pub(crate) fn estimate(v: &Value) -> Option<f64> {
    if v.is_null() {
        None
    } else {
        Some(js_num(v))
    }
}

/// `err.message` of a connection that could not open, as Node words the common ones.
pub(crate) fn io_message(err: &std::io::Error, host: &str, port: u16) -> String {
    match err.kind() {
        std::io::ErrorKind::ConnectionRefused => format!("connect ECONNREFUSED {host}:{port}"),
        std::io::ErrorKind::TimedOut => format!("connect ETIMEDOUT {host}:{port}"),
        _ => err.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn system_schemas_as_node() {
        assert!(is_system_schema("postgresql", "PG_CATALOG", None));
        assert!(!is_system_schema("postgresql", "public", None));
        assert!(is_system_schema("oracle", "APEX_230200", None));
        assert!(!is_system_schema("oracle", "apex_app", None));
        assert!(is_system_schema("trino", "system", Some(&json!({ "connector": "Iceberg" }))));
        assert!(!is_system_schema("trino", "system", Some(&json!({ "connector": "tpch" }))));
    }

    #[test]
    fn settings_read_as_javascript() {
        let st = json!({ "port": "55434", "bad": "x", "zero": 0, "ssl": "true", "one": 1, "s1": "1" });
        let st = st.as_object().unwrap();
        assert_eq!(n(st, "port", 5432), 55434);
        assert_eq!(n(st, "bad", 5432), 5432);
        assert_eq!(n(st, "zero", 5432), 5432);
        assert_eq!(n(st, "none", 3306), 3306);
        assert!(b(st, "ssl") && b(st, "one") && !b(st, "s1") && !b(st, "none"));
    }

    #[test]
    fn test_result_as_json() {
        let ok = TestResult { ok: true, version: Some("PostgreSQL 17".into()), error: None, ms: 3 };
        assert_eq!(serde_json::to_string(&ok).unwrap(), r#"{"ok":true,"version":"PostgreSQL 17","ms":3}"#);
        let ko = TestResult { ok: false, version: None, error: Some("x".into()), ms: 3 };
        assert_eq!(serde_json::to_string(&ko).unwrap(), r#"{"ok":false,"error":"x","ms":3}"#);
    }
}
