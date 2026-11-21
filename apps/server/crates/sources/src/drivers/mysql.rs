//! MySQL, comme `mysql2` : sans base par défaut (« Base de données » liste celles que la source
//! garde, pas une base où se connecter).

use super::{b, n, s, NativeColumn, NativeForeignKey, NativeIntrospection, NativeTable, TIMEOUT_MS};
use crate::catalogs::Settings;
use mysql_async::prelude::Queryable;
use mysql_async::{Conn, OptsBuilder, Row, SslOpts, Value as My};
use std::time::Duration;

fn message(err: mysql_async::Error) -> String {
    match err {
        mysql_async::Error::Server(e) => e.message,
        mysql_async::Error::Io(mysql_async::IoError::Io(e)) => e.to_string(),
        other => other.to_string(),
    }
}

async fn conn(st: &Settings) -> Result<Conn, String> {
    let (host, port) = (s(st, "host"), n(st, "port", 3306));
    let mut opts = OptsBuilder::default().ip_or_hostname(host.clone()).tcp_port(port).user(Some(s(st, "user"))).pass(Some(s(st, "password")));
    if b(st, "ssl") {
        opts = opts.ssl_opts(Some(SslOpts::default().with_danger_accept_invalid_certs(true).with_danger_skip_domain_validation(true)));
    }
    match tokio::time::timeout(Duration::from_millis(TIMEOUT_MS), Conn::new(opts)).await {
        Ok(Ok(c)) => Ok(c),
        Ok(Err(mysql_async::Error::Io(mysql_async::IoError::Io(e)))) => Err(super::io_message(&e, &host, port)),
        Ok(Err(e)) => Err(message(e)),
        Err(_) => Err("connect ETIMEDOUT".into()),
    }
}

/// `String(v ?? '')` of a MySQL value.
fn text(v: Option<&My>) -> String {
    match v {
        None | Some(My::NULL) => String::new(),
        Some(My::Bytes(b)) => String::from_utf8_lossy(b).into_owned(),
        Some(My::Int(i)) => i.to_string(),
        Some(My::UInt(u)) => u.to_string(),
        Some(My::Float(f)) => crate::util::js_str(Some(&serde_json::json!(f64::from(*f)))),
        Some(My::Double(f)) => crate::util::js_str(Some(&serde_json::json!(f))),
        Some(other) => other.as_sql(true),
    }
}

fn nullable_text(v: Option<&My>) -> Option<String> {
    Some(text(v)).filter(|t| !t.is_empty())
}

fn number(v: Option<&My>) -> Option<f64> {
    match v {
        None | Some(My::NULL) => None,
        Some(My::Int(i)) => Some(*i as f64),
        Some(My::UInt(u)) => Some(*u as f64),
        other => Some(eodia_base::jsnum::js_number(&text(other)).unwrap_or(f64::NAN)),
    }
}

pub(super) async fn version(st: &Settings) -> Result<Option<String>, String> {
    let mut c = conn(st).await?;
    let out = async {
        let rows: Vec<Row> = c.query("SELECT VERSION() AS v").await.map_err(message)?;
        let v = text(rows.first().and_then(|r| r.as_ref(0)));
        if let Some(wanted) = eodia_base::snapshot::source_schemas("mysql", &serde_json::Value::Object(st.clone())) {
            let found: Vec<Row> = c.query("SELECT LOWER(SCHEMA_NAME) AS n FROM information_schema.SCHEMATA").await.map_err(message)?;
            let known: std::collections::HashSet<String> = found.iter().map(|r| text(r.as_ref(0))).collect();
            // The set's order is that of the names typed, as a JS `Set`.
            let typed: Vec<String> = s(st, "database").split(',').map(|d| d.trim().to_lowercase()).filter(|d| !d.is_empty()).collect();
            let mut missing: Vec<String> = vec![];
            for d in typed {
                if wanted.contains(&d) && !known.contains(&d) && !missing.contains(&d) {
                    missing.push(d);
                }
            }
            if !missing.is_empty() {
                return Err(format!("base introuvable ou invisible pour cet utilisateur : {}", missing.join(", ")));
            }
        }
        Ok(Some(format!("MySQL {v}")))
    }
    .await;
    let _ = c.disconnect().await;
    out
}

pub(super) async fn introspect(st: &Settings) -> Result<NativeIntrospection, String> {
    let mut c = conn(st).await?;
    let out = async {
        let w = "NOT IN ('mysql','information_schema','performance_schema','sys')";
        let tables: Vec<Row> = c
            .query(format!("SELECT TABLE_SCHEMA AS s, TABLE_NAME AS t, TABLE_COMMENT AS c, TABLE_ROWS AS r FROM information_schema.TABLES WHERE TABLE_SCHEMA {w}"))
            .await
            .map_err(message)?;
        let columns: Vec<Row> = c
            .query(format!(
                "SELECT TABLE_SCHEMA AS s, TABLE_NAME AS t, COLUMN_NAME AS n, COLUMN_COMMENT AS c, COLUMN_TYPE AS ty, IS_NULLABLE AS nu, COLUMN_KEY AS k FROM information_schema.COLUMNS WHERE TABLE_SCHEMA {w}"
            ))
            .await
            .map_err(message)?;
        let fks: Vec<Row> = c
            .query(format!(
                "SELECT TABLE_SCHEMA AS s, TABLE_NAME AS t, COLUMN_NAME AS n, REFERENCED_TABLE_SCHEMA AS rs, REFERENCED_TABLE_NAME AS rt, REFERENCED_COLUMN_NAME AS rc
       FROM information_schema.KEY_COLUMN_USAGE WHERE REFERENCED_TABLE_NAME IS NOT NULL AND TABLE_SCHEMA {w}"
            ))
            .await
            .map_err(message)?;
        Ok(NativeIntrospection {
            tables: tables
                .iter()
                .map(|r| NativeTable { schema: text(r.as_ref(0)), name: text(r.as_ref(1)), comment: nullable_text(r.as_ref(2)), row_estimate: number(r.as_ref(3)) })
                .collect(),
            columns: columns
                .iter()
                .map(|r| NativeColumn {
                    schema: text(r.as_ref(0)),
                    table: text(r.as_ref(1)),
                    name: text(r.as_ref(2)),
                    comment: nullable_text(r.as_ref(3)),
                    native_type: Some(text(r.as_ref(4))),
                    pk: text(r.as_ref(6)) == "PRI",
                    nullable: text(r.as_ref(5)) == "YES",
                })
                .collect(),
            foreign_keys: fks
                .iter()
                .map(|r| NativeForeignKey {
                    schema: text(r.as_ref(0)),
                    table: text(r.as_ref(1)),
                    column: text(r.as_ref(2)),
                    ref_schema: text(r.as_ref(3)),
                    ref_table: text(r.as_ref(4)),
                    ref_column: text(r.as_ref(5)),
                })
                .collect(),
            missing: None,
        })
    }
    .await;
    let _ = c.disconnect().await;
    out
}
