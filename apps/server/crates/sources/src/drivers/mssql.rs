//! SQL Server, comme `mssql` (tedious) : délai de requête de 60 s.

use super::{b, n, s, NativeColumn, NativeForeignKey, NativeIntrospection, NativeTable};
use crate::catalogs::Settings;
use std::time::Duration;
use tiberius::{AuthMethod, Client, Config, EncryptionLevel, Row};
use tokio::net::TcpStream;
use tokio_util::compat::{Compat, TokioAsyncWriteCompatExt};

type Mssql = Client<Compat<TcpStream>>;

fn message(err: tiberius::error::Error) -> String {
    match err {
        tiberius::error::Error::Server(e) => e.message().to_string(),
        other => other.to_string(),
    }
}

async fn pool(st: &Settings) -> Result<Mssql, String> {
    let (host, port) = (s(st, "host"), n(st, "port", 1433));
    let mut cfg = Config::new();
    cfg.host(&host);
    cfg.port(port);
    let db = s(st, "database");
    if !db.is_empty() {
        cfg.database(db);
    }
    cfg.authentication(AuthMethod::sql_server(s(st, "user"), s(st, "password")));
    if b(st, "encrypt") {
        cfg.encryption(EncryptionLevel::Required);
        if b(st, "trust_server_certificate") {
            cfg.trust_cert();
        }
    } else {
        // Only the login is encrypted, as tedious does without `encrypt`: its certificate is not checked.
        cfg.encryption(EncryptionLevel::Off);
        cfg.trust_cert();
    }
    let tcp = TcpStream::connect(cfg.get_addr()).await.map_err(|e| super::io_message(&e, &host, port))?;
    let _ = tcp.set_nodelay(true);
    Client::connect(cfg, tcp.compat_write()).await.map_err(message)
}

async fn query(c: &mut Mssql, sql: &str) -> Result<Vec<Row>, String> {
    let run = async { c.simple_query(sql).await?.into_first_result().await };
    match tokio::time::timeout(Duration::from_secs(60), run).await {
        Ok(r) => r.map_err(message),
        Err(_) => Err("Timeout: Request failed to complete in 60000ms".into()),
    }
}

fn text(r: &Row, i: usize) -> Option<String> {
    r.try_get::<&str, _>(i).ok().flatten().map(String::from)
}

fn int(r: &Row, i: usize) -> Option<f64> {
    if let Ok(v) = r.try_get::<i64, _>(i) {
        return v.map(|v| v as f64);
    }
    if let Ok(v) = r.try_get::<i32, _>(i) {
        return v.map(f64::from);
    }
    if let Ok(v) = r.try_get::<tiberius::numeric::Numeric, _>(i) {
        return v.map(f64::from);
    }
    None
}

pub(super) async fn version(st: &Settings) -> Result<Option<String>, String> {
    let mut c = pool(st).await?;
    let rows = query(&mut c, "SELECT @@VERSION AS v").await?;
    let v = rows.first().and_then(|r| text(r, 0)).unwrap_or_default();
    let _ = c.close().await;
    Ok(Some(v.split('\n').next().unwrap_or_default().to_string()))
}

pub(super) async fn introspect(st: &Settings) -> Result<NativeIntrospection, String> {
    let mut c = pool(st).await?;
    let out = async {
        let tables = query(
            &mut c,
            "
      SELECT s.name AS s, t.name AS t, CAST(ep.value AS nvarchar(4000)) AS c,
             (SELECT SUM(p.rows) FROM sys.partitions p WHERE p.object_id = t.object_id AND p.index_id IN (0, 1)) AS r
      FROM sys.tables t JOIN sys.schemas s ON s.schema_id = t.schema_id
      LEFT JOIN sys.extended_properties ep ON ep.major_id = t.object_id AND ep.minor_id = 0 AND ep.name = 'MS_Description'",
        )
        .await?;
        let columns = query(
            &mut c,
            "
      SELECT s.name AS s, t.name AS t, c.name AS n, CAST(ep.value AS nvarchar(4000)) AS cm, ty.name AS ty, c.is_nullable AS nu,
             CASE WHEN EXISTS (SELECT 1 FROM sys.index_columns ic JOIN sys.indexes i ON i.object_id = ic.object_id AND i.index_id = ic.index_id
                               WHERE i.is_primary_key = 1 AND ic.object_id = c.object_id AND ic.column_id = c.column_id) THEN 1 ELSE 0 END AS pk
      FROM sys.columns c JOIN sys.tables t ON t.object_id = c.object_id JOIN sys.schemas s ON s.schema_id = t.schema_id
      JOIN sys.types ty ON ty.user_type_id = c.user_type_id
      LEFT JOIN sys.extended_properties ep ON ep.major_id = c.object_id AND ep.minor_id = c.column_id AND ep.name = 'MS_Description'",
        )
        .await?;
        let fks = query(
            &mut c,
            "
      SELECT sp.name AS s, tp.name AS t, cp.name AS n, sr.name AS rs, tr.name AS rt, cr.name AS rc
      FROM sys.foreign_key_columns fkc
      JOIN sys.tables tp ON tp.object_id = fkc.parent_object_id JOIN sys.schemas sp ON sp.schema_id = tp.schema_id
      JOIN sys.columns cp ON cp.object_id = fkc.parent_object_id AND cp.column_id = fkc.parent_column_id
      JOIN sys.tables tr ON tr.object_id = fkc.referenced_object_id JOIN sys.schemas sr ON sr.schema_id = tr.schema_id
      JOIN sys.columns cr ON cr.object_id = fkc.referenced_object_id AND cr.column_id = fkc.referenced_column_id",
        )
        .await?;
        let t = |r: &Row, i| text(r, i).unwrap_or_default();
        Ok(NativeIntrospection {
            tables: tables.iter().map(|r| NativeTable { schema: t(r, 0), name: t(r, 1), comment: text(r, 2), row_estimate: int(r, 3) }).collect(),
            columns: columns
                .iter()
                .map(|r| NativeColumn {
                    schema: t(r, 0),
                    table: t(r, 1),
                    name: t(r, 2),
                    comment: text(r, 3),
                    native_type: text(r, 4),
                    pk: int(r, 6) == Some(1.0),
                    nullable: r.try_get::<bool, _>(5).ok().flatten().unwrap_or(false),
                })
                .collect(),
            foreign_keys: fks
                .iter()
                .map(|r| NativeForeignKey { schema: t(r, 0), table: t(r, 1), column: t(r, 2), ref_schema: t(r, 3), ref_table: t(r, 4), ref_column: t(r, 5) })
                .collect(),
            missing: None,
        })
    }
    .await;
    let _ = c.close().await;
    out
}
