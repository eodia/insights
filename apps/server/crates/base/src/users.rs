//! Personnes et sessions (`auth/users.ts`) dont le socle a besoin : création d'une personne
//! (connexion basedb, OIDC, invitations, démo…), ouverture d'une session.

use crate::crypto::{hash_password, random_token, sha256_hex};
use crate::db;
use crate::error::{internal, invalid, AppError};
use crate::params;
use crate::state::AppState;
use crate::workspaces::{add_member, default_workspace, personal_folder};
use deadpool_postgres::GenericClient;
use regex::Regex;
use serde_json::Value;
use std::sync::OnceLock;

/// `LOOK_COLORS` without `gray`.
const COLORS: [&str; 16] = [
    "red", "orange", "amber", "yellow", "lime", "green", "emerald", "teal", "cyan", "sky", "blue", "indigo", "violet", "purple", "pink", "rose",
];

/// `colorFor(email)`: a stable colour per address (over UTF-16 units, as `charCodeAt`).
pub fn color_for(email: &str) -> &'static str {
    // `[...email]` walks code points, `charCodeAt(0)` keeps their first UTF-16 unit.
    let h = email.chars().fold(7u32, |h, c| {
        let mut buf = [0u16; 2];
        h.wrapping_mul(31).wrapping_add(c.encode_utf16(&mut buf)[0] as u32)
    });
    COLORS[(h as usize) % COLORS.len()]
}

pub fn validate_password(password: &str) -> Result<(), AppError> {
    if password.encode_utf16().count() < 10 {
        return Err(invalid("Le mot de passe doit faire au moins 10 caractères.", None));
    }
    Ok(())
}

#[derive(Debug, Clone, Default)]
pub struct NewUser {
    pub email: String,
    pub name: String,
    pub password: Option<String>,
    /// Administrator of the instance.
    pub admin: bool,
    pub groups: Vec<String>,
    pub attributes: Vec<(String, String)>,
    /// The space they enter and their role there; by default the oldest open one.
    pub workspace: Option<(String, String)>,
}

fn email_ok(email: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[^\s@]+@[^\s@]+\.[^\s@]+$").unwrap()).is_match(email)
}

async fn insert_user<C: GenericClient + Sync>(c: &C, input: &NewUser, email: &str, hash: Option<String>) -> Result<String, AppError> {
    if db::one(c, "SELECT 1 FROM app_user WHERE email = $1", &params![email]).await?.is_some() {
        return Err(AppError::new("CONFLICT", "Une personne utilise déjà cette adresse."));
    }
    let name = match input.name.trim() {
        "" => email.to_string(),
        n => n.to_string(),
    };
    let row = db::one(
        c,
        "INSERT INTO app_user (email, name, password_hash, color) VALUES ($1, $2, $3, $4) RETURNING id",
        &params![email, name, hash, color_for(email)],
    )
    .await?;
    let id = row.and_then(|r| r.get("id").and_then(Value::as_str).map(String::from)).ok_or_else(|| internal("app_user sans id"))?;
    let (space, role) = match &input.workspace {
        Some((w, r)) => (w.clone(), r.clone()),
        None => (default_workspace(c).await?, if input.admin { "admin" } else { "member" }.to_string()),
    };
    add_member(c, &space, &id, &role).await?;
    db::exec(c, "UPDATE app_user SET workspace_id = $2 WHERE id = $1", &params![id, space]).await?;
    personal_folder(c, &id, &space).await?;
    let mut groups = input.groups.clone();
    if input.admin {
        if let Some(g) = db::one(c, "SELECT id FROM user_group WHERE kind = 'admin'", &params![]).await? {
            if let Some(g) = g.get("id").and_then(Value::as_str) {
                groups.push(g.to_string());
            }
        }
    }
    let mut seen = std::collections::HashSet::new();
    for g in groups.into_iter().filter(|g| seen.insert(g.clone())) {
        db::exec(c, "INSERT INTO group_member (group_id, user_id) VALUES ($1, $2) ON CONFLICT DO NOTHING", &params![g, id]).await?;
    }
    for (k, v) in &input.attributes {
        db::exec(c, "INSERT INTO user_attribute (user_id, key, value) VALUES ($1, $2, $3)", &params![id, k, v]).await?;
    }
    Ok(id)
}

/// `createUser`: the person, their membership, personal folder, groups — in one transaction.
pub async fn create_user(st: &AppState, input: &NewUser) -> Result<String, AppError> {
    let email = input.email.trim().to_lowercase();
    if !email_ok(&email) {
        return Err(invalid("Adresse e-mail invalide.", None));
    }
    let hash = match &input.password {
        Some(p) => {
            validate_password(p)?;
            let p = p.clone();
            Some(tokio::task::spawn_blocking(move || hash_password(&p)).await.map_err(internal)?)
        }
        None => None,
    };
    let mut client = st.db().await?;
    let tx = client.transaction().await?;
    let id = insert_user(&tx, input, &email, hash).await?;
    tx.commit().await?;
    st.changed();
    Ok(id)
}

/// `createUser(core, input, client)`: inside a transaction the caller holds.
pub async fn create_user_in<C: GenericClient + Sync>(st: &AppState, c: &C, input: &NewUser) -> Result<String, AppError> {
    let email = input.email.trim().to_lowercase();
    if !email_ok(&email) {
        return Err(invalid("Adresse e-mail invalide.", None));
    }
    let hash = match &input.password {
        Some(p) => {
            validate_password(p)?;
            let p = p.clone();
            Some(tokio::task::spawn_blocking(move || hash_password(&p)).await.map_err(internal)?)
        }
        None => None,
    };
    let id = insert_user(c, input, &email, hash).await?;
    st.changed();
    Ok(id)
}

/// `openSession`: a new session token (the cookie's value).
pub async fn open_session(st: &AppState, user_id: &str, ip: Option<&str>, user_agent: Option<&str>) -> Result<String, AppError> {
    let token = random_token(32);
    let c = st.db().await?;
    db::exec(
        &c,
        "INSERT INTO session (id, user_id, expires_at, user_agent, ip) VALUES ($1, $2, now() + make_interval(days => $3), $4, $5)",
        &params![sha256_hex(&token), user_id, st.cfg.session_days, user_agent, ip],
    )
    .await?;
    db::exec(&c, "UPDATE app_user SET last_login_at = now() WHERE id = $1", &params![user_id]).await?;
    Ok(token)
}

/// `closeSession`.
pub async fn close_session(st: &AppState, token: &str) -> Result<(), AppError> {
    let c = st.db().await?;
    db::exec(&c, "DELETE FROM session WHERE id = $1", &params![sha256_hex(token)]).await?;
    Ok(())
}

/// `summaryOf`: who these people are (`{id, name, email, color}`), by id — authors, recipients…
pub async fn summary_of(st: &AppState, ids: &[Option<&str>]) -> Result<std::collections::HashMap<String, db::Row>, AppError> {
    let mut wanted: Vec<&str> = ids.iter().flatten().copied().filter(|s| !s.is_empty()).collect();
    wanted.sort_unstable();
    wanted.dedup();
    if wanted.is_empty() {
        return Ok(Default::default());
    }
    let c = st.db().await?;
    let rows = db::many(&c, "SELECT id, name, email, color FROM app_user WHERE id = ANY($1)", &params![wanted]).await?;
    Ok(rows.into_iter().map(|r| (r["id"].as_str().unwrap_or_default().to_string(), r)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_as_node() {
        // `colorFor` in Node for these addresses.
        assert_eq!(color_for("admin@eodia.local"), "teal");
        assert_eq!(color_for("analyste@eodia.local"), "sky");
        assert_eq!(color_for("zoé@exemple.fr"), "rose");
        assert_eq!(color_for("😀x@y.z"), "teal");
        assert!(email_ok("a@b.co"));
        assert!(!email_ok("a b@c.d"));
    }
}
