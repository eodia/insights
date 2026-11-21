//! Un tableau de bord en image, tel que la personne l'imprimerait (`delivery/render.ts`) : le
//! service de rendu (Gotenberg, un Chromium sans écran) ouvre la page d'impression de
//! l'interface avec un jeton de rendu, qui lui laisse lire ce seul tableau, comme cette seule
//! personne, cinq minutes. Le formulaire multipart est écrit ici, champ à champ comme `FormData`.

use eodia_base::crypto::random_token;
use eodia_base::render::{render_token, RenderGrant};
use eodia_base::AppState;
use eodia_query::export::js_stringify;
use serde_json::{json, Value};
use std::time::Duration;

pub fn render_enabled(st: &AppState) -> bool {
    st.cfg.render.is_some()
}

/// The fields of a multipart form, in their order.
pub type Form = Vec<(&'static str, String)>;

/// The form `renderDashboard` posts, in its order: the print page's address, then the options.
pub fn render_form(st: &AppState, grant: &RenderGrant, format: &str, values: &Value, options: &Value, locale: &str) -> Result<(String, Form), String> {
    let render = st.cfg.render.as_ref().ok_or("Aucun service de rendu (RENDER_URL) n’est configuré.")?;
    let mut page = url::Url::parse(&format!("{}/print/dashboard/{}", render.page_url, grant.dashboard_id)).map_err(|_| "Invalid URL".to_string())?;
    {
        let mut q = page.query_pairs_mut();
        q.append_pair("values", &js_stringify(values, 0));
        q.append_pair("options", &js_stringify(options, 0));
        q.append_pair("auto", "0");
        q.append_pair("render", &render_token(&st.cfg.secret_key, grant));
        if format == "png" {
            q.append_pair("screen", "1");
        }
    }
    let mut form: Vec<(&'static str, String)> = vec![
        ("url", page.to_string()),
        ("waitForExpression", "window.__eodiaReady === true".into()),
        ("waitDelay", "1s".into()),
        ("extraHttpHeaders", js_stringify(&json!({ "Accept-Language": if locale.is_empty() { "fr" } else { locale } }), 0)),
    ];
    let endpoint = if format == "pdf" {
        form.push(("printBackground", "true".into()));
        form.push(("preferCssPageSize", "true".into()));
        for side in ["marginTop", "marginBottom", "marginLeft", "marginRight"] {
            form.push((side, "0".into()));
        }
        "/forms/chromium/convert/url"
    } else {
        for (k, v) in [("format", "png"), ("width", "1240"), ("height", "1754"), ("clip", "false"), ("emulatedMediaType", "screen")] {
            form.push((k, v.into()));
        }
        "/forms/chromium/screenshot/url"
    };
    Ok((format!("{}{endpoint}", render.url), form))
}

/// `multipart/form-data` as `FormData` writes text fields (CR LF, quotes escaped).
fn multipart(fields: &[(&str, String)]) -> (String, Vec<u8>) {
    let boundary = format!("----formdata-eodia-{}", random_token(12));
    let mut body = Vec::new();
    for (name, value) in fields {
        let name = name.replace('"', "%22").replace('\r', "%0D").replace('\n', "%0A");
        let value = value.replace("\r\n", "\n").replace('\r', "\n").replace('\n', "\r\n");
        body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n").as_bytes());
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={boundary}"), body)
}

/// `renderDashboard`: the dashboard as a PDF or a PNG, seen by `grant`'s person.
pub async fn render_dashboard(st: &AppState, grant: &RenderGrant, format: &str, values: &Value, options: &Value, locale: &str) -> Result<Vec<u8>, String> {
    let (endpoint, fields) = render_form(st, grant, format, values, options, locale)?;
    let (content_type, body) = multipart(&fields);
    let res = st
        .https
        .post(&endpoint)
        .header("content-type", content_type)
        .body(body)
        .timeout(Duration::from_secs(90))
        .send()
        .await
        .map_err(|e| if e.is_timeout() { "The operation was aborted due to timeout".to_string() } else { "fetch failed".to_string() })?;
    let status = res.status();
    if !status.is_success() {
        let detail = res.text().await.unwrap_or_default();
        return Err(format!("Le rendu du tableau de bord a échoué ({}) : {}", status.as_u16(), crate::channels::slice16(&detail, 300)));
    }
    res.bytes().await.map(|b| b.to_vec()).map_err(|_| "fetch failed".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_form_data() {
        let (ct, body) = multipart(&[("url", "http://x/?a=1".into()), ("waitDelay", "1s".into())]);
        let boundary = ct.strip_prefix("multipart/form-data; boundary=").unwrap();
        let text = String::from_utf8(body).unwrap();
        assert_eq!(
            text,
            format!("--{boundary}\r\nContent-Disposition: form-data; name=\"url\"\r\n\r\nhttp://x/?a=1\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"waitDelay\"\r\n\r\n1s\r\n--{boundary}--\r\n")
        );
    }
}
