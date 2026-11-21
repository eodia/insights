//! La source que tient l'application hôte (`packages/core/src/host/source.ts`) : elle la pose par
//! l'API (`PUT /api/v1/host/source`, jeton de service signé du secret partagé), jamais à la main
//! ici. Son catalogue Trino se connecte avec un rôle de service, qui ne lit que la structure ;
//! chaque personne y lit les données avec son propre rôle, que l'hôte lui donne
//! (`eodia_base::host`) et que portent ses requêtes (`user-credential-name`…).

use crate::catalogs;
use crate::datasources::{catalog_definition, request_sync};
use crate::util::{buffer, js_num, num_json, obj, one, truthy, txt};
use eodia_base::db::{p, Param};
use eodia_base::host::{DELEGATED_PASSWORD, DELEGATED_USER};
use eodia_base::{params, AppError, Shared};
use regex::Regex;
use serde_json::{json, Map, Value};
use std::sync::LazyLock;

fn log(m: &str) {
    println!("[eodia] application hôte : {m}");
}

/// The source as the host describes it: a PostgreSQL database, its service role, its schemas.
#[derive(Debug, Clone, PartialEq)]
pub struct HostSource {
    pub catalog: String,
    pub name: String,
    pub description: Option<String>,
    pub host: String,
    pub port: Option<f64>,
    pub database: String,
    pub ssl: bool,
    pub user: String,
    pub password: String,
    /// The schemas shown, with the label each reads under.
    pub schemas: Vec<(String, Option<String>)>,
}

static CATALOG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z][a-z0-9_]{0,62}$").unwrap());

/// `checkHostSource`: the host's description, checked — `INVALID_INPUT` on what cannot be a source.
pub fn check_host_source(input: &Value) -> Result<HostSource, AppError> {
    let empty = Map::new();
    let src = input.as_object().unwrap_or(&empty);
    let text = |k: &str| -> Result<String, AppError> {
        match src.get(k).and_then(Value::as_str).map(str::trim) {
            Some(v) if !v.is_empty() => Ok(v.to_string()),
            _ => Err(AppError::new("INVALID_INPUT", format!("« {k} » manquant."))),
        }
    };
    let catalog = text("catalog")?;
    if !CATALOG.is_match(&catalog) {
        return Err(AppError::new("INVALID_INPUT", format!("Nom de catalogue invalide : « {catalog} ».")));
    }
    let name = text("name")?;
    let host = text("host")?;
    let database = text("database")?;
    let user = text("user")?;
    let schemas = src
        .get("schemas")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
        .iter()
        .filter_map(|s| {
            let schema = s.get("schema")?.as_str()?.to_string();
            let label = s.get("label").and_then(Value::as_str).filter(|l| !l.is_empty()).map(String::from);
            Some((schema, label))
        })
        .collect();
    Ok(HostSource {
        catalog,
        name,
        description: src.get("description").and_then(Value::as_str).map(String::from),
        host,
        port: src.get("port").map(js_num),
        database,
        ssl: src.get("ssl") == Some(&Value::Bool(true)),
        user,
        password: src.get("password").and_then(Value::as_str).unwrap_or("").to_string(),
        schemas,
    })
}

/// `managedSource`: the source's settings and options, as the host describes it.
pub fn managed_source(src: &HostSource) -> (Map<String, Value>, Map<String, Value>) {
    let port = src.port.filter(|n| !n.is_nan() && *n != 0.0).unwrap_or(5432.0);
    let config = json!({ "host": src.host, "port": num_json(port), "database": src.database, "user": src.user, "ssl": src.ssl });
    let schemas: Vec<&(String, Option<String>)> = src.schemas.iter().filter(|(s, _)| !s.is_empty()).collect();
    // No schema yet: one no one has, rather than every schema of the database.
    let names: Vec<Value> = if schemas.is_empty() { vec![json!("-")] } else { schemas.iter().map(|(s, _)| json!(s)).collect() };
    let labels: Map<String, Value> = schemas.iter().filter_map(|(s, l)| l.as_ref().map(|l| (s.clone(), json!(l)))).collect();
    let options = json!({
        "delegated": true,
        "native_sql": false,
        "schemas": names,
        "schema_labels": labels,
        "trino_properties": { "user-credential-name": DELEGATED_USER, "password-credential-name": DELEGATED_PASSWORD },
    });
    (obj(Some(&config)), obj(Some(&options)))
}

/// `JSON.stringify(stable(v))`: keys sorted, numbers as JavaScript writes them.
fn stable(v: &Value) -> String {
    match v {
        Value::Array(a) => format!("[{}]", a.iter().map(stable).collect::<Vec<_>>().join(",")),
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            let parts: Vec<String> = keys.iter().map(|k| format!("{}:{}", Value::String((*k).clone()), stable(&m[*k]))).collect();
            format!("{{{}}}", parts.join(","))
        }
        Value::Number(n) => n.as_f64().map(eodia_base::jsnum::js_to_string).unwrap_or_else(|| n.to_string()),
        other => other.to_string(),
    }
}

/// `sameJson`: equal as JSON, whatever the order of keys (PostgreSQL's `jsonb` keeps its own).
pub fn same_json(a: &Value, b: &Value) -> bool {
    stable(a) == stable(b)
}

/// `applyHostSource`: creates or brings up to date the host's source from its description; its
/// structure is synchronised again when its schemas changed. `CONFLICT` when the catalog is a
/// source made by hand here.
pub async fn apply_host_source(st: &Shared, input: &HostSource) -> Result<Value, AppError> {
    let (config, new_options) = managed_source(input);
    let catalog = input.catalog.as_str();
    let existing = one(st, "SELECT id, config, secret, options FROM datasource WHERE catalog = $1", &params![catalog]).await?;
    let existing_options = existing.as_ref().map(|r| obj(r.get("options")));
    if existing_options.as_ref().is_some_and(|o| !truthy(o.get("delegated"))) {
        return Err(AppError::new("CONFLICT", format!("Le catalogue « {catalog} » existe déjà, créé à la main.")));
    }
    let saved_password: Option<Value> = match existing.as_ref().and_then(|r| buffer(r.get("secret"))) {
        Some(bytes) => {
            let text = eodia_base::crypto::decrypt(&st.cfg.secret_key, &bytes)
                .ok_or_else(|| eodia_base::error::internal("Unsupported state or unable to authenticate data"))?;
            let v: Value = serde_json::from_str(&text).map_err(eodia_base::error::internal)?;
            v.get("password").cloned()
        }
        None => None,
    };
    // Kept: what was set on it besides the host's description.
    let mut options = existing_options.clone().unwrap_or_default();
    for (k, v) in &new_options {
        options.insert(k.clone(), v.clone());
    }
    let (options_v, config_v) = (Value::Object(options.clone()), Value::Object(config.clone()));
    let changed = match &existing {
        None => true,
        Some(r) => {
            !same_json(r.get("config").unwrap_or(&Value::Null), &config_v)
                || saved_password.as_ref().and_then(Value::as_str) != Some(input.password.as_str())
                || !same_json(r.get("options").unwrap_or(&Value::Null), &options_v)
        }
    };
    let description = input.description.as_ref().map_or(Value::Null, |d| json!(d));
    if let (Some(r), false) = (&existing, changed) {
        let id = txt(r, "id");
        crate::util::exec(
            st,
            "UPDATE datasource SET name = $2, description = $3 WHERE id = $1 AND (name <> $2 OR description IS DISTINCT FROM $3)",
            &[p(&id), p(&input.name), p(&description)],
        )
        .await?;
        return Ok(json!({ "id": id, "catalog": catalog, "changed": false }));
    }

    let mut settings = config.clone();
    settings.insert("password".into(), json!(input.password));
    let def = catalog_definition(catalog, "postgresql", &options, settings);
    if let Err(e) = catalogs::put_catalog(st, &def).await {
        // Nothing saved: the host's next call tries again, rather than finding it « unchanged ».
        log(&format!("Trino refuse le catalogue « {catalog} » : {}", e.0));
        return Err(AppError::new("CONNECTION_FAILED", format!("Trino refuse le catalogue « {catalog} » : {}", e.0)));
    }
    let secret = Param::Bytes(eodia_base::crypto::encrypt(&st.cfg.secret_key, &json!({ "password": input.password }).to_string()));
    let keys = vec!["password".to_string()];
    let id = match &existing {
        Some(r) => {
            let id = txt(r, "id");
            crate::util::exec(
                st,
                "UPDATE datasource SET name = $2, description = $3, config = $4, secret = $5, secret_keys = $6, options = $7, updated_at = now() WHERE id = $1",
                &[p(&id), p(&input.name), p(&description), p(&config_v), secret, p(&keys), p(&options_v)],
            )
            .await?;
            id
        }
        None => {
            let c = st.db().await?;
            let workspace = eodia_base::workspaces::default_workspace(&c).await?;
            drop(c);
            let row = one(
                st,
                "INSERT INTO datasource (name, engine, catalog, description, config, secret, secret_keys, options, schedule, workspace_id)
       VALUES ($1, 'postgresql', $2, $3, $4, $5, $6, $7, 'hourly', $8)
       ON CONFLICT (catalog) DO NOTHING RETURNING id",
                &[p(&input.name), p(catalog), p(&description), p(&config_v), secret, p(&keys), p(&options_v), p(&workspace)],
            )
            .await?;
            // Another call created it meanwhile: it is up to date.
            let Some(row) = row else {
                let other = one(st, "SELECT id FROM datasource WHERE catalog = $1", &params![catalog]).await?;
                return Ok(json!({ "id": other.map(|o| txt(&o, "id")).unwrap_or_default(), "catalog": catalog, "changed": false }));
            };
            txt(&row, "id")
        }
    };
    st.changed();
    // The schemas changed: their structure follows at once.
    let schemas_changed = existing_options
        .as_ref()
        .is_none_or(|o| !same_json(o.get("schemas").unwrap_or(&Value::Null), options.get("schemas").unwrap_or(&Value::Null)));
    if schemas_changed {
        request_sync(st, &id, None, Some(&["schema".to_string()])).await?;
    }
    log(&if existing.is_some() { format!("source « {catalog} » actualisée.") } else { format!("source « {catalog} » créée.") });
    Ok(json!({ "id": id, "catalog": catalog, "changed": true }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_schemas_labels_and_credential_names() {
        let src = check_host_source(&json!({
            "catalog": "erp", "name": "ERP", "host": "db", "port": 5432, "database": "erp", "user": "erp_insights", "password": "s",
            "schemas": [{ "schema": "atelier", "label": "Atelier Lumen" }, { "schema": "compta" }, { "nope": 1 }],
        }))
        .unwrap();
        let (config, options) = managed_source(&src);
        assert_eq!(Value::Object(config), json!({ "host": "db", "port": 5432, "database": "erp", "user": "erp_insights", "ssl": false }));
        assert_eq!(options["schemas"], json!(["atelier", "compta"]));
        assert_eq!(options["schema_labels"], json!({ "atelier": "Atelier Lumen" }));
        assert_eq!(options["trino_properties"]["password-credential-name"], json!("delegated_password"));
        // No schema yet: one no one has, never all of the database.
        let bare = check_host_source(&json!({ "catalog": "erp", "name": "ERP", "host": "db", "database": "b", "user": "u" })).unwrap();
        assert_eq!(managed_source(&bare).1["schemas"], json!(["-"]));
        assert_eq!(bare.password, "");
    }

    #[test]
    fn checks_the_hosts_description() {
        let refused = |v: Value| check_host_source(&v).unwrap_err().message;
        assert_eq!(refused(json!({ "catalog": "Not-A-Name", "name": "x" })), "Nom de catalogue invalide : « Not-A-Name ».");
        assert_eq!(refused(json!({ "catalog": "erp", "name": "ERP" })), "« host » manquant.");
        assert_eq!(refused(Value::Null), "« catalog » manquant.");
    }

    #[test]
    fn compares_settings_whatever_the_order_of_their_keys() {
        assert!(same_json(&json!({ "a": 1, "b": { "c": [1, 2], "d": 2 } }), &json!({ "b": { "d": 2, "c": [1, 2] }, "a": 1.0 })));
        assert!(!same_json(&json!({ "a": [1, 2] }), &json!({ "a": [2, 1] })));
    }
}
