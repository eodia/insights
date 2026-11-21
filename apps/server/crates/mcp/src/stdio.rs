//! stdio (`eodia-mcp --stdio`): for a client that starts the server itself (Claude Desktop…),
//! one JSON-RPC message per line on stdin, the answers on stdout; everything else on stderr.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;

use crate::api::{Api, Backend};
use crate::protocol::{self, id_key, Step};
use crate::tools::Ctx;

/// `_requestHandlerAbortControllers`: the cancellation flag of the last request of each id,
/// dropped (whoever it belongs to) as soon as a request of that id is answered.
type Running = Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>;

pub async fn run(backend: Backend, token: &str) {
    let ctx = Ctx { api: Api::new(backend, token), web: crate::web_url() };
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    let writer = tokio::spawn(async move {
        let mut stdout = tokio::io::stdout();
        while let Some(line) = rx.recv().await {
            if stdout.write_all(line.as_bytes()).await.is_err() || stdout.flush().await.is_err() {
                break;
            }
        }
    });
    let send = |tx: &mpsc::UnboundedSender<String>, v: &Value| {
        let _ = tx.send(format!("{}\n", serde_json::to_string(v).unwrap_or_default()));
    };
    let running: Running = Arc::default();
    let mut tasks = Vec::new();
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        // A line that is not a message is dropped, as the SDK's `ReadBuffer` does.
        let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
        let msg = eodia_base::jsnum::js_json(msg);
        if !protocol::is_message(&msg) {
            continue;
        }
        match protocol::step(&msg) {
            Step::Immediate(response) => send(&tx, &response),
            Step::Reply { id, response, .. } => {
                running.lock().unwrap_or_else(|e| e.into_inner()).remove(&id_key(&id));
                send(&tx, &response);
            }
            Step::Call { id, name, arguments } => {
                let key = id_key(&id);
                let fut = match crate::http::try_now(&ctx, id, name, arguments) {
                    Ok((_, response)) => {
                        running.lock().unwrap_or_else(|e| e.into_inner()).remove(&key);
                        send(&tx, &response);
                        continue;
                    }
                    Err(fut) => fut,
                };
                let flag = Arc::new(AtomicBool::new(false));
                running.lock().unwrap_or_else(|e| e.into_inner()).insert(key.clone(), flag.clone());
                let (tx, running) = (tx.clone(), running.clone());
                tasks.push(tokio::spawn(async move {
                    let response = fut.await;
                    running.lock().unwrap_or_else(|e| e.into_inner()).remove(&key);
                    if !flag.load(Ordering::SeqCst) {
                        send(&tx, &response);
                    }
                }));
            }
            Step::Cancel(id) => {
                if let Some(flag) = running.lock().unwrap_or_else(|e| e.into_inner()).get(&id_key(&id)) {
                    flag.store(true, Ordering::SeqCst);
                }
            }
            Step::Ignore => {}
        }
    }
    for t in tasks {
        let _ = t.await;
    }
    drop(tx);
    let _ = writer.await;
}
