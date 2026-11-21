//! Mentions et notifications (`content/notifications.ts`). Un commentaire ou une annotation
//! appelle quelqu'un en écrivant `@[Son nom](son-id)` ; cette personne — membre de l'espace qui
//! peut ouvrir ce dont il s'agit, personne d'autre — en est avertie, et par e-mail si SMTP l'est.

use crate::common::{js_slice, many, one, person, text, val};
use crate::items::{get_dashboard, get_question};
use eodia_base::mailer::send_mail;
use eodia_base::users::summary_of;
use eodia_base::{params, Actor, AppError, AppState, Shared, Via};
use regex::Regex;
use serde_json::{json, Map, Value};
use std::sync::LazyLock;

static MENTION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)@\[([^\]\n]{1,120})\]\(([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})\)").expect("mention"));

/// The people a text calls on, once each.
pub fn mentions_in(text: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for c in MENTION.captures_iter(text) {
        let id = c[2].to_lowercase();
        if !out.contains(&id) {
            out.push(id);
        }
    }
    out
}

/// A text as one reads it: `@[Marie](…)` becomes « @Marie ».
pub fn readable(text: &str) -> String {
    MENTION.replace_all(text, "@$1").into_owned()
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' | '<' | '>' | '"' | '\'' => out.push_str(&format!("&#{};", c as u32)),
            _ => out.push(c),
        }
    }
    out
}

/// What a mention is about: a dashboard's card, or a question.
#[derive(Clone, Copy, Default)]
pub struct About<'a> {
    pub dashboard: Option<&'a str>,
    pub question: Option<&'a str>,
    pub card: Option<&'a str>,
}

/// Tells those a text mentions, if they may open what it is about — their access checked under
/// their own identity: one cannot learn a comment one may not see by being mentioned in it.
pub async fn notify_mentions(st: &Shared, actor: &Actor, about: About<'_>, text_: &str) -> Result<(), AppError> {
    let ids: Vec<String> = mentions_in(text_).into_iter().filter(|id| *id != actor.user_id).collect();
    if ids.is_empty() {
        return Ok(());
    }
    let members = many(
        st,
        "SELECT u.id, u.email, u.name FROM app_user u JOIN workspace_member m ON m.user_id = u.id AND m.workspace_id = $2
     WHERE u.id = ANY($1::uuid[]) AND u.active",
        &params![ids, actor.workspace_id],
    )
    .await?;
    let people = summary_of(st, &[Some(actor.user_id.as_str())]).await?;
    let author = people.get(&actor.user_id).and_then(|p| p.get("name")).and_then(Value::as_str).unwrap_or("Quelqu’un").to_string();
    let excerpt = js_slice(&readable(text_), 280);
    for m in &members {
        let uid = text(m, "id").unwrap_or_default();
        let reader = Actor::new(uid, actor.workspace_id.clone(), Via::System);
        let (title, path) = if let Some(d) = about.dashboard.filter(|d| !d.is_empty()) {
            match get_dashboard(st, &reader, d).await {
                Ok(v) => (v["name"].as_str().unwrap_or_default().to_string(), format!("/dashboard/{d}")),
                Err(_) => continue,
            }
        } else if let Some(q) = about.question.filter(|q| !q.is_empty()) {
            match get_question(st, &reader, q).await {
                Ok(v) => (v["name"].as_str().unwrap_or_default().to_string(), format!("/question/{q}")),
                Err(_) => continue,
            }
        } else {
            continue;
        };
        crate::common::exec(
            st,
            "INSERT INTO notification (user_id, workspace_id, kind, actor_id, dashboard_id, question_id, card_id, excerpt) VALUES ($1, $2, 'mention', $3, $4, $5, $6, $7)",
            &params![
                uid,
                actor.workspace_id,
                actor.user_id,
                about.dashboard,
                if about.dashboard.is_some() { None } else { about.question },
                about.card,
                excerpt
            ],
        )
        .await?;
        let url = format!("{}{path}", st.cfg.public_url.trim_end_matches('/'));
        let subject = format!("{author} vous a mentionné sur « {title} »");
        let body = format!("{author} vous a mentionné sur « {title} » :\n\n{excerpt}\n\nOuvrir : {url}");
        let html = format!(
            "<div style=\"font-family:system-ui,sans-serif;max-width:520px;margin:auto;padding:24px;color:#18181b\">
      <p style=\"margin:0 0 12px\"><strong>{}</strong> vous a mentionné sur « {} » :</p>
      <blockquote style=\"margin:0 0 20px;padding:10px 14px;border-left:3px solid #2da31e;background:#f4f7f3;border-radius:6px\">{}</blockquote>
      <p><a href=\"{}\" style=\"background:#2da31e;color:#fff;padding:10px 18px;border-radius:8px;text-decoration:none;font-weight:600\">Ouvrir</a></p></div>",
            escape(&author),
            escape(&title),
            escape(&excerpt),
            escape(&url)
        );
        let to = text(m, "email").unwrap_or_default().to_string();
        // The e-mail is a courtesy: the notification is already there.
        let shared = st.clone();
        tokio::spawn(async move {
            let _ = send_mail(&shared, &to, &subject, &body, &html, &[]).await;
        });
    }
    Ok(())
}

/// The person's latest notifications, and how many are unread.
pub async fn list_notifications(st: &AppState, actor: &Actor) -> Result<Value, AppError> {
    let rows = many(
        st,
        "SELECT n.id, n.kind, n.actor_id, n.dashboard_id, n.question_id, n.card_id, n.excerpt, n.created_at, n.read_at,
            d.name AS dashboard_name, q.name AS question_name
     FROM notification n LEFT JOIN dashboard d ON d.id = n.dashboard_id LEFT JOIN question q ON q.id = n.question_id
     WHERE n.user_id = $1 AND n.workspace_id = $2 ORDER BY n.created_at DESC LIMIT 50",
        &params![actor.user_id, actor.workspace_id],
    )
    .await?;
    let ids: Vec<Option<&str>> = rows.iter().map(|r| text(r, "actor_id")).collect();
    let people = summary_of(st, &ids).await?;
    let unread = one(
        st,
        "SELECT count(*)::int AS n FROM notification WHERE user_id = $1 AND workspace_id = $2 AND read_at IS NULL",
        &params![actor.user_id, actor.workspace_id],
    )
    .await?;
    let named = |r: &eodia_base::db::Row, id: &str, name: &str| match text(r, id).filter(|s| !s.is_empty()) {
        Some(i) => json!({ "id": i, "name": text(r, name).unwrap_or("") }),
        None => Value::Null,
    };
    let items: Vec<Value> = rows
        .iter()
        .map(|r| {
            let mut m = Map::new();
            m.insert("id".into(), val(r, "id"));
            m.insert("kind".into(), val(r, "kind"));
            m.insert("actor".into(), person(&people, text(r, "actor_id")));
            m.insert("dashboard".into(), named(r, "dashboard_id", "dashboard_name"));
            m.insert("question".into(), named(r, "question_id", "question_name"));
            m.insert("card".into(), val(r, "card_id"));
            m.insert("excerpt".into(), val(r, "excerpt"));
            m.insert("created_at".into(), val(r, "created_at"));
            m.insert("read".into(), Value::Bool(!val(r, "read_at").is_null()));
            Value::Object(m)
        })
        .collect();
    let n = unread.as_ref().and_then(|r| r.get("n")).cloned().unwrap_or_else(|| json!(0));
    Ok(json!({ "unread": n, "items": items }))
}

/// Notifications read: those named, or all of them.
pub async fn read_notifications(st: &AppState, actor: &Actor, ids: Option<&[Value]>) -> Result<(), AppError> {
    match ids.filter(|i| !i.is_empty()) {
        Some(ids) => {
            crate::common::exec(
                st,
                "UPDATE notification SET read_at = now() WHERE user_id = $1 AND id = ANY($2::uuid[]) AND read_at IS NULL",
                &params![actor.user_id, ids],
            )
            .await?
        }
        None => {
            crate::common::exec(
                st,
                "UPDATE notification SET read_at = now() WHERE user_id = $1 AND workspace_id = $2 AND read_at IS NULL",
                &params![actor.user_id, actor.workspace_id],
            )
            .await?
        }
    };
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mentions_once_each_lowercased() {
        let t = "Voir @[Marie](0A1B2C3D-0000-4000-8000-000000000001) et @[M](0a1b2c3d-0000-4000-8000-000000000001), @[x](pas-un-id)";
        assert_eq!(mentions_in(t), vec!["0a1b2c3d-0000-4000-8000-000000000001".to_string()]);
    }

    #[test]
    fn readable_names() {
        assert_eq!(readable("Bonjour @[Marie Curie](0a1b2c3d-0000-4000-8000-000000000001) !"), "Bonjour @Marie Curie !");
        assert_eq!(escape("<a href='x'>&\"</a>"), "&#60;a href=&#39;x&#39;&#62;&#38;&#34;&#60;/a&#62;");
    }
}
