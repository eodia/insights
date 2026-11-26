//! Les e-mails sortants (invitations, abonnements, alertes, notifications), comme
//! `packages/core/src/mailer.ts`. Sans `SMTP_URL`, rien ne part : le lien reste à copier.
//!
//! `SMTP_URL` se lit comme nodemailer le lit : `smtp://user:pass@hôte:port` (port 587 par
//! défaut, STARTTLS dès que le serveur le propose), `smtps://…` (TLS implicite, port 465),
//! `?secure=true` équivaut à `smtps`, `?ignoreTLS=true` interdit STARTTLS. Les certificats sont
//! ceux du magasin Windows/système (proxy d'entreprise compris).

use crate::error::{internal, AppError};
use crate::state::AppState;
use lettre::message::header::ContentType;
use lettre::message::{Attachment, Mailbox, MultiPart, SinglePart};
use lettre::transport::smtp::authentication::Credentials;
use lettre::transport::smtp::client::{Tls, TlsParameters};
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use std::sync::OnceLock;

/// A file joined to an e-mail; with `cid`, an image the message's HTML shows inline.
#[derive(Debug, Clone)]
pub struct MailAttachment {
    pub filename: String,
    pub content: Vec<u8>,
    pub content_type: String,
    pub cid: Option<String>,
}

pub fn mail_enabled(st: &AppState) -> bool {
    st.cfg.smtp.is_some()
}

/// The transport `SMTP_URL` describes (nodemailer's reading of it).
pub fn transport(url: &str) -> Result<AsyncSmtpTransport<Tokio1Executor>, String> {
    let u = reqwest::Url::parse(url).map_err(|e| format!("SMTP_URL illisible : {e}"))?;
    let query = |k: &str| u.query_pairs().find(|(n, _)| n == k).map(|(_, v)| v.to_string());
    let secure = u.scheme() == "smtps" || query("secure").as_deref() == Some("true");
    if !matches!(u.scheme(), "smtp" | "smtps") {
        return Err(format!("SMTP_URL : protocole {} inconnu", u.scheme()));
    }
    let host = u.host_str().ok_or("SMTP_URL sans hôte")?.to_string();
    let port = u.port().unwrap_or(if secure { 465 } else { 587 });
    let params = TlsParameters::new(host.clone()).map_err(|e| e.to_string())?;
    let tls = if secure {
        Tls::Wrapper(params)
    } else if query("ignoreTLS").as_deref() == Some("true") {
        Tls::None
    } else if query("requireTLS").as_deref() == Some("true") {
        Tls::Required(params)
    } else {
        Tls::Opportunistic(params)
    };
    let mut b = AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(host).port(port).tls(tls);
    if !u.username().is_empty() {
        let decode = |s: &str| percent_decode(s);
        b = b.credentials(Credentials::new(decode(u.username()), decode(u.password().unwrap_or_default())));
    }
    Ok(b.build())
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(v) = u8::from_str_radix(std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("zz"), 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The message nodemailer would build: text and HTML as alternatives, inline images (`cid`)
/// related to the HTML, other files attached.
pub fn message(from: &str, to: &str, subject: &str, text: &str, html: &str, attachments: &[MailAttachment]) -> Result<Message, String> {
    let from: Mailbox = from.parse().map_err(|e| format!("SMTP_FROM invalide : {e}"))?;
    let to: Mailbox = to.parse().map_err(|e| format!("destinataire invalide : {e}"))?;
    let builder = Message::builder().from(from).to(to).subject(subject);
    let kind = |ct: &str| ContentType::parse(ct).unwrap_or(ContentType::parse("application/octet-stream").unwrap());
    let inline: Vec<&MailAttachment> = attachments.iter().filter(|a| a.cid.is_some()).collect();
    let files: Vec<&MailAttachment> = attachments.iter().filter(|a| a.cid.is_none()).collect();
    let html_part = if inline.is_empty() {
        MultiPart::alternative().singlepart(SinglePart::plain(text.to_string())).singlepart(SinglePart::html(html.to_string()))
    } else {
        let mut related = MultiPart::related().singlepart(SinglePart::html(html.to_string()));
        for a in inline {
            let cid = a.cid.clone().unwrap_or_default();
            // nodemailer names an inline image too (`Content-Disposition: inline; filename=…`).
            let part = if a.filename.is_empty() { Attachment::new_inline(cid) } else { Attachment::new_inline_with_name(cid, a.filename.clone()) };
            related = related.singlepart(part.body(a.content.clone(), kind(&a.content_type)));
        }
        MultiPart::alternative().singlepart(SinglePart::plain(text.to_string())).multipart(related)
    };
    let body = if files.is_empty() {
        html_part
    } else {
        let mut mixed = MultiPart::mixed().multipart(html_part);
        for a in files {
            mixed = mixed.singlepart(Attachment::new(a.filename.clone()).body(a.content.clone(), kind(&a.content_type)));
        }
        mixed
    };
    builder.multipart(body).map_err(|e| e.to_string())
}

/// Sends an e-mail (`sendMail`): `false` when no SMTP is configured.
pub async fn send_mail(st: &AppState, to: &str, subject: &str, text: &str, html: &str, attachments: &[MailAttachment]) -> Result<bool, AppError> {
    let Some(smtp) = &st.cfg.smtp else { return Ok(false) };
    static TRANSPORT: OnceLock<Result<AsyncSmtpTransport<Tokio1Executor>, String>> = OnceLock::new();
    let transport = TRANSPORT.get_or_init(|| transport(&smtp.url)).as_ref().map_err(|e| internal(e.clone()))?;
    let msg = message(&smtp.from, to, subject, text, html, attachments).map_err(internal)?;
    transport.send(msg).await.map_err(|e| internal(format!("envoi SMTP impossible : {e}")))?;
    Ok(true)
}

fn escape(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '&' | '<' | '>' | '"' | '\'' => format!("&#{};", c as u32),
            c => c.to_string(),
        })
        .collect()
}

/// `sendInvitation`: the invitation e-mail, then `invitation.emailed_at`.
pub async fn send_invitation(st: &AppState, id: &str, email: &str, url: &str, inviter: &str) -> Result<bool, AppError> {
    let subject = format!("{inviter} vous invite sur eodia insights");
    let text = format!("Bonjour,\n\n{inviter} vous invite à rejoindre eodia insights.\nCréez votre compte : {url}\n\nLe lien est valable 7 jours.");
    let html = format!(
        "<div style=\"font-family:system-ui,sans-serif;max-width:520px;margin:auto;padding:24px;color:#18181b\">
    <h2 style=\"margin:0 0 16px\">Rejoignez eodia insights</h2>
    <p>{} vous invite à rejoindre l'espace d'analyse de votre organisation.</p>
    <p style=\"margin:24px 0\"><a href=\"{}\" style=\"background:#2da31e;color:#fff;padding:10px 18px;border-radius:8px;text-decoration:none;font-weight:600\">Créer mon compte</a></p>
    <p style=\"color:#71717a;font-size:13px\">Le lien est valable 7 jours.</p></div>",
        escape(inviter),
        escape(url)
    );
    let sent = send_mail(st, email, &subject, &text, &html, &[]).await?;
    if sent {
        let c = st.db().await?;
        crate::db::exec(&c, "UPDATE invitation SET emailed_at = now() WHERE id = $1", &crate::params![id]).await?;
    }
    Ok(sent)
}

/// The password reset e-mail — asked by an administrator (`admin`) or by the person — then
/// `password_reset.emailed_at`.
pub async fn send_password_reset(st: &AppState, id: &str, email: &str, url: &str, admin: Option<&str>) -> Result<bool, AppError> {
    let subject = "Réinitialisez votre mot de passe eodia insights".to_string();
    let (lead, note) = match admin {
        Some(admin) => (
            format!("{admin} vous propose de choisir un nouveau mot de passe pour eodia insights."),
            "Le lien est valable 24 heures et ne sert qu'une fois. Votre mot de passe actuel reste valable tant qu'il n'a pas servi.",
        ),
        None => (
            "Vous avez demandé à choisir un nouveau mot de passe pour eodia insights.".to_string(),
            "Le lien est valable 24 heures et ne sert qu'une fois. Si vous n'êtes pas à l'origine de cette demande, ignorez cet e-mail : votre mot de passe actuel reste valable.",
        ),
    };
    let text = format!("Bonjour,\n\n{lead}\n{url}\n\n{note}");
    let html = format!(
        "<div style=\"font-family:system-ui,sans-serif;max-width:520px;margin:auto;padding:24px;color:#18181b\">
    <h2 style=\"margin:0 0 16px\">Nouveau mot de passe</h2>
    <p>{}</p>
    <p style=\"margin:24px 0\"><a href=\"{}\" style=\"background:#2da31e;color:#fff;padding:10px 18px;border-radius:8px;text-decoration:none;font-weight:600\">Choisir mon mot de passe</a></p>
    <p style=\"color:#71717a;font-size:13px\">{}</p></div>",
        escape(&lead),
        escape(url),
        escape(note)
    );
    let sent = send_mail(st, email, &subject, &text, &html, &[]).await?;
    if sent {
        let c = st.db().await?;
        crate::db::exec(&c, "UPDATE password_reset SET emailed_at = now() WHERE id = $1", &crate::params![id]).await?;
    }
    Ok(sent)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn reads_smtp_urls_as_nodemailer() {
        assert!(transport("smtp://localhost:1025").is_ok());
        assert!(transport("smtps://user:p%40ss@smtp.example.com").is_ok());
        assert!(transport("smtp://smtp.example.com?ignoreTLS=true").is_ok());
        assert!(transport("http://example.com").is_err());
        assert_eq!(percent_decode("p%40ss%2"), "p@ss%2");
        assert_eq!(escape("<a href='x'>&</a>"), "&#60;a href=&#39;x&#39;&#62;&#38;&#60;/a&#62;");
    }

    #[test]
    fn builds_messages_with_inline_images_and_files() {
        let png = MailAttachment { filename: "c.png".into(), content: vec![1, 2, 3], content_type: "image/png".into(), cid: Some("card1".into()) };
        let csv = MailAttachment { filename: "d.csv".into(), content: b"a,b".to_vec(), content_type: "text/csv".into(), cid: None };
        let m = message("eodia insights <noreply@localhost>", "a@b.fr", "Sujet é", "texte", "<img src=\"cid:card1\">", &[png, csv]).unwrap();
        let raw = String::from_utf8_lossy(&m.formatted()).into_owned();
        assert!(raw.contains("multipart/mixed") && raw.contains("multipart/related") && raw.contains("multipart/alternative"), "{raw}");
        assert!(raw.contains("Content-ID: <card1>") && raw.contains("filename=\"d.csv\""), "{raw}");
        assert!(message("x", "a@b.fr", "s", "t", "h", &[]).is_err());
    }
}
