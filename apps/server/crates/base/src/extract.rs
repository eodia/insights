//! Les entrées validées comme `@hono/zod-openapi` les valide (`defaultHook` de `http.ts`) :
//! un corps refusé répond `400 { error: { code: 'INVALID_INPUT', message: 'Entrée invalide — …',
//! details: issues } }`, issues de zod à l'identique ([`eodia_contracts::zod`]).
//!
//! ```ignore
//! impl Input for RunQueryInput { fn schema() -> &'static Schema { &schemas::RUN_QUERY } }
//! async fn run(actor: Actor, Valid(input): Valid<RunQueryInput>) -> … { … }
//! ```

use crate::error::json_response;
use crate::limits::MAX_BODY;
use axum::extract::{FromRequest, FromRequestParts, Request};
use axum::http::request::Parts;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use eodia_contracts::zod::{Invalid, Schema};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

/// A body the API reads: its zod schema.
pub trait Input: DeserializeOwned {
    fn schema() -> &'static Schema;
}

/// The refusal of an input, as Hono's `defaultHook` answers it.
pub fn refused(invalid: &Invalid) -> Response {
    json_response(StatusCode::BAD_REQUEST, &invalid.body())
}

/// `schema.safeParse(value)`, refused as Hono refuses.
#[allow(clippy::result_large_err)]
pub fn check(schema: &Schema, value: &Value) -> Result<Value, Response> {
    schema.parse(value).map_err(|issues| refused(&Invalid(issues)))
}

/// The JSON body. As Hono's validator: a body that is not `application/json` reads as `{}`.
/// A malformed one is refused (Node: a 500 of Hono's `HTTPException`, a deliberate difference).
#[allow(clippy::result_large_err)]
pub async fn json_body(req: Request) -> Result<Value, Response> {
    let is_json = req
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|t| t.to_ascii_lowercase().split(';').next().unwrap_or("").trim().ends_with("json"));
    let bytes = axum::body::to_bytes(req.into_body(), MAX_BODY)
        .await
        .map_err(|_| crate::error::invalid("Corps de requête trop volumineux.", None).into_response())?;
    if !is_json {
        return Ok(Value::Object(Map::new()));
    }
    serde_json::from_slice(&bytes).map_err(|_| crate::error::invalid("Corps JSON illisible.", None).into_response())
}

/// The body, validated by `T::schema()` then read as `T`.
pub struct Valid<T>(pub T);

impl<T: Input, S: Send + Sync> FromRequest<S> for Valid<T> {
    type Rejection = Response;
    async fn from_request(req: Request, _: &S) -> Result<Self, Response> {
        let body = json_body(req).await?;
        T::schema().validate::<T>(&body).map(Valid).map_err(|e| refused(&e))
    }
}

/// The body validated by a schema, kept as JSON (unknown keys removed, defaults filled).
pub struct ValidJson(pub Value);

impl ValidJson {
    #[allow(clippy::result_large_err)]
    pub async fn read(req: Request, schema: &Schema) -> Result<Value, Response> {
        check(schema, &json_body(req).await?)
    }
}

/// The query string, every value a string (the last one when repeated), validated by
/// `T::schema()` — as `c.req.valid('query')`.
pub struct ValidQuery<T>(pub T);

impl<T: Input, S: Send + Sync> FromRequestParts<S> for ValidQuery<T> {
    type Rejection = Response;
    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Response> {
        let mut map = Map::new();
        for pair in parts.uri.query().unwrap_or("").split('&').filter(|s| !s.is_empty()) {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            let dec = |s: &str| crate::http::percent_decode(&s.replace('+', " ")).unwrap_or_else(|| s.to_string());
            map.insert(dec(k), Value::String(dec(v)));
        }
        T::schema().validate::<T>(&Value::Object(map)).map(ValidQuery).map_err(|e| refused(&e))
    }
}

impl Input for eodia_contracts::types::RunQueryInput {
    fn schema() -> &'static Schema {
        &eodia_contracts::schemas::RUN_QUERY
    }
}
