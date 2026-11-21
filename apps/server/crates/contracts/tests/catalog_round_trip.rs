//! The questions and dashboards of the real catalogue (docker compose, :55435): each reads into
//! the Rust types and writes back to the very same JSON, and passes the zod schemas. Skipped
//! when the catalogue is not running.

use eodia_contracts::{schemas, types};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{json, Value};

fn url() -> String {
    std::env::var("CATALOG_DATABASE_URL").unwrap_or_else(|_| "postgres://eodia:eodia@localhost:55435/eodia".into())
}

fn same<T: Serialize + DeserializeOwned>(what: &str, v: &Value, failures: &mut Vec<String>) {
    match serde_json::from_value::<T>(v.clone()) {
        Ok(t) => {
            let back = serde_json::to_value(&t).unwrap();
            if &back != v {
                failures.push(format!("{what} : relu différemment\n  avant : {v}\n  après : {back}"));
            }
        }
        Err(e) => failures.push(format!("{what} : {e}\n  {v}")),
    }
}

#[tokio::test]
async fn catalog_json_round_trips() {
    let Ok((client, conn)) = tokio_postgres::connect(&url(), tokio_postgres::NoTls).await else {
        eprintln!("catalogue injoignable : test ignoré");
        return;
    };
    tokio::spawn(conn);
    let mut failures = Vec::new();
    let questions = client.query("SELECT id::text, query, visualization FROM eodia.question", &[]).await.unwrap();
    for r in &questions {
        let id: String = r.get(0);
        let query: Value = r.get(1);
        let viz: Value = r.get(2);
        same::<types::QuestionQuery>(&format!("question {id} query"), &query, &mut failures);
        same::<types::Visualization>(&format!("question {id} visualization"), &viz, &mut failures);
        if let Err(e) = schemas::QUESTION_QUERY.parse(&query) {
            failures.push(format!("question {id} : refusée par QuestionQuerySchema {}", json!(e)));
        }
    }
    let dashboards = client.query("SELECT id::text, tabs, parameters, cards FROM eodia.dashboard", &[]).await.unwrap();
    for r in &dashboards {
        let id: String = r.get(0);
        let tabs: Value = r.get(1);
        let parameters: Value = r.get(2);
        let cards: Value = r.get(3);
        same::<Vec<types::DashboardTab>>(&format!("dashboard {id} tabs"), &tabs, &mut failures);
        same::<Vec<types::DashboardParameter>>(&format!("dashboard {id} parameters"), &parameters, &mut failures);
        same::<Vec<types::Card>>(&format!("dashboard {id} cards"), &cards, &mut failures);
        for tab in tabs.as_array().into_iter().flatten() {
            if let Err(e) = schemas::TAB.parse(tab) {
                failures.push(format!("dashboard {id} : onglet refusé {}", json!(e)));
            }
        }
    }
    eprintln!("{} questions, {} tableaux de bord relus", questions.len(), dashboards.len());
    assert!(failures.is_empty(), "{} écart(s) :\n{}", failures.len(), failures.join("\n"));
}