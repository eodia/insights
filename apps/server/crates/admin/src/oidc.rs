//! Connexion OIDC (`packages/core/src/auth/oidc.ts`, routes `/api/auth/oidc/*` de `auth.ts`) :
//! code d'autorisation + PKCE, jeton d'identité vérifié contre les clés publiées par le
//! fournisseur — comme `jose` (`jwtVerify`, `createRemoteJWKSet`), mêmes messages d'erreur. Les
//! claims choisies deviennent des attributs ; un claim de groupes reflète les groupes du
//! fournisseur.

use crate::auth::set_session;
use crate::util::{in_app, meta, query, redirect};
use axum::extract::State;
use axum::http::{HeaderMap, Uri};
use base64::Engine;
use eodia_base::audit::{audit, Audited};
use eodia_base::crypto::{b64url, random_token};
use eodia_base::http::{cookie, percent_encode, set_cookie, CookieOptions};
use eodia_base::users::{create_user, open_session, NewUser};
use eodia_base::{db, params, ApiResult, AppError, Shared};
use serde_json::{json, Map, Value};
use sha2::Digest;
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const OIDC_COOKIE: &str = "eodia_oidc";

/// What the provider publishes (`/.well-known/openid-configuration`), and its keys once read.
#[derive(Clone)]
struct Discovery {
    issuer: String,
    doc: Value,
    jwks: Option<(Vec<Value>, Instant)>,
}

/// The provider's discovery, kept while the issuer is the same (as `oidc.ts` keeps it).
#[derive(Default)]
struct Cache(Mutex<Option<Discovery>>);

fn not_configured() -> AppError {
    AppError::new("NOT_FOUND", "La connexion SSO n'est pas configurée.")
}

fn doc_str<'a>(doc: &'a Value, k: &str) -> &'a str {
    doc.get(k).and_then(Value::as_str).unwrap_or("")
}

/// An error as the callback shows it to the person: its message, untranslated (`err.message`).
#[derive(Debug)]
pub struct Failure(pub String);

impl From<AppError> for Failure {
    fn from(e: AppError) -> Self {
        Failure(e.message.to_string())
    }
}

fn fail(msg: impl Into<String>) -> Failure {
    Failure(msg.into())
}

async fn discover(st: &Shared, issuer: &str) -> Result<Discovery, AppError> {
    let cache = st.ext::<Cache>();
    if let Some(d) = cache.0.lock().unwrap().as_ref().filter(|d| d.issuer == issuer) {
        return Ok(d.clone());
    }
    let url = format!("{}/.well-known/openid-configuration", issuer.strip_suffix('/').unwrap_or(issuer));
    let res = st.https.get(&url).timeout(Duration::from_secs(5)).send().await.map_err(|_| eodia_base::error::internal("fetch failed"))?;
    if !res.status().is_success() {
        return Err(AppError::new("ENGINE_UNAVAILABLE", format!("Fournisseur d'identité injoignable ({}).", res.status().as_u16())));
    }
    let doc: Value = res.json().await.map_err(eodia_base::error::internal)?;
    let d = Discovery { issuer: issuer.to_string(), doc, jwks: None };
    *cache.0.lock().unwrap() = Some(d.clone());
    Ok(d)
}

/// `oidcStart`: where to send the browser, and the short cookie kept until it comes back.
pub async fn oidc_start(st: &Shared, return_to: &str) -> Result<(String, String), AppError> {
    let oidc = st.cfg.oidc.as_ref().ok_or_else(not_configured)?;
    let d = discover(st, &oidc.issuer).await?;
    let state = random_token(16);
    let verifier = random_token(32);
    let nonce = random_token(16);
    let challenge = b64url(&sha2::Sha256::digest(verifier.as_bytes()));
    let mut url = url::Url::parse(doc_str(&d.doc, "authorization_endpoint")).map_err(|_| eodia_base::error::internal("Invalid URL"))?;
    let search = form_urlencoded::Serializer::new(String::new())
        .append_pair("response_type", "code")
        .append_pair("client_id", &oidc.client_id)
        .append_pair("redirect_uri", &format!("{}/api/auth/oidc/callback", st.cfg.public_url))
        .append_pair("scope", &oidc.scopes)
        .append_pair("state", &state)
        .append_pair("nonce", &nonce)
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256")
        .finish();
    url.set_query(if search.is_empty() { None } else { Some(&search) });
    let safe = if return_to.starts_with('/') && !return_to.starts_with("//") { return_to } else { "/" };
    let mut kept = Map::new();
    kept.insert("state".into(), json!(state));
    kept.insert("verifier".into(), json!(verifier));
    kept.insert("nonce".into(), json!(nonce));
    kept.insert("returnTo".into(), json!(safe));
    Ok((url.to_string(), Value::Object(kept).to_string()))
}

fn oidc_cookie_options(st: &Shared, max_age: i64, full: bool) -> CookieOptions {
    CookieOptions {
        max_age: Some(max_age),
        path: Some(format!("{}/api/auth/oidc", st.cfg.base_path)),
        http_only: full,
        secure: full && st.cfg.cookie_secure,
        same_site: full.then_some("Lax"),
    }
}

/// `GET /api/auth/oidc/start`.
pub async fn start(State(st): State<Shared>, uri: Uri) -> ApiResult {
    let return_to = query(&uri, "return").unwrap_or_else(|| "/".into());
    let (url, kept) = oidc_start(&st, &return_to).await?;
    let mut res = redirect(&url);
    set_cookie(&mut res, OIDC_COOKIE, &kept, &oidc_cookie_options(&st, 600, true));
    Ok(res)
}

/// `String(v)` of JavaScript, for a claim.
fn js_string(v: Option<&Value>) -> String {
    match v {
        None => "undefined".into(),
        Some(Value::Null) => "null".into(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.as_f64().map(eodia_base::jsnum::js_to_string).unwrap_or_else(|| n.to_string()),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Array(a)) => a.iter().map(|x| if x.is_null() { String::new() } else { js_string(Some(x)) }).collect::<Vec<_>>().join(","),
        Some(Value::Object(_)) => "[object Object]".into(),
    }
}

/// A claim present and not `null` (`??`).
fn given<'a>(payload: &'a Map<String, Value>, k: &str) -> Option<&'a Value> {
    payload.get(k).filter(|v| !v.is_null())
}

/// `oidcCallback`: the code exchanged, the identity token verified, the person found (or made),
/// a session opened. `(token, returnTo)`.
pub async fn oidc_callback(
    st: &Shared,
    code: &str,
    state: &str,
    kept: Option<&str>,
    ip: Option<&str>,
    ua: Option<&str>,
) -> Result<(String, String), Failure> {
    let oidc = st.cfg.oidc.as_ref().ok_or_else(not_configured)?;
    let saved = match kept {
        Some(raw) => Some(serde_json::from_str::<Value>(raw).map_err(|e| fail(format!("{e}")))?),
        None => None,
    };
    let saved = saved
        .filter(|s| s.get("state").and_then(Value::as_str) == Some(state))
        .ok_or_else(|| AppError::new("UNAUTHENTICATED", "Réponse du fournisseur inattendue : recommencez la connexion."))?;
    let d = discover(st, &oidc.issuer).await?;
    let redirect_uri = format!("{}/api/auth/oidc/callback", st.cfg.public_url);
    let body = {
        let mut form = form_urlencoded::Serializer::new(String::new());
        form.append_pair("grant_type", "authorization_code")
        .append_pair("code", code)
        .append_pair("redirect_uri", &redirect_uri)
        .append_pair("client_id", &oidc.client_id)
        .append_pair("code_verifier", &js_string(saved.get("verifier")));
        if let Some(secret) = oidc.client_secret.as_deref().filter(|s| !s.is_empty()) {
            form.append_pair("client_secret", secret);
        }
        form.finish()
    };
    let res = st
        .https
        .post(doc_str(&d.doc, "token_endpoint"))
        .header("content-type", "application/x-www-form-urlencoded")
        .body(body)
        .timeout(Duration::from_secs(10))
        .send()
        .await
        .map_err(|_| fail("fetch failed"))?;
    if !res.status().is_success() {
        return Err(AppError::new("UNAUTHENTICATED", format!("Le fournisseur a refusé le code ({}).", res.status().as_u16())).into());
    }
    let tokens: Value = res.json().await.map_err(|e| fail(format!("{e}")))?;
    let id_token = match tokens.get("id_token") {
        Some(Value::String(s)) if !s.is_empty() => s.clone(),
        _ => return Err(AppError::new("UNAUTHENTICATED", "Le fournisseur n'a pas renvoyé de jeton d'identité.").into()),
    };
    let payload = jwt_verify(st, &d, &id_token, doc_str(&d.doc, "issuer"), &oidc.client_id).await?;
    if payload.get("nonce") != saved.get("nonce") {
        return Err(AppError::new("UNAUTHENTICATED", "Jeton rejoué : recommencez la connexion.").into());
    }
    let subject = js_string(payload.get("sub"));
    let email = given(&payload, "email").map(|v| js_string(Some(v))).unwrap_or_default().to_lowercase();
    let name = js_string(Some(given(&payload, "name").or_else(|| given(&payload, "preferred_username")).unwrap_or(&Value::String(email.clone()))));
    let claims = Value::Object(payload.clone());

    let c = st.db().await?;
    let mut user_id = db::one(&c, "SELECT user_id FROM auth_identity WHERE provider = 'oidc' AND subject = $1", &params![subject])
        .await?
        .and_then(|r| r.get("user_id").and_then(Value::as_str).map(String::from));
    const IDENTITY: &str = "INSERT INTO auth_identity (user_id, provider, subject, claims) VALUES ($1, 'oidc', $2, $3)";
    if user_id.is_none() && !email.is_empty() {
        user_id = db::one(&c, "SELECT id FROM app_user WHERE email = $1", &params![email]).await?.and_then(|r| r.get("id").and_then(Value::as_str).map(String::from));
        if let Some(uid) = &user_id {
            db::exec(&c, IDENTITY, &params![uid, subject, claims]).await?;
        }
    }
    let user_id = match user_id {
        Some(u) => u,
        None => {
            if email.is_empty() {
                return Err(AppError::new("UNAUTHENTICATED", "Le fournisseur n'a pas transmis d'adresse e-mail.").into());
            }
            let uid = create_user(st, &NewUser { email: email.clone(), name: name.clone(), ..Default::default() }).await?;
            db::exec(&c, IDENTITY, &params![uid, subject, claims]).await?;
            audit(st, Some(&Audited::person(&uid, None)), "user.create_oidc", Some(("user", Some(&uid))), json!({})).await;
            uid
        }
    };
    let active = db::one(&c, "SELECT active FROM app_user WHERE id = $1", &params![user_id]).await?.and_then(|r| r.get("active").and_then(Value::as_bool));
    if active != Some(true) {
        return Err(AppError::new("FORBIDDEN", "Votre compte est désactivé.").into());
    }
    for claim in &oidc.attribute_claims {
        let Some(v) = given(&payload, claim) else { continue };
        db::exec(
            &c,
            "INSERT INTO user_attribute (user_id, key, value, source) VALUES ($1, $2, $3, 'oidc')
             ON CONFLICT (user_id, key) DO UPDATE SET value = EXCLUDED.value, source = 'oidc'",
            &params![user_id, claim, js_string(Some(v))],
        )
        .await?;
    }
    if let Some(groups_claim) = oidc.groups_claim.as_deref().filter(|g| !g.is_empty()) {
        let names: Vec<String> = match payload.get(groups_claim) {
            Some(Value::Array(a)) => a.iter().map(|g| js_string(Some(g))).map(|g| g.strip_prefix('/').map(String::from).unwrap_or(g)).collect(),
            _ => vec![],
        };
        db::exec(&c, "DELETE FROM group_member WHERE user_id = $1 AND group_id IN (SELECT id FROM user_group WHERE kind = 'custom')", &params![user_id]).await?;
        db::exec(
            &c,
            "INSERT INTO group_member (group_id, user_id)
             SELECT g.id, $1 FROM user_group g
             WHERE g.name = ANY($2) AND (g.kind = 'admin'
               OR (g.kind = 'custom' AND g.workspace_id IN (SELECT workspace_id FROM workspace_member WHERE user_id = $1)))
             ON CONFLICT DO NOTHING",
            &params![user_id, names],
        )
        .await?;
    }
    drop(c);
    st.changed();
    let token = open_session(st, &user_id, ip, ua).await?;
    audit(st, Some(&Audited::person(&user_id, None)), "auth.login_oidc", Some(("user", Some(&user_id))), json!({})).await;
    Ok((token, js_string(saved.get("returnTo"))))
}

/// `GET /api/auth/oidc/callback`: every failure comes back to the sign-in page, its message shown.
pub async fn callback(State(st): State<Shared>, headers: HeaderMap, uri: Uri) -> ApiResult {
    let code = query(&uri, "code").filter(|s| !s.is_empty());
    let state = query(&uri, "state").filter(|s| !s.is_empty());
    let (Some(code), Some(state)) = (code, state) else {
        let why = query(&uri, "error_description").unwrap_or_else(|| "Connexion annulée.".into());
        return Ok(redirect(&in_app(&st, &format!("/login?error={}", percent_encode(&why)))));
    };
    let (ip, ua) = meta(&headers);
    let kept = cookie(&headers, OIDC_COOKIE);
    match oidc_callback(&st, &code, &state, kept.as_deref(), ip.as_deref(), ua.as_deref()).await {
        Ok((token, return_to)) => {
            let mut res = redirect(&in_app(&st, &return_to));
            set_cookie(&mut res, OIDC_COOKIE, "", &oidc_cookie_options(&st, 0, false));
            set_session(&st, &mut res, &token);
            Ok(res)
        }
        Err(Failure(message)) => Ok(redirect(&in_app(&st, &format!("/login?error={}", percent_encode(&message))))),
    }
}

/// `GET /api/auth/host`: the host application opens a session for the person it has signed in,
/// then shows the page asked for. `embedded=1`: inside the host's own page, in its theme
/// (`theme`) and language (`lang`).
pub async fn host(State(st): State<Shared>, headers: HeaderMap, uri: Uri) -> ApiResult {
    let next = query(&uri, "next").unwrap_or_else(|| "/".into());
    let safe_next = if next.starts_with('/') && !next.starts_with("//") && !next.starts_with("/\\") { next } else { "/".into() };
    let token = query(&uri, "token").unwrap_or_default();
    let (ip, ua) = meta(&headers);
    let session = if token.is_empty() { None } else { eodia_base::host::host_login(&st, &token, ip, ua.as_deref()).await? };
    let Some(session) = session else {
        let why = percent_encode("Lien de connexion de l'application hôte invalide ou expiré.");
        return Ok(redirect(&in_app(&st, &format!("/login?error={why}"))));
    };
    let mut res = redirect(&in_app(&st, &safe_next));
    set_session(&st, &mut res, &session);
    let shown = |max_age: Option<i64>| CookieOptions {
        max_age,
        path: Some("/".into()),
        http_only: false,
        secure: st.cfg.cookie_secure,
        same_site: Some("Lax"),
    };
    if query(&uri, "embedded").as_deref() == Some("1") {
        set_cookie(&mut res, EMBEDDED_COOKIE, "1", &shown(None));
    } else {
        set_cookie(&mut res, EMBEDDED_COOKIE, "", &CookieOptions { max_age: Some(0), path: Some("/".into()), ..Default::default() });
    }
    if let Some(theme) = query(&uri, "theme").filter(|t| t == "dark" || t == "light") {
        set_cookie(&mut res, THEME_COOKIE, &theme, &shown(Some(365 * 86_400)));
    }
    let lang: Option<String> = query(&uri, "lang").map(|l| l.chars().take(2).collect::<String>().to_lowercase());
    if let Some(lang) = lang.filter(|l| matches!(l.as_str(), "fr" | "en" | "es")) {
        set_cookie(&mut res, LOCALE_COOKIE, &lang, &shown(Some(365 * 86_400)));
    }
    Ok(res)
}

const EMBEDDED_COOKIE: &str = "insights_embedded";
const THEME_COOKIE: &str = "eodia-theme";
const LOCALE_COOKIE: &str = "eodia-locale";

// ── jwtVerify ───────────────────────────────────────────────────────────────

fn b64_json(part: &str) -> Option<Value> {
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(part.trim_end_matches('=')).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn b64_bytes(v: Option<&Value>) -> Option<Vec<u8>> {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(v?.as_str()?.trim_end_matches('=')).ok()
}

/// The key type an algorithm needs (`getKtyFromAlg`).
fn kty_of(alg: &str) -> Option<&'static str> {
    match alg {
        "RS256" | "RS384" | "RS512" | "PS256" | "PS384" | "PS512" => Some("RSA"),
        "ES256" | "ES384" | "ES512" | "ES256K" => Some("EC"),
        "EdDSA" | "Ed25519" => Some("OKP"),
        _ => None,
    }
}

/// The candidates of the key set for this header (`LocalJWKSet._getKey`).
fn candidates<'a>(keys: &'a [Value], alg: &str, kid: Option<&str>) -> Vec<&'a Value> {
    let kty = kty_of(alg).unwrap_or("");
    keys.iter()
        .filter(|k| {
            let s = |f: &str| k.get(f).and_then(Value::as_str);
            s("kty") == Some(kty)
                && kid.is_none_or(|kid| s("kid") == Some(kid))
                && s("alg").is_none_or(|a| a == alg)
                && s("use").is_none_or(|u| u == "sig")
                && k.get("key_ops").and_then(Value::as_array).is_none_or(|ops| ops.iter().any(|o| o == "verify"))
                && match alg {
                    "ES256" => s("crv") == Some("P-256"),
                    "ES256K" => s("crv") == Some("secp256k1"),
                    "ES384" => s("crv") == Some("P-384"),
                    "ES512" => s("crv") == Some("P-521"),
                    "EdDSA" | "Ed25519" => s("crv") == Some("Ed25519"),
                    _ => true,
                }
        })
        .collect()
}

/// Whether this key signed this input — `Err` when the key cannot be used.
fn verify_with(jwk: &Value, alg: &str, input: &[u8], sig: &[u8]) -> Result<bool, Failure> {
    use ring::signature as rs;
    let unsupported = || fail("Unsupported \"alg\" value for a JSON Web Key Set");
    match kty_of(alg) {
        Some("RSA") => {
            let n = b64_bytes(jwk.get("n")).ok_or_else(|| fail("Invalid JWK RSA key"))?;
            let e = b64_bytes(jwk.get("e")).ok_or_else(|| fail("Invalid JWK RSA key"))?;
            let bits = n.iter().skip_while(|b| **b == 0).count() * 8;
            if bits < 2048 {
                return Err(fail(format!("{alg} requires key modulusLength to be 2048 bits or larger")));
            }
            let params: &rs::RsaParameters = match alg {
                "RS256" => &rs::RSA_PKCS1_2048_8192_SHA256,
                "RS384" => &rs::RSA_PKCS1_2048_8192_SHA384,
                "RS512" => &rs::RSA_PKCS1_2048_8192_SHA512,
                "PS256" => &rs::RSA_PSS_2048_8192_SHA256,
                "PS384" => &rs::RSA_PSS_2048_8192_SHA384,
                _ => &rs::RSA_PSS_2048_8192_SHA512,
            };
            Ok(rs::RsaPublicKeyComponents { n: &n, e: &e }.verify(params, input, sig).is_ok())
        }
        Some("EC") => {
            let algo: &dyn rs::VerificationAlgorithm = match alg {
                "ES256" => &rs::ECDSA_P256_SHA256_FIXED,
                "ES384" => &rs::ECDSA_P384_SHA384_FIXED,
                _ => return Err(unsupported()),
            };
            let x = b64_bytes(jwk.get("x")).ok_or_else(|| fail("Invalid JWK EC key"))?;
            let y = b64_bytes(jwk.get("y")).ok_or_else(|| fail("Invalid JWK EC key"))?;
            let mut point = vec![4u8];
            point.extend(x);
            point.extend(y);
            Ok(rs::UnparsedPublicKey::new(algo, point).verify(input, sig).is_ok())
        }
        Some("OKP") => {
            let x = b64_bytes(jwk.get("x")).ok_or_else(|| fail("Invalid JWK OKP key"))?;
            Ok(rs::UnparsedPublicKey::new(&rs::ED25519, x).verify(input, sig).is_ok())
        }
        _ => Err(unsupported()),
    }
}

async fn fetch_jwks(st: &Shared, d: &Discovery) -> Result<Vec<Value>, Failure> {
    let res = st.https.get(doc_str(&d.doc, "jwks_uri")).timeout(Duration::from_secs(5)).send().await.map_err(|e| {
        if e.is_timeout() {
            fail("request timed out")
        } else {
            fail("fetch failed")
        }
    })?;
    if res.status().as_u16() != 200 {
        return Err(fail("Expected 200 OK from the JSON Web Key Set HTTP response"));
    }
    let set: Value = res.json().await.map_err(|_| fail("JSON Web Key Set malformed"))?;
    let keys = set.get("keys").and_then(Value::as_array).cloned().ok_or_else(|| fail("JSON Web Key Set malformed"))?;
    let cache = st.ext::<Cache>();
    if let Some(cur) = cache.0.lock().unwrap().as_mut().filter(|c| c.issuer == d.issuer) {
        cur.jwks = Some((keys.clone(), Instant::now()));
    }
    Ok(keys)
}

/// The key set as `createRemoteJWKSet` keeps it: read again after ten minutes, or when no key
/// matches (at most every thirty seconds).
async fn keys_for(st: &Shared, d: &Discovery, alg: &str, kid: Option<&str>) -> Result<Vec<Value>, Failure> {
    let cached = st.ext::<Cache>().0.lock().unwrap().as_ref().filter(|c| c.issuer == d.issuer).and_then(|c| c.jwks.clone());
    let keys = match cached {
        Some((keys, at)) if at.elapsed() < Duration::from_secs(600) => {
            if candidates(&keys, alg, kid).is_empty() && at.elapsed() >= Duration::from_secs(30) {
                fetch_jwks(st, d).await?
            } else {
                keys
            }
        }
        _ => fetch_jwks(st, d).await?,
    };
    Ok(candidates(&keys, alg, kid).into_iter().cloned().collect())
}

/// `jwtVerify(token, jwks, { issuer, audience })`: the claims, or jose's refusal.
async fn jwt_verify(st: &Shared, d: &Discovery, token: &str, issuer: &str, audience: &str) -> Result<Map<String, Value>, Failure> {
    let parts: Vec<&str> = token.split('.').collect();
    if parts.len() != 3 {
        return Err(fail("Invalid Compact JWS"));
    }
    let header = b64_json(parts[0]).and_then(|h| h.as_object().cloned()).ok_or_else(|| fail("Invalid JWS Protected Header"))?;
    let alg = header.get("alg").and_then(Value::as_str).ok_or_else(|| fail("JWS \"alg\" (Algorithm) Header Parameter missing or invalid"))?.to_string();
    if kty_of(&alg).is_none() {
        return Err(fail("Unsupported \"alg\" value for a JSON Web Key Set"));
    }
    let kid = header.get("kid").and_then(Value::as_str);
    let keys = keys_for(st, d, &alg, kid).await?;
    if keys.is_empty() {
        return Err(fail("no applicable key found in the JSON Web Key Set"));
    }
    let sig = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(parts[2]).map_err(|_| fail("Failed to base64url decode the signature"))?;
    let input = format!("{}.{}", parts[0], parts[1]);
    let mut verified = false;
    for k in &keys {
        if verify_with(k, &alg, input.as_bytes(), &sig)? {
            verified = true;
            break;
        }
    }
    if !verified {
        return Err(fail("signature verification failed"));
    }
    let payload = b64_json(parts[1]).and_then(|p| p.as_object().cloned()).ok_or_else(|| fail("JWT Claims Set must be a top-level JSON object"))?;
    check_claims(&payload, issuer, audience, chrono::Utc::now().timestamp())?;
    Ok(payload)
}

/// `validateClaimsSet` with `{ issuer, audience }`, no clock tolerance.
fn check_claims(payload: &Map<String, Value>, issuer: &str, audience: &str, now: i64) -> Result<(), Failure> {
    for claim in ["iss", "aud"] {
        if !payload.contains_key(claim) {
            return Err(fail(format!("missing required \"{claim}\" claim")));
        }
    }
    if payload.get("iss").and_then(Value::as_str) != Some(issuer) {
        return Err(fail("unexpected \"iss\" claim value"));
    }
    let aud_ok = match payload.get("aud") {
        Some(Value::String(a)) => a == audience,
        Some(Value::Array(a)) => a.iter().any(|x| x.as_str() == Some(audience)),
        _ => false,
    };
    if !aud_ok {
        return Err(fail("unexpected \"aud\" claim value"));
    }
    if payload.get("iat").is_some_and(|v| !v.is_number()) {
        return Err(fail("\"iat\" claim must be a number"));
    }
    let now = now as f64;
    if let Some(nbf) = payload.get("nbf") {
        let n = nbf.as_f64().ok_or_else(|| fail("\"nbf\" claim must be a number"))?;
        if n > now {
            return Err(fail("\"nbf\" claim timestamp check failed"));
        }
    }
    if let Some(exp) = payload.get("exp") {
        let e = exp.as_f64().ok_or_else(|| fail("\"exp\" claim must be a number"))?;
        if e <= now {
            return Err(fail("\"exp\" claim timestamp check failed"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn claims(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap()
    }

    #[test]
    fn claims_checked_as_jose() {
        let ok = claims(json!({ "iss": "https://idp", "aud": ["x", "app"], "exp": 200, "nbf": 100, "iat": 100 }));
        assert!(check_claims(&ok, "https://idp", "app", 150).is_ok());
        let msg = |p: Value, now| check_claims(&claims(p), "https://idp", "app", now).unwrap_err().0;
        assert_eq!(msg(json!({ "aud": "app" }), 0), "missing required \"iss\" claim");
        assert_eq!(msg(json!({ "iss": "https://idp" }), 0), "missing required \"aud\" claim");
        assert_eq!(msg(json!({ "iss": "https://other", "aud": "app" }), 0), "unexpected \"iss\" claim value");
        assert_eq!(msg(json!({ "iss": "https://idp", "aud": "nope" }), 0), "unexpected \"aud\" claim value");
        assert_eq!(msg(json!({ "iss": "https://idp", "aud": "app", "exp": 200 }), 200), "\"exp\" claim timestamp check failed");
        assert_eq!(msg(json!({ "iss": "https://idp", "aud": "app", "nbf": 201 }), 200), "\"nbf\" claim timestamp check failed");
        assert_eq!(msg(json!({ "iss": "https://idp", "aud": "app", "iat": "x" }), 0), "\"iat\" claim must be a number");
    }

    #[test]
    fn claims_as_javascript_strings() {
        assert_eq!(js_string(Some(&json!(["a", 1, null, true]))), "a,1,,true");
        assert_eq!(js_string(Some(&json!(12.5))), "12.5");
        assert_eq!(js_string(None), "undefined");
    }

    #[test]
    fn keys_chosen_as_jose() {
        let keys = vec![
            json!({ "kty": "RSA", "kid": "a", "use": "sig" }),
            json!({ "kty": "RSA", "kid": "b", "use": "enc" }),
            json!({ "kty": "EC", "kid": "c", "crv": "P-256" }),
            json!({ "kty": "RSA", "kid": "d", "alg": "RS512" }),
        ];
        let kids = |alg, kid| candidates(&keys, alg, kid).iter().map(|k| k["kid"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!(kids("RS256", None), ["a"]);
        assert_eq!(kids("RS512", None), ["a", "d"]);
        assert_eq!(kids("RS256", Some("b")), Vec::<String>::new());
        assert_eq!(kids("ES256", None), ["c"]);
        assert_eq!(kids("ES384", None), Vec::<String>::new());
    }
}

