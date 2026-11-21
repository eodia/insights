//! Sources de données : connexions, catalogues Trino, synchronisation et introspection, vues, basedb.

pub mod catalogs;
pub mod datasources;
pub mod drivers;
pub mod host_source;
pub mod metadata;
mod routes;
mod semantic;
pub mod sync;
pub mod views;
mod util;

use eodia_base::Shared;
use std::sync::Mutex;
use std::time::Instant;

/// Les routes `/api/…` natives de ce domaine.
pub fn routes() -> axum::Router<Shared> {
    routes::routes()
}

static LAST_HOUSEKEEPING: Mutex<Option<Instant>> = Mutex::new(None);

/// Ce que le worker fait entre deux jobs, au plus une fois par minute (`housekeeping`) : les
/// synchronisations dues, les catalogues perdus par un redémarrage de Trino, et toutes les cinq
/// minutes les vues matérialisées à rafraîchir.
async fn housekeeping(st: Shared) {
    {
        let mut last = LAST_HOUSEKEEPING.lock().unwrap();
        if last.is_some_and(|t| t.elapsed().as_millis() < 60_000) {
            return;
        }
        *last = Some(Instant::now());
    }
    let _ = datasources::schedule_due_syncs(&st).await;
    let _ = datasources::ensure_catalogs(&st).await;
    use chrono::Timelike;
    if chrono::Local::now().minute().is_multiple_of(5) {
        let _ = views::refresh_due_views(&st).await;
    }
}

/// Les jobs de ce domaine et ses tâches périodiques (voir `eodia_base::jobs`).
pub fn jobs() -> eodia_base::jobs::Jobs {
    eodia_base::jobs::Jobs::new()
        .handle("sync", sync::sync_job)
        .handle("refresh_view", views::refresh_view_job)
        .every_tick("sources", housekeeping)
}