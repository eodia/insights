//! Connexion OIDC de bout en bout contre un fournisseur simulé (découverte, clés ES256, échange
//! du code), sur le vrai catalogue — ignoré quand il ne répond pas. La personne créée par le
//! fournisseur est supprimée à la fin.

use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use eodia_base::config::Oidc;
use ring::rand::SystemRandom;
use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_FIXED_SIGNING};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use tower::ServiceExt;

const CLIENT: &str = "insights-tests";

/// What the simulated provider signs next.
struct Idp {
    issuer: String,
    key: EcdsaKeyPair,
    claims: Mutex<Value>,
    tamper: Mutex<bool>,
}

impl Idp {
    fn id_token(&self) -> String {
        let header = json!({ "alg": "ES256", "kid": "k1", "typ": "JWT" });
        let enc = |v: &Value| URL_SAFE_NO_PAD.encode(serde_json::to_vec(v).unwrap());
        let input = format!("{}.{}", enc(&header), enc(&self.claims.lock().unwrap()));
        let mut sig = self.key.sign(&SystemRandom::new(), input.as_bytes()).unwrap().as_ref().to_vec();
        if *self.tamper.lock().unwrap() {
            sig[0] ^= 1;
        }
        format!("{input}.{}", URL_SAFE_NO_PAD.encode(sig))
    }
}

async fn provider() -> Arc<Idp> {
    let rng = SystemRandom::new();
    let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).unwrap();
    let key = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8.as_ref(), &rng).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let issuer = format!("http://{}", listener.local_addr().unwrap());
    let idp = Arc::new(Idp { issuer: issuer.clone(), key, claims: Mutex::new(json!({})), tamper: Mutex::new(false) });
    let point = idp.key.public_key().as_ref().to_vec();
    let jwk = json!({ "kty": "EC", "crv": "P-256", "kid": "k1", "use": "sig", "alg": "ES256",
        "x": URL_SAFE_NO_PAD.encode(&point[1..33]), "y": URL_SAFE_NO_PAD.encode(&point[33..65]) });
    let discovery = json!({
        "issuer": issuer,
        "authorization_endpoint": format!("{issuer}/authorize"),
        "token_endpoint": format!("{issuer}/token"),
        "jwks_uri": format!("{issuer}/jwks"),
    });
    let signer = idp.clone();
    let app = Router::new()
        .route("/.well-known/openid-configuration", get(move || async move { Json(discovery) }))
        .route("/jwks", get(move || async move { Json(json!({ "keys": [jwk] })) }))
        .route(
            "/token",
            post(move |form: String| async move {
                assert!(form.contains("grant_type=authorization_code") && form.contains("code_verifier="), "{form}");
                Json(json!({ "access_token": "x", "id_token": signer.id_token() }))
            }),
        );
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    idp
}

fn query_param(url: &str, name: &str) -> String {
    let url = url::Url::parse(url).unwrap();
    url.query_pairs().find(|(k, _)| k == name).map(|(_, v)| v.into_owned()).unwrap_or_default()
}

fn set_cookie(res: &axum::http::Response<Body>, name: &str) -> Option<String> {
    res.headers().get_all("set-cookie").iter().filter_map(|v| v.to_str().ok()).find_map(|c| {
        let (pair, _) = c.split_once(';').unwrap_or((c, ""));
        let (k, v) = pair.split_once('=')?;
        (k == name).then(|| v.to_string())
    })
}

async fn send(router: &Router, uri: &str, cookie: Option<String>) -> axum::http::Response<Body> {
    let mut req = Request::builder().uri(uri).header("x-forwarded-for", "127.0.0.1");
    if let Some(c) = cookie {
        req = req.header("cookie", c);
    }
    router.clone().oneshot(req.body(Body::empty()).unwrap()).await.unwrap()
}

#[tokio::test]
async fn sign_in_through_the_provider() {
    let idp = provider().await;
    let mut cfg = eodia_base::config::load();
    cfg.oidc = Some(Oidc {
        issuer: idp.issuer.clone(),
        client_id: CLIENT.into(),
        client_secret: Some("secret".into()),
        label: "SSO de test".into(),
        scopes: "openid email profile".into(),
        attribute_claims: vec!["region".into()],
        groups_claim: None,
    });
    let Ok(st) = eodia_base::state::AppState::new(cfg) else { return };
    if tokio::time::timeout(std::time::Duration::from_secs(3), st.pool.get()).await.map(|r| r.is_err()).unwrap_or(true) {
        eprintln!("catalogue injoignable : test ignoré");
        return;
    }
    let router = eodia_base::app::build(st.clone(), eodia_admin::routes());
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let email = format!("zz-rust-admin-oidc-{n}@test.local");

    let res = send(&router, "/api/auth/state", None).await;
    let state: Value = serde_json::from_slice(&to_bytes(res.into_body(), usize::MAX).await.unwrap()).unwrap();
    assert_eq!(state["oidc"]["label"], "SSO de test");

    // Le départ : vers le fournisseur, avec state, nonce et PKCE.
    let start = |cookie_back: bool| {
        let router = router.clone();
        async move {
            let res = send(&router, "/api/auth/oidc/start?return=/questions", None).await;
            assert_eq!(res.status(), StatusCode::FOUND);
            let to = res.headers()["location"].to_str().unwrap().to_string();
            assert_eq!(query_param(&to, "code_challenge_method"), "S256");
            assert_eq!(query_param(&to, "client_id"), CLIENT);
            let kept = set_cookie(&res, eodia_admin::oidc::OIDC_COOKIE).expect("cookie OIDC");
            let cookie = cookie_back.then(|| format!("{}={kept}", eodia_admin::oidc::OIDC_COOKIE));
            (query_param(&to, "state"), query_param(&to, "nonce"), cookie)
        }
    };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let claims = |nonce: &str| {
        json!({ "iss": idp.issuer, "aud": CLIENT, "sub": format!("rust-test-{n}"), "email": email, "name": "Par le SSO",
                "region": "Sud", "nonce": nonce, "iat": now, "exp": now + 300 })
    };
    let error_of = |res: &axum::http::Response<Body>| {
        let to = res.headers()["location"].to_str().unwrap().to_string();
        assert!(to.contains("/login?error="), "{to}");
        query_param(&format!("http://x{}", &to[to.find("/login").unwrap()..]), "error")
    };

    // Une signature altérée est refusée, comme un state qui ne correspond pas.
    let (state, nonce, cookie) = start(true).await;
    *idp.claims.lock().unwrap() = claims(&nonce);
    *idp.tamper.lock().unwrap() = true;
    let res = send(&router, &format!("/api/auth/oidc/callback?code=abc&state={state}"), cookie.clone()).await;
    assert_eq!(error_of(&res), "signature verification failed");
    *idp.tamper.lock().unwrap() = false;
    let res = send(&router, "/api/auth/oidc/callback?code=abc&state=autre", cookie).await;
    assert_eq!(error_of(&res), "Réponse du fournisseur inattendue : recommencez la connexion.");
    let res = send(&router, "/api/auth/oidc/callback?error_description=Refus", None).await;
    assert_eq!(error_of(&res), "Refus");

    // Un nonce rejoué.
    let (state, _, cookie) = start(true).await;
    *idp.claims.lock().unwrap() = claims("ancien");
    let res = send(&router, &format!("/api/auth/oidc/callback?code=abc&state={state}"), cookie).await;
    assert_eq!(error_of(&res), "Jeton rejoué : recommencez la connexion.");

    // La bonne : la personne est créée, sa claim `region` devient un attribut, la session s'ouvre.
    let (state, nonce, cookie) = start(true).await;
    *idp.claims.lock().unwrap() = claims(&nonce);
    let res = send(&router, &format!("/api/auth/oidc/callback?code=abc&state={state}"), cookie).await;
    assert_eq!(res.status(), StatusCode::FOUND);
    assert!(res.headers()["location"].to_str().unwrap().ends_with("/questions"), "{:?}", res.headers()["location"]);
    let session = set_cookie(&res, eodia_base::actor::SESSION_COOKIE).filter(|s| !s.is_empty()).expect("session");
    let res = send(&router, "/api/v1/me", Some(format!("{}={session}", eodia_base::actor::SESSION_COOKIE))).await;
    assert_eq!(res.status(), StatusCode::OK);
    let me: Value = serde_json::from_slice(&to_bytes(res.into_body(), usize::MAX).await.unwrap()).unwrap();
    assert_eq!(me["email"], email.as_str());
    assert_eq!(me["name"], "Par le SSO");

    let c = st.db().await.unwrap();
    let region: String = c
        .query_one("SELECT a.value FROM user_attribute a JOIN app_user u ON u.id = a.user_id WHERE u.email = $1 AND a.key = 'region'", &[&email])
        .await
        .unwrap()
        .get(0);
    assert_eq!(region, "Sud");
    c.execute("DELETE FROM app_user WHERE email = $1", &[&email]).await.unwrap();
}
