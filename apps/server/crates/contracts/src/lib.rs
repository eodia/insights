//! Port de `packages/contracts/src` (qui reste en TypeScript pour le web) :
//! - [`constants`] : les listes et limites, **générées** (`tools/gen-constants.mts`) ;
//! - [`zod`] : un zod qui répond comme zod 4 — mêmes issues, même message `Entrée invalide — …` ;
//! - [`schemas`] : chaque schéma zod du contrat, même nom en MAJUSCULES ;
//! - [`types`] : les types échangés entre domaines, fidèles au JSON du catalogue.
//!
//! Les fonctions pures de `analytics.ts` (`resultNames`, `applyConstraints`, dates…) appartiennent
//! au lot « query » ; celles de `delivery.ts` (`nextRun`, `alertHolds`) au lot « delivery ».

pub mod constants;
pub mod schemas;
pub mod types;
pub mod zod;

pub use zod::Invalid;