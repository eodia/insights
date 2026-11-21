//! Poster dans un canal — Microsoft Teams (webhook « Workflows ») ou Slack (webhook entrant) —
//! et les fichiers qu'un message montre par leur adresse (`delivery/channels.ts`).

use eodia_base::crypto::{decrypt, encrypt, random_token};
use eodia_base::db::{self, p, Param};
use eodia_base::error::{internal, invalid, AppError};
use eodia_base::AppState;
use eodia_query::export::js_stringify;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::Duration;
use deadpool_postgres::GenericClient;

/// What a post says.
pub struct Post {
    pub title: String,
    /// Lines of text, Markdown-light (`**bold**`), one per paragraph.
    pub lines: Vec<String>,
    pub link: (String, String),
    pub image: Option<String>,
    pub file: Option<(String, String)>,
}

/// `String.prototype.slice(0, n)`: `n` UTF-16 units, a cut surrogate pair kept as JS keeps it
/// (here dropped: `serde_json` cannot write a lone surrogate).
pub fn slice16(s: &str, n: usize) -> String {
    let mut out = String::new();
    let mut units = 0;
    for c in s.chars() {
        units += c.len_utf16();
        if units > n {
            break;
        }
        out.push(c);
    }
    out
}

fn teams_payload(post: &Post) -> Value {
    let mut body = vec![json!({ "type": "TextBlock", "text": post.title, "weight": "Bolder", "size": "Medium", "wrap": true })];
    body.extend(post.lines.iter().map(|text| json!({ "type": "TextBlock", "text": text, "wrap": true, "spacing": "Small" })));
    if let Some(image) = &post.image {
        body.push(json!({
            "type": "Image", "url": image, "size": "Stretch", "altText": post.title,
            "selectAction": { "type": "Action.OpenUrl", "url": post.link.0 },
        }));
    }
    let mut actions = vec![json!({ "type": "Action.OpenUrl", "title": post.link.1, "url": post.link.0 })];
    if let Some((url, label)) = &post.file {
        actions.push(json!({ "type": "Action.OpenUrl", "title": label, "url": url }));
    }
    json!({
        "type": "message",
        "attachments": [{
            "contentType": "application/vnd.microsoft.card.adaptive",
            "content": {
                "$schema": "http://adaptivecards.io/schemas/adaptive-card.json",
                "type": "AdaptiveCard",
                "version": "1.4",
                "msteams": { "width": "Full" },
                "body": body,
                "actions": actions,
            },
        }],
    })
}

fn mrkdwn(s: &str) -> String {
    static BOLD: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"\*\*([^\n]+?)\*\*").unwrap());
    BOLD.replace_all(s, "*$1*").into_owned()
}

fn slack_payload(post: &Post) -> Value {
    let mut blocks = vec![json!({ "type": "header", "text": { "type": "plain_text", "text": slice16(&post.title, 150), "emoji": true } })];
    if !post.lines.is_empty() {
        blocks.push(json!({ "type": "section", "text": { "type": "mrkdwn", "text": slice16(&mrkdwn(&post.lines.join("\n")), 2900) } }));
    }
    if let Some(image) = &post.image {
        blocks.push(json!({ "type": "image", "image_url": image, "alt_text": slice16(&post.title, 200) }));
    }
    let mut elements = vec![json!({ "type": "button", "text": { "type": "plain_text", "text": post.link.1 }, "url": post.link.0, "style": "primary" })];
    if let Some((url, label)) = &post.file {
        elements.push(json!({ "type": "button", "text": { "type": "plain_text", "text": label }, "url": url }));
    }
    blocks.push(json!({ "type": "actions", "elements": elements }));
    json!({ "text": post.title, "blocks": blocks })
}

/// `postToChannel`.
pub async fn post_to_channel(st: &AppState, kind: &str, url: &str, post: &Post) -> Result<(), String> {
    let payload = if kind == "teams" { teams_payload(post) } else { slack_payload(post) };
    let res = st
        .https
        .post(url)
        .header("content-type", "application/json")
        .body(js_stringify(&payload, 0))
        .timeout(Duration::from_secs(20))
        .send()
        .await
        .map_err(|e| if e.is_timeout() { "The operation was aborted due to timeout".to_string() } else { "fetch failed".to_string() })?;
    let status = res.status();
    if !status.is_success() {
        let text = res.text().await.unwrap_or_default();
        return Err(format!("{} a refusé le message ({}) : {}", if kind == "teams" { "Teams" } else { "Slack" }, status.as_u16(), slice16(&text, 200)));
    }
    Ok(())
}

/// `checkWebhook`: Teams' and Slack's own hosts — nothing inside the network.
fn check_webhook(kind: &str, raw: &str) -> Result<String, AppError> {
    let url = url::Url::parse(raw).map_err(|_| invalid("Adresse de webhook invalide.", None))?;
    let host = url.host_str().unwrap_or("").to_lowercase();
    let ok = url.scheme() == "https"
        && if kind == "slack" {
            host == "hooks.slack.com"
        } else {
            host.ends_with(".logic.azure.com") || host.ends_with(".powerplatform.com") || host.ends_with(".webhook.office.com") || host.ends_with(".environment.api.powerplatform.com")
        };
    if !ok {
        return Err(invalid(
            if kind == "slack" {
                "Un webhook Slack commence par https://hooks.slack.com/."
            } else {
                "Un webhook Teams est une adresse « Workflows » de Microsoft (https://…logic.azure.com/… ou …powerplatform.com/…)."
            },
            None,
        ));
    }
    Ok(url.to_string())
}

/// The bytes node-pg gives for a `bytea` (`{ type: 'Buffer', data }`).
pub fn bytes_of(v: &Value) -> Option<Vec<u8>> {
    v.get("data")?.as_array().map(|a| a.iter().filter_map(Value::as_u64).map(|b| b as u8).collect())
}

/// `saveChannels`: replaces the channels of a subscription or an alert; a channel kept without
/// its address keeps the old one.
pub async fn save_channels<C: GenericClient + Sync>(st: &AppState, column: &str, owner: &str, inputs: &[Value], c: &C) -> Result<(), AppError> {
    let existing = db::many(c, &format!("SELECT id, kind, url_enc FROM delivery_channel WHERE {column} = $1"), &[p(owner)]).await?;
    db::exec(c, &format!("DELETE FROM delivery_channel WHERE {column} = $1"), &[p(owner)]).await?;
    for (position, ch) in inputs.iter().enumerate() {
        let kind = ch["kind"].as_str().unwrap_or("");
        let given = ch.get("id").and_then(Value::as_str).filter(|s| !s.is_empty());
        let kept = given.and_then(|id| existing.iter().find(|e| e["id"].as_str() == Some(id) && e["kind"].as_str() == Some(kind)));
        let url = match ch.get("url").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            Some(u) => Some(encrypt(&st.cfg.secret_key, &check_webhook(kind, u)?)),
            None => kept.and_then(|k| bytes_of(&k["url_enc"])),
        };
        let Some(url) = url else { return Err(invalid("Donnez l’adresse du webhook de chaque canal.", None)) };
        db::exec(
            c,
            &format!("INSERT INTO delivery_channel ({column}, kind, label, url_enc, position) VALUES ($1, $2, $3, $4, $5)"),
            &[p(owner), p(kind), p(ch["label"].as_str().unwrap_or("").trim()), Param::Bytes(url), p(&position)],
        )
        .await?;
    }
    Ok(())
}

/// A channel with its address decrypted — never sent to a browser.
#[derive(Debug, Clone)]
pub struct StoredChannel {
    pub id: String,
    pub kind: String,
    pub label: String,
    pub url: String,
}

impl StoredChannel {
    pub fn public(&self) -> Value {
        json!({ "id": self.id, "kind": self.kind, "label": self.label })
    }
}

/// `channelsOf`.
pub async fn channels_of(st: &AppState, column: &str, ids: &[String]) -> Result<HashMap<String, Vec<StoredChannel>>, AppError> {
    let mut out: HashMap<String, Vec<StoredChannel>> = HashMap::new();
    if ids.is_empty() {
        return Ok(out);
    }
    let c = st.db().await?;
    let rows = db::many(&c, &format!("SELECT id, {column} AS owner, kind, label, url_enc FROM delivery_channel WHERE {column} = ANY($1::uuid[]) ORDER BY position"), &[p(ids)]).await?;
    for r in rows {
        let url = bytes_of(&r["url_enc"]).and_then(|b| decrypt(&st.cfg.secret_key, &b)).unwrap_or_default();
        let s = |k: &str| r[k].as_str().unwrap_or("").to_string();
        out.entry(s("owner")).or_default().push(StoredChannel { id: s("id"), kind: s("kind"), label: s("label"), url });
    }
    Ok(out)
}

/// `storeFile`: keeps a file a channel shows by its address; the address holds its token.
pub async fn store_file(st: &AppState, mime: &str, data: Vec<u8>) -> Result<String, AppError> {
    let token = random_token(24);
    let c = st.db().await?;
    let row = db::one(&c, "INSERT INTO delivery_file (token, mime, data) VALUES ($1, $2, $3) RETURNING id", &[p(&token), p(mime), Param::Bytes(data)]).await?;
    let id = row.and_then(|r| r["id"].as_str().map(String::from)).ok_or_else(|| internal("delivery_file"))?;
    let ext = if mime == "application/pdf" { "pdf" } else { "png" };
    Ok(format!("{}/api/public/files/{id}/{token}.{ext}", st.cfg.public_url))
}

/// `readFile`.
pub async fn read_file(st: &AppState, id: &str, token: &str) -> Result<Option<(String, Vec<u8>)>, AppError> {
    let uuidish = id.len() == 36 && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-');
    if !uuidish {
        return Ok(None);
    }
    let c = st.db().await?;
    let row = db::one(&c, "SELECT token, mime, data FROM delivery_file WHERE id = $1 AND created_at > now() - interval '31 days'", &[p(id)]).await;
    let row = match row {
        Ok(r) => r,
        // A malformed uuid (`----…`) makes PostgreSQL refuse: node-pg throws too.
        Err(e) => return Err(e),
    };
    let Some(row) = row else { return Ok(None) };
    if row["token"].as_str() != Some(token) {
        return Ok(None);
    }
    Ok(Some((row["mime"].as_str().unwrap_or("").to_string(), bytes_of(&row["data"]).unwrap_or_default())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_webhooks_as_node() {
        assert_eq!(check_webhook("slack", "https://hooks.slack.com/services/A/B").unwrap(), "https://hooks.slack.com/services/A/B");
        assert!(check_webhook("slack", "http://hooks.slack.com/x").is_err());
        assert_eq!(check_webhook("teams", "https://Prod-1.WestEurope.logic.azure.com:443/w?a=1").unwrap(), "https://prod-1.westeurope.logic.azure.com/w?a=1");
        assert!(check_webhook("teams", "https://evil.com/.logic.azure.com").is_err());
        assert_eq!(mrkdwn("**a** et **b**\n**c"), "*a* et *b*\n**c");
    }
}
