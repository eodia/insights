//! Migrations du catalogue (`apps/server/migrations/NNNN_nom.sql`) : des fichiers SQL numérotés,
//! embarqués dans le binaire (ou lus dans `CATALOG_MIGRATIONS_DIR`), appliqués chacun dans sa
//! transaction et notés avec leur somme de contrôle dans `catalog_migration`. Une migration
//! publiée (`sealed.json`) ne change plus jamais : une installation dont la somme diffère refuse
//! de démarrer.

use sha2::{Digest, Sha256};
use std::path::Path;

#[derive(Debug, Clone)]
pub struct Migration {
    pub id: i32,
    pub name: String,
    pub sql: String,
    pub checksum: String,
}

mod embedded {
    include!(concat!(env!("OUT_DIR"), "/migrations.rs"));
}

/// SHA-256 hex of a migration, line endings brought to LF.
pub fn checksum_of(sql: &str) -> String {
    Sha256::digest(sql.replace("\r\n", "\n").as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

fn migration_of(file: &str, sql: &str) -> Migration {
    let sql = sql.replace("\r\n", "\n");
    let checksum = checksum_of(&sql);
    Migration { id: file[..4].parse().unwrap_or(0), name: file[5..file.len() - 4].to_string(), sql, checksum }
}

/// The migrations built into the binary (`apps/server/migrations`), in order.
pub fn embedded_migrations() -> Vec<Migration> {
    embedded::EMBEDDED.iter().map(|(file, sql)| migration_of(file, sql)).collect()
}

/// The migrations of `dir` if given, else those built in.
pub fn migrations_of(dir: Option<&Path>) -> Result<Vec<Migration>, String> {
    match dir {
        Some(dir) => list_migrations(dir),
        None => Ok(embedded_migrations()),
    }
}

/// `sealed.json` of `dir` if given, else the one built in: `(release, file, sha256)`.
pub fn sealed_of(dir: Option<&Path>) -> Result<Vec<(String, String, String)>, String> {
    let text = match dir {
        Some(dir) => std::fs::read_to_string(dir.join("sealed.json")).map_err(|e| format!("sealed.json : {e}"))?,
        None => embedded::SEALED.to_string(),
    };
    let raw: serde_json::Value = serde_json::from_str(&text).map_err(|e| format!("sealed.json illisible : {e}"))?;
    let mut out = Vec::new();
    for (release, files) in raw.as_object().into_iter().flatten() {
        for (file, sum) in files.as_object().into_iter().flatten() {
            out.push((release.clone(), file.clone(), sum.as_str().unwrap_or_default().to_string()));
        }
    }
    Ok(out)
}

/// Every sealed migration still exists, under its name, with its text: the problems found.
pub fn verify_sealed(all: &[Migration], sealed: &[(String, String, String)]) -> Vec<String> {
    let file_of = |m: &Migration| format!("{:04}_{}.sql", m.id, m.name);
    let mut problems = Vec::new();
    for (release, file, sum) in sealed {
        match all.iter().find(|m| file_of(m) == *file) {
            None => match all.iter().find(|m| file.get(..4) == Some(&format!("{:04}", m.id))) {
                Some(renamed) => problems.push(format!("{file} (scellée en {release}) a été renommée en {}.", file_of(renamed))),
                None => problems.push(format!("{file} (scellée en {release}) a disparu.")),
            },
            Some(m) if m.checksum != *sum => problems.push(format!(
                "{file} a été modifiée après sa publication en {release} : remettez-la telle quelle et écrivez le changement dans une nouvelle migration (pnpm catalog new <nom>)."
            )),
            Some(_) => {}
        }
    }
    problems
}

/// What the catalog recorded: `(id, name, checksum, applied_at)`; empty before the first migration.
pub async fn applied(pool: &deadpool_postgres::Pool, schema: &str) -> Result<Vec<(i32, String, String, String)>, String> {
    let client = pool.get().await.map_err(|e| e.to_string())?;
    let err = |e: tokio_postgres::Error| e.to_string();
    let exists: Option<String> =
        client.query_one("SELECT to_regclass($1)::text", &[&format!("{schema}.catalog_migration")]).await.map_err(err)?.get(0);
    if exists.is_none() {
        return Ok(Vec::new());
    }
    let rows = client
        .query(
            &format!("SELECT id, name, checksum, to_char(applied_at AT TIME ZONE 'UTC', 'YYYY-MM-DD HH24:MI') FROM {schema}.catalog_migration ORDER BY id"),
            &[],
        )
        .await
        .map_err(err)?;
    Ok(rows.iter().map(|r| (r.get(0), r.get(1), r.get(2), r.get(3))).collect())
}

/// `NNNN_name.sql` of `dir`, in order, CRLF read as LF.
pub fn list_migrations(dir: &Path) -> Result<Vec<Migration>, String> {
    let re = regex::Regex::new(r"^\d{4}_[a-z0-9_]+\.sql$").unwrap();
    let mut files: Vec<String> = std::fs::read_dir(dir)
        .map_err(|e| format!("Migrations introuvables dans {} : {e}", dir.display()))?
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|f| re.is_match(f))
        .collect();
    files.sort();
    files
        .into_iter()
        .map(|file| {
            let sql = std::fs::read_to_string(dir.join(&file)).map_err(|e| format!("{file} : {e}"))?;
            Ok(migration_of(&file, &sql))
        })
        .collect()
}

fn mismatch(migration: &str) -> String {
    format!(
        "CATALOG_CHECKSUM_MISMATCH : la migration {migration} a changé depuis son application. Une migration appliquée ne se modifie pas : créez-en une nouvelle."
    )
}

/// The pending migrations (of `dir`, else those built in), in order, each in its own
/// transaction. Their names.
pub async fn migrate(pool: &deadpool_postgres::Pool, dir: Option<&Path>, schema: &str) -> Result<Vec<String>, String> {
    let migrations = migrations_of(dir)?;
    let client = pool.get().await.map_err(|e| e.to_string())?;
    let err = |e: tokio_postgres::Error| e.to_string();
    client.batch_execute("SELECT pg_advisory_lock(727274)").await.map_err(err)?;
    let result = async {
        client.batch_execute(&format!("CREATE SCHEMA IF NOT EXISTS {schema}")).await.map_err(err)?;
        client.batch_execute(&format!("SET search_path TO {schema}, public")).await.map_err(err)?;
        client
            .batch_execute(
                "CREATE TABLE IF NOT EXISTS catalog_migration (
        id int PRIMARY KEY, name text NOT NULL, checksum text NOT NULL, applied_at timestamptz NOT NULL DEFAULT now())",
            )
            .await
            .map_err(err)?;
        let done: std::collections::HashMap<i32, String> =
            client.query("SELECT id, checksum FROM catalog_migration", &[]).await.map_err(err)?.iter().map(|r| (r.get(0), r.get(1))).collect();
        let mut applied = Vec::new();
        for m in &migrations {
            let label = format!("{}_{}", m.id, m.name);
            if let Some(known) = done.get(&m.id) {
                if *known != m.checksum {
                    return Err(mismatch(&label));
                }
                continue;
            }
            client.batch_execute("BEGIN").await.map_err(err)?;
            let step = async {
                client.batch_execute(&m.sql).await?;
                client.execute("INSERT INTO catalog_migration (id, name, checksum) VALUES ($1, $2, $3)", &[&m.id, &m.name, &m.checksum]).await?;
                client.batch_execute("COMMIT").await
            }
            .await;
            if let Err(e) = step {
                let _ = client.batch_execute("ROLLBACK").await;
                return Err(format!("migration {label} : {e}"));
            }
            applied.push(label);
        }
        Ok(applied)
    }
    .await;
    let _ = client.batch_execute("SELECT pg_advisory_unlock(727274)").await;
    // The pooled connection's search_path came from its options; this SET kept it the same.
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sealed_migrations_are_untouched() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../migrations");
        let list = list_migrations(&dir).unwrap();
        assert!(!list.is_empty());
        assert!(list.iter().enumerate().all(|(i, m)| m.id as usize == i + 1), "numéros consécutifs depuis 0001");
        // Built in, the same files.
        let built: Vec<_> = embedded_migrations().into_iter().map(|m| (m.id, m.checksum)).collect();
        assert_eq!(built, list.iter().map(|m| (m.id, m.checksum.clone())).collect::<Vec<_>>());
        // A published migration never changes: `pnpm catalog new <nom>` writes the next one.
        let sealed = sealed_of(Some(&dir)).unwrap();
        assert!(!sealed.is_empty());
        assert_eq!(verify_sealed(&list, &sealed), Vec::<String>::new());
    }

    #[test]
    fn a_changed_migration_is_refused() {
        let mut list = embedded_migrations();
        let sealed = sealed_of(None).unwrap();
        list[0].checksum = checksum_of("SELECT 1");
        let problems = verify_sealed(&list, &sealed);
        assert_eq!(problems.len(), 1);
        assert!(problems[0].starts_with("0001_catalogue.sql a été modifiée"));
        list.remove(1);
        assert!(verify_sealed(&list, &sealed).iter().any(|p| p.contains("a disparu")));
    }
}
