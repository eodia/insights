//! La file de jobs du catalogue, comme `packages/core/src/jobs.ts` : table `job`, prise par
//! `FOR UPDATE SKIP LOCKED`, battement de cœur, arrêt depuis n'importe quel processus, barrière
//! des jobs `demo_content`. Chaque crate de domaine déclare ses jobs et ses tâches périodiques
//! (le `housekeeping` de `core/src/index.ts`) dans un [`Jobs`] ; le serveur les réunit.
//!
//! ```ignore
//! pub fn jobs() -> Jobs {
//!     Jobs::new()
//!         .handle("sync", |st, payload, progress, stop| async move { sync(&st, payload, &progress, stop).await })
//!         .every_tick("syncs dues", |st| async move { schedule_due_syncs(&st).await })
//! }
//! ```
//!
//! Le worker ne prend que les sortes de jobs qu'il sait traiter : pendant la migration, celui de
//! Node et celui-ci vident la même file sans se gêner (chaque job est pris une fois).

use crate::db;
use crate::error::AppError;
use crate::params;
use crate::state::Shared;
use chrono::{DateTime, Utc};
use futures_util::future::BoxFuture;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

/// What a job ends with: its result (stored as JSON) or the message of its failure.
pub type JobResult = Result<Value, String>;
type Handler = Arc<dyn Fn(Shared, Value, Progress, CancellationToken) -> BoxFuture<'static, JobResult> + Send + Sync>;
type Tick = Arc<dyn Fn(Shared) -> BoxFuture<'static, ()> + Send + Sync>;

/// The message a stopped job ends with (`JobStopped`).
pub const STOPPED: &str = "Tâche arrêtée.";
/// How often a running job looks whether it was stopped (and beats its heart).
const STOP_POLL: Duration = Duration::from_secs(2);
/// How often a worker looks for jobs left behind by a dead process.
const REQUEUE_EVERY: Duration = Duration::from_secs(60);
/// Jobs that wait for every job queued before them to end (the demo content needs both syncs).
const BARRIER_KINDS: &[&str] = &["demo_content"];

/// The jobs a domain runs and what it checks between them.
#[derive(Clone, Default)]
pub struct Jobs {
    handlers: HashMap<String, Handler>,
    ticks: Vec<(String, Tick)>,
}

impl Jobs {
    pub fn new() -> Self {
        Self::default()
    }

    /// The handler of the jobs of `kind` (`JOB_HANDLERS[kind]`).
    pub fn handle<F, Fut>(mut self, kind: &str, f: F) -> Self
    where
        F: Fn(Shared, Value, Progress, CancellationToken) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = JobResult> + Send + 'static,
    {
        let f = Arc::new(f);
        self.handlers.insert(kind.to_string(), Arc::new(move |st, payload, progress, stop| Box::pin(f(st, payload, progress, stop))));
        self
    }

    /// Housekeeping run on every tick of the worker (each one keeps its own pace: a minute, five…).
    pub fn every_tick<F, Fut>(mut self, name: &str, f: F) -> Self
    where
        F: Fn(Shared) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let f = Arc::new(f);
        self.ticks.push((name.to_string(), Arc::new(move |st| Box::pin(f(st)))));
        self
    }

    /// Two domains' jobs together; a kind handled twice is a mistake caught at start.
    pub fn merge(mut self, other: Jobs) -> Self {
        for (kind, h) in other.handlers {
            assert!(!self.handlers.contains_key(&kind), "job « {kind} » déclaré par deux crates");
            self.handlers.insert(kind, h);
        }
        self.ticks.extend(other.ticks);
        self
    }

    pub fn kinds(&self) -> Vec<String> {
        let mut k: Vec<String> = self.handlers.keys().cloned().collect();
        k.sort();
        k
    }

    pub fn is_empty(&self) -> bool {
        self.handlers.is_empty() && self.ticks.is_empty()
    }
}

/// `enqueue`'s options.
#[derive(Debug, Clone, Default)]
pub struct Enqueue {
    pub dedupe: Option<String>,
    pub created_by: Option<String>,
    pub run_after: Option<DateTime<Utc>>,
}

/// A job queued (or the one already queued or running under the same `dedupe` key): its id.
pub async fn enqueue(st: &Shared, kind: &str, payload: &Value, opts: Enqueue) -> Result<String, AppError> {
    let c = st.db().await?;
    if let Some(key) = &opts.dedupe {
        if let Some(row) = db::one(&c, "SELECT id::text FROM job WHERE dedupe_key = $1 AND status IN ('queued', 'running')", &params![key]).await? {
            return Ok(row["id"].as_str().unwrap_or_default().to_string());
        }
    }
    let run_after = opts.run_after.unwrap_or_else(Utc::now).to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let row = db::one(
        &c,
        "INSERT INTO job (kind, payload, dedupe_key, created_by, run_after) VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (dedupe_key) WHERE status IN ('queued', 'running') DO UPDATE SET dedupe_key = EXCLUDED.dedupe_key
         RETURNING id::text",
        &params![kind, payload, opts.dedupe, opts.created_by, run_after],
    )
    .await?;
    Ok(row.and_then(|r| r["id"].as_str().map(String::from)).unwrap_or_default())
}

/// Stops a job still queued or running: it ends as failed, with `reason` (`stopJob`).
pub async fn stop_job(st: &Shared, id: &str, reason: &str) -> Result<bool, AppError> {
    let c = st.db().await?;
    let n = db::exec(&c, "UPDATE job SET status = 'failed', finished_at = now(), error = $2 WHERE id = $1 AND status IN ('queued', 'running')", &params![id, reason]).await?;
    Ok(n > 0)
}

/// A job as `GET /api/v1/jobs/:id` shows it (`JobState`).
pub async fn job_state(st: &Shared, id: &str) -> Result<Option<Value>, AppError> {
    let c = st.db().await?;
    let row = db::one(&c, "SELECT id::text, kind, status, progress, error, result, created_at, finished_at FROM job WHERE id = $1", &params![id]).await?;
    Ok(row.map(Value::Object))
}

/// What a running job reports; fails with [`STOPPED`] once the job was stopped.
#[derive(Clone)]
pub struct Progress {
    st: Shared,
    id: String,
    stop: CancellationToken,
}

impl Progress {
    pub async fn step(&self, step: &str, done: u64, total: u64) -> Result<(), String> {
        if self.stop.is_cancelled() {
            return Err(STOPPED.to_string());
        }
        let c = self.st.db().await.map_err(|e| e.message)?;
        db::exec(&c, "UPDATE job SET progress = $2, heartbeat_at = now() WHERE id = $1", &params![self.id, json!({ "step": step, "done": done, "total": total })])
            .await
            .map_err(|e| e.message)?;
        Ok(())
    }
}

/// The worker running: [`Worker::stop`] lets the jobs underway go back to the queue later.
pub struct Worker {
    stop: CancellationToken,
}

impl Worker {
    pub fn stop(&self) {
        self.stop.cancel();
    }
}

struct Inner {
    st: Shared,
    jobs: Jobs,
    kinds: Vec<String>,
    running: AtomicUsize,
    ticking: AtomicBool,
    wake: Notify,
    stop: CancellationToken,
    last_requeue: std::sync::Mutex<Option<Instant>>,
}

/// Starts the worker (`new Worker(core, JOB_HANDLERS, housekeeping).start()`): a tick every
/// 1.5 s, and as soon as a job ends.
pub fn start(st: Shared, jobs: Jobs) -> Worker {
    let stop = CancellationToken::new();
    let inner = Arc::new(Inner {
        kinds: jobs.kinds(),
        st,
        jobs,
        running: AtomicUsize::new(0),
        ticking: AtomicBool::new(false),
        wake: Notify::new(),
        stop: stop.clone(),
        last_requeue: std::sync::Mutex::new(None),
    });
    tokio::spawn(async move {
        loop {
            tick(&inner).await;
            tokio::select! {
                _ = inner.stop.cancelled() => break,
                _ = tokio::time::sleep(Duration::from_millis(1500)) => {}
                _ = inner.wake.notified() => {}
            }
        }
    });
    Worker { stop }
}

async fn tick(inner: &Arc<Inner>) {
    if inner.ticking.swap(true, Ordering::SeqCst) {
        return;
    }
    let _ = take_jobs(inner).await;
    inner.ticking.store(false, Ordering::SeqCst);
}

async fn take_jobs(inner: &Arc<Inner>) -> Result<(), AppError> {
    let due = {
        let mut last = inner.last_requeue.lock().unwrap();
        let due = last.is_none_or(|t| t.elapsed() >= REQUEUE_EVERY);
        if due {
            *last = Some(Instant::now());
        }
        due
    };
    if due {
        if let Ok(c) = inner.st.db().await {
            let _ = db::exec(&c, "UPDATE job SET status = 'queued', started_at = NULL WHERE status = 'running' AND heartbeat_at < now() - interval '2 minutes'", &[]).await;
        }
    }
    for (_, tick) in &inner.jobs.ticks {
        tick(inner.st.clone()).await;
    }
    if inner.kinds.is_empty() {
        return Ok(());
    }
    let concurrency = inner.st.cfg.worker_concurrency.max(1);
    while !inner.stop.is_cancelled() && inner.running.load(Ordering::SeqCst) < concurrency {
        let c = inner.st.db().await?;
        let Some(job) = claim(&c, &inner.kinds).await? else { break };
        inner.running.fetch_add(1, Ordering::SeqCst);
        let me = inner.clone();
        tokio::spawn(async move {
            run(&me, job).await;
            me.running.fetch_sub(1, Ordering::SeqCst);
            // A free slot takes the next job without waiting for the timer.
            me.wake.notify_one();
        });
    }
    Ok(())
}

/// The next due job of these kinds, taken (`running`) by this process.
async fn claim(c: &deadpool_postgres::Object, kinds: &[String]) -> Result<Option<db::Row>, AppError> {
    db::one(
        c,
        "UPDATE job SET status = 'running', started_at = now(), heartbeat_at = now()
         WHERE id = (
           SELECT j.id FROM job j
           WHERE j.status = 'queued' AND j.run_after <= now() AND j.kind = ANY($2::text[])
             AND (j.kind <> ALL($1::text[]) OR NOT EXISTS (
               SELECT 1 FROM job e WHERE e.id < j.id
                 AND (e.status = 'running' OR (e.status = 'queued' AND e.run_after <= now()))))
           ORDER BY j.id FOR UPDATE SKIP LOCKED LIMIT 1)
         RETURNING id::text, kind, payload",
        &params![BARRIER_KINDS, kinds],
    )
    .await
}

async fn run(inner: &Inner, job: db::Row) {
    let id = job["id"].as_str().unwrap_or_default().to_string();
    let kind = job["kind"].as_str().unwrap_or_default().to_string();
    let payload = job.get("payload").cloned().unwrap_or(json!({}));
    let st = inner.st.clone();
    let stop = CancellationToken::new();
    // The watch beats the heart, and tells the job when it was stopped from elsewhere.
    let watch = {
        let (st, id, stop) = (st.clone(), id.clone(), stop.clone());
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(STOP_POLL).await;
                let Ok(c) = st.db().await else { continue };
                if let Ok(None) = db::one(&c, "UPDATE job SET heartbeat_at = now() WHERE id = $1 AND status = 'running' RETURNING 1 AS ok", &params![id]).await {
                    stop.cancel();
                    break;
                }
            }
        })
    };
    let outcome = match inner.jobs.handlers.get(&kind) {
        None => Err(format!("Job inconnu : {kind}")),
        Some(handler) => {
            let progress = Progress { st: st.clone(), id: id.clone(), stop: stop.clone() };
            let work = handler(st.clone(), payload, progress, stop.clone());
            tokio::select! {
                r = work => r,
                _ = stop.cancelled() => Err(STOPPED.to_string()),
            }
        }
    };
    watch.abort();
    stop.cancel();
    if let Ok(c) = st.db().await {
        let _ = match outcome {
            Ok(result) => {
                let text = serde_json::to_string(&result).unwrap_or_else(|_| "null".into());
                db::exec(&c, "UPDATE job SET status = 'done', finished_at = now(), result = $2 WHERE id = $1 AND status = 'running'", &params![id, text]).await
            }
            Err(message) => db::exec(&c, "UPDATE job SET status = 'failed', finished_at = now(), error = $2 WHERE id = $1 AND status = 'running'", &params![id, message]).await,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[should_panic(expected = "deux crates")]
    fn a_kind_belongs_to_one_crate() {
        let a = Jobs::new().handle("sync", |_, _, _, _| async { Ok(Value::Null) });
        let b = Jobs::new().handle("sync", |_, _, _, _| async { Ok(Value::Null) });
        let _ = a.merge(b);
    }

    #[tokio::test]
    async fn runs_jobs_of_its_kinds() {
        let Some(app) = crate::testing::test_app(axum::Router::new()).await else { return };
        let st = app.st.clone();
        let kind = format!("test_{}", std::process::id());
        let jobs = Jobs::new().handle(&kind, |_, payload, progress, _| async move {
            progress.step("calcul", 1, 1).await?;
            Ok(json!({ "twice": payload["n"].as_i64().unwrap_or(0) * 2 }))
        });
        // Due in an hour: Node's worker (which takes every kind) leaves it alone meanwhile.
        let later = Enqueue { dedupe: Some(kind.clone()), run_after: Some(Utc::now() + chrono::Duration::hours(1)), ..Default::default() };
        let id = enqueue(&st, &kind, &json!({ "n": 21 }), later.clone()).await.unwrap();
        assert_eq!(id, enqueue(&st, &kind, &json!({}), later).await.unwrap(), "même clé, même job");
        let inner = Inner {
            kinds: jobs.kinds(),
            st: st.clone(),
            jobs,
            running: AtomicUsize::new(0),
            ticking: AtomicBool::new(false),
            wake: Notify::new(),
            stop: CancellationToken::new(),
            last_requeue: std::sync::Mutex::new(None),
        };
        // The claim's SQL is valid (nothing due of this kind yet), then the job runs.
        let c = st.db().await.unwrap();
        assert!(claim(&c, &inner.kinds).await.unwrap().is_none());
        let job = db::one(&c, "UPDATE job SET status = 'running', heartbeat_at = now() WHERE id = $1 RETURNING id::text, kind, payload", &params![id]).await.unwrap().unwrap();
        run(&inner, job).await;
        let state = job_state(&st, &id).await.unwrap().unwrap();
        db::exec(&c, "DELETE FROM job WHERE kind = $1", &params![kind]).await.unwrap();
        assert_eq!(state["status"], "done", "{state}");
        assert_eq!(state["result"], json!({ "twice": 42 }));
        assert_eq!(state["progress"], json!({ "step": "calcul", "done": 1, "total": 1 }));
    }
}