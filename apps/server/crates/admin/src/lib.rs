//! Authentification complète, administration (personnes, groupes, droits), espaces de travail,
//! intégrations signées.
//!
//! - [`auth`] : connexion, déconnexion, `GET /api/v1/me` ;
//! - [`account`] : premier compte, invitations, profil, jetons d'API ;
//! - [`oidc`] : connexion par un fournisseur OpenID Connect, ou depuis l'application hôte ;
//! - [`people`] : personnes, annuaire, invitations (administration) ;
//! - [`perms`] : groupes et permissions (données, requêtes, colonnes, lignes, dossiers, droits) ;
//! - [`settings`] : audit, état de l'instance, cache, secrets d'intégration signée ;
//! - [`spaces`] : espaces de travail et leurs membres ;
//! - [`demo`] : le job `demo_content` (contenu de démonstration, mis en file par le seed) ;
//! - [`start`] : le démarrage (catalogues Trino recréés, seed de l'instance de démonstration).

pub mod account;
pub mod auth;
pub mod demo;
pub mod oidc;
pub mod people;
pub mod perms;
pub mod settings;
pub mod spaces;
pub mod start;
mod util;

use axum::routing::{delete, get, post};
use eodia_base::Shared;

/// Les routes `/api/…` natives de ce domaine.
pub fn routes() -> axum::Router<Shared> {
    axum::Router::new()
        .route("/api/auth/state", get(account::state))
        .route("/api/auth/setup", post(account::setup))
        .route("/api/auth/login", post(auth::login))
        .route("/api/auth/logout", post(auth::logout))
        .route("/api/auth/oidc/start", get(oidc::start))
        .route("/api/auth/oidc/callback", get(oidc::callback))
        .route("/api/auth/host", get(oidc::host))
        .route("/api/auth/invitation/{token}", get(account::invitation).post(account::accept))
        .route("/api/auth/password-reset", post(account::forgot_password))
        .route("/api/auth/password-reset/{token}", get(account::password_reset).post(account::use_password_reset))
        .route("/api/v1/me", get(auth::me).patch(account::patch_me))
        .route("/api/v1/me/tokens", get(account::tokens).post(account::token_create))
        .route("/api/v1/me/tokens/{id}", delete(account::token_revoke))
        .merge(people::routes())
        .merge(perms::routes())
        .merge(settings::routes())
        .merge(spaces::routes())
}

/// Les jobs de ce domaine et ses tâches périodiques (voir `eodia_base::jobs`).
pub fn jobs() -> eodia_base::jobs::Jobs {
    eodia_base::jobs::Jobs::new().handle("demo_content", |st, payload, _progress, _stop| async move {
        demo::demo_content(&st, &payload).await.map_err(|e| e.message)
    })
}