//! The MCP protocol as `@modelcontextprotocol/sdk` 1.32 answers it for `apps/mcp/src/server.ts`:
//! the messages a transport accepts, then what `McpServer` (and the `Protocol` beneath it) does
//! with each one — the same results, the same errors, the same order.

use std::sync::OnceLock;

use eodia_contracts::zod::{any, array, boolean, enumeration, literal, number, object, record, string, union, unknown, Schema};
use serde_json::{json, Value};

use crate::tools::{self, Ctx, CHART_URI};

pub const VERSION: &str = "0.1.0";
pub const LATEST: &str = "2025-11-25";
pub const SUPPORTED: [&str; 5] = [LATEST, "2025-06-18", "2025-03-26", "2024-11-05", "2024-10-07"];

pub const INSTRUCTIONS: &str = "eodia insights est un outil de BI : ses données viennent de plusieurs bases, toutes interrogées par Trino sous les droits du propriétaire du jeton. Le jeton agit dans un seul espace (une équipe, une filiale) : vous n'en voyez que les sources (et celles qui lui sont partagées), les métriques, les questions et les tableaux de bord — whoami dit lequel. Pour répondre à une question chiffrée, préférez une métrique existante (list_metrics, query_metric) ou une question enregistrée (list_questions, run_question) ; sinon repérez les tables (search_schema, describe_table) puis écrivez du SQL Trino (run_sql). Pour montrer des chiffres, show_chart les dessine ; pour garder un résultat dans eodia insights, save_question l'enregistre comme question (dossier personnel par défaut).";

/// The chart view (`assets/chart.html`, built from `apps/mcp/view`).
pub const CHART_HTML: &str = include_str!("../assets/chart.html");
const APP_MIME: &str = "text/html;profile=mcp-app";

// ── Schémas (types.js du SDK) ───────────────────────────────────────────────

fn id() -> Schema {
    union(vec![string(), number().int()])
}

/// `AssertObjectSchema`: `z.custom(v => v !== null && typeof v === 'object')`.
fn assert_object() -> Schema {
    any().refine(|v| v.is_object() || v.is_array(), None)
}

fn meta() -> Schema {
    object(vec![
        ("progressToken", id().optional()),
        ("io.modelcontextprotocol/related-task", object(vec![("taskId", string())]).optional()),
    ])
}

fn base_params() -> Schema {
    object(vec![("_meta", meta().optional())])
}

fn task_augmented() -> Schema {
    base_params().extend(vec![("task", object(vec![("ttl", number().optional())]).optional())])
}

struct Schemas {
    request: Schema,
    notification: Schema,
    result: Schema,
    error: Schema,
    initialize: Schema,
    ping: Schema,
    paginated: Schema,
    call: Schema,
    read: Schema,
    task_augmented: Schema,
    cancelled: Schema,
}

fn schemas() -> &'static Schemas {
    static S: OnceLock<Schemas> = OnceLock::new();
    S.get_or_init(|| {
        let jsonrpc = || literal("2.0");
        let request = |params: Schema| object(vec![("method", string()), ("params", params)]);
        let capabilities = object(vec![
            ("experimental", record(string(), assert_object()).optional()),
            ("sampling", object(vec![("context", assert_object().optional()), ("tools", assert_object().optional())]).optional()),
            // An intersection with a record in the SDK: read here as the object it must be.
            (
                "elicitation",
                object(vec![("form", object(vec![("applyDefaults", boolean().optional())]).optional()), ("url", assert_object().optional())])
                    .optional(),
            ),
            ("roots", object(vec![("listChanged", boolean().optional())]).optional()),
            (
                "tasks",
                object(vec![
                    ("list", assert_object().optional()),
                    ("cancel", assert_object().optional()),
                    (
                        "requests",
                        object(vec![
                            ("sampling", object(vec![("createMessage", assert_object().optional())]).optional()),
                            ("elicitation", object(vec![("create", assert_object().optional())]).optional()),
                        ])
                        .optional(),
                    ),
                ])
                .optional(),
            ),
            ("extensions", record(string(), assert_object()).optional()),
        ]);
        let icon = object(vec![
            ("src", string()),
            ("mimeType", string().optional()),
            ("sizes", array(string()).optional()),
            ("theme", enumeration(&["light", "dark"]).optional()),
        ]);
        let implementation = object(vec![
            ("name", string()),
            ("title", string().optional()),
            ("icons", array(icon).optional()),
            ("version", string()),
            ("websiteUrl", string().optional()),
            ("description", string().optional()),
        ]);
        Schemas {
            request: object(vec![("jsonrpc", jsonrpc()), ("id", id()), ("method", string()), ("params", base_params().optional())]).strict(),
            notification: object(vec![("jsonrpc", jsonrpc()), ("method", string()), ("params", base_params().optional())]).strict(),
            result: object(vec![("jsonrpc", jsonrpc()), ("id", id()), ("result", object(vec![("_meta", meta().optional())]))]).strict(),
            error: object(vec![
                ("jsonrpc", jsonrpc()),
                ("id", id().optional()),
                ("error", object(vec![("code", number().int()), ("message", string()), ("data", unknown().optional())])),
            ])
            .strict(),
            initialize: request(base_params().extend(vec![
                ("protocolVersion", string()),
                ("capabilities", capabilities),
                ("clientInfo", implementation),
            ])),
            ping: request(base_params().optional()),
            paginated: request(base_params().extend(vec![("cursor", string().optional())]).optional()),
            call: request(task_augmented().extend(vec![("name", string()), ("arguments", record(string(), unknown()).optional())])),
            read: request(base_params().extend(vec![("uri", string())])),
            task_augmented: task_augmented(),
            cancelled: request(base_params().extend(vec![("requestId", id().optional()), ("reason", string().optional())])),
        }
    })
}

/// `JSONRPCMessageSchema`: what a transport lets through.
pub fn is_message(v: &Value) -> bool {
    let s = schemas();
    [&s.request, &s.notification, &s.result, &s.error].iter().any(|schema| schema.parse(v).is_ok())
}

/// `isJSONRPCRequest`.
pub fn is_request(v: &Value) -> bool {
    schemas().request.parse(v).is_ok()
}

fn is_notification(v: &Value) -> bool {
    schemas().notification.parse(v).is_ok()
}

/// `isInitializeRequest`: the whole initialize shape, whatever the envelope.
pub fn is_initialize(v: &Value) -> bool {
    v.get("method").and_then(Value::as_str) == Some("initialize") && schemas().initialize.parse(v).is_ok()
}

// ── Réponses ────────────────────────────────────────────────────────────────

pub fn result(id: &Value, result: Value) -> Value {
    json!({ "result": result, "jsonrpc": "2.0", "id": id })
}

pub fn error(id: &Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// A handler's schema failed: the `ZodError` thrown, its message the issues as JSON.
fn invalid(id: &Value, issues: Vec<Value>) -> Value {
    error(id, -32603, &serde_json::to_string_pretty(&issues).unwrap_or_default())
}

/// What one message asks of the server.
pub enum Step {
    /// Nothing to answer (a response, an unknown or invalid notification).
    Ignore,
    /// `notifications/cancelled` for this request id.
    Cancel(Value),
    /// No handler: `Protocol` answers at once, before any handler's answer.
    Immediate(Value),
    /// A handler's answer, ready after `level` rounds of microtasks (see `http::answer`).
    Reply { id: Value, response: Value, level: u8 },
    /// `tools/call`: an answer to wait for.
    Call { id: Value, name: String, arguments: Option<Value> },
}

/// `Protocol._onrequest` / `_onnotification` for one message already accepted by the transport.
pub fn step(msg: &Value) -> Step {
    if is_request(msg) {
        return request(msg);
    }
    if is_notification(msg) && msg["method"] == "notifications/cancelled" && schemas().cancelled.parse(msg).is_ok() {
        let requested = &msg["params"]["requestId"];
        if crate::js::truthy(Some(requested)) {
            return Step::Cancel(requested.clone());
        }
    }
    Step::Ignore
}

fn request(msg: &Value) -> Step {
    let id = msg["id"].clone();
    let method = msg["method"].as_str().unwrap_or_default();
    let s = schemas();
    let schema = match method {
        "initialize" => &s.initialize,
        "ping" => &s.ping,
        "tools/list" | "resources/list" | "resources/templates/list" => &s.paginated,
        "tools/call" => &s.call,
        "resources/read" => &s.read,
        _ => return Step::Immediate(error(&id, -32601, "Method not found")),
    };
    let reply_at = |level: u8, response: Value| Step::Reply { id: id.clone(), response, level };
    let reply = |response: Value| reply_at(2, response);
    // A request asking for a task: this server does not create any.
    if let Some(params) = msg.get("params") {
        if s.task_augmented.parse(params).is_ok() && crate::js::truthy(params.get("task")) {
            return reply_at(1, error(&id, -32603, &format!("Server does not support task creation (required for {method})")));
        }
    }
    if let Err(issues) = schema.parse(msg) {
        return reply_at(1, invalid(&id, issues));
    }
    let params = msg.get("params");
    match method {
        "initialize" => {
            let asked = params.and_then(|p| p["protocolVersion"].as_str()).unwrap_or_default();
            let version = if SUPPORTED.contains(&asked) { asked } else { LATEST };
            reply(result(
                &id,
                json!({
                    "protocolVersion": version,
                    "capabilities": { "resources": { "listChanged": true }, "tools": { "listChanged": true } },
                    "serverInfo": { "name": "eodia-insights", "version": VERSION },
                    "instructions": INSTRUCTIONS,
                }),
            ))
        }
        "ping" => reply(result(&id, json!({}))),
        "tools/list" => reply(result(&id, json!({ "tools": tools::listed() }))),
        "resources/list" => reply(result(
            &id,
            json!({ "resources": [{
                "uri": CHART_URI,
                "name": "Graphique eodia insights",
                "mimeType": APP_MIME,
                "description": "Affiche le résultat de show_chart sous forme de graphique.",
            }] }),
        )),
        "resources/templates/list" => reply(result(&id, json!({ "resourceTemplates": [] }))),
        "resources/read" => {
            let uri = params.and_then(|p| p["uri"].as_str()).unwrap_or_default();
            match url::Url::parse(uri) {
                Err(_) => reply(error(&id, -32603, "Invalid URL")),
                Ok(u) if u.as_str() == CHART_URI => reply_at(3, result(
                    &id,
                    json!({ "contents": [{
                        "uri": CHART_URI,
                        "mimeType": APP_MIME,
                        "text": CHART_HTML,
                        "_meta": { "ui": { "prefersBorder": true } },
                    }] }),
                )),
                Ok(u) => reply(error(&id, -32602, &format!("MCP error -32602: Resource {} not found", u.as_str()))),
            }
        }
        _ => {
            let p = params.cloned().unwrap_or(Value::Null);
            Step::Call { id, name: p["name"].as_str().unwrap_or_default().to_string(), arguments: p.get("arguments").cloned() }
        }
    }
}

/// The answer to a `tools/call`.
pub async fn call(ctx: &Ctx, id: &Value, name: &str, arguments: Option<&Value>) -> Value {
    result(id, tools::call(ctx, name, arguments).await)
}

/// A request id as a key: `1` and `"1"` are two ids, as in a JavaScript `Map`.
pub fn id_key(id: &Value) -> String {
    id.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(msg: Value) -> Value {
        match step(&msg) {
            Step::Reply { response, .. } | Step::Immediate(response) => response,
            _ => panic!("pas de réponse"),
        }
    }

    #[test]
    fn transport_accepts_what_the_sdk_accepts() {
        assert!(is_message(&json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" })));
        assert!(is_message(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })));
        assert!(is_message(&json!({ "jsonrpc": "2.0", "id": 1, "result": {} })));
        assert!(is_message(&json!({ "jsonrpc": "2.0", "error": { "code": 1, "message": "x" } })));
        assert!(!is_message(&json!({ "jsonrpc": "2.0", "id": null, "method": "ping" })));
        assert!(!is_message(&json!({ "jsonrpc": "2.0", "id": 1.5, "method": "ping" })));
        assert!(!is_message(&json!({ "jsonrpc": "2.0", "id": 1, "method": "ping", "x": 1 })));
        assert!(!is_message(&json!({ "foo": 1 })));
        assert!(!is_message(&json!([])));
        let init = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "x", "capabilities": {}, "clientInfo": { "name": "a", "version": "1" } } });
        assert!(is_initialize(&init));
        assert!(!is_initialize(&json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} })));
    }

    #[test]
    fn handlers_answer_as_node() {
        let r = reply(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "1999-01-01", "capabilities": {}, "clientInfo": { "name": "x", "version": "1" } } }));
        assert_eq!(r["result"]["protocolVersion"], LATEST);
        assert_eq!(serde_json::to_string(&r).unwrap()[..30], *r#"{"result":{"protocolVersion":""#);
        assert_eq!(reply(json!({ "jsonrpc": "2.0", "id": 1, "method": "foo/bar" })), json!({ "jsonrpc": "2.0", "id": 1, "error": { "code": -32601, "message": "Method not found" } }));
        let r = reply(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call" }));
        assert_eq!(
            r["error"]["message"],
            "[\n  {\n    \"expected\": \"object\",\n    \"code\": \"invalid_type\",\n    \"path\": [\n      \"params\"\n    ],\n    \"message\": \"Invalid input: expected object, received undefined\"\n  }\n]"
        );
        let r = reply(json!({ "jsonrpc": "2.0", "id": 1, "method": "resources/read", "params": { "uri": "ui://x" } }));
        assert_eq!(r["error"]["message"], "MCP error -32602: Resource ui://x not found");
        let r = reply(json!({ "jsonrpc": "2.0", "id": 1, "method": "resources/read", "params": { "uri": "not a uri" } }));
        assert_eq!(r["error"], json!({ "code": -32603, "message": "Invalid URL" }));
        let r = reply(json!({ "jsonrpc": "2.0", "id": 1, "method": "resources/read", "params": { "uri": CHART_URI } }));
        assert_eq!(r["result"]["contents"][0]["text"], CHART_HTML);
        let r = reply(json!({ "jsonrpc": "2.0", "id": 1, "method": "ping", "params": { "task": {} } }));
        assert_eq!(r["error"]["message"], "Server does not support task creation (required for ping)");
        assert!(matches!(step(&json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": 0 } })), Step::Ignore));
        assert!(matches!(step(&json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": 3 } })), Step::Cancel(_)));
    }
}
