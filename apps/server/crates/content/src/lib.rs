//! Contenu : questions, tableaux de bord, dossiers, favoris, recherche, commentaires,
//! annotations, partages, thèmes, versions, vues, notifications, accueil et snippets
//! (`packages/core/src/content/*`, routes de `content.ts` hors exécution).
//!
//! Les droits sur le contenu se lisent dans [`access::ContentIndex`] (dossiers, partages,
//! propriétaire), au-dessus de `eodia_base::decide` : les autres domaines passent par
//! [`get_question`], [`get_dashboard`] ou [`assert_item_access`] plutôt que de lire les tables.

pub mod access;
pub mod comments;
mod common;
pub mod folders;
pub mod grid;
pub mod here;
pub mod home;
pub mod items;
pub mod map_layers;
pub mod notifications;
mod routes;
pub mod themes;
pub mod versions;
pub mod views;

pub use access::{content_index, Access, ContentIndex};
pub use folders::{assert_item_access, folder_permissions, items_where, record_view, set_folder_permission};
pub use items::{access_of, check_cards, get_dashboard, get_question, list_by_type, metric_definition, update_dashboard};
pub use themes::resolve_theme;

use eodia_base::Shared;

/// Les routes `/api/…` natives de ce domaine.
pub fn routes() -> axum::Router<Shared> {
    routes::router()
}

/// Les jobs de ce domaine et ses tâches périodiques (voir `eodia_base::jobs`).
pub fn jobs() -> eodia_base::jobs::Jobs {
    eodia_base::jobs::Jobs::new()
}
