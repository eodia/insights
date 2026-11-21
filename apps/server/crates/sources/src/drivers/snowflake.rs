//! Snowflake par son API REST (celle des pilotes officiels) : `login-request`, puis
//! `query-request` par instruction, résultats JSON, morceaux (`chunks`) compris.

use super::{estimate, s, NativeColumn, NativeForeignKey, NativeIntrospection, NativeTable, TIMEOUT_MS};
use crate::catalogs::{snowflake_account, Settings};
use crate::util::js_str;
use eodia_base::state::Shared;
use serde_json::{json, Map, Value};
use std::io::Read;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

type Row = Map<String, Value>;

struct Session {
    base: String,
    token: String,
}

fn uuid() -> String {
    let b = eodia_base::crypto::random_bytes::<16>();
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("{}-{}-4{}-a{}-{}", &h[0..8], &h[8..12], &h[13..16], &h[17..20], &h[20..32])
}

fn failure(body: &Value) -> String {
    let m = js_str(body.get("message"));
    if m.is_empty() {
        "Échec de la requête Snowflake.".into()
    } else {
        m
    }
}

async fn login(st: &Shared, settings: &Settings) -> Result<Session, String> {
    let account = snowflake_account(&s(settings, "account"));
    let base = format!("https://{account}.snowflakecomputing.com");
    let mut query = vec![("databaseName", s(settings, "database")), ("warehouse", s(settings, "warehouse"))];
    if !s(settings, "role").is_empty() {
        query.push(("roleName", s(settings, "role")));
    }
    let body = json!({ "data": {
        "CLIENT_APP_ID": "JavaScript",
        "CLIENT_APP_VERSION": "2.0.0",
        "ACCOUNT_NAME": account.split('.').next().unwrap_or_default().to_uppercase(),
        "LOGIN_NAME": s(settings, "user"),
        "PASSWORD": s(settings, "password"),
        "SESSION_PARAMETERS": { "QUERY_RESULT_FORMAT": "JSON" },
    }});
    let res = st
        .https
        .post(format!("{base}/session/v1/login-request"))
        .query(&query)
        .query(&[("requestId", uuid())])
        .header("accept", "application/json")
        .timeout(Duration::from_millis(TIMEOUT_MS))
        .json(&body)
        .send()
        .await
        .map_err(|e| e.to_string())?;
    let out: Value = res.json().await.map_err(|e| e.to_string())?;
    if out.get("success") != Some(&Value::Bool(true)) {
        return Err(failure(&out));
    }
    let token = js_str(out.pointer("/data/token"));
    Ok(Session { base, token })
}

async fn chunk(st: &Shared, data: &Value, url: &str) -> Result<Vec<Value>, String> {
    let mut req = st.https.get(url);
    if let Some(headers) = data.get("chunkHeaders").and_then(Value::as_object) {
        for (k, v) in headers {
            req = req.header(k.as_str(), js_str(Some(v)));
        }
    } else if let Some(qrmk) = data.get("qrmk").and_then(Value::as_str) {
        req = req.header("x-amz-server-side-encryption-customer-algorithm", "AES256").header("x-amz-server-side-encryption-customer-key", qrmk);
    }
    let bytes = req.send().await.map_err(|e| e.to_string())?.bytes().await.map_err(|e| e.to_string())?;
    let text = if bytes.starts_with(&[0x1f, 0x8b]) {
        let mut out = String::new();
        flate2::read::GzDecoder::new(&bytes[..]).read_to_string(&mut out).map_err(|e| e.to_string())?;
        out
    } else {
        String::from_utf8_lossy(&bytes).into_owned()
    };
    let rows: Value = serde_json::from_str(&format!("[{text}]")).map_err(|e| e.to_string())?;
    Ok(rows.as_array().cloned().unwrap_or_default())
}

async fn execute(st: &Shared, session: &Session, sql: &str, sequence: u64) -> Result<Vec<Row>, String> {
    let auth = format!("Snowflake Token=\"{}\"", session.token);
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
    let res = st
        .https
        .post(format!("{}/queries/v1/query-request", session.base))
        .query(&[("requestId", uuid())])
        .header("accept", "application/snowflake")
        .header("authorization", &auth)
        .json(&json!({ "sqlText": sql, "asyncExec": false, "sequenceId": sequence, "querySubmissionTime": now }))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    let mut out: Value = res.json().await.map_err(|e| e.to_string())?;
    // Still running past the server's wait: its result is asked for until it comes.
    while js_str(out.get("code")) == "333334" {
        let Some(url) = out.pointer("/data/getResultUrl").and_then(Value::as_str).map(String::from) else { break };
        tokio::time::sleep(Duration::from_millis(500)).await;
        out = st
            .https
            .get(format!("{}{url}", session.base))
            .header("accept", "application/snowflake")
            .header("authorization", &auth)
            .send()
            .await
            .map_err(|e| e.to_string())?
            .json()
            .await
            .map_err(|e| e.to_string())?;
    }
    if out.get("success") != Some(&Value::Bool(true)) {
        return Err(failure(&out));
    }
    let data = out.get("data").cloned().unwrap_or(Value::Null);
    let names: Vec<String> = data.get("rowtype").and_then(Value::as_array).map(|a| a.iter().map(|c| js_str(c.get("name"))).collect()).unwrap_or_default();
    let mut raw: Vec<Value> = data.get("rowset").and_then(Value::as_array).cloned().unwrap_or_default();
    for c in data.get("chunks").and_then(Value::as_array).cloned().unwrap_or_default() {
        if let Some(url) = c.get("url").and_then(Value::as_str) {
            raw.extend(chunk(st, &data, url).await?);
        }
    }
    Ok(raw
        .into_iter()
        .map(|r| {
            let cells = r.as_array().cloned().unwrap_or_default();
            names.iter().cloned().zip(cells.into_iter().chain(std::iter::repeat(Value::Null))).collect()
        })
        .collect())
}

async fn run(st: &Shared, settings: &Settings, sqls: &[&str]) -> Result<Vec<Vec<Row>>, String> {
    let session = login(st, settings).await?;
    let mut out = vec![];
    for (i, sql) in sqls.iter().enumerate() {
        out.push(execute(st, &session, sql, i as u64 + 1).await?);
    }
    // The session is closed, as `conn.destroy`.
    let _ = st
        .https
        .post(format!("{}/session?delete=true", session.base))
        .header("authorization", format!("Snowflake Token=\"{}\"", session.token))
        .header("accept", "application/snowflake")
        .send()
        .await;
    Ok(out)
}

pub(super) async fn version(st: &Shared, settings: &Settings) -> Result<Option<String>, String> {
    let rows = run(st, settings, &["SELECT CURRENT_VERSION() AS V"]).await?;
    Ok(Some(format!("Snowflake {}", js_str(rows.first().and_then(|r| r.first()).and_then(|r| r.get("V"))))))
}

fn opt_text(v: Option<&Value>) -> Option<String> {
    match v {
        None | Some(Value::Null) => None,
        other => Some(js_str(other)),
    }
}

pub(super) async fn introspect(st: &Shared, settings: &Settings) -> Result<NativeIntrospection, String> {
    let mut parts = run(
        st,
        settings,
        &[
            "SELECT TABLE_SCHEMA AS S, TABLE_NAME AS T, COMMENT AS C, ROW_COUNT AS R FROM INFORMATION_SCHEMA.TABLES WHERE TABLE_SCHEMA <> 'INFORMATION_SCHEMA'",
            "SELECT TABLE_SCHEMA AS S, TABLE_NAME AS T, COLUMN_NAME AS N, COMMENT AS C, DATA_TYPE AS TY, IS_NULLABLE AS NU FROM INFORMATION_SCHEMA.COLUMNS WHERE TABLE_SCHEMA <> 'INFORMATION_SCHEMA'",
            "SHOW PRIMARY KEYS IN DATABASE",
            "SHOW IMPORTED KEYS IN DATABASE",
        ],
    )
    .await?
    .into_iter();
    let (tables, columns, pks, fks) = (parts.next().unwrap_or_default(), parts.next().unwrap_or_default(), parts.next().unwrap_or_default(), parts.next().unwrap_or_default());
    let g = |r: &Row, k: &str| js_str(r.get(k));
    let pk_set: std::collections::HashSet<String> = pks.iter().map(|r| format!("{}.{}.{}", g(r, "schema_name"), g(r, "table_name"), g(r, "column_name")).to_lowercase()).collect();
    Ok(NativeIntrospection {
        tables: tables
            .iter()
            .map(|r| NativeTable { schema: g(r, "S"), name: g(r, "T"), comment: opt_text(r.get("C")), row_estimate: estimate(r.get("R").unwrap_or(&Value::Null)) })
            .collect(),
        columns: columns
            .iter()
            .map(|r| NativeColumn {
                schema: g(r, "S"),
                table: g(r, "T"),
                name: g(r, "N"),
                comment: opt_text(r.get("C")),
                native_type: Some(g(r, "TY")),
                pk: pk_set.contains(&format!("{}.{}.{}", g(r, "S"), g(r, "T"), g(r, "N")).to_lowercase()),
                nullable: g(r, "NU") == "YES",
            })
            .collect(),
        foreign_keys: fks
            .iter()
            .map(|r| NativeForeignKey {
                schema: g(r, "fk_schema_name"),
                table: g(r, "fk_table_name"),
                column: g(r, "fk_column_name"),
                ref_schema: g(r, "pk_schema_name"),
                ref_table: g(r, "pk_table_name"),
                ref_column: g(r, "pk_column_name"),
            })
            .collect(),
        missing: None,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn request_ids_are_uuids() {
        let id = super::uuid();
        assert_eq!(id.len(), 36);
        assert_eq!(&id[14..15], "4");
    }
}
