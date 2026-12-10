//! Le copilote et les routes d'IA face à un fournisseur factice (aucun appel payant), sur le vrai
//! catalogue et le vrai Trino (ignorés sans catalogue). Les données que lit le modèle passent par
//! le moteur de requêtes sous l'identité de la personne : l'analyste ne lui livre aucun e-mail.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use axum::extract::State;
use axum::http::{HeaderMap, Method, StatusCode};
use axum::routing::post;
use axum::{Json, Router};
use eodia_base::config::AiProvider;
use eodia_base::testing::{Caller, TestApp};
use eodia_base::{db, params, AppState};
use serde_json::{json, Value};

const MODEL: &str = "mock-tests-rust";
const EMAILS: &str = "SELECT email FROM boutique.public.clients ORDER BY id LIMIT 5";

type Seen = Arc<Mutex<Vec<Value>>>;

static LIMITED: AtomicUsize = AtomicUsize::new(0);

fn sse(event: &str, data: Value) -> String {
    format!("event: {event}\ndata: {data}\n\n")
}

/// A recorded Anthropic stream: text, then the tools asked for.
fn stream(text: &str, tools: &[(&str, Value)]) -> String {
    let mut out = sse(
        "message_start",
        json!({ "type": "message_start", "message": { "id": "msg", "type": "message", "role": "assistant", "content": [], "usage": { "input_tokens": 10, "output_tokens": 1 } } }),
    );
    let mut index = 0;
    if !text.is_empty() {
        out += &sse("content_block_start", json!({ "type": "content_block_start", "index": index, "content_block": { "type": "text", "text": "" } }));
        let chars: Vec<char> = text.chars().collect();
        for part in chars.chunks(7) {
            let part: String = part.iter().collect();
            out += &sse("content_block_delta", json!({ "type": "content_block_delta", "index": index, "delta": { "type": "text_delta", "text": part } }));
        }
        out += &sse("content_block_stop", json!({ "type": "content_block_stop", "index": index }));
        index += 1;
    }
    for (n, (name, input)) in tools.iter().enumerate() {
        out += &sse(
            "content_block_start",
            json!({ "type": "content_block_start", "index": index, "content_block": { "type": "tool_use", "id": format!("toolu_{n}"), "name": name, "input": {} } }),
        );
        out += &sse("content_block_delta", json!({ "type": "content_block_delta", "index": index, "delta": { "type": "input_json_delta", "partial_json": input.to_string() } }));
        out += &sse("content_block_stop", json!({ "type": "content_block_stop", "index": index }));
        index += 1;
    }
    let stop = if tools.is_empty() { "end_turn" } else { "tool_use" };
    out += &sse("message_delta", json!({ "type": "message_delta", "delta": { "stop_reason": stop }, "usage": { "output_tokens": 5 } }));
    out + &sse("message_stop", json!({ "type": "message_stop" }))
}

type Reply = (StatusCode, [(&'static str, &'static str); 1], String);

async fn messages(State(seen): State<Seen>, headers: HeaderMap, Json(body): Json<Value>) -> Reply {
    let h = |k: &str| headers.get(k).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    seen.lock().unwrap().push(json!({ "api_key": h("x-api-key"), "version": h("anthropic-version"), "body": body }));
    let events = |s: String| (StatusCode::OK, [("content-type", "text/event-stream")], s);
    let last = body["messages"].as_array().and_then(|m| m.last()).cloned().unwrap_or(Value::Null);
    let blocks = last["content"].as_array().cloned().unwrap_or_default();
    if let Some(result) = blocks.iter().find(|b| b["type"] == "tool_result") {
        return events(stream(&format!("Vu : {}", result["content"].as_str().unwrap_or("")), &[]));
    }
    let said: String = blocks.iter().filter_map(|b| b["text"].as_str()).chain(last["content"].as_str()).collect();
    if said.contains("#panne") {
        let error = json!({ "type": "error", "error": { "type": "api_error", "message": "panne" } });
        return (StatusCode::INTERNAL_SERVER_ERROR, [("content-type", "application/json")], error.to_string());
    }
    // Over its rate limit for the three attempts of a turn, then back.
    if said.contains("#limite") && LIMITED.fetch_add(1, Ordering::SeqCst) < 3 {
        let error = json!({ "type": "error", "error": { "type": "rate_limit_error", "message": "trop de demandes" } });
        return (StatusCode::TOO_MANY_REQUESTS, [("content-type", "application/json")], error.to_string());
    }
    if said.contains("#emails") {
        return events(stream("Je regarde.", &[("run_query", json!({ "sql": EMAILS }))]));
    }
    if said.contains("#competence") {
        return events(stream("", &[("use_skill", json!({ "name": "« test rust compétence »" }))]));
    }
    events(stream("Bonjour !", &[]))
}

/// The application, its AI pointed at a provider served here.
async fn app() -> Option<(TestApp, Seen)> {
    app_with(None).await
}

/// [`app`] with a quota of messages per hour.
async fn app_with(quota: Option<u32>) -> Option<(TestApp, Seen)> {
    let seen: Seen = Arc::default();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.ok()?;
    let port = listener.local_addr().ok()?.port();
    let mock = Router::new().route("/v1/messages", post(messages)).with_state(seen.clone());
    tokio::spawn(async move { axum::serve(listener, mock).await.ok() });

    let mut cfg = eodia_base::config::load();
    cfg.ai.provider = AiProvider::Anthropic;
    cfg.ai.api_key = Some("cle-factice".into());
    cfg.ai.base_url = Some(format!("http://127.0.0.1:{port}"));
    cfg.ai.model = MODEL.into();
    cfg.ai.hourly_quota = quota;
    let st = AppState::new(cfg).ok()?;
    if tokio::time::timeout(std::time::Duration::from_secs(3), st.pool.get()).await.ok()?.is_err() {
        eprintln!("catalogue injoignable : test ignoré");
        return None;
    }
    let router = eodia_base::app::build(st.clone(), eodia_ai::routes());
    Some((TestApp { st, router }, seen))
}

/// The events of a copilot turn.
async fn turn(app: &TestApp, who: &Caller, body: Value) -> (StatusCode, Vec<Value>) {
    let (status, headers, bytes) = app.raw(Method::POST, "/api/v1/copilot", Some(&body), who).await;
    if status != StatusCode::OK {
        return (status, vec![serde_json::from_slice(&bytes).unwrap_or(Value::Null)]);
    }
    assert_eq!(headers.get("content-type").unwrap(), "text/event-stream");
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let events = text
        .split("\n\n")
        .filter(|b| !b.trim().is_empty())
        .map(|b| {
            let (event, data) = b.split_once('\n').expect("event + data");
            let data: Value = serde_json::from_str(data.strip_prefix("data: ").expect("data")).expect("JSON");
            assert_eq!(event.strip_prefix("event: "), data["type"].as_str());
            data
        })
        .collect();
    (status, events)
}

fn conversations_of(events: &[Value]) -> Vec<String> {
    events.iter().filter(|e| e["type"] == "conversation").filter_map(|e| e["id"].as_str().map(String::from)).collect()
}

/// What the tests leave in the catalogue: their sessions, conversations, calls, the audit of a deletion.
async fn cleanup(app: &TestApp, who: &[&Caller], conversations: &[String]) {
    for token in who.iter().filter_map(|w| w.cookie.as_deref()) {
        eodia_base::users::close_session(&app.st, token).await.unwrap();
    }
    let c = app.st.db().await.unwrap();
    db::exec(&c, "DELETE FROM ai_conversation WHERE id::text = ANY($1)", &params![conversations.to_vec()]).await.unwrap();
    db::exec(&c, "DELETE FROM audit_log WHERE action = 'copilot.delete_conversation' AND target_id::text = ANY($1)", &params![conversations.to_vec()]).await.unwrap();
    db::exec(&c, "DELETE FROM ai_call WHERE model = $1", &params![MODEL]).await.unwrap();
}

fn text_of(events: &[Value]) -> String {
    events.iter().filter(|e| e["type"] == "text").filter_map(|e| e["delta"].as_str()).collect()
}

#[tokio::test]
async fn skills_glossary_and_feedback() {
    let Some((app, seen)) = app().await else { return };
    let admin = app.login("admin@eodia.local", "").await;
    let analyste = app.login("analyste@eodia.local", "").await;

    let (status, _) = app.get("/api/v1/ai/skills", &analyste).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "skills are the administrators'");
    let c = app.st.db().await.unwrap();
    db::exec(&c, "DELETE FROM ai_skill WHERE name = 'Test rust compétence'", &params![]).await.unwrap();
    db::exec(&c, "DELETE FROM ai_glossary WHERE term = 'Sprocklet'", &params![]).await.unwrap();
    db::exec(&c, "DELETE FROM ai_feedback WHERE question LIKE 'Combien de sprocklets%'", &params![]).await.unwrap();
    drop(c);
    let skill = json!({ "name": "Test rust compétence", "description": "Pour les tests", "instructions": "Toujours compter les sprocklets.", "enabled": true });
    let (status, created) = app.post("/api/v1/ai/skills", &skill, &admin).await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let skill_id = created["id"].as_str().unwrap().to_string();
    let (status, _) = app.post("/api/v1/ai/skills", &json!({ "name": "TEST RUST COMPÉTENCE", "instructions": "x" }), &admin).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "a name once");
    let term = json!({ "term": "Sprocklet", "synonyms": ["sprock", "Sprocklet", " "], "definition": "Unité  de\n\ntest.", "refs": [] });
    let (status, saved) = app.post("/api/v1/ai/glossary", &term, &admin).await;
    assert_eq!((status, saved["synonyms"].clone()), (StatusCode::OK, json!(["sprock"])), "{saved}");
    let term_id = saved["id"].as_str().unwrap().to_string();

    let (status, events) = turn(&app, &admin, json!({ "message": "Combien de sprocklets ? #competence" })).await;
    assert_eq!(status, StatusCode::OK);
    let created = conversations_of(&events);
    let id = created[0].clone();
    assert!(text_of(&events).contains("Toujours compter les sprocklets."), "{events:?}");
    let first = seen.lock().unwrap().iter().rev().nth(1).cloned().unwrap()["body"].to_string();
    assert!(first.contains("Sprocklet") && first.contains("Unité de test.") && first.contains("Test rust compétence"), "{first}");

    let path = format!("/api/v1/copilot/conversations/{id}/feedback");
    let (status, _) = app.post(&path, &json!({ "turn": 0, "rating": -1, "comment": "Mauvaise unité" }), &analyste).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "only on one's own conversation");
    let (status, _) = app.post(&path, &json!({ "turn": 3, "rating": 1 }), &admin).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "no such answer");
    let (status, body) = app.post(&path, &json!({ "turn": 0, "rating": -1, "comment": "Mauvaise unité" }), &admin).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, read) = app.get(&format!("/api/v1/copilot/conversations/{id}"), &admin).await;
    assert_eq!(read["turns"][1]["feedback"]["rating"], -1, "{read}");

    let (status, list) = app.get("/api/v1/ai/feedback?rating=-1&skill=Test%20rust%20comp%C3%A9tence", &admin).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    let item = list["items"].as_array().unwrap().iter().find(|i| i["comment"] == "Mauvaise unité").cloned().unwrap_or_else(|| panic!("the opinion: {list}"));
    assert_eq!(item["question"], "Combien de sprocklets ? #competence");
    assert_eq!(item["skills"], json!(["Test rust compétence"]));
    let (status, _) = app.get("/api/v1/ai/feedback", &analyste).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = app.call(Method::DELETE, &format!("/api/v1/ai/feedback/{}", item["id"].as_str().unwrap()), None, &admin).await;
    assert_eq!(status, StatusCode::OK);

    for path in [format!("/api/v1/ai/skills/{skill_id}"), format!("/api/v1/ai/glossary/{term_id}")] {
        let (status, _) = app.call(Method::DELETE, &path, None, &admin).await;
        assert_eq!(status, StatusCode::OK);
    }
    let c = app.st.db().await.unwrap();
    db::exec(&c, "DELETE FROM audit_log WHERE (action LIKE 'ai\\_skill.%' OR action LIKE 'ai\\_glossary.%') AND target_id::text = ANY($1)", &params![vec![skill_id, term_id]]).await.unwrap();
    drop(c);
    cleanup(&app, &[&admin, &analyste], &created).await;
}

#[tokio::test]
async fn copilot_streams_and_keeps_the_conversation() {
    let Some((app, seen)) = app().await else { return };
    let mut admin = app.login("admin@eodia.local", "").await;
    admin.locale = Some("fr".into());

    let (status, body) = app.post("/api/v1/copilot", &json!({ "message": "Bonjour" }), &Caller::nobody()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
    let (status, body) = app.post("/api/v1/copilot", &json!({ "message": "  " }), &admin).await;
    assert_eq!((status, body["error"]["message"].as_str()), (StatusCode::BAD_REQUEST, Some("Message invalide.")));
    let six: Vec<Value> = (0..6).map(|i| json!({ "name": format!("f{i}"), "data": "" })).collect();
    let (status, body) = app.post("/api/v1/copilot", &json!({ "message": "x", "attachments": six }), &admin).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body["error"]["message"].as_str().unwrap().starts_with("5 pièces jointes"), "{body}");

    let (status, events) = turn(&app, &admin, json!({ "message": "Bonjour" })).await;
    assert_eq!(status, StatusCode::OK);
    let mut created = conversations_of(&events);
    assert_eq!(events.first().unwrap()["type"], "conversation");
    assert_eq!(events.last().unwrap()["type"], "done");
    assert_eq!(text_of(&events), "Bonjour !");
    let id = created[0].clone();

    let asked = seen.lock().unwrap().last().cloned().unwrap();
    assert_eq!(asked["api_key"], "cle-factice");
    assert_eq!(asked["version"], "2023-06-01");
    assert_eq!(asked["body"]["model"], MODEL);
    assert_eq!(asked["body"]["stream"], true);
    let tools: Vec<&str> = asked["body"]["tools"].as_array().unwrap().iter().filter_map(|t| t["name"].as_str()).collect();
    assert!(!tools.contains(&"run_query") && tools.contains(&"propose_dashboard"), "{tools:?}");

    let (status, events) = turn(&app, &admin, json!({ "conversation": id, "message": "Et ensuite ?" })).await;
    assert_eq!((status, events[0]["id"].as_str()), (StatusCode::OK, Some(id.as_str())));
    let history = seen.lock().unwrap().last().unwrap()["body"]["messages"].as_array().unwrap().len();
    assert_eq!(history, 3, "the second turn carries the first exchange");

    let path = format!("/api/v1/copilot/conversations/{id}");
    let (status, read) = app.get(&path, &admin).await;
    assert_eq!((status, read["title"].as_str()), (StatusCode::OK, Some("Bonjour")), "{read}");
    let (status, _) = app.call(Method::PATCH, &path, Some(&json!({ "title": "  Renommée  " })), &admin).await;
    assert_eq!(status, StatusCode::OK);
    let (_, list) = app.get("/api/v1/copilot/conversations?kind=panel", &admin).await;
    assert!(list.as_array().unwrap().iter().any(|c| c["id"] == id.as_str() && c["title"] == "Renommée"), "{list}");
    let analyste = app.login("analyste@eodia.local", "").await;
    let (status, _) = app.get(&path, &analyste).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "a conversation is its author's");
    let (status, _) = app.call(Method::DELETE, &path, None, &admin).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = app.get(&path, &admin).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (_, events) = turn(&app, &admin, json!({ "message": "#panne" })).await;
    created.extend(conversations_of(&events));
    cleanup(&app, &[&admin, &analyste], &created).await;
    let error = events.iter().find(|e| e["type"] == "error").expect("an error event");
    assert!(error["message"].as_str().unwrap().starts_with("500 "), "{error}");
}

#[tokio::test]
async fn a_rate_limited_turn_resumes_where_it_stopped() {
    let Some((app, seen)) = app().await else { return };
    let mut admin = app.login("admin@eodia.local", "").await;
    admin.locale = Some("fr".into());

    let (status, body) = app.post("/api/v1/copilot", &json!({ "resume": true }), &admin).await;
    assert_eq!((status, body["error"]["message"].as_str()), (StatusCode::BAD_REQUEST, Some("Rien à reprendre dans cette conversation.")));

    let (_, events) = turn(&app, &admin, json!({ "message": "#limite" })).await;
    let created = conversations_of(&events);
    let error = events.iter().find(|e| e["type"] == "error").expect("an error event");
    assert_eq!((error["code"].as_str(), error["retry_after"].as_u64()), (Some("rate_limited"), Some(20)), "{error}");

    let id = created[0].clone();
    let (status, events) = turn(&app, &admin, json!({ "conversation": id, "resume": true })).await;
    assert_eq!((status, events[0]["id"].as_str()), (StatusCode::OK, Some(id.as_str())));
    assert_eq!(text_of(&events), "Bonjour !");
    let history = seen.lock().unwrap().last().unwrap()["body"]["messages"].as_array().unwrap().len();
    assert_eq!(history, 1, "the question is sent again, not asked twice");

    let (_, events) = turn(&app, &admin, json!({ "conversation": id, "resume": true })).await;
    cleanup(&app, &[&admin], &created).await;
    let error = events.iter().find(|e| e["type"] == "error").expect("an error event");
    assert_eq!(error["message"], "Rien à reprendre dans cette conversation.", "a finished answer has nothing to resume");
}

#[tokio::test]
async fn the_model_sees_only_what_the_person_may_see() {
    let Some((app, seen)) = app().await else { return };
    let mut created = vec![];
    let mut results = vec![];
    let mut sessions = vec![];
    for email in ["admin@eodia.local", "analyste@eodia.local"] {
        let who = app.login(email, "").await;
        sessions.push(who.clone());
        let (status, events) = turn(&app, &who, json!({ "message": "#emails", "allow_run": true })).await;
        assert_eq!(status, StatusCode::OK);
        created.extend(conversations_of(&events));
        let result = events.iter().find(|e| e["type"] == "tool_result").cloned().unwrap_or(Value::Null);
        let messages = seen.lock().unwrap().last().unwrap()["body"]["messages"].clone();
        let sent = messages.as_array().unwrap().last().unwrap()["content"][0]["content"].as_str().unwrap_or("").to_string();
        results.push((result, sent));
    }
    cleanup(&app, &sessions.iter().collect::<Vec<_>>(), &created).await;
    let (admin_result, admin_sent) = &results[0];
    let (_, analyste_sent) = &results[1];
    if admin_result["ok"] != true {
        eprintln!("base de démo indisponible : contrôle des masques ignoré ({admin_result})");
        return;
    }
    let emails: Vec<&str> = admin_sent.lines().skip(1).filter(|l| l.contains('@')).collect();
    assert!(!emails.is_empty(), "the admin's rows reach the model: {admin_sent}");
    assert!(emails.iter().all(|e| !analyste_sent.contains(e)), "none of them reaches it for the analyst: {analyste_sent}");
}

#[tokio::test]
async fn advice_and_info() {
    let Some((app, seen)) = app().await else { return };
    let (status, info) = app.get("/api/v1/copilot/info", &Caller::nobody()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(info, json!({ "enabled": true, "provider": "anthropic", "model": MODEL }));

    let admin = app.login("admin@eodia.local", "").await;
    let (status, body) = app.post("/api/v1/performance/advice", &json!({ "sql": "" }), &admin).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let (status, body) = app.post("/api/v1/performance/advice", &json!({ "sql": "SELECT 1" }), &admin).await;
    cleanup(&app, &[&admin], &[]).await;
    if status != StatusCode::OK {
        eprintln!("Trino indisponible ({status}) : conseils ignorés");
        return;
    }
    assert_eq!(body["advice"], "Bonjour !");
    assert!(body["plan"].as_str().is_some_and(|p| !p.is_empty()), "{body}");
    let asked = seen.lock().unwrap().last().cloned().unwrap();
    assert!(asked["body"]["messages"].to_string().contains("SELECT 1"), "{asked}");
}

/// Calls made an hour ago or less, recorded under a model of each test's own: the other tests'
/// cleanup leaves them alone.
async fn spend(app: &TestApp, model: &str, email: &str, calls: usize) {
    let c = app.st.db().await.unwrap();
    for _ in 0..calls {
        db::exec(&c, "INSERT INTO ai_call (user_id, provider, model) SELECT id, 'anthropic', $2 FROM app_user WHERE lower(email) = $1", &params![email, model]).await.unwrap();
    }
}

async fn unspend(app: &TestApp, model: &str) {
    let c = app.st.db().await.unwrap();
    db::exec(&c, "DELETE FROM ai_call WHERE model = $1", &params![model]).await.unwrap();
}

#[tokio::test]
async fn without_a_quota_never_refused() {
    let Some((app, _)) = app_with(None).await else { return };
    let admin = app.login("admin@eodia.local", "").await;
    spend(&app, "mock-tests-no-quota", "admin@eodia.local", 100).await;
    let (status, events) = turn(&app, &admin, json!({ "message": "Bonjour" })).await;
    unspend(&app, "mock-tests-no-quota").await;
    let created = conversations_of(&events);
    cleanup(&app, &[&admin], &created).await;
    assert_eq!(status, StatusCode::OK, "{events:?}");
    assert_eq!(text_of(&events), "Bonjour !");
}

#[tokio::test]
async fn with_a_quota_refused_beyond_it() {
    let Some((app, _)) = app_with(Some(2)).await else { return };
    let mut admin = app.login("admin@eodia.local", "").await;
    admin.locale = Some("fr".into());
    spend(&app, "mock-tests-quota", "admin@eodia.local", 2).await;
    let (status, events) = turn(&app, &admin, json!({ "message": "Bonjour" })).await;
    unspend(&app, "mock-tests-quota").await;
    let created = conversations_of(&events);
    cleanup(&app, &[&admin], &created).await;
    assert_eq!(status, StatusCode::OK, "{events:?}");
    assert!(created.is_empty(), "refused before any conversation: {events:?}");
    assert_eq!(events, vec![json!({ "type": "error", "message": "Quota du copilot atteint (2 appels par heure). Réessayez plus tard." })]);
}