//! Le serveur MCP d'eodia insights (`apps/mcp`), en Rust : Streamable HTTP sans session sur
//! `/mcp` (monté dans `eodia-server`, ou servi seul par le binaire `eodia-mcp`) et stdio
//! (`eodia-mcp --stdio`). Chaque outil appelle l'API sous le jeton de l'appelant : tout passe
//! par Trino, sous ses droits.

pub mod api;
pub mod format;
pub mod http;
pub mod js;
pub mod protocol;
pub mod render;
pub mod stdio;
pub mod tools;

use std::collections::HashMap;
use std::sync::OnceLock;

pub use api::Backend;
pub use http::{router, standalone_router};

/// The variables of the repository's `.env`, then `.env.local` (`loadEnvFiles` of `server.ts`).
fn env_files() -> &'static HashMap<String, String> {
    static FILES: OnceLock<HashMap<String, String>> = OnceLock::new();
    FILES.get_or_init(|| {
        let mut values = HashMap::new();
        let Some(root) = std::env::current_dir().ok().and_then(|d| eodia_base::config::repo_root(&d)) else { return values };
        for name in [".env", ".env.local"] {
            if let Ok(text) = std::fs::read_to_string(root.join(name)) {
                values.extend(eodia_base::config::parse_env(&text));
            }
        }
        values
    })
}

/// `process.env[key]` once the `.env` files are loaded: the real environment first.
pub fn env(key: &str) -> Option<String> {
    std::env::var(key).ok().or_else(|| env_files().get(key).cloned())
}

/// The web application, for « Ouvrir » links: `PUBLIC_URL ?? EODIA_URL ?? ''`, without its final `/`.
pub fn web_url() -> String {
    static WEB: OnceLock<String> = OnceLock::new();
    WEB.get_or_init(|| env("PUBLIC_URL").or_else(|| env("EODIA_URL")).unwrap_or_default().trim_end_matches('/').to_string()).clone()
}
