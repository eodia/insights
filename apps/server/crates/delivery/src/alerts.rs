//! Alertes : une question vérifiée selon un calendrier, son propriétaire prévenu — par e-mail,
//! dans un canal Teams ou Slack — quand elle dit ce qu'il attend (`delivery/alerts.ts`).
//! Vérifiée sous l'identité du propriétaire, comme tout ce qu'il lit.

use crate::channels::{channels_of, post_to_channel, save_channels, slice16, Post, StoredChannel};
use crate::intl::{NumberFormat, Style};
use crate::schedule::alert_holds;
use crate::subscriptions::{is_workspace_admin, iso_now_next, s, summary};
use crate::words::{escape_html, op_sign, word};
use eodia_base::db::{self, p, Row};
use eodia_base::error::{forbidden, invalid, not_found};
use eodia_base::jsnum::js_json_number;
use eodia_base::mailer::{mail_enabled, send_mail};
use eodia_base::users::summary_of;
use eodia_base::{Actor, AppError, Shared, Via};
use eodia_content::get_question;
use eodia_query::engine::{run_question, Failure, QuestionRun};
use eodia_query::export::js_stringify;
use serde_json::{json, Map, Value};

const SELECT: &str = "SELECT a.*, q.name AS question_name FROM alert a JOIN question q ON q.id = a.question_id";

async fn to_alerts(st: &Shared, actor: &Actor, rows: Vec<Row>) -> Result<Vec<Value>, AppError> {
    let refs: Vec<Option<&str>> = rows.iter().map(|r| r["user_id"].as_str()).collect();
    let people = summary_of(st, &refs).await?;
    let ids: Vec<String> = rows.iter().map(|r| r["id"].as_str().unwrap_or("").to_string()).collect();
    let channels = channels_of(st, "alert_id", &ids).await?;
    Ok(rows
        .iter()
        .map(|r| {
            let id = r["id"].as_str().unwrap_or("");
            let user = r["user_id"].as_str().unwrap_or("");
            let chans: Vec<Value> = channels.get(id).map(|l| l.iter().map(StoredChannel::public).collect()).unwrap_or_default();
            json!({
                "id": id,
                "question": r["question_id"],
                "question_name": r["question_name"],
                "name": r["name"],
                "owner": summary(&people, user),
                "mine": user == actor.user_id,
                "condition": r["condition"],
                "schedule": r["schedule"],
                "mode": r["mode"],
                "email": r["email"],
                "channels": chans,
                "message": r["message"],
                "enabled": r["enabled"],
                "triggered": r["triggered"],
                "last_value": r["last_value"],
                "checked_at": r["checked_at"],
                "notified_at": r["notified_at"],
                "next_run_at": r["next_run_at"],
                "last_error": r["last_error"],
                "created_at": r["created_at"],
            })
        })
        .collect())
}

/// `listAlerts`.
pub async fn list_alerts(st: &Shared, actor: &Actor, question: Option<&str>) -> Result<Vec<Value>, AppError> {
    let admin = is_workspace_admin(st, actor).await?;
    let rows = {
        let c = st.db().await?;
        db::many(
            &c,
            &format!("{SELECT} WHERE a.workspace_id = $1 AND ($2::boolean OR a.user_id = $3) AND ($4::uuid IS NULL OR a.question_id = $4) ORDER BY a.created_at DESC"),
            &[p(&actor.workspace_id), p(&admin), p(&actor.user_id), p(&question)],
        )
        .await?
    };
    to_alerts(st, actor, rows).await
}

async fn own_row(st: &Shared, actor: &Actor, id: &str) -> Result<Row, AppError> {
    let row = {
        let c = st.db().await?;
        db::one(&c, &format!("{SELECT} WHERE a.id = $1 AND a.workspace_id = $2"), &[p(id), p(&actor.workspace_id)]).await?
    };
    let Some(row) = row else { return Err(not_found(Some("Alerte introuvable."))) };
    if row["user_id"].as_str() != Some(actor.user_id.as_str()) && !is_workspace_admin(st, actor).await? {
        return Err(forbidden(Some("Cette alerte est à quelqu’un d’autre.")));
    }
    Ok(row)
}

/// `saveAlert`.
pub async fn save_alert(st: &Shared, actor: &Actor, input: &Value, id: Option<&str>) -> Result<Value, AppError> {
    let previous = match id {
        Some(id) => Some(own_row(st, actor, id).await?),
        None => None,
    };
    let question = s(input, "question");
    get_question(st, actor, question).await?;
    let email = input["email"].as_bool().unwrap_or(true);
    let channels = input["channels"].as_array().cloned().unwrap_or_default();
    if !email && channels.is_empty() {
        return Err(invalid("Choisissez comment être prévenu : par e-mail, ou dans un canal.", None));
    }
    let enabled = input["enabled"].as_bool().unwrap_or(true);
    let next = enabled.then(|| iso_now_next(&input["schedule"]));
    // A changed condition starts over: it may hold at once, and say so.
    let reset = previous.as_ref().is_none_or(|prev| js_stringify(&prev["condition"], 0) != js_stringify(&input["condition"], 0));
    let (name, message) = (s(input, "name").trim(), s(input, "message").trim());
    let saved = {
        let mut c = st.db().await?;
        let t = c.transaction().await?;
        let row = match &previous {
            Some(prev) => {
                db::one(
                    &t,
                    "UPDATE alert SET question_id = $2, name = $3, condition = $4, schedule = $5, mode = $6, email = $7, message = $8, enabled = $9, next_run_at = $10,
             triggered = CASE WHEN $11 THEN false ELSE triggered END
           WHERE id = $1 RETURNING id",
                    &[
                        p(&prev["id"]),
                        p(question),
                        p(name),
                        p(&input["condition"]),
                        p(&input["schedule"]),
                        p(&input["mode"]),
                        p(&email),
                        p(message),
                        p(&enabled),
                        p(&next),
                        p(&reset),
                    ],
                )
                .await?
            }
            None => {
                db::one(
                    &t,
                    "INSERT INTO alert (workspace_id, question_id, user_id, name, condition, schedule, mode, email, message, enabled, next_run_at)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11) RETURNING id",
                    &[
                        p(&actor.workspace_id),
                        p(question),
                        p(&actor.user_id),
                        p(name),
                        p(&input["condition"]),
                        p(&input["schedule"]),
                        p(&input["mode"]),
                        p(&email),
                        p(message),
                        p(&enabled),
                        p(&next),
                    ],
                )
                .await?
            }
        };
        let saved = row.and_then(|r| r["id"].as_str().map(String::from)).unwrap_or_default();
        save_channels(st, "alert_id", &saved, &channels, &t).await?;
        t.commit().await?;
        saved
    };
    let row = own_row(st, actor, &saved).await?;
    Ok(to_alerts(st, actor, vec![row]).await?.remove(0))
}

/// `deleteAlert`.
pub async fn delete_alert(st: &Shared, actor: &Actor, id: &str) -> Result<(), AppError> {
    let row = own_row(st, actor, id).await?;
    let c = st.db().await?;
    db::exec(&c, "DELETE FROM alert WHERE id = $1", &[p(&row["id"])]).await?;
    Ok(())
}

fn number(v: Option<f64>) -> Value {
    v.map(js_json_number).unwrap_or(Value::Null)
}

/// `checkAlert`: runs the question as its owner, says whether it holds, tells them when it
/// starts holding (`change`) or each time (`always`); `force`, whenever it holds.
pub async fn check_alert(st: &Shared, id: &str, force: bool) -> Result<Value, AppError> {
    let (alert, owner) = {
        let c = st.db().await?;
        let alert = db::one(&c, &format!("{SELECT} WHERE a.id = $1"), &[p(id)]).await?;
        let Some(alert) = alert else { return Err(not_found(Some("Alerte introuvable."))) };
        let owner = db::one(&c, "SELECT name, email, locale, active FROM app_user WHERE id = $1", &[p(&alert["user_id"])]).await?;
        (alert, owner)
    };
    let Some(owner) = owner.filter(|o| o["active"].as_bool() == Some(true)) else {
        return Ok(json!({ "holds": false, "value": null, "rows": 0, "notified": false }));
    };
    let alert_id = alert["id"].as_str().unwrap_or("").to_string();
    let actor = Actor::new(alert["user_id"].as_str().unwrap_or(""), alert["workspace_id"].as_str().unwrap_or(""), Via::System);
    let run = run_question(st, &actor, alert["question_id"].as_str().unwrap_or(""), QuestionRun { origin: Some("alert"), fresh: true, ..Default::default() }).await;
    let result: Map<String, Value> = match run {
        Ok(r) => r,
        Err(Failure::App(e)) => {
            let error = e.message;
            let c = st.db().await?;
            db::exec(&c, "UPDATE alert SET checked_at = now(), last_error = $2 WHERE id = $1", &[p(&alert_id), p(&slice16(&error, 1000))]).await?;
            db::exec(&c, "INSERT INTO delivery (alert_id, status, detail, error) VALUES ($1, $2, $3, $4)", &[p(&alert_id), p("failed"), p(&json!({ "check": true })), p(&slice16(&error, 2000))]).await?;
            return Ok(json!({ "holds": false, "value": null, "rows": 0, "notified": false, "error": error }));
        }
    };
    let empty = vec![];
    let columns = result.get("columns").and_then(Value::as_array).unwrap_or(&empty);
    let rows = result.get("rows").and_then(Value::as_array).unwrap_or(&empty);
    let condition = &alert["condition"];
    let check = alert_holds(condition, columns, rows);
    let label_of = |name: &str| -> String {
        columns.iter().find(|c| c.get("name").and_then(Value::as_str) == Some(name)).and_then(|c| c.get("label")).and_then(Value::as_str).unwrap_or(name).to_string()
    };
    let triggered = alert["triggered"].as_bool().unwrap_or(false);
    let tell = check.holds && (force || alert["mode"].as_str() == Some("always") || !triggered);
    let mut errors: Vec<String> = vec![];
    let mut sent = 0usize;
    if tell {
        let locale = owner["locale"].as_str().unwrap_or("");
        let question_name = alert["question_name"].as_str().unwrap_or("");
        let title = alert["name"].as_str().filter(|n| !n.is_empty()).unwrap_or(question_name);
        let subject = word(locale, "alertSubject", &[("name", title)]);
        let fmt = NumberFormat::new(locale, Style::Decimal, None, 2);
        let said = if condition["kind"].as_str() == Some("rows") {
            if condition["test"].as_str() == Some("some") {
                word(locale, "alertRows", &[("question", question_name), ("count", &check.rows.to_string())])
            } else {
                word(locale, "alertNoRows", &[("question", question_name)])
            }
        } else {
            let value = check.value.map(|v| fmt.format(v)).unwrap_or_else(|| "—".into());
            let threshold = fmt.format(condition["value"].as_f64().unwrap_or(f64::NAN));
            word(
                locale,
                "alertValue",
                &[("column", &label_of(condition["column"].as_str().unwrap_or(""))), ("value", &value), ("op", op_sign(condition["op"].as_str().unwrap_or(""))), ("threshold", &threshold)],
            )
        };
        let link = format!("{}/question/{}", st.cfg.public_url, alert["question_id"].as_str().unwrap_or(""));
        let message = alert["message"].as_str().unwrap_or("");
        if alert["email"].as_bool() == Some(true) {
            if !mail_enabled(st) {
                errors.push("Aucun serveur d’envoi d’e-mails (SMTP_URL) n’est configuré.".into());
            } else {
                let said_message = if message.is_empty() {
                    String::new()
                } else {
                    format!(r#"<p style="margin:0 0 12px;font-size:14px;white-space:pre-wrap">{}</p>"#, escape_html(message))
                };
                let html = format!(
                    r#"<div style="font-family:system-ui,-apple-system,Segoe UI,sans-serif;max-width:560px;margin:auto;padding:24px;color:#18181b">
          <div style="display:inline-block;background:#fef3c7;color:#92400e;border-radius:999px;padding:3px 10px;font-size:12px;font-weight:600;margin-bottom:12px">⚠ {}</div>
          {said_message}
          <p style="margin:0 0 8px;font-size:16px;font-weight:600">{}</p>
          <p style="margin:20px 0"><a href="{}" style="background:#2da31e;color:#fff;padding:10px 18px;border-radius:8px;text-decoration:none;font-weight:600">{}</a></p>
          <p style="color:#a1a1aa;font-size:11px;margin-top:24px">{}</p></div>"#,
                    escape_html(title),
                    escape_html(&said),
                    escape_html(&link),
                    escape_html(&word(locale, "openQuestion", &[])),
                    escape_html(&word(locale, "alertWhy", &[("name", owner["name"].as_str().unwrap_or(""))])),
                );
                let text = format!("{}{said}\n\n{link}", if message.is_empty() { String::new() } else { format!("{message}\n\n") });
                match send_mail(st, owner["email"].as_str().unwrap_or(""), &subject, &text, &html, &[]).await {
                    Ok(true) => sent += 1,
                    Ok(false) => {}
                    Err(e) => errors.push(e.message),
                }
            }
        }
        let channels = channels_of(st, "alert_id", std::slice::from_ref(&alert_id)).await?.remove(&alert_id).unwrap_or_default();
        for ch in &channels {
            let mut lines = vec![];
            if !message.is_empty() {
                lines.push(message.to_string());
            }
            lines.push(format!("**{said}**"));
            let post = Post { title: format!("⚠ {subject}"), lines, link: (link.clone(), word(locale, "openQuestion", &[])), image: None, file: None };
            match post_to_channel(st, &ch.kind, &ch.url, &post).await {
                Ok(()) => sent += 1,
                Err(e) => errors.push(format!("{} : {e}", ch.label)),
            }
        }
        let status = if errors.is_empty() {
            "ok"
        } else if sent > 0 {
            "partial"
        } else {
            "failed"
        };
        let error = Some(slice16(&errors.join(" ; "), 2000)).filter(|e| !e.is_empty());
        let c = st.db().await?;
        db::exec(
            &c,
            "INSERT INTO delivery (alert_id, status, detail, error) VALUES ($1, $2, $3, $4)",
            &[p(&alert_id), p(status), p(&json!({ "sent": sent, "value": number(check.value), "rows": check.rows, "forced": force })), p(&error)],
        )
        .await?;
    }
    let notified = tell && sent > 0;
    let c = st.db().await?;
    db::exec(
        &c,
        "UPDATE alert SET checked_at = now(), triggered = $2, last_value = $3, last_error = $4, notified_at = CASE WHEN $5 THEN now() ELSE notified_at END WHERE id = $1",
        &[p(&alert_id), p(&check.holds), p(&number(check.value)), p(&(!errors.is_empty()).then(|| slice16(&errors.join(" ; "), 1000))), p(&notified)],
    )
    .await?;
    let mut out = json!({ "holds": check.holds, "value": number(check.value), "rows": check.rows, "notified": notified });
    if !errors.is_empty() {
        out["error"] = json!(errors.join(" ; "));
    }
    Ok(out)
}

/// `scheduleDueAlerts`.
pub async fn schedule_due_alerts(st: &Shared) -> Result<(), AppError> {
    let due = {
        let c = st.db().await?;
        db::many(
            &c,
            "UPDATE alert SET next_run_at = NULL WHERE id IN (
       SELECT id FROM alert WHERE enabled AND next_run_at IS NOT NULL AND next_run_at <= now() ORDER BY next_run_at LIMIT 100 FOR UPDATE SKIP LOCKED
     ) RETURNING id, schedule",
            &[],
        )
        .await?
    };
    for row in due {
        let id = row["id"].as_str().unwrap_or("");
        {
            let c = st.db().await?;
            db::exec(&c, "UPDATE alert SET next_run_at = $2 WHERE id = $1", &[p(id), p(&iso_now_next(&row["schedule"]))]).await?;
        }
        eodia_base::jobs::enqueue(st, "check_alert", &json!({ "id": id }), eodia_base::jobs::Enqueue { dedupe: Some(format!("alert:{id}")), ..Default::default() }).await?;
    }
    Ok(())
}

/// `purgeDeliveries`: a month for pictures, three for the log.
pub async fn purge_deliveries(st: &Shared) -> Result<(), AppError> {
    let c = st.db().await?;
    db::exec(&c, "DELETE FROM delivery_file WHERE created_at < now() - interval '31 days'", &[]).await?;
    db::exec(&c, "DELETE FROM delivery WHERE at < now() - interval '90 days'", &[]).await?;
    Ok(())
}
