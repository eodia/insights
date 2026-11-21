//! Le journal d'audit (`audit.ts`) : une ligne par action, sans jamais faire échouer l'action.

use crate::actor::{Actor, Via};
use crate::db;
use crate::state::AppState;
use serde_json::{Map, Value};

/// Who an audit line is about: an actor, or a person before any space (a sign-in).
#[derive(Debug, Clone)]
pub struct Audited {
    pub user_id: String,
    pub via: Via,
    pub ip: Option<String>,
    pub workspace_id: Option<String>,
}

impl From<&Actor> for Audited {
    fn from(a: &Actor) -> Self {
        Self { user_id: a.user_id.clone(), via: a.via, ip: a.ip.clone(), workspace_id: Some(a.workspace_id.clone()) }
    }
}

impl Audited {
    /// A person signing in: no space yet.
    pub fn person(user_id: &str, ip: Option<String>) -> Self {
        Self { user_id: user_id.to_string(), via: Via::Session, ip, workspace_id: None }
    }
}

/// `audit(core, actor, action, target, details)`.
pub async fn audit(st: &AppState, actor: Option<&Audited>, action: &str, target: Option<(&str, Option<&str>)>, details: Value) {
    let mut d = match details {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    if let Some(a) = actor.filter(|a| a.via != Via::Session) {
        d.insert("via".into(), Value::from(a.via.as_str()));
    }
    let Ok(c) = st.pool.get().await else { return };
    let actor_id = actor.filter(|a| a.via != Via::System).map(|a| a.user_id.clone());
    let workspace = actor.and_then(|a| a.workspace_id.clone()).filter(|w| !w.is_empty());
    let ip = actor.and_then(|a| a.ip.clone());
    let _ = db::exec(
        &c,
        "INSERT INTO audit_log (actor_id, action, target_kind, target_id, details, ip, workspace_id) VALUES ($1, $2, $3, $4, $5, $6, $7)",
        &crate::params![actor_id, action, target.map(|t| t.0), target.and_then(|t| t.1), Value::Object(d), ip, workspace],
    )
    .await;
}
