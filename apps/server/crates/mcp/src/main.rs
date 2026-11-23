//! `eodia-mcp` : le serveur MCP seul, hors d'`eodia-server`.
//!
//! - HTTP (défaut) : `POST /mcp` sur `MCP_HOST`:`MCP_PORT` (0.0.0.0:4200, comme le MCP Node d'avant la 0.7), l'API à `API_URL`
//!   (ou `EODIA_URL`, défaut http://localhost:4100) ;
//! - stdio (`--stdio`) : `EODIA_URL` et `EODIA_TOKEN` dans l'environnement.

use eodia_mcp::{env, standalone_router, stdio, Backend};

#[tokio::main]
async fn main() {
    if std::env::args().any(|a| a == "--stdio") {
        let url = env("EODIA_URL").unwrap_or_else(|| "http://localhost:4100".into());
        let Some(token) = env("EODIA_TOKEN").filter(|t| !t.is_empty()) else {
            // stdout belongs to the protocol: everything else goes to stderr.
            eprintln!("[eodia-mcp] EODIA_TOKEN manquant : créez un jeton (surface MCP) depuis la page « API et MCP ».");
            std::process::exit(1);
        };
        eprintln!("[eodia-mcp] prêt en stdio, API {url}");
        stdio::run(Backend::http(&url), &token).await;
        return;
    }
    let port = env("MCP_PORT").unwrap_or_else(|| "4200".into());
    let host = env("MCP_HOST").unwrap_or_else(|| "0.0.0.0".into());
    let api = env("API_URL").or_else(|| env("EODIA_URL")).unwrap_or_else(|| "http://localhost:4100".into());
    let listener = match tokio::net::TcpListener::bind(format!("{host}:{port}")).await {
        Ok(l) => l,
        Err(e) => {
            eprintln!("[eodia-mcp] écoute impossible sur {host}:{port} : {e}");
            std::process::exit(1);
        }
    };
    println!("[eodia-mcp] prêt sur http://localhost:{port}/mcp (API {api})");
    let app = standalone_router(Backend::http(&api));
    let shutdown = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    if let Err(e) = axum::serve(listener, app).with_graceful_shutdown(shutdown).await {
        eprintln!("[eodia-mcp] {e}");
    }
}
