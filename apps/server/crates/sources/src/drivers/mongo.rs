//! MongoDB : les collections de chaque base, `_id` pour clé, volumes estimés.

use super::{s, system_schemas, NativeColumn, NativeIntrospection, NativeTable, TIMEOUT_MS};
use crate::catalogs::Settings;
use mongodb::bson::doc;
use mongodb::options::ClientOptions;
use mongodb::Client;
use std::time::Duration;

fn message(err: mongodb::error::Error) -> String {
    match *err.kind {
        mongodb::error::ErrorKind::Command(ref c) => c.message.clone(),
        mongodb::error::ErrorKind::Authentication { ref message, .. } => message.clone(),
        _ => err.to_string(),
    }
}

async fn client(st: &Settings) -> Result<Client, String> {
    let mut opts = ClientOptions::parse(s(st, "connection_url")).await.map_err(message)?;
    opts.server_selection_timeout = Some(Duration::from_millis(TIMEOUT_MS));
    opts.connect_timeout = Some(Duration::from_millis(TIMEOUT_MS));
    let client = Client::with_options(opts).map_err(message)?;
    // `client.connect()`: a server is reached before anything is read.
    client.database("admin").run_command(doc! { "ping": 1 }).await.map_err(message)?;
    Ok(client)
}

pub(super) async fn version(st: &Settings) -> Result<Option<String>, String> {
    let c = client(st).await?;
    let info = c.database("admin").run_command(doc! { "buildInfo": 1 }).await.map_err(message);
    c.shutdown().await;
    let info = info?;
    let v = match info.get("version") {
        Some(mongodb::bson::Bson::String(v)) => v.clone(),
        Some(other) => other.to_string(),
        None => String::new(),
    };
    Ok(Some(format!("MongoDB {v}")))
}

pub(super) async fn introspect(st: &Settings) -> Result<NativeIntrospection, String> {
    let c = client(st).await?;
    let out = async {
        let dbs = c.list_database_names().await.map_err(message)?;
        let mut tables = vec![];
        let mut columns = vec![];
        for db_name in dbs {
            if system_schemas("mongodb").contains(&db_name.as_str()) {
                continue;
            }
            let db = c.database(&db_name);
            for name in db.list_collection_names().await.map_err(message)? {
                if name.starts_with("system.") || name == "_schema" {
                    continue;
                }
                let count = db.collection::<mongodb::bson::Document>(&name).estimated_document_count().await.ok().map(|n| n as f64);
                tables.push(NativeTable { schema: db_name.clone(), name: name.clone(), comment: None, row_estimate: count });
                columns.push(NativeColumn {
                    schema: db_name.clone(),
                    table: name,
                    name: "_id".into(),
                    comment: None,
                    native_type: Some("ObjectId".into()),
                    pk: true,
                    nullable: false,
                });
            }
        }
        Ok(NativeIntrospection { tables, columns, foreign_keys: vec![], missing: None })
    }
    .await;
    c.shutdown().await;
    out
}
