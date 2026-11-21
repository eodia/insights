//! `eodia-server` : le serveur eodia insights. Il assemble les routes des crates de domaine,
//! sert le point de décision OPA que Trino interroge, migre le catalogue au démarrage, recrée les
//! catalogues Trino (et l'instance de démonstration avec `DEMO=1`), fait tourner la file de jobs ;
//! `eodia-server worker` ne fait que la file ; `eodia-server catalog` dit l'état des migrations.

use axum::serve::ListenerExt;
use axum::Router;
use eodia_base::jobs::{self, Jobs};
use eodia_base::{app, config, migrate, AppState, Shared};
use std::sync::{Arc, Mutex};

/// Every domain's native routes. Two crates declaring the same route make this panic at start.
fn routes() -> Router<Shared> {
    Router::new()
        .merge(eodia_admin::routes())
        .merge(eodia_query::routes())
        .merge(eodia_content::routes())
        .merge(eodia_sources::routes())
        .merge(eodia_delivery::routes())
        .merge(eodia_ai::routes())
}

/// Every domain's jobs and housekeeping. A kind declared twice panics at start.
fn jobs() -> Jobs {
    Jobs::new()
        .merge(eodia_admin::jobs())
        .merge(eodia_query::jobs())
        .merge(eodia_content::jobs())
        .merge(eodia_sources::jobs())
        .merge(eodia_delivery::jobs())
        .merge(eodia_ai::jobs())
}

fn fail(message: String) -> ! {
    eprintln!("{message}");
    std::process::exit(1)
}

#[tokio::main]
async fn main() {
    let cfg = config::load();
    let st = AppState::new(cfg).unwrap_or_else(|e| fail(e));
    if std::env::args().nth(1).as_deref() == Some("catalog") {
        return catalog_status(&st).await;
    }

    // The catalog up to date before anything reads it.
    match migrate::migrate(&st.pool, st.cfg.migrations_dir.as_deref(), &st.cfg.database_schema).await {
        Ok(applied) if applied.is_empty() => {}
        Ok(applied) => println!("Catalogue migré : {}", applied.join(", ")),
        Err(e) => fail(format!("Migration du catalogue impossible : {e}")),
    }
    if std::env::args().nth(1).as_deref() == Some("worker") {
        return worker_only(st).await;
    }

    let api = app::build(st.clone(), routes());
    // The MCP server (`/mcp`) calls the API in memory, under the caller's token.
    let router = api.clone().merge(eodia_mcp::router(eodia_mcp::Backend::InMemory(api)));
    // Listening first: Trino asks the OPA endpoint before it runs anything, our own queries too.
    let listener = tokio::net::TcpListener::bind((st.cfg.host.as_str(), st.cfg.port))
        .await
        .unwrap_or_else(|e| fail(format!("Impossible d'écouter sur {}:{} : {e}", st.cfg.host, st.cfg.port)))
        .tap_io(|tcp| {
            let _ = tcp.set_nodelay(true);
        });
    println!("eodia-server écoute sur http://{}:{}", st.cfg.host, st.cfg.port);
    if st.cfg.ai.provider != config::AiProvider::None && !st.cfg.ai.ssl_verify {
        eprintln!(
            "[eodia] IA : le certificat du fournisseur {} n'est pas vérifié (AI_PROVIDER_SSL_VERIFY=false).",
            st.cfg.ai.provider.as_str()
        );
    }
    app::warm(&st);
    // Node's `start()`, once the OPA endpoint answers: catalogs, demo, then the worker.
    let worker = Arc::new(Mutex::new(None));
    let boot = tokio::spawn(boot(st.clone(), st.cfg.in_process_worker, "[eodia]", worker.clone()));
    axum::serve(listener, router)
        .with_graceful_shutdown(async {
            shutdown_signal().await;
        })
        .await
        .unwrap_or_else(|e| fail(format!("Serveur arrêté : {e}")));
    boot.abort();
    let taken = worker.lock().unwrap().take();
    if let Some(w) = taken {
        w.stop();
    }
}

/// `start(core, { worker })`: catalogs and demo, then the queue (the kinds every domain handles).
async fn boot(st: Shared, runs_worker: bool, prefix: &'static str, slot: Arc<Mutex<Option<jobs::Worker>>>) {
    let log = move |m: &str| println!("{prefix} {m}");
    eodia_admin::start::start(&st, runs_worker, &log).await;
    if runs_worker {
        let jobs = jobs();
        println!("Worker : {}", jobs.kinds().join(", "));
        *slot.lock().unwrap() = Some(jobs::start(st, jobs));
    }
}

/// `eodia-server worker`: the queue alone (`apps/worker`), for an API run with `INPROCESS_WORKER=0`.
async fn worker_only(st: Shared) {
    let slot = Arc::new(Mutex::new(None));
    boot(st.clone(), true, "[eodia-worker]", slot.clone()).await;
    println!("[eodia-worker] prêt (Trino {})", st.cfg.trino_url);
    let signal = shutdown_signal().await;
    println!("[eodia-worker] {signal} reçu : arrêt");
    let taken = slot.lock().unwrap().take();
    if let Some(w) = taken {
        w.stop();
    }
}

/// `eodia-server catalog [status]`: each migration, sealed or not, applied or not (`pnpm catalog:status`).
async fn catalog_status(st: &Shared) {
    let dir = st.cfg.migrations_dir.as_deref();
    let all = migrate::migrations_of(dir).unwrap_or_else(|e| fail(e));
    let sealed = migrate::sealed_of(dir).unwrap_or_else(|e| fail(e));
    let applied = migrate::applied(&st.pool, &st.cfg.database_schema).await;
    if let Err(e) = &applied {
        println!("(catalogue injoignable : {e})\n");
    }
    for m in &all {
        let file = format!("{:04}_{}.sql", m.id, m.name);
        let seal = match sealed.iter().find(|s| s.1 == file) {
            None => "à sceller".to_string(),
            Some(s) if s.2 == m.checksum => format!("scellée ({})", s.0),
            Some(_) => "MODIFIÉE".to_string(),
        };
        let state = match &applied {
            Err(_) => String::new(),
            Ok(rows) => match rows.iter().find(|r| r.0 == m.id) {
                None => "non appliquée".to_string(),
                Some(r) if r.2 == m.checksum => format!("appliquée le {} UTC", r.3),
                Some(_) => "APPLIQUÉE AVEC UNE AUTRE SOMME".to_string(),
            },
        };
        println!("{file:<40} {seal:<20} {state}");
    }
    if let Ok(rows) = &applied {
        for r in rows.iter().filter(|r| !all.iter().any(|m| m.id == r.0)) {
            println!("{:<40} {:<20} appliquée", format!("{:04}_{}.sql", r.0, r.1), "absente du dépôt");
        }
    }
    let problems = migrate::verify_sealed(&all, &sealed);
    for p in &problems {
        eprintln!("✗ {p}");
    }
    if !problems.is_empty() {
        std::process::exit(1);
    }
}

/// SIGINT or SIGTERM (`docker stop`, systemd), like Node's `process.on(…)`: the name of the signal.
async fn shutdown_signal() -> &'static str {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        if let Ok(mut term) = signal(SignalKind::terminate()) {
            return tokio::select! {
                _ = tokio::signal::ctrl_c() => "SIGINT",
                _ = term.recv() => "SIGTERM",
            };
        }
    }
    let _ = tokio::signal::ctrl_c().await;
    "SIGINT"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn domains_merge_without_conflict() {
        let st = AppState::new(config::load_from(|_| None, None)).unwrap();
        let api = app::build(st, routes());
        let _ = api.clone().merge(eodia_mcp::router(eodia_mcp::Backend::InMemory(api)));
        let _ = jobs();
    }
}