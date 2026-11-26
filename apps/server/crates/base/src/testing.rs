//! Le harnais de test des domaines : l'application complète ([`crate::app::build`]) montée sur
//! le vrai catalogue (docker compose, :55435) et le vrai Trino (:58080), appelée sans réseau.
//!
//! ```ignore
//! #[tokio::test]
//! async fn lists_folders() {
//!     let Some(app) = eodia_base::testing::test_app(eodia_content::routes()).await else { return };
//!     let admin = app.login("admin@eodia.local", "eodia-insights").await;
//!     let (status, body) = app.get("/api/v1/folders", &admin).await;
//!     assert_eq!(status, 200);
//! }
//! ```
//!
//! `test_app` rend `None` (le test s'arrête, sans échouer) quand le catalogue ne répond pas.
//! Seules les routes de `routes` existent : les autres répondent `404`.

use crate::config;
use crate::state::{AppState, Shared};
use axum::body::{to_bytes, Body};
use axum::http::{Method, Request, StatusCode};
use axum::Router;
use serde_json::Value;
use tower::ServiceExt;

pub struct TestApp {
    pub st: Shared,
    pub router: Router,
}

/// Who calls: a session cookie (CSRF header added on writes), a bearer token, or nobody.
#[derive(Clone, Debug, Default)]
pub struct Caller {
    pub cookie: Option<String>,
    pub bearer: Option<String>,
    pub workspace: Option<String>,
    pub locale: Option<String>,
}

impl Caller {
    pub fn nobody() -> Self {
        Self::default()
    }
}

/// The application over `routes`, or `None` when the catalogue is not there.
pub async fn test_app(routes: Router<Shared>) -> Option<TestApp> {
    test_app_with(routes, |_| {}).await
}

/// [`test_app`] with its configuration adjusted (an SMTP server, a demo…).
pub async fn test_app_with(routes: Router<Shared>, adjust: impl FnOnce(&mut config::Config)) -> Option<TestApp> {
    let mut cfg = config::load();
    adjust(&mut cfg);
    let st = AppState::new(cfg).ok()?;
    if tokio::time::timeout(std::time::Duration::from_secs(3), st.pool.get()).await.ok()?.is_err() {
        eprintln!("catalogue injoignable : test ignoré");
        return None;
    }
    let router = crate::app::build(st.clone(), routes);
    Some(TestApp { st, router })
}

impl TestApp {
    /// Any request; the body as JSON (`Value::Null` when it is not).
    pub async fn call(&self, method: Method, path: &str, body: Option<&Value>, who: &Caller) -> (StatusCode, Value) {
        let (status, _, bytes) = self.raw(method, path, body, who).await;
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    /// Any request: status, headers, body.
    pub async fn raw(&self, method: Method, path: &str, body: Option<&Value>, who: &Caller) -> (StatusCode, axum::http::HeaderMap, bytes::Bytes) {
        let writes = !matches!(method, Method::GET | Method::HEAD | Method::OPTIONS);
        let mut req = Request::builder().method(method).uri(path).header("x-forwarded-for", "127.0.0.1");
        if let Some(c) = &who.cookie {
            req = req.header("cookie", format!("{}={c}", crate::actor::SESSION_COOKIE));
            if writes {
                req = req.header("x-eodia-csrf", "1");
            }
        }
        if let Some(b) = &who.bearer {
            req = req.header("authorization", format!("Bearer {b}"));
        }
        if let Some(w) = &who.workspace {
            req = req.header("x-eodia-workspace", w);
        }
        if let Some(l) = &who.locale {
            req = req.header("accept-language", l);
        }
        let body = match body {
            Some(v) => {
                req = req.header("content-type", "application/json");
                Body::from(serde_json::to_vec(v).unwrap())
            }
            None => Body::empty(),
        };
        let res = self.router.clone().oneshot(req.body(body).unwrap()).await.unwrap();
        let (parts, body) = res.into_parts();
        let bytes = to_bytes(body, usize::MAX).await.unwrap_or_default();
        (parts.status, parts.headers, bytes)
    }

    pub async fn get(&self, path: &str, who: &Caller) -> (StatusCode, Value) {
        self.call(Method::GET, path, None, who).await
    }

    pub async fn post(&self, path: &str, body: &Value, who: &Caller) -> (StatusCode, Value) {
        self.call(Method::POST, path, Some(body), who).await
    }

    /// A session opened for that person directly in the catalogue (no password needed): the
    /// login route itself belongs to the admin crate and is tested there.
    pub async fn login(&self, email: &str, _password: &str) -> Caller {
        let db = self.st.db().await.expect("catalogue");
        let row = db
            .query_one("SELECT id::text FROM app_user WHERE lower(email) = lower($1)", &[&email])
            .await
            .unwrap_or_else(|e| panic!("{email} introuvable : {e}"));
        let user: String = row.get(0);
        let token = crate::users::open_session(&self.st, &user, Some("127.0.0.1"), Some("eodia-tests")).await.expect("session");
        Caller { cookie: Some(token), ..Caller::default() }
    }
}
