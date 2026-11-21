//! Catalogues dynamiques (`packages/engine/src/catalogs.ts`) : chaque source devient un catalogue
//! Trino, créé par `CREATE CATALOG … USING <connecteur> WITH (…)`. Trino tourne avec
//! `catalog.store=memory` : l'application est la source de vérité et recrée les catalogues.

use crate::util::{js_str, strip_accents};
use eodia_base::state::Shared;
use eodia_base::trino::{self, quote_ident, quote_string, TrinoError};
use eodia_contracts::constants::{CATALOG_NAME_RE, ENGINE_SPECS};
use indexmap::IndexMap;
use regex::Regex;
use serde_json::{Map, Value};
use std::collections::HashSet;
use std::sync::LazyLock;

/// Connection settings and secrets, merged.
pub type Settings = Map<String, Value>;

#[derive(Debug, Clone)]
pub struct CatalogDefinition {
    pub catalog: String,
    pub engine: String,
    pub settings: Settings,
    /// Extra properties from the source's « Avancé » tab.
    pub extra: IndexMap<String, String>,
    /// The host Trino uses for `localhost` (`host.docker.internal` in development).
    pub localhost_alias: Option<String>,
}

fn st(s: &Settings, k: &str) -> String {
    js_str(s.get(k))
}

fn bool_of(v: Option<&Value>) -> bool {
    match v {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => s == "true" || s == "1",
        Some(Value::Number(n)) => n.as_f64() == Some(1.0),
        _ => false,
    }
}

static LOCALHOST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(localhost|127\.0\.0\.1|::1)$").unwrap());

fn host_for(def: &CatalogDefinition) -> String {
    let host = st(&def.settings, "host").trim().to_string();
    match &def.localhost_alias {
        Some(alias) if !alias.is_empty() && LOCALHOST.is_match(&host) => alias.clone(),
        _ => host,
    }
}

const JDBC_DEFAULTS: [(&str, &str); 4] = [
    ("metadata.cache-ttl", "10m"),
    ("metadata.cache-missing", "true"),
    ("case-insensitive-name-matching", "true"),
    ("case-insensitive-name-matching.cache-ttl", "10m"),
];

fn or(v: String, d: &str) -> String {
    if v.is_empty() {
        d.to_string()
    } else {
        v
    }
}

type Props = IndexMap<String, String>;

fn put(p: &mut Props, k: &str, v: impl Into<String>) {
    p.insert(k.to_string(), v.into());
}

fn jdbc(p: &mut Props, url: String, s: &Settings) {
    put(p, "connection-url", url);
    put(p, "connection-user", st(s, "user"));
    put(p, "connection-password", st(s, "password"));
    for (k, v) in JDBC_DEFAULTS {
        put(p, k, v);
    }
}

/// `catalogProperties`: the catalog properties of a source, without the extras.
pub fn catalog_properties(def: &CatalogDefinition) -> Props {
    let s = &def.settings;
    let host = host_for(def);
    let mut p = Props::new();
    match def.engine.as_str() {
        "postgresql" => {
            let params = if bool_of(s.get("ssl")) { "?sslmode=require" } else { "" };
            jdbc(&mut p, format!("jdbc:postgresql://{host}:{}/{}{params}", or(st(s, "port"), "5432"), st(s, "database")), s);
            put(&mut p, "postgresql.array-mapping", "AS_ARRAY");
        }
        "mysql" => {
            let params = if bool_of(s.get("ssl")) { "?sslMode=REQUIRED" } else { "" };
            jdbc(&mut p, format!("jdbc:mysql://{host}:{}{params}", or(st(s, "port"), "3306")), s);
        }
        "sqlserver" => {
            let mut parts = vec![
                format!("jdbc:sqlserver://{host}:{}", or(st(s, "port"), "1433")),
                format!("databaseName={}", st(s, "database")),
                format!("encrypt={}", if bool_of(s.get("encrypt")) { "true" } else { "false" }),
            ];
            if bool_of(s.get("trust_server_certificate")) {
                parts.push("trustServerCertificate=true".into());
            }
            jdbc(&mut p, parts.join(";"), s);
        }
        "oracle" => {
            jdbc(&mut p, format!("jdbc:oracle:thin:@//{host}:{}/{}", or(st(s, "port"), "1521"), st(s, "service")), s);
        }
        "snowflake" => {
            let account = snowflake_account(&st(s, "account"));
            put(&mut p, "connection-url", format!("jdbc:snowflake://{account}.snowflakecomputing.com"));
            put(&mut p, "connection-user", st(s, "user"));
            put(&mut p, "connection-password", st(s, "password"));
            put(&mut p, "snowflake.account", account);
            put(&mut p, "snowflake.database", st(s, "database"));
            put(&mut p, "snowflake.warehouse", st(s, "warehouse"));
            if !st(s, "role").is_empty() {
                put(&mut p, "snowflake.role", st(s, "role"));
            }
            for (k, v) in JDBC_DEFAULTS {
                put(&mut p, k, v);
            }
        }
        "mongodb" => {
            let mut url = st(s, "connection_url");
            if let Some(alias) = def.localhost_alias.as_deref().filter(|a| !a.is_empty()) {
                static AT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)@(localhost|127\.0\.0\.1)([:/])").unwrap());
                static START: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(mongodb(?:\+srv)?://)(localhost|127\.0\.0\.1)([:/])").unwrap());
                url = AT.replace(&url, format!("@{}$2", alias.replace('$', "$$"))).into_owned();
                url = START.replace(&url, format!("${{1}}{}$3", alias.replace('$', "$$"))).into_owned();
            }
            put(&mut p, "mongodb.connection-url", url);
            put(&mut p, "mongodb.case-insensitive-name-matching", "true");
        }
        "iceberg" => return iceberg_properties(def),
        "trino" => return parse_properties(&st(s, "properties")),
        _ => {}
    }
    p
}

/// The account without `.snowflakecomputing.com`.
pub fn snowflake_account(account: &str) -> String {
    static SUFFIX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\.snowflakecomputing\.com$").unwrap());
    SUFFIX.replace(account, "").into_owned()
}

/// `localhost` in the URLs of a list (`thrift://localhost:9083,…`) as Trino reaches it.
fn alias_urls(def: &CatalogDefinition, urls: &str) -> String {
    let Some(alias) = def.localhost_alias.as_deref().filter(|a| !a.is_empty()) else { return urls.to_string() };
    // `(?=[:/,]|$)` without look-ahead: the following character is matched and put back.
    static URL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)(://)(localhost|127\.0\.0\.1)([:/,]|$)").unwrap());
    URL.replace_all(urls, |c: &regex::Captures| format!("{}{alias}{}", &c[1], &c[3])).into_owned()
}

fn iceberg_properties(def: &CatalogDefinition) -> Props {
    let s = &def.settings;
    let kind = or(st(s, "catalog_type"), "hive_metastore");
    let mut p = Props::new();
    put(&mut p, "iceberg.catalog.type", kind.clone());
    if kind == "hive_metastore" {
        put(&mut p, "hive.metastore.uri", alias_urls(def, st(s, "metastore_uri").trim()));
    }
    if kind == "rest" {
        put(&mut p, "iceberg.rest-catalog.uri", alias_urls(def, st(s, "rest_uri").trim()));
        put(&mut p, "iceberg.rest-catalog.warehouse", st(s, "warehouse").trim());
        if !st(s, "rest_credential").is_empty() || !st(s, "rest_token").is_empty() {
            put(&mut p, "iceberg.rest-catalog.security", "OAUTH2");
            if !st(s, "rest_credential").is_empty() {
                put(&mut p, "iceberg.rest-catalog.oauth2.credential", st(s, "rest_credential"));
            } else {
                put(&mut p, "iceberg.rest-catalog.oauth2.token", st(s, "rest_token"));
            }
            if !st(s, "rest_scope").trim().is_empty() {
                put(&mut p, "iceberg.rest-catalog.oauth2.scope", st(s, "rest_scope").trim());
            }
        }
        if bool_of(s.get("vended_credentials")) {
            put(&mut p, "iceberg.rest-catalog.vended-credentials-enabled", "true");
        }
    }
    if kind == "glue" {
        put(&mut p, "hive.metastore.glue.region", st(s, "glue_region").trim());
        put(&mut p, "hive.metastore.glue.aws-access-key", st(s, "s3_access_key"));
        put(&mut p, "hive.metastore.glue.aws-secret-key", st(s, "s3_secret_key"));
    }
    put(&mut p, "fs.s3.enabled", "true");
    put(&mut p, "s3.endpoint", alias_urls(def, st(s, "s3_endpoint").trim()));
    put(&mut p, "s3.region", or(st(s, "s3_region").trim().to_string(), "us-east-1"));
    put(&mut p, "s3.aws-access-key", st(s, "s3_access_key"));
    put(&mut p, "s3.aws-secret-key", st(s, "s3_secret_key"));
    if bool_of(s.get("s3_path_style")) {
        put(&mut p, "s3.path-style-access", "true");
    }
    p
}

/// `clé=valeur` lines, `#` comments ignored.
pub fn parse_properties(text: &str) -> Props {
    let mut out = Props::new();
    for raw in text.split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw).trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some(eq) = line.find('=') else { continue };
        if eq == 0 {
            continue;
        }
        out.insert(line[..eq].trim().to_string(), line[eq + 1..].trim().to_string());
    }
    out
}

/// `connectorOf`: for the advanced engine, the connector typed; else the engine's.
pub fn connector_of(engine: &str, settings: &Settings) -> String {
    if engine == "trino" {
        return st(settings, "connector").trim().to_string();
    }
    ENGINE_SPECS[engine]["connector"].as_str().unwrap_or_default().to_string()
}

static CATALOG_NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(CATALOG_NAME_RE).unwrap());

/// Whether a catalog name is one Trino and the application accept.
pub fn valid_catalog_name(name: &str) -> bool {
    CATALOG_NAME.is_match(name)
}

/// `createCatalogSql`: every value is a quoted literal.
pub fn create_catalog_sql(def: &CatalogDefinition) -> Result<String, String> {
    if !valid_catalog_name(&def.catalog) {
        return Err(format!("Nom de catalogue invalide : {}", def.catalog));
    }
    let connector = connector_of(&def.engine, &def.settings);
    static CONNECTOR: LazyLock<Regex> = LazyLock::new(|| Regex::new("^[a-z][a-z0-9_]*$").unwrap());
    if !CONNECTOR.is_match(&connector) {
        return Err(format!("Connecteur invalide : {connector}"));
    }
    let mut props = catalog_properties(def);
    for (k, v) in &def.extra {
        props.insert(k.clone(), v.clone());
    }
    let entries: Vec<String> = props.iter().filter(|(_, v)| !v.is_empty()).map(|(k, v)| format!("{} = {}", quote_ident(k), quote_string(v))).collect();
    let with = if entries.is_empty() { String::new() } else { format!(" WITH ({})", entries.join(", ")) };
    Ok(format!("CREATE CATALOG {} USING {connector}{with}", quote_ident(&def.catalog)))
}

pub fn drop_catalog_sql(catalog: &str) -> String {
    format!("DROP CATALOG IF EXISTS {}", quote_ident(catalog))
}

/// `catalogNameFor`: `Ventes Europe` → `ventes_europe`, not one already taken.
pub fn catalog_name_for(name: &str, taken: &HashSet<String>) -> String {
    let folded = strip_accents(name).to_lowercase();
    let mut base = String::new();
    let mut in_gap = false;
    for c in folded.chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            base.push(c);
            in_gap = false;
        } else if !in_gap {
            base.push('_');
            in_gap = true;
        }
    }
    let mut base = base.trim_matches('_').to_string();
    if base.starts_with(|c: char| c.is_ascii_digit()) {
        base = format!("s_{base}");
    }
    // `.slice(0, 50)`: the name is ASCII by now.
    base.truncate(50);
    if base.is_empty() {
        base = "source".into();
    }
    let reserved = |n: &str| n == "system" || n == "information_schema" || taken.contains(n);
    if !reserved(&base) {
        return base;
    }
    let mut i = 2;
    loop {
        let candidate = format!("{base}_{i}");
        if !reserved(&candidate) {
            return candidate;
        }
        i += 1;
    }
}

/// A statement of the service itself (`engine.run` without a user).
pub async fn service(st: &Shared, sql: &str) -> Result<trino::TrinoResult, TrinoError> {
    trino::service(st.clone(), sql).await
}

/// The text of a failure of [`put_catalog`].
#[derive(Debug)]
pub struct CatalogError(pub String);

fn message(err: TrinoError) -> CatalogError {
    CatalogError(crate::util::trino_message(&err, trino::SERVICE_TIMEOUT_MS))
}

/// `putCatalog`: dropped first when present, so a new password takes effect.
pub async fn put_catalog(st: &Shared, def: &CatalogDefinition) -> Result<(), CatalogError> {
    service(st, &drop_catalog_sql(&def.catalog)).await.map_err(message)?;
    let mut def = def.clone();
    if def.localhost_alias.is_none() {
        def.localhost_alias = st.cfg.trino_localhost_alias.clone();
    }
    let sql = create_catalog_sql(&def).map_err(CatalogError)?;
    service(st, &sql).await.map_err(message)?;
    Ok(())
}

pub async fn drop_catalog(st: &Shared, catalog: &str) -> Result<(), CatalogError> {
    service(st, &drop_catalog_sql(catalog)).await.map(|_| ()).map_err(message)
}

/// `SHOW CATALOGS`.
pub async fn catalogs(st: &Shared) -> Result<Vec<String>, CatalogError> {
    let res = service(st, "SHOW CATALOGS").await.map_err(message)?;
    Ok(res.data.iter().map(|r| crate::util::js_string(&r[0])).collect())
}

/// `engine.ensureCatalogs`: creates the catalogs the coordinator lacks — after its restart, say.
pub async fn ensure_catalog_defs(st: &Shared, defs: &[CatalogDefinition]) -> Result<(Vec<String>, Vec<(String, String)>), CatalogError> {
    let present: HashSet<String> = catalogs(st).await?.into_iter().collect();
    let (mut created, mut failed) = (vec![], vec![]);
    for def in defs {
        if present.contains(&def.catalog) {
            continue;
        }
        match put_catalog(st, def).await {
            Ok(()) => created.push(def.catalog.clone()),
            Err(e) => failed.push((def.catalog.clone(), e.0)),
        }
    }
    Ok((created, failed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn def(engine: &str, settings: Value, alias: Option<&str>) -> CatalogDefinition {
        CatalogDefinition {
            catalog: "ventes".into(),
            engine: engine.into(),
            settings: settings.as_object().unwrap().clone(),
            extra: IndexMap::new(),
            localhost_alias: alias.map(String::from),
        }
    }

    #[test]
    fn postgres_catalog_as_node() {
        let d = def("postgresql", json!({ "host": "localhost", "port": 55434, "database": "boutique", "user": "demo", "password": "x'y", "ssl": false }), Some("host.docker.internal"));
        assert_eq!(
            create_catalog_sql(&d).unwrap(),
            "CREATE CATALOG \"ventes\" USING postgresql WITH (\"connection-url\" = 'jdbc:postgresql://host.docker.internal:55434/boutique', \"connection-user\" = 'demo', \"connection-password\" = 'x''y', \"metadata.cache-ttl\" = '10m', \"metadata.cache-missing\" = 'true', \"case-insensitive-name-matching\" = 'true', \"case-insensitive-name-matching.cache-ttl\" = '10m', \"postgresql.array-mapping\" = 'AS_ARRAY')"
        );
    }

    #[test]
    fn extras_override_in_place_and_empty_values_drop() {
        let mut d = def("mysql", json!({ "host": "db", "user": "u", "ssl": "true" }), None);
        d.extra.insert("metadata.cache-ttl".into(), "1m".into());
        d.extra.insert("x.y".into(), "z".into());
        let sql = create_catalog_sql(&d).unwrap();
        assert!(sql.starts_with("CREATE CATALOG \"ventes\" USING mysql WITH (\"connection-url\" = 'jdbc:mysql://db:3306?sslMode=REQUIRED', \"connection-user\" = 'u', \"metadata.cache-ttl\" = '1m'"));
        assert!(sql.ends_with("\"x.y\" = 'z')"));
        assert!(!sql.contains("connection-password"));
    }

    #[test]
    fn mongodb_and_iceberg_aliases() {
        let d = def("mongodb", json!({ "connection_url": "mongodb://u:p@localhost:27017/" }), Some("h"));
        assert_eq!(catalog_properties(&d)["mongodb.connection-url"], "mongodb://u:p@h:27017/");
        let d = def("mongodb", json!({ "connection_url": "mongodb://127.0.0.1/x" }), Some("h"));
        assert_eq!(catalog_properties(&d)["mongodb.connection-url"], "mongodb://h/x");
        let d = def("iceberg", json!({ "metastore_uri": " thrift://localhost:9083,thrift://localhost " }), Some("h"));
        let p = catalog_properties(&d);
        assert_eq!(p["hive.metastore.uri"], "thrift://h:9083,thrift://h");
        assert_eq!(p["s3.region"], "us-east-1");
        assert_eq!(p.keys().next().unwrap(), "iceberg.catalog.type");
    }

    #[test]
    fn advanced_connector_and_names() {
        let d = def("trino", json!({ "connector": "tpch", "properties": "# x\r\ntpch.splits-per-node=4\n=bad\nk = v = w\n" }), None);
        assert_eq!(create_catalog_sql(&d).unwrap(), "CREATE CATALOG \"ventes\" USING tpch WITH (\"tpch.splits-per-node\" = '4', \"k\" = 'v = w')");
        let bad = def("trino", json!({ "connector": "Tpch" }), None);
        assert_eq!(create_catalog_sql(&bad).unwrap_err(), "Connecteur invalide : Tpch");
        let taken: HashSet<String> = ["ventes_europe".to_string()].into();
        assert_eq!(catalog_name_for("Ventes Europe", &taken), "ventes_europe_2");
        assert_eq!(catalog_name_for("  Électricité 2024!", &HashSet::new()), "electricite_2024");
        assert_eq!(catalog_name_for("2024 ventes", &HashSet::new()), "s_2024_ventes");
        assert_eq!(catalog_name_for("!!!", &HashSet::new()), "source");
        assert_eq!(catalog_name_for("System", &HashSet::new()), "system_2");
        assert_eq!(snowflake_account("XY12.eu-west-1.SnowflakeComputing.com"), "XY12.eu-west-1");
    }
}
