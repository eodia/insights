//! Partage hors de l'application (`sharing/links.ts`) :
//! - lien public ou réservé aux membres (± groupes), exécuté sous l'autorité de son auteur ;
//!   `can_embed` autorise l'iframe ;
//! - intégration signée (JWT HS256) : l'application hôte signe la ressource, les paramètres
//!   verrouillés et les attributs du visiteur ; les données sont lues sous une identité
//!   virtuelle qui prend les droits du groupe du secret — et ses règles de ligne.

use base64::Engine;
use eodia_base::audit::{audit, Audited};
use eodia_base::crypto::{decrypt, hmac_sha256, lenient_base64, random_token, same, sha256_hex};
use eodia_base::db::{self, p, Row};
use eodia_base::decide::user_of;
use eodia_base::error::not_found;
use eodia_base::snapshot::{register_virtual_user, SnapUser};
use eodia_base::{params, Actor, AppError, Shared, Via};
use eodia_content::{assert_item_access, get_dashboard, get_question, Access};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::time::Duration;

use crate::subscriptions::js_string;

/// `dto`: a link as the interface reads it.
fn dto(st: &Shared, r: &Row) -> Value {
    let kind = r.get("item_kind").and_then(Value::as_str).unwrap_or("");
    let token = r.get("token").and_then(Value::as_str).unwrap_or("");
    json!({
        "id": r.get("id").cloned().unwrap_or(Value::Null),
        "item_kind": kind,
        "item_id": r.get("item_id").cloned().unwrap_or(Value::Null),
        "token": token,
        "url": format!("{}/{}/{token}", st.cfg.public_url, if kind == "dashboard" { "d" } else { "q" }),
        "audience": r.get("audience").cloned().unwrap_or(Value::Null),
        "groups": r.get("groups").cloned().unwrap_or(Value::Null),
        "can_embed": r.get("can_embed").cloned().unwrap_or(Value::Null),
        "locked_parameters": r.get("locked_parameters").cloned().unwrap_or(Value::Null),
        "created_at": r.get("created_at").cloned().unwrap_or(Value::Null),
    })
}

fn str_of<'a>(r: &'a Row, k: &str) -> &'a str {
    r.get(k).and_then(Value::as_str).unwrap_or("")
}

/// `input.x ?? fallback`: absent or `null` take the fallback.
fn or<'a>(input: &'a Value, k: &str, fallback: &'a Value) -> &'a Value {
    match input.get(k) {
        None | Some(Value::Null) => fallback,
        Some(v) => v,
    }
}

pub async fn list_share_links(st: &Shared, actor: &Actor, kind: &str, id: &str) -> Result<Vec<Value>, AppError> {
    assert_item_access(st, actor, kind, id, Access::View).await?;
    let c = st.db().await?;
    let rows = db::many(
        &c,
        "SELECT * FROM share_link WHERE item_kind = $1 AND item_id = $2 AND revoked_at IS NULL ORDER BY created_at",
        &params![kind, id],
    )
    .await?;
    Ok(rows.iter().map(|r| dto(st, r)).collect())
}

pub async fn create_share_link(st: &Shared, actor: &Actor, input: &Value) -> Result<Value, AppError> {
    let kind = input["item_kind"].as_str().unwrap_or("");
    let item = input["item_id"].as_str().unwrap_or("");
    assert_item_access(st, actor, kind, item, Access::Edit).await?;
    let empty_list = json!([]);
    let empty_map = json!({});
    let can_embed = input.get("can_embed").and_then(Value::as_bool).unwrap_or(false);
    let c = st.db().await?;
    let row = db::one(
        &c,
        "INSERT INTO share_link (item_kind, item_id, token, audience, groups, can_embed, locked_parameters, created_by, workspace_id)
     VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) RETURNING *",
        &[
            p(kind),
            p(item),
            p(&random_token(18)),
            p(&input["audience"]),
            p(or(input, "groups", &empty_list)),
            p(&can_embed),
            p(or(input, "locked_parameters", &empty_map)),
            p(&actor.user_id),
            p(&actor.workspace_id),
        ],
    )
    .await?
    .unwrap_or_default();
    audit(
        st,
        Some(&Audited::from(actor)),
        "share_link.create",
        Some((kind, Some(item))),
        json!({ "audience": input["audience"], "embed": can_embed }),
    )
    .await;
    Ok(dto(st, &row))
}

pub async fn update_share_link(st: &Shared, actor: &Actor, id: &str, patch: &Value) -> Result<Value, AppError> {
    let c = st.db().await?;
    let Some(row) = db::one(&c, "SELECT * FROM share_link WHERE id = $1 AND revoked_at IS NULL", &params![id]).await? else {
        return Err(not_found(Some("Lien introuvable.")));
    };
    drop(c);
    assert_item_access(st, actor, str_of(&row, "item_kind"), str_of(&row, "item_id"), Access::Edit).await?;
    let c = st.db().await?;
    let next = db::one(
        &c,
        "UPDATE share_link SET audience = $2, groups = $3, can_embed = $4, locked_parameters = $5 WHERE id = $1 RETURNING *",
        &[
            p(id),
            p(or(patch, "audience", &row["audience"])),
            p(or(patch, "groups", &row["groups"])),
            p(or(patch, "can_embed", &row["can_embed"])),
            p(or(patch, "locked_parameters", &row["locked_parameters"])),
        ],
    )
    .await?
    .unwrap_or_default();
    audit(st, Some(&Audited::from(actor)), "share_link.update", Some((str_of(&row, "item_kind"), Some(str_of(&row, "item_id")))), json!({})).await;
    Ok(dto(st, &next))
}

pub async fn revoke_share_link(st: &Shared, actor: &Actor, id: &str) -> Result<(), AppError> {
    let c = st.db().await?;
    let Some(row) = db::one(&c, "SELECT * FROM share_link WHERE id = $1", &params![id]).await? else {
        return Err(not_found(Some("Lien introuvable.")));
    };
    drop(c);
    assert_item_access(st, actor, str_of(&row, "item_kind"), str_of(&row, "item_id"), Access::Edit).await?;
    let c = st.db().await?;
    db::exec(&c, "UPDATE share_link SET revoked_at = now() WHERE id = $1", &params![id]).await?;
    audit(st, Some(&Audited::from(actor)), "share_link.revoke", Some((str_of(&row, "item_kind"), Some(str_of(&row, "item_id")))), json!({})).await;
    Ok(())
}

/// An opened link: its row, and the actor its content is read and run as — its author.
pub struct Opened {
    pub kind: String,
    pub item_id: String,
    pub can_embed: bool,
    pub locked: Map<String, Value>,
    pub actor: Actor,
}

/// `openShareLink`: the link for a visitor (`viewer`, when signed in).
pub async fn open_share_link(st: &Shared, token: &str, viewer: Option<&Actor>) -> Result<Opened, AppError> {
    let c = st.db().await?;
    let row = db::one(&c, "SELECT * FROM share_link WHERE token = $1 AND revoked_at IS NULL", &params![token]).await?;
    drop(c);
    let Some(row) = row else {
        return Err(not_found(Some("Ce lien de partage n’existe pas ou a été désactivé.")));
    };
    if str_of(&row, "audience") == "members" {
        let Some(viewer) = viewer else {
            return Err(AppError::new("UNAUTHENTICATED", "Connectez-vous pour voir ce contenu."));
        };
        let wanted: Vec<&str> = row.get("groups").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
        if !wanted.is_empty() {
            let snap = st.snapshot().await?;
            let shared = user_of(&snap, &viewer.user_id).is_some_and(|u| wanted.iter().any(|g| u.groups.contains(*g)));
            if !shared {
                return Err(AppError::new("FORBIDDEN", "Ce contenu n'est pas partagé avec vous."));
            }
        }
    }
    // The link reads as its author, in the space of what it shows.
    let actor = Actor::new(str_of(&row, "created_by"), str_of(&row, "workspace_id"), Via::Share);
    let kind = str_of(&row, "item_kind").to_string();
    let item_id = str_of(&row, "item_id").to_string();
    // The author lost access: the link goes dark with it.
    if assert_item_access(st, &actor, &kind, &item_id, Access::View).await.is_err() {
        return Err(not_found(Some("Ce lien de partage n’est plus actif.")));
    }
    Ok(Opened {
        kind,
        item_id,
        can_embed: row.get("can_embed").and_then(Value::as_bool).unwrap_or(false),
        locked: row.get("locked_parameters").and_then(Value::as_object).cloned().unwrap_or_default(),
        actor,
    })
}

/// A dashboard as a visitor sees it: the locked filters hidden, for viewing only.
pub fn for_viewing(mut d: Value, locked: &HashSet<String>) -> Value {
    if let Some(o) = d.as_object_mut() {
        if let Some(Value::Array(ps)) = o.get_mut("parameters") {
            ps.retain(|p| !p.get("id").and_then(Value::as_str).is_some_and(|id| locked.contains(id)));
        }
        o.insert("access".into(), json!("view"));
    }
    d
}

/// Its question cards given their question's name and chart: a public page cannot read the
/// questions themselves, and would show each card untitled, as a table.
pub async fn with_questions(st: &Shared, actor: &Actor, mut d: Value) -> Value {
    let Some(Value::Array(cards)) = d.get_mut("cards") else { return d };
    let mut read: HashMap<String, Option<Value>> = HashMap::new();
    for card in cards.iter_mut() {
        if card.get("kind").and_then(Value::as_str) != Some("question") {
            continue;
        }
        let Some(qid) = card.get("question").and_then(Value::as_str).map(str::to_owned) else { continue };
        if !read.contains_key(&qid) {
            let q = get_question(st, actor, &qid).await.ok();
            read.insert(qid.clone(), q);
        }
        let (Some(Some(q)), Some(c)) = (read.get(&qid), card.as_object_mut()) else { continue };
        if c.get("title").and_then(Value::as_str).is_none_or(str::is_empty) {
            if let Some(name) = q.get("name").filter(|n| n.is_string()) {
                c.insert("title".into(), name.clone());
            }
        }
        if c.get("visualization").is_none_or(Value::is_null) {
            if let Some(viz) = q.get("visualization").filter(|v| v.is_object()) {
                c.insert("visualization".into(), viz.clone());
            }
        }
    }
    d
}

/// `sharedContent`.
pub async fn shared_content(st: &Shared, token: &str, viewer: Option<&Actor>) -> Result<Value, AppError> {
    let link = open_share_link(st, token, viewer).await?;
    let said = json!({ "can_embed": link.can_embed, "kind": link.kind });
    if link.kind == "dashboard" {
        let d = with_questions(st, &link.actor, get_dashboard(st, &link.actor, &link.item_id).await?).await;
        let locked: HashSet<String> = link.locked.keys().cloned().collect();
        return Ok(json!({ "link": said, "dashboard": for_viewing(d, &locked) }));
    }
    let q = get_question(st, &link.actor, &link.item_id).await?;
    let variables = if q["query"]["kind"].as_str() == Some("builder") {
        json!([])
    } else {
        match q["query"].get("variables") {
            None | Some(Value::Null) => json!([]),
            Some(v) => v.clone(),
        }
    };
    Ok(json!({
        "link": said,
        "question": {
            "id": q["id"],
            "name": q["name"],
            "description": q["description"],
            "visualization": q["visualization"],
            "type": q["type"],
            "variables": variables,
            "resolved_theme": q.get("resolved_theme").cloned().unwrap_or(Value::Null),
        },
    }))
}

// ── Intégration signée ───────────────────────────────────────────────────────

/// `JSON.parse` of a token part as Node decodes it (`Buffer.from(part, 'base64url')`).
fn node_json(part: &str) -> Result<Value, AppError> {
    let text = String::from_utf8_lossy(&lenient_base64(part)).into_owned();
    let text = if text.is_empty() { "{}".to_string() } else { text };
    serde_json::from_str(&text).map_err(|e| eodia_base::error::internal(format!("SyntaxError: {e}")))
}

/// `atob` after jose's base64url check: whitespace skipped, padding only at the end.
fn jose_b64(part: &str) -> Option<Vec<u8>> {
    if part.contains('+') || part.contains('/') {
        return None;
    }
    let mut s: String = part.chars().filter(|c| !matches!(c, ' ' | '\t' | '\n' | '\x0c' | '\r')).collect();
    if s.len().is_multiple_of(4) {
        for _ in 0..2 {
            if s.ends_with('=') {
                s.pop();
            }
        }
    }
    if s.len() % 4 == 1 || !s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return None;
    }
    let engine = base64::engine::GeneralPurpose::new(
        &base64::alphabet::URL_SAFE,
        base64::engine::GeneralPurposeConfig::new()
            .with_decode_padding_mode(base64::engine::DecodePaddingMode::RequireNone)
            .with_decode_allow_trailing_bits(true),
    );
    engine.decode(s).ok()
}

fn is_number(v: Option<&Value>) -> bool {
    v.is_some_and(Value::is_number)
}

/// `jwtVerify(token, key, { algorithms: ['HS256'], requiredClaims: ['exp'] })`: the claims,
/// or `None` for any refusal (they all say the same to the caller).
pub fn verify_hs256(token: &str, key: &[u8], now_secs: f64) -> Option<Map<String, Value>> {
    let parts: Vec<&str> = token.split('.').collect();
    let [header, payload, signature] = parts[..] else { return None };
    let protected: Value = serde_json::from_str(&String::from_utf8_lossy(&jose_b64(header)?)).ok()?;
    let protected = protected.as_object()?;
    // `crit`: only `b64` is understood, and a JWT never goes unencoded.
    if let Some(crit) = protected.get("crit") {
        let list = crit.as_array().filter(|a| !a.is_empty())?;
        for c in list {
            let name = c.as_str().filter(|s| !s.is_empty())?;
            if name != "b64" || !protected.contains_key(name) {
                return None;
            }
        }
        if protected.get("b64")?.as_bool()? {
        } else {
            return None;
        }
    }
    if protected.get("alg").and_then(Value::as_str) != Some("HS256") {
        return None;
    }
    if !header.is_ascii() || !payload.is_ascii() {
        return None;
    }
    let signature = jose_b64(signature)?;
    let expected = hmac_sha256(key, format!("{header}.{payload}").as_bytes());
    if !same(&expected, &signature) {
        return None;
    }
    let text = String::from_utf8(jose_b64(payload)?).ok()?;
    let Value::Object(claims) = serde_json::from_str::<Value>(&text).ok()? else { return None };
    if !claims.contains_key("exp") {
        return None;
    }
    let now = now_secs.floor();
    for k in ["iat", "nbf", "exp"] {
        if claims.contains_key(k) && !is_number(claims.get(k)) {
            return None;
        }
    }
    if claims.get("nbf").and_then(Value::as_f64).is_some_and(|nbf| nbf > now) {
        return None;
    }
    if claims.get("exp").and_then(Value::as_f64).is_some_and(|exp| exp <= now) {
        return None;
    }
    Some(claims)
}

/// The order a JS object gives its keys: integer-like ones first, ascending.
fn js_key_order(m: &Map<String, Value>) -> Vec<(&String, &Value)> {
    let index = |k: &str| -> Option<u32> {
        if k == "0" || (!k.starts_with('0') && !k.is_empty() && k.len() <= 10 && k.bytes().all(|b| b.is_ascii_digit())) {
            k.parse::<u64>().ok().filter(|n| *n < u32::MAX as u64).map(|n| n as u32)
        } else {
            None
        }
    };
    let mut ints: Vec<(u32, &String, &Value)> = m.iter().filter_map(|(k, v)| index(k).map(|i| (i, k, v))).collect();
    ints.sort_by_key(|(i, _, _)| *i);
    let mut out: Vec<(&String, &Value)> = ints.into_iter().map(|(_, k, v)| (k, v)).collect();
    out.extend(m.iter().filter(|(k, _)| index(k).is_none()));
    out
}

/// A signed embed opened: its claims, and how to read — the content as the secret's author,
/// the data as a virtual visitor in the secret's group.
pub struct Embed {
    pub claims: Map<String, Value>,
    pub actor: Actor,
}

/// `openEmbed`.
pub async fn open_embed(st: &Shared, token: &str) -> Result<Embed, AppError> {
    let header = node_json(token.split('.').next().unwrap_or(""))?;
    if header.is_null() {
        return Err(eodia_base::error::internal("TypeError: Cannot read properties of null (reading 'kid')"));
    }
    let kid = header.get("kid").filter(|k| match k {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        _ => true,
    });
    let row = match kid {
        None => None,
        Some(kid) => {
            let c = st.db().await?;
            db::one(
                &c,
                "SELECT e.id, e.secret, e.group_id, e.created_by, g.workspace_id FROM embed_secret e JOIN user_group g ON g.id = e.group_id
         WHERE e.id = $1 AND e.revoked_at IS NULL",
                &params![js_string(kid)],
            )
            .await?
        }
    };
    let Some(row) = row.filter(|r| !str_of(r, "created_by").is_empty() && !str_of(r, "workspace_id").is_empty()) else {
        return Err(AppError::new("UNAUTHENTICATED", "Jeton d'intégration inconnu (kid)."));
    };
    let secret = crate::channels::bytes_of(&row["secret"]).and_then(|b| decrypt(&st.cfg.secret_key, &b)).unwrap_or_default();
    let now = chrono::Utc::now().timestamp_millis() as f64 / 1000.0;
    let Some(claims) = verify_hs256(token, secret.as_bytes(), now) else {
        return Err(AppError::new("UNAUTHENTICATED", "Jeton d'intégration invalide ou expiré."));
    };
    let user = claims.get("user");
    let visitor = match user.and_then(|u| u.get("id")) {
        None | Some(Value::Null) => "anonyme".to_string(),
        Some(v) => js_string(v),
    };
    let mut attributes = Map::new();
    if let Some(Value::Object(a)) = user.and_then(|u| u.get("attributes")) {
        for (k, v) in js_key_order(a) {
            attributes.insert(k.clone(), Value::String(js_string(v)));
        }
    }
    let attributes_json = serde_json::to_string(&attributes).unwrap_or_default();
    let secret_id = str_of(&row, "id");
    let id = format!("embed-{}", &sha256_hex(&format!("{secret_id}\u{0}{visitor}\u{0}{attributes_json}"))[..32]);
    let workspace = str_of(&row, "workspace_id").to_string();
    // The visitor reads in the space of the secret's group, with that group's rights only.
    register_virtual_user(
        SnapUser {
            id: id.clone(),
            email: format!("{visitor}@embed"),
            name: visitor,
            active: true,
            home: None,
            groups: std::iter::once(str_of(&row, "group_id").to_string()).collect(),
            attributes: attributes.iter().map(|(k, v)| (k.clone(), v.as_str().unwrap_or("").to_string())).collect::<HashMap<_, _>>(),
            workspace: Some(workspace.clone()),
        },
        Duration::from_secs(15 * 60),
    );
    let mut actor = Actor::new(str_of(&row, "created_by"), workspace, Via::Embed);
    actor.data_user = Some(id);
    Ok(Embed { claims, actor })
}

#[cfg(test)]
mod tests {
    use super::*;
    use eodia_base::crypto::b64url;

    fn sign(header: &str, claims: &str, key: &[u8]) -> String {
        let h = b64url(header.as_bytes());
        let c = b64url(claims.as_bytes());
        let s = b64url(&hmac_sha256(key, format!("{h}.{c}").as_bytes()));
        format!("{h}.{c}.{s}")
    }

    #[test]
    fn hs256_as_jose_checks_it() {
        let key = b"secret";
        let now = 1_700_000_000.0;
        let good = sign(r#"{"alg":"HS256","kid":"x"}"#, r#"{"exp":1700000100,"resource":{"dashboard":"d"}}"#, key);
        assert_eq!(verify_hs256(&good, key, now).unwrap()["resource"]["dashboard"], "d");
        assert!(verify_hs256(&good, b"other", now).is_none());
        // Expired at the very second; `exp` required and a number.
        assert!(verify_hs256(&good, key, 1_700_000_100.2).is_none());
        assert!(verify_hs256(&sign(r#"{"alg":"HS256"}"#, r#"{"a":1}"#, key), key, now).is_none());
        assert!(verify_hs256(&sign(r#"{"alg":"HS256"}"#, r#"{"exp":"1800000000"}"#, key), key, now).is_none());
        assert!(verify_hs256(&sign(r#"{"alg":"HS512"}"#, r#"{"exp":1800000000}"#, key), key, now).is_none());
        assert!(verify_hs256(&sign(r#"{"alg":"HS256"}"#, r#"{"exp":1800000000,"nbf":1800000000}"#, key), key, now).is_none());
        assert!(verify_hs256(&sign(r#"{"alg":"HS256","crit":["x"],"x":1}"#, r#"{"exp":1800000000}"#, key), key, now).is_none());
        assert!(verify_hs256(&sign(r#"{"alg":"HS256"}"#, r#"[1]"#, key), key, now).is_none());
        assert!(verify_hs256(&format!("{good}.x"), key, now).is_none());
    }

    #[test]
    fn keys_in_js_order() {
        let m: Map<String, Value> = serde_json::from_str(r#"{"b":1,"10":2,"a":3,"2":4,"01":5}"#).unwrap();
        let keys: Vec<&str> = js_key_order(&m).into_iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, ["2", "10", "b", "a", "01"]);
    }
}
