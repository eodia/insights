//! Abonnements : un tableau de bord envoyé selon un calendrier, par e-mail à des personnes de
//! l'espace et dans des canaux Teams ou Slack (`delivery/subscriptions.ts`).
//!
//! Chaque personne le reçoit comme elle le verrait — chaque carte calculée sous sa propre
//! identité, ses filtres de lignes et masques appliqués. Un canal reçoit ce que voit le
//! propriétaire de l'abonnement.

use crate::channels::{channels_of, post_to_channel, save_channels, slice16, store_file, Post, StoredChannel};
use crate::digest::{digest_dashboard, digest_html, digest_lines, digest_text};
use crate::render::{render_dashboard, render_enabled};
use crate::schedule::next_run;
use crate::words::{escape_html, period_label, word};
use chrono::Utc;
use eodia_base::db::{self, p, Row};
use eodia_base::decide::is_admin;
use eodia_base::error::{forbidden, invalid, not_found};
use eodia_base::jsnum::js_to_string;
use eodia_base::mailer::{mail_enabled, send_mail, MailAttachment};
use eodia_base::render::RenderGrant;
use eodia_base::users::summary_of;
use eodia_base::{Actor, AppError, Shared, Via};
use eodia_content::get_dashboard;
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

const SELECT: &str = "SELECT s.*, d.name AS dashboard_name FROM subscription s JOIN dashboard d ON d.id = s.dashboard_id";

pub(crate) fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

pub(crate) fn strings(v: &Value) -> Vec<String> {
    v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default()
}

pub(crate) fn iso_now_next(schedule: &Value) -> String {
    next_run(schedule, Utc::now()).to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

pub(crate) async fn is_workspace_admin(st: &Shared, actor: &Actor) -> Result<bool, AppError> {
    let snap = st.snapshot().await?;
    Ok(is_admin(&snap, &format!("{}@{}", actor.user_id, actor.workspace_id)))
}

pub(crate) fn summary(people: &HashMap<String, Row>, id: &str) -> Option<Value> {
    people.get(id).map(|r| Value::Object(r.clone()))
}

async fn to_subscriptions(st: &Shared, actor: &Actor, rows: Vec<Row>) -> Result<Vec<Value>, AppError> {
    let mut ids: Vec<String> = vec![];
    for r in &rows {
        ids.push(r["user_id"].as_str().unwrap_or("").to_string());
        ids.extend(strings(&r["recipients"]));
    }
    let refs: Vec<Option<&str>> = ids.iter().map(|i| Some(i.as_str())).collect();
    let people = summary_of(st, &refs).await?;
    let channels = channels_of(st, "subscription_id", &rows.iter().map(|r| r["id"].as_str().unwrap_or("").to_string()).collect::<Vec<_>>()).await?;
    Ok(rows
        .iter()
        .map(|r| {
            let id = r["id"].as_str().unwrap_or("");
            let user = r["user_id"].as_str().unwrap_or("");
            let recipients: Vec<Value> = strings(&r["recipients"]).iter().filter_map(|i| summary(&people, i)).collect();
            let chans: Vec<Value> = channels.get(id).map(|l| l.iter().map(StoredChannel::public).collect()).unwrap_or_default();
            json!({
                "id": id,
                "dashboard": r["dashboard_id"],
                "dashboard_name": r["dashboard_name"],
                "name": r["name"],
                "owner": summary(&people, user),
                "mine": user == actor.user_id,
                "schedule": r["schedule"],
                "format": r["format"],
                "options": r["options"],
                "values": r["filter_values"],
                "recipients": recipients,
                "channels": chans,
                "message": r["message"],
                "enabled": r["enabled"],
                "next_run_at": r["next_run_at"],
                "last_run_at": r["last_run_at"],
                "last_status": r["last_status"],
                "last_error": r["last_error"],
                "created_at": r["created_at"],
            })
        })
        .collect())
}

/// `listSubscriptions`: one's own — of a dashboard, or all; an administrator sees the space's.
pub async fn list_subscriptions(st: &Shared, actor: &Actor, dashboard: Option<&str>) -> Result<Vec<Value>, AppError> {
    let admin = is_workspace_admin(st, actor).await?;
    let rows = {
        let c = st.db().await?;
        db::many(
            &c,
            &format!("{SELECT} WHERE s.workspace_id = $1 AND ($2::boolean OR s.user_id = $3) AND ($4::uuid IS NULL OR s.dashboard_id = $4) ORDER BY s.created_at DESC"),
            &[p(&actor.workspace_id), p(&admin), p(&actor.user_id), p(&dashboard)],
        )
        .await?
    };
    to_subscriptions(st, actor, rows).await
}

async fn own_row(st: &Shared, actor: &Actor, id: &str) -> Result<Row, AppError> {
    let row = {
        let c = st.db().await?;
        db::one(&c, &format!("{SELECT} WHERE s.id = $1 AND s.workspace_id = $2"), &[p(id), p(&actor.workspace_id)]).await?
    };
    let Some(row) = row else { return Err(not_found(Some("Abonnement introuvable."))) };
    if row["user_id"].as_str() != Some(actor.user_id.as_str()) && !is_workspace_admin(st, actor).await? {
        return Err(forbidden(Some("Cet abonnement est à quelqu’un d’autre.")));
    }
    Ok(row)
}

/// `members`: the people among `ids` who belong to the space — the only ones a subscription names.
async fn members(st: &Shared, workspace_id: &str, ids: &[String]) -> Result<Vec<String>, AppError> {
    if ids.is_empty() {
        return Ok(vec![]);
    }
    let mut distinct: Vec<&String> = vec![];
    for i in ids {
        if !distinct.contains(&i) {
            distinct.push(i);
        }
    }
    let c = st.db().await?;
    let rows = db::many(
        &c,
        "SELECT m.user_id FROM workspace_member m JOIN app_user u ON u.id = m.user_id WHERE m.workspace_id = $1 AND m.user_id = ANY($2::uuid[]) AND u.active",
        &[p(workspace_id), p(&distinct)],
    )
    .await?;
    let found: HashSet<&str> = rows.iter().filter_map(|r| r["user_id"].as_str()).collect();
    Ok(ids.iter().filter(|i| found.contains(i.as_str())).cloned().collect())
}

/// `saveSubscription`.
pub async fn save_subscription(st: &Shared, actor: &Actor, input: &Value, id: Option<&str>) -> Result<Value, AppError> {
    let previous = match id {
        Some(id) => Some(own_row(st, actor, id).await?),
        None => None,
    };
    let dashboard = s(input, "dashboard");
    if previous.as_ref().is_some_and(|p| p["dashboard_id"].as_str() != Some(dashboard)) {
        return Err(invalid("Un abonnement garde son tableau de bord.", None));
    }
    get_dashboard(st, actor, dashboard).await?;
    let wanted = strings(&input["recipients"]);
    let channels = input["channels"].as_array().cloned().unwrap_or_default();
    if wanted.is_empty() && channels.is_empty() {
        return Err(invalid("Choisissez au moins un destinataire ou un canal.", None));
    }
    let recipients = members(st, &actor.workspace_id, &wanted).await?;
    if recipients.len() != wanted.iter().collect::<HashSet<_>>().len() {
        return Err(invalid("Un destinataire n’est pas membre de cet espace.", None));
    }
    let enabled = input["enabled"].as_bool().unwrap_or(true);
    let next = enabled.then(|| iso_now_next(&input["schedule"]));
    let (name, message) = (s(input, "name").trim(), s(input, "message").trim());
    let saved = {
        let mut c = st.db().await?;
        let t = c.transaction().await?;
        let row = match &previous {
            Some(prev) => {
                db::one(
                    &t,
                    "UPDATE subscription SET name = $2, schedule = $3, format = $4, options = $5, filter_values = $6, recipients = $7, message = $8, enabled = $9, next_run_at = $10
           WHERE id = $1 RETURNING id",
                    &[p(&prev["id"]), p(name), p(&input["schedule"]), p(&input["format"]), p(&input["options"]), p(&input["values"]), p(&recipients), p(message), p(&enabled), p(&next)],
                )
                .await?
            }
            None => {
                db::one(
                    &t,
                    "INSERT INTO subscription (workspace_id, dashboard_id, user_id, name, schedule, format, options, filter_values, recipients, message, enabled, next_run_at)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12) RETURNING id",
                    &[
                        p(&actor.workspace_id),
                        p(dashboard),
                        p(&actor.user_id),
                        p(name),
                        p(&input["schedule"]),
                        p(&input["format"]),
                        p(&input["options"]),
                        p(&input["values"]),
                        p(&recipients),
                        p(message),
                        p(&enabled),
                        p(&next),
                    ],
                )
                .await?
            }
        };
        let saved = row.and_then(|r| r["id"].as_str().map(String::from)).unwrap_or_default();
        save_channels(st, "subscription_id", &saved, &channels, &t).await?;
        t.commit().await?;
        saved
    };
    let row = own_row(st, actor, &saved).await?;
    Ok(to_subscriptions(st, actor, vec![row]).await?.remove(0))
}

/// `deleteSubscription`.
pub async fn delete_subscription(st: &Shared, actor: &Actor, id: &str) -> Result<(), AppError> {
    let row = own_row(st, actor, id).await?;
    let c = st.db().await?;
    db::exec(&c, "DELETE FROM subscription WHERE id = $1", &[p(&row["id"])]).await?;
    Ok(())
}

/// `valuesFor`: the subscription's filters, the dashboard's defaults elsewhere.
fn values_for(dashboard: &Value, kept: &Value) -> Map<String, Value> {
    let mut out = Map::new();
    for param in dashboard["parameters"].as_array().into_iter().flatten() {
        let id = s(param, "id").to_string();
        let v = match kept.get(&id) {
            Some(v) => v.clone(),
            None => param.get("default").cloned().unwrap_or(Value::Null),
        };
        out.insert(id, v);
    }
    out
}

/// `String(v)`.
pub(crate) fn js_string(v: &Value) -> String {
    match v {
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.as_f64().map(js_to_string).unwrap_or_else(|| n.to_string()),
        Value::String(s) => s.clone(),
        Value::Array(a) => js_join(a, ","),
        Value::Object(_) => "[object Object]".into(),
    }
}

/// `Array.prototype.join`: `null` written as nothing.
fn js_join(a: &[Value], sep: &str) -> String {
    a.iter().map(|v| if v.is_null() { String::new() } else { js_string(v) }).collect::<Vec<_>>().join(sep)
}

fn filters_said(dashboard: &Value, values: &Map<String, Value>, locale: &str) -> String {
    dashboard["parameters"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|param| {
            let v = values.get(s(param, "id")).unwrap_or(&Value::Null);
            let empty = v.is_null() || v.as_str() == Some("") || v.as_array().is_some_and(|a| a.is_empty());
            if empty {
                return None;
            }
            let said = match v {
                Value::Array(a) => js_join(a, ", "),
                _ if s(param, "type") == "date" => period_label(&js_string(v), locale),
                _ => js_string(v),
            };
            Some(format!("{} : {said}", js_string(param.get("label").unwrap_or(&Value::Null))))
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

/// What one reader receives.
pub struct Content {
    pub subject: String,
    pub html: String,
    pub text: String,
    pub attachments: Vec<MailAttachment>,
    pub lines: Vec<String>,
    pub picture: Option<(String, Vec<u8>)>,
}

fn truthy_str(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| !s.is_empty())
}

/// `contentFor`: the dashboard as the reader sees it, pictured or written.
pub async fn content_for(st: &Shared, reader: &Actor, sub: &Row, owner_name: &str, locale: &str, test: bool, channel: bool) -> Result<Content, String> {
    let dashboard = get_dashboard(st, reader, sub["dashboard_id"].as_str().unwrap_or("")).await.map_err(|e| e.message)?;
    let options = &sub["options"];
    let values = values_for(&dashboard, &sub["filter_values"]);
    let link = format!("{}/dashboard/{}", st.cfg.public_url, s(&dashboard, "id"));
    let title = truthy_str(&options["title"]).unwrap_or(s(&dashboard, "name")).to_string();
    let message = sub["message"].as_str().unwrap_or("");
    let subject = format!("{}{}", if test { word(locale, "test", &[]) } else { String::new() }, truthy_str(&sub["name"]).unwrap_or(&title));
    let filters = if options.get("filters") == Some(&Value::Bool(false)) { String::new() } else { filters_said(&dashboard, &values, locale) };
    let intro = [
        if message.is_empty() {
            String::new()
        } else {
            format!(r#"<p style="margin:0 0 14px;font-size:14px;color:#18181b;white-space:pre-wrap">{}</p>"#, escape_html(message))
        },
        format!(r#"<h2 style="margin:0 0 4px;font-size:20px;color:#18181b">{}</h2>"#, escape_html(&title)),
        if filters.is_empty() {
            String::new()
        } else {
            format!(r#"<p style="margin:0 0 14px;font-size:12px;color:#71717a">{} — {}</p>"#, escape_html(&word(locale, "filters", &[])), escape_html(&filters))
        },
    ]
    .join("");
    let button = format!(
        r#"<p style="margin:20px 0"><a href="{}" style="background:#2da31e;color:#fff;padding:10px 18px;border-radius:8px;text-decoration:none;font-weight:600">{}</a></p>"#,
        escape_html(&link),
        escape_html(&word(locale, "open", &[]))
    );
    let footer = format!(
        r#"<p style="color:#a1a1aa;font-size:11px;margin-top:24px">{}</p>"#,
        escape_html(&word(locale, if channel { "sentChannel" } else { "sentBy" }, &[("name", owner_name)]))
    );
    let wrap = |body: &str| format!(r#"<div style="font-family:system-ui,-apple-system,Segoe UI,sans-serif;max-width:720px;margin:auto;padding:24px;color:#18181b">{intro}{body}{button}{footer}</div>"#);
    let format = sub["format"].as_str().unwrap_or("");
    let said_message = if message.is_empty() { String::new() } else { format!("{message}\n\n") };
    let lines_head: Vec<String> = if message.is_empty() { vec![] } else { vec![message.to_string()] };
    if (format == "pdf" || format == "png") && render_enabled(st) {
        let grant = RenderGrant { user_id: reader.user_id.clone(), workspace_id: reader.workspace_id.clone(), dashboard_id: s(&dashboard, "id").to_string() };
        let data = render_dashboard(st, &grant, format, &Value::Object(values.clone()), options, locale).await?;
        static UNSAFE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^\p{L}\p{N} _-]+").unwrap());
        let safe = slice16(UNSAFE.replace_all(&title, "").trim(), 80);
        let safe = if safe.is_empty() { "tableau-de-bord".to_string() } else { safe };
        if format == "png" {
            return Ok(Content {
                subject,
                html: wrap(&format!(r#"<img src="cid:dashboard" alt="{}" style="width:100%;border:1px solid #e4e4e7;border-radius:8px" />"#, escape_html(&title))),
                text: format!("{said_message}{title}\n{link}"),
                attachments: vec![MailAttachment { filename: format!("{safe}.png"), content: data.clone(), content_type: "image/png".into(), cid: Some("dashboard".into()) }],
                lines: lines_head,
                picture: Some(("image/png".into(), data)),
            });
        }
        return Ok(Content {
            subject,
            html: wrap(&format!(r#"<p style="font-size:14px;color:#3f3f46">{}</p>"#, escape_html(&word(locale, "attached", &[])))),
            text: format!("{said_message}{title}\n{}\n{link}", word(locale, "attached", &[])),
            attachments: vec![MailAttachment { filename: format!("{safe}.pdf"), content: data.clone(), content_type: "application/pdf".into(), cid: None }],
            lines: lines_head,
            picture: Some(("application/pdf".into(), data)),
        });
    }
    let cards = digest_dashboard(st, reader, &dashboard, &values, options, locale).await;
    let mut lines = lines_head;
    lines.extend(digest_lines(&cards, 8));
    Ok(Content {
        subject,
        html: wrap(&digest_html(&cards, locale)),
        text: format!("{said_message}{title}\n{filters}\n\n{}\n\n{link}", digest_text(&cards, locale)),
        attachments: vec![],
        lines,
        picture: None,
    })
}

/// `deliverSubscription`: to each person (as they see it), then to each channel (as its owner
/// sees it). `only_to`: a trial, to that person alone.
pub async fn deliver_subscription(st: &Shared, id: &str, only_to: Option<&str>) -> Result<Value, AppError> {
    let (sub, owner) = {
        let c = st.db().await?;
        let sub = db::one(&c, "SELECT * FROM subscription WHERE id = $1", &[p(id)]).await?;
        let Some(sub) = sub else { return Err(not_found(Some("Abonnement introuvable."))) };
        let owner = db::one(&c, "SELECT id, name, email, locale, active FROM app_user WHERE id = $1", &[p(&sub["user_id"])]).await?;
        (sub, owner)
    };
    let workspace = sub["workspace_id"].as_str().unwrap_or("").to_string();
    let test = only_to.is_some();
    let mut errors: Vec<String> = vec![];
    let mut sent = 0usize;
    let owner_name = owner.as_ref().and_then(|o| o["name"].as_str()).unwrap_or("").to_string();
    let people = match only_to {
        Some(u) => vec![u.to_string()],
        None => members(st, &workspace, &strings(&sub["recipients"])).await?,
    };
    if !people.is_empty() && !mail_enabled(st) {
        errors.push("Aucun serveur d’envoi d’e-mails (SMTP_URL) n’est configuré.".into());
    } else {
        for user_id in &people {
            let person = {
                let c = st.db().await?;
                db::one(&c, "SELECT email, locale, active FROM app_user WHERE id = $1", &[p(user_id)]).await?
            };
            let Some(person) = person.filter(|p| p["active"].as_bool() == Some(true)) else { continue };
            let reader = Actor::new(user_id.clone(), workspace.clone(), Via::System);
            let email = person["email"].as_str().unwrap_or("");
            let locale = person["locale"].as_str().unwrap_or("");
            let outcome = match content_for(st, &reader, &sub, &owner_name, locale, test, false).await {
                Ok(c) => send_mail(st, email, &c.subject, &c.text, &c.html, &c.attachments).await.map_err(|e| e.message),
                Err(e) => Err(e),
            };
            match outcome {
                Ok(true) => sent += 1,
                Ok(false) => {}
                Err(e) => errors.push(format!("{email} : {e}")),
            }
        }
    }
    let sub_id = sub["id"].as_str().unwrap_or("").to_string();
    let channels: Vec<StoredChannel> = if test { vec![] } else { channels_of(st, "subscription_id", std::slice::from_ref(&sub_id)).await?.remove(&sub_id).unwrap_or_default() };
    let owner_active = owner.as_ref().is_some_and(|o| o["active"].as_bool() == Some(true));
    if !channels.is_empty() && owner_active {
        let owner = owner.as_ref().unwrap();
        let locale = owner["locale"].as_str().unwrap_or("");
        let reader = Actor::new(sub["user_id"].as_str().unwrap_or(""), workspace.clone(), Via::System);
        let posted = async {
            let c = content_for(st, &reader, &sub, &owner_name, locale, false, true).await?;
            let file = match &c.picture {
                Some((mime, data)) => Some(store_file(st, mime, data.clone()).await.map_err(|e| e.message)?),
                None => None,
            };
            let link = (format!("{}/dashboard/{}", st.cfg.public_url, sub["dashboard_id"].as_str().unwrap_or("")), word(locale, "open", &[]));
            let mime = c.picture.as_ref().map(|(m, _)| m.as_str()).unwrap_or("");
            let mut outcomes = vec![];
            for ch in &channels {
                let post = Post {
                    title: c.subject.clone(),
                    lines: c.lines.clone(),
                    link: link.clone(),
                    image: file.clone().filter(|_| mime == "image/png"),
                    file: file.clone().filter(|_| mime == "application/pdf").map(|f| (f, word(locale, "pdf", &[]))),
                };
                outcomes.push(post_to_channel(st, &ch.kind, &ch.url, &post).await.map_err(|e| format!("{} : {e}", ch.label)));
            }
            Ok::<_, String>(outcomes)
        };
        match posted.await {
            Ok(outcomes) => {
                for o in outcomes {
                    match o {
                        Ok(()) => sent += 1,
                        Err(e) => errors.push(e),
                    }
                }
            }
            Err(e) => errors.push(e),
        }
    }
    let status = if errors.is_empty() {
        "ok"
    } else if sent > 0 {
        "partial"
    } else {
        "failed"
    };
    let error = (!errors.is_empty()).then(|| slice16(&errors.join(" ; "), 2000));
    let c = st.db().await?;
    db::exec(&c, "INSERT INTO delivery (subscription_id, status, detail, error) VALUES ($1, $2, $3, $4)", &[p(&sub_id), p(status), p(&json!({ "sent": sent, "test": test })), p(&error)]).await?;
    if !test {
        db::exec(&c, "UPDATE subscription SET last_run_at = now(), last_status = $2, last_error = $3 WHERE id = $1", &[p(&sub_id), p(status), p(&error)]).await?;
    }
    Ok(json!({ "status": status, "sent": sent, "failed": errors.len() }))
}

/// `scheduleDueSubscriptions`: their next time set at once, their sending queued.
pub async fn schedule_due_subscriptions(st: &Shared) -> Result<(), AppError> {
    let due = {
        let c = st.db().await?;
        db::many(
            &c,
            "UPDATE subscription SET next_run_at = NULL WHERE id IN (
       SELECT id FROM subscription WHERE enabled AND next_run_at IS NOT NULL AND next_run_at <= now() ORDER BY next_run_at LIMIT 50 FOR UPDATE SKIP LOCKED
     ) RETURNING id, schedule",
            &[],
        )
        .await?
    };
    for row in due {
        let id = row["id"].as_str().unwrap_or("");
        {
            let c = st.db().await?;
            db::exec(&c, "UPDATE subscription SET next_run_at = $2 WHERE id = $1", &[p(id), p(&iso_now_next(&row["schedule"]))]).await?;
        }
        eodia_base::jobs::enqueue(st, "deliver_subscription", &json!({ "id": id }), eodia_base::jobs::Enqueue { dedupe: Some(format!("subscription:{id}")), ..Default::default() }).await?;
    }
    Ok(())
}
