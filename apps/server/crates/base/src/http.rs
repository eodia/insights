//! Petits outils HTTP à l'identique de Hono : en-têtes, cookies (`getCookie` / `setCookie`),
//! adresse du client, réponses JSON (`c.json`, `ok`).

use crate::error::json_response;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::Response;
use serde::Serialize;
use serde_json::json;

pub fn header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}

/// `clientIp`: the first `X-Forwarded-For` entry, else `X-Real-Ip`.
pub fn client_ip(headers: &HeaderMap) -> Option<String> {
    if let Some(xff) = header(headers, "x-forwarded-for") {
        return xff.split(',').next().map(|s| s.trim().to_string());
    }
    header(headers, "x-real-ip").map(String::from)
}

pub fn percent_decode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = s.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// `encodeURIComponent`.
pub fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Hono's `getCookie`: the value trimmed, unquoted, URI-decoded when it holds a `%`.
pub fn cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    for raw in headers.get_all("cookie") {
        let Ok(raw) = raw.to_str() else { continue };
        for pair in raw.split(';') {
            let Some((k, v)) = pair.split_once('=') else { continue };
            if k.trim() != name {
                continue;
            }
            let mut v = v.trim();
            if v.len() >= 2 && v.starts_with('"') && v.ends_with('"') {
                v = &v[1..v.len() - 1];
            }
            return Some(if v.contains('%') { percent_decode(v).unwrap_or_else(|| v.to_string()) } else { v.to_string() });
        }
    }
    None
}

/// Options of Hono's `setCookie`, in the order Hono writes them.
#[derive(Default, Clone, Debug)]
pub struct CookieOptions {
    pub max_age: Option<i64>,
    pub path: Option<String>,
    pub http_only: bool,
    pub secure: bool,
    pub same_site: Option<&'static str>,
}

/// `setCookie(c, name, value, opts)`: `name=value; Max-Age=…; Path=…; HttpOnly; Secure; SameSite=…`.
pub fn set_cookie(res: &mut Response, name: &str, value: &str, o: &CookieOptions) {
    let mut c = format!("{name}={}", percent_encode(value));
    if let Some(m) = o.max_age {
        c.push_str(&format!("; Max-Age={m}"));
    }
    if let Some(p) = &o.path {
        c.push_str(&format!("; Path={p}"));
    }
    if o.http_only {
        c.push_str("; HttpOnly");
    }
    if o.secure {
        c.push_str("; Secure");
    }
    if let Some(s) = o.same_site {
        c.push_str(&format!("; SameSite={s}"));
    }
    if let Ok(v) = HeaderValue::from_str(&c) {
        res.headers_mut().append("set-cookie", v);
    }
}

/// `c.json(body)`.
pub fn json<T: Serialize>(body: &T) -> Response {
    json_response(StatusCode::OK, &serde_json::to_value(body).unwrap_or_default())
}

/// `ok(c)`: `{ "ok": true }`.
pub fn ok() -> Response {
    json_response(StatusCode::OK, &json!({ "ok": true }))
}

/// A body that is not an error, with its status (`c.json(body, 201)`).
pub fn json_status<T: Serialize>(status: u16, body: &T) -> Response {
    json_response(StatusCode::from_u16(status).unwrap_or(StatusCode::OK), &serde_json::to_value(body).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_cookies_as_hono() {
        let mut h = HeaderMap::new();
        h.insert("cookie", HeaderValue::from_static("a=1; eodia_session=\"abc%2Fd\"; b=2"));
        assert_eq!(cookie(&h, "eodia_session").as_deref(), Some("abc/d"));
        assert_eq!(cookie(&h, "nope"), None);
    }

    #[test]
    fn writes_cookies_as_hono() {
        let mut res = ok();
        set_cookie(&mut res, "x", "a b/c", &CookieOptions { max_age: Some(60), path: Some("/".into()), http_only: true, secure: false, same_site: Some("Lax") });
        assert_eq!(res.headers()["set-cookie"], "x=a%20b%2Fc; Max-Age=60; Path=/; HttpOnly; SameSite=Lax");
    }

    #[test]
    fn client_ip_as_node() {
        let mut h = HeaderMap::new();
        h.insert("x-real-ip", HeaderValue::from_static("10.0.0.2"));
        assert_eq!(client_ip(&h).as_deref(), Some("10.0.0.2"));
        h.insert("x-forwarded-for", HeaderValue::from_static(" 1.2.3.4 , 5.6.7.8"));
        assert_eq!(client_ip(&h).as_deref(), Some("1.2.3.4"));
    }
}
