//! Le socle du serveur eodia insights, partagé par tous les crates de domaine :
//!
//! - configuration ([`config`], mêmes variables que `packages/core/src/config.ts`) ;
//! - état partagé ([`state`] : catalogue, clients HTTP, instantané des droits, exécutions,
//!   emplacements par crate) ;
//! - erreurs ([`error`], rendu de `onError`), langue ([`i18n`], [`layers`]) ;
//! - identité ([`actor`] : session, CSRF, jetons d'intégration, de rendu, basedb) ;
//! - entrées validées comme zod ([`extract`]) ;
//! - Trino ([`trino`]) et ses décisions d'accès ([`decide`], [`opa`], [`snapshot`]) ;
//! - catalogue ([`db`], [`migrate`], [`audit`], [`users`], [`workspaces`]), chiffrement ([`crypto`]) ;
//! - taille des corps de requête ([`limits`]) ;
//! - assemblage ([`app`]) et harnais de test ([`testing`]).

pub mod actor;
pub mod app;
pub mod audit;
pub mod cache;
pub mod basedb;
pub mod config;
pub mod crypto;
pub mod db;
pub mod decide;
pub mod demo_guard;
pub mod error;
pub mod extract;
pub mod host;
pub mod http;
pub mod i18n;
pub mod jobs;
pub mod jsnum;
pub mod layers;
pub mod mailer;
pub mod migrate;
pub mod opa;
pub mod limits;
pub mod render;
pub mod rows;
pub mod snapshot;
pub mod state;
pub mod testing;
pub mod trino;
pub mod users;
pub mod workspaces;

pub use actor::{Actor, MaybeActor, Via};
pub use error::{AppError, ErrorInfo};
pub use extract::{Input, Valid, ValidJson, ValidQuery};
pub use state::{AppState, Shared};

/// A handler's answer.
pub type ApiResult<T = axum::response::Response> = Result<T, AppError>;
