//! Connexion depuis un basedb voisin (`auth/basedb.ts`) : un JWT HS256 signé du secret partagé
//! `BASEDB_SSO_SECRET`, vérifié comme `jose.jwtVerify` (émetteur, audience `insights`, `exp`,
//! `sub`, `iat` de moins de 15 minutes, `nbf`).

use crate::actor::{Actor, Via};
use crate::audit::{audit, Audited};
use crate::config::Config;
use crate::crypto::{b64url, hmac_sha256, lenient_base64, same};
use crate::db;
use crate::error::AppError;
use crate::params;
use crate::state::AppState;
use crate::users::{create_user, open_session, NewUser};
use crate::workspaces::workspace_for;
use serde_json::{json, Value};
use std::time::{SystemTime, UNIX_EPOCH};

const PROVIDER: &str = "basedb";
const AUDIENCE: &str = "insights";
const MAX_AGE_S: f64 = 15.0 * 60.0;

#[derive(Debug, Clone, PartialEq)]
pub struct Claims {
    pub sub: String,
    pub email: String,
    pub name: String,
}

/// `isBasedbToken`: a JWT, and this instance trusts a basedb.
pub fn is_basedb_token(cfg: &Config, token: &str) -> bool {
    cfg.basedb.is_some() && token.starts_with("eyJ") && token.split('.').count() == 3
}

fn js_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "null".into(),
        Value::Number(n) => n.as_f64().map(crate::jsnum::js_to_string).unwrap_or_else(|| n.to_string()),
        Value::Bool(b) => b.to_string(),
        Value::Array(_) | Value::Object(_) => "[object Object]".into(),
    }
}

/// `verify`: the claims of a token that holds, at `now` (seconds).
pub fn verify_at(secret: &[u8], issuer: &str, token: &str, now: f64) -> Option<Claims> {
    let payload = verify_payload_at(secret, issuer, token, now, MAX_AGE_S)?;
    let sub = payload.get("sub").and_then(Value::as_str)?;
    let email = payload.get("email").map(js_string).unwrap_or_default().trim().to_lowercase();
    if email.is_empty() {
        return None;
    }
    let name = match payload.get("name") {
        None | Some(Value::Null) => email.clone(),
        Some(v) => js_string(v),
    };
    Some(Claims { sub: sub.to_string(), email, name })
}

/// `jwtVerify(token, secret, { algorithms: ['HS256'], issuer, audience: 'insights',
/// requiredClaims: ['exp'], maxTokenAge })`: the payload of a token that holds, at `now` (seconds).
pub fn verify_payload_at(secret: &[u8], issuer: &str, token: &str, now: f64, max_age_s: f64) -> Option<serde_json::Map<String, Value>> {
    let mut parts = token.split('.');
    let (h, p, s) = (parts.next()?, parts.next()?, parts.next()?);
    let header: Value = serde_json::from_slice(&lenient_base64(h)).ok()?;
    if header.get("alg").and_then(Value::as_str) != Some("HS256") {
        return None;
    }
    if header.get("crit").is_some() {
        return None;
    }
    let expected = b64url(&hmac_sha256(secret, format!("{h}.{p}").as_bytes()));
    if !same(expected.as_bytes(), s.as_bytes()) {
        return None;
    }
    let payload: Value = serde_json::from_slice(&lenient_base64(p)).ok()?;
    let payload = payload.as_object()?;
    let now = now.floor();
    if payload.get("iss").and_then(Value::as_str) != Some(issuer) {
        return None;
    }
    let aud_ok = match payload.get("aud")? {
        Value::String(a) => a == AUDIENCE,
        Value::Array(a) => a.iter().any(|x| x.as_str() == Some(AUDIENCE)),
        _ => false,
    };
    if !aud_ok {
        return None;
    }
    let num = |k: &str| payload.get(k).map(|v| v.as_f64());
    let exp = num("exp")??;
    if exp <= now {
        return None;
    }
    if let Some(nbf) = num("nbf") {
        if nbf? > now {
            return None;
        }
    }
    let iat = num("iat")??;
    if now - iat > max_age_s || iat > now {
        return None;
    }
    if payload.get("sub").is_some_and(|s| !s.is_string()) {
        return None;
    }
    Some(payload.clone())
}

fn verify(cfg: &Config, token: &str) -> Option<Claims> {
    let b = cfg.basedb.as_ref()?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs_f64();
    verify_at(&b.secret, &b.issuer, token, now)
}

fn id_in(row: Option<db::Row>, key: &str) -> Option<String> {
    row.and_then(|r| r.get(key).and_then(Value::as_str).map(String::from))
}

/// `userFor`: found by their basedb identity, else their address, else created.
pub async fn user_for(st: &AppState, claims: &Claims) -> Result<String, AppError> {
    let c = st.db().await?;
    let mut user_id = id_in(
        db::one(&c, "SELECT user_id FROM auth_identity WHERE provider = $1 AND subject = $2", &params![PROVIDER, claims.sub]).await?,
        "user_id",
    );
    if user_id.is_none() {
        let mut id = id_in(db::one(&c, "SELECT id FROM app_user WHERE email = $1", &params![claims.email]).await?, "id");
        if id.is_none() {
            let made = create_user(st, &NewUser { email: claims.email.clone(), name: claims.name.clone(), ..Default::default() }).await?;
            audit(st, Some(&Audited::person(&made, None)), "user.create_basedb", Some(("user", Some(&made))), json!({})).await;
            id = Some(made);
        }
        let id = id.unwrap_or_default();
        db::exec(
            &c,
            "INSERT INTO auth_identity (user_id, provider, subject, claims) VALUES ($1, $2, $3, $4) ON CONFLICT (provider, subject) DO NOTHING",
            &params![id, PROVIDER, claims.sub, json!({ "email": claims.email, "name": claims.name })],
        )
        .await?;
        if let Some(hook) = st.basedb_rights() {
            hook.forget(&id);
        }
        st.changed();
        user_id = Some(id);
    }
    let user_id = user_id.unwrap_or_default();
    let active = db::one(&c, "SELECT active FROM app_user WHERE id = $1", &params![user_id]).await?;
    if active.and_then(|r| r.get("active").and_then(Value::as_bool)) != Some(true) {
        return Err(AppError::new("FORBIDDEN", "Votre compte est désactivé."));
    }
    Ok(user_id)
}

/// `basedbLogin`: a session from basedb's signed link; `None` when the token does not hold.
pub async fn basedb_login(st: &AppState, token: &str, ip: Option<String>, user_agent: Option<&str>) -> Result<Option<String>, AppError> {
    let Some(claims) = verify(&st.cfg, token) else { return Ok(None) };
    let user_id = user_for(st, &claims).await?;
    let session = open_session(st, &user_id, ip.as_deref(), user_agent).await?;
    audit(st, Some(&Audited::person(&user_id, ip)), "auth.login_basedb", Some(("user", Some(&user_id))), json!({})).await;
    if let Some(hook) = st.basedb_rights() {
        hook.forget(&user_id);
        hook.refresh_source_soon();
    }
    Ok(Some(session))
}

/// `actorFromBasedb`: the person a basedb calls for, as a bearer on the API and MCP.
pub async fn actor_from_basedb(st: &AppState, token: &str, ip: Option<String>) -> Result<Option<Actor>, AppError> {
    let Some(claims) = verify(&st.cfg, token) else { return Ok(None) };
    let user_id = user_for(st, &claims).await?;
    let snap = st.snapshot().await?;
    let workspace_id = workspace_for(&snap, &user_id, None);
    if let Some(hook) = st.basedb_rights() {
        hook.refresh_source_soon();
    }
    let mut actor = Actor::new(user_id, workspace_id, Via::Token);
    actor.surfaces = Some(vec!["rest".into(), "mcp".into()]);
    actor.ip = ip;
    Ok(Some(actor))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sign(secret: &[u8], header: &str, payload: &Value) -> String {
        let h = b64url(header.as_bytes());
        let p = b64url(payload.to_string().as_bytes());
        let s = b64url(&hmac_sha256(secret, format!("{h}.{p}").as_bytes()));
        format!("{h}.{p}.{s}")
    }

    #[test]
    fn verifies_as_jose() {
        let secret = b"0123456789abcdef0123456789abcdef";
        let hs = r#"{"alg":"HS256","typ":"JWT"}"#;
        let now = 1_700_000_000.0;
        let good = json!({ "iss": "basedb", "aud": "insights", "sub": "42", "email": " Zoé@X.fr ", "iat": now - 10.0, "exp": now + 60.0 });
        let t = sign(secret, hs, &good);
        assert_eq!(
            verify_at(secret, "basedb", &t, now),
            Some(Claims { sub: "42".into(), email: "zoé@x.fr".into(), name: "zoé@x.fr".into() })
        );
        assert_eq!(verify_at(b"autre", "basedb", &t, now), None);
        assert_eq!(verify_at(secret, "autre", &t, now), None);
        assert_eq!(verify_at(secret, "basedb", &t, now + 61.0), None);
        // Older than 15 minutes, or from the future.
        assert_eq!(verify_at(secret, "basedb", &t, now + 16.0 * 60.0), None);
        let mut future = good.clone();
        future["iat"] = json!(now + 5.0);
        assert_eq!(verify_at(secret, "basedb", &sign(secret, hs, &future), now), None);
        let mut no_aud = good.clone();
        no_aud["aud"] = json!(["x", "insights"]);
        assert!(verify_at(secret, "basedb", &sign(secret, hs, &no_aud), now).is_some());
        no_aud["aud"] = json!("x");
        assert_eq!(verify_at(secret, "basedb", &sign(secret, hs, &no_aud), now), None);
        assert_eq!(verify_at(secret, "basedb", &sign(secret, r#"{"alg":"none"}"#, &good), now), None);
    }
}
