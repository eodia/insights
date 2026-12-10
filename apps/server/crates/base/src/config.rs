//! Configuration : mêmes variables d'environnement, mêmes valeurs par défaut que l'ancienne API
//! Node (dont `API_PORT`/`API_HOST`, port 4100), plus `CATALOG_MIGRATIONS_DIR`. Les fichiers `.env` puis `.env.local`
//! de la racine du dépôt sont lus sans jamais écraser une variable déjà présente.

use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AiProvider {
    Anthropic,
    Openai,
    Mistral,
    OpenaiCompatible,
    None,
}

impl AiProvider {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Anthropic => "anthropic",
            Self::Openai => "openai",
            Self::Mistral => "mistral",
            Self::OpenaiCompatible => "openai-compatible",
            Self::None => "none",
        }
    }
    fn parse(s: &str) -> Self {
        match s {
            "anthropic" => Self::Anthropic,
            "openai" => Self::Openai,
            "mistral" => Self::Mistral,
            "openai-compatible" => Self::OpenaiCompatible,
            _ => Self::None,
        }
    }
}

/// The API an OpenAI-like provider is spoken to through (`AI_OPENAI_RESPONSE_TYPE`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OpenAiApi {
    /// `/chat/completions`: every compatible server has it.
    #[default]
    Chat,
    /// `/responses`: OpenAI's newer API.
    Responses,
}

impl OpenAiApi {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Chat => "chat",
            Self::Responses => "responses",
        }
    }
}

/// `AI_OPENAI_RESPONSE_TYPE`: unset, empty or `chat` (`chat_completions`), the chat completions;
/// `responses`, the Responses API. Anything else stops the start.
fn openai_api_of(raw: Option<&str>) -> OpenAiApi {
    let Some(raw) = raw.map(str::trim).filter(|v| !v.is_empty()) else { return OpenAiApi::Chat };
    match raw.to_lowercase().replace('-', "_").as_str() {
        "chat" | "chat_completions" | "completions" => OpenAiApi::Chat,
        "responses" | "response" => OpenAiApi::Responses,
        _ => panic!("AI_OPENAI_RESPONSE_TYPE invalide (« {raw} ») : « chat » ou « responses »."),
    }
}

#[derive(Clone, Debug)]
pub struct Oidc {
    pub issuer: String,
    pub client_id: String,
    pub client_secret: Option<String>,
    pub label: String,
    pub scopes: String,
    pub attribute_claims: Vec<String>,
    pub groups_claim: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Basedb {
    pub secret: Vec<u8>,
    pub issuer: String,
    pub url: Option<String>,
    pub public_url: Option<String>,
}

/// The host application this instance is shown in (`HOST_SSO_SECRET`, shared with it): it signs
/// people in, calls the API for them, and keeps a source whose rights it decides (`host.rs`).
#[derive(Clone, Debug)]
pub struct HostApp {
    pub secret: Vec<u8>,
    /// The `iss` of its tokens, the `aud` of those sent to it (`HOST_SSO_ISSUER`, `host`).
    pub issuer: String,
    /// Where a person's rights on its source are asked (`HOST_ACCESS_URL`).
    pub access_url: Option<String>,
    /// Its public address (`HOST_PUBLIC_URL`): the page that frames this interface.
    pub public_url: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Smtp {
    pub url: String,
    pub from: String,
}

#[derive(Clone, Debug)]
pub struct Render {
    pub url: String,
    pub page_url: String,
}

#[derive(Clone, Debug)]
pub struct Ai {
    pub provider: AiProvider,
    pub api_key: Option<String>,
    pub model: String,
    pub base_url: Option<String>,
    /// Messages per person and per hour; `None` (the default): no limit.
    pub hourly_quota: Option<u32>,
    pub ssl_verify: bool,
    /// For OpenAI, Mistral and compatible servers: chat completions or Responses.
    pub openai_api: OpenAiApi,
    /// `AI_VISION`: the model reads images — the copilot may then look at the screen.
    pub vision: bool,
}

#[derive(Clone, Debug)]
pub struct DemoSources {
    pub postgres_host: String,
    pub postgres_port: u16,
    pub mongo_url: String,
}

#[derive(Clone, Debug)]
pub struct Config {
    // ── Propres au serveur Rust ──
    pub port: u16,
    pub host: String,
    /// `CATALOG_MIGRATIONS_DIR`; none: the migrations built into the binary (`apps/server/migrations`).
    pub migrations_dir: Option<PathBuf>,
    /// `NODE_ENV` ≠ `production`.
    pub dev: bool,

    // ── config.ts ──
    pub database_url: String,
    pub database_schema: String,
    /// 32 bytes: encrypts the sources' secrets, signs render tokens.
    pub secret_key: [u8; 32],
    pub trino_url: String,
    pub trino_service_user: String,
    pub trino_password: Option<String>,
    pub trino_localhost_alias: Option<String>,
    pub opa_secret: String,
    pub public_url: String,
    pub cookie_secure: bool,
    pub session_days: i32,
    pub max_rows: usize,
    pub query_timeout_ms: u64,
    pub default_cache_ttl: f64,
    pub cache_stale_ttl: f64,
    pub sync_concurrency: usize,
    pub sync_query_timeout_ms: u64,
    pub worker_concurrency: usize,
    pub oidc: Option<Oidc>,
    pub password_login: bool,
    /// The former basedb (`BASEDB_*`), which Node no longer reads: kept for its crates' API.
    pub basedb: Option<Basedb>,
    pub host_app: Option<HostApp>,
    pub base_path: String,
    pub smtp: Option<Smtp>,
    pub render: Option<Render>,
    pub ai: Ai,
    pub demo: bool,
    pub demo_public: bool,
    pub demo_sources: DemoSources,
    pub in_process_worker: bool,
    /// `MAP_TILES_URL`: the maps' tiles (`https://…/{z}/{x}/{y}.png`), `off` for none; unset,
    /// each map chooses its own.
    pub map_tiles: Option<String>,
    /// `MAP_TILES_ATTRIBUTION`: the credit those tiles require.
    pub map_tiles_attribution: Option<String>,
    /// `MAP_CARTO_KEY`: CARTO's basemaps key — the plain maps then wear CARTO's tiles.
    pub map_carto_key: Option<String>,
}

impl Config {
    pub fn ai_enabled(&self) -> bool {
        self.ai.provider != AiProvider::None && self.ai.api_key.is_some()
    }
    /// The host's public page (`HOST_PUBLIC_URL`) that may frame the interface.
    pub fn frame_ancestors(&self) -> Option<&str> {
        self.host_app
            .as_ref()
            .and_then(|h| h.public_url.as_deref())
            .or_else(|| self.basedb.as_ref().and_then(|b| b.public_url.as_deref()))
    }
}

/// The repository root: the first folder up from `from` holding `pnpm-workspace.yaml`.
pub fn repo_root(from: &Path) -> Option<PathBuf> {
    let mut dir = from.to_path_buf();
    for _ in 0..8 {
        if dir.join("pnpm-workspace.yaml").exists() {
            return Some(dir);
        }
        if !dir.pop() {
            return None;
        }
    }
    None
}

/// A minimal `.env` reader, as Node's `util.parseEnv`: `KEY=value`, quotes, `#` comments.
pub fn parse_env(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").unwrap_or(line);
        let Some((k, v)) = line.split_once('=') else { continue };
        let key = k.trim().to_string();
        let mut value = v.trim().to_string();
        let quoted = value.len() >= 2
            && ((value.starts_with('"') && value.ends_with('"')) || (value.starts_with('\'') && value.ends_with('\'')));
        if quoted {
            value = value[1..value.len() - 1].to_string();
        } else if let Some(i) = value.find(" #") {
            value = value[..i].trim_end().to_string();
        }
        out.push((key, value));
    }
    out
}

/// `normalizeBasePath`: `insights/` → `/insights`; nothing, or `/`, is the root (empty).
pub fn normalize_base_path(raw: Option<&str>) -> String {
    let t = raw.unwrap_or("").trim().trim_matches('/');
    if t.is_empty() {
        String::new()
    } else {
        format!("/{t}")
    }
}

/// `Number(x)` then the bounds config.ts gives; `NaN` → `fallback`.
fn num(v: &str) -> Option<f64> {
    crate::jsnum::js_number(v).filter(|n| !n.is_nan())
}

fn sha256(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

/// `SECRET_KEY`: 64 hex characters are the key, anything else is hashed into one.
pub fn secret_key_of(raw: Option<&str>) -> [u8; 32] {
    match raw {
        Some(k) if k.len() == 64 && k.bytes().all(|b| b.is_ascii_hexdigit()) => {
            let mut out = [0u8; 32];
            for (i, chunk) in k.as_bytes().chunks(2).enumerate() {
                out[i] = u8::from_str_radix(std::str::from_utf8(chunk).unwrap(), 16).unwrap();
            }
            out
        }
        Some(k) => sha256(k.as_bytes()),
        None => sha256(b"eodia-insights-dev-key"),
    }
}

/// `AI_HOURLY_QUOTA`: unset or empty, no limit; a whole number above 0, the limit. Anything else
/// stops the start rather than falling back on a limit nobody chose.
fn hourly_quota_of(raw: Option<&str>) -> Option<u32> {
    let raw = raw.map(str::trim).filter(|v| !v.is_empty())?;
    match raw.parse::<u32>() {
        Ok(n) if n > 0 => Some(n),
        _ => panic!("AI_HOURLY_QUOTA invalide (« {raw} ») : un entier supérieur à 0, ou rien pour aucune limite."),
    }
}

/// Reads the configuration from the environment, `.env` and `.env.local`.
pub fn load() -> Config {
    let mut from_files: HashMap<String, String> = HashMap::new();
    let root = std::env::current_dir().ok().and_then(|d| repo_root(&d));
    if let Some(root) = &root {
        for name in [".env", ".env.local"] {
            if let Ok(text) = std::fs::read_to_string(root.join(name)) {
                for (k, v) in parse_env(&text) {
                    from_files.insert(k, v);
                }
            }
        }
    }
    load_from(|key| std::env::var(key).ok().or_else(|| from_files.get(key).cloned()), root.as_deref())
}

/// The configuration from any source of variables — the tests give theirs.
pub fn load_from(get: impl Fn(&str) -> Option<String>, _root: Option<&Path>) -> Config {
    // An empty variable counts as unset, as in config.ts.
    let env = |key: &str| -> Option<String> { get(key).filter(|v| !v.is_empty()) };
    let or = |key: &str, fallback: &str| env(key).unwrap_or_else(|| fallback.to_string());
    let n = |key: &str, fallback: &str| num(&or(key, fallback));

    let dev = or("NODE_ENV", "development") != "production";
    let raw_key = env("SECRET_KEY");
    if raw_key.is_none() && !dev {
        panic!("SECRET_KEY est obligatoire en production (64 caractères hexadécimaux).");
    }
    let public_url = or("PUBLIC_URL", "http://localhost:3100");
    let provider = AiProvider::parse(&env("AI_PROVIDER").unwrap_or_else(|| {
        if env("ANTHROPIC_API_KEY").is_some() {
            "anthropic".into()
        } else if env("OPENAI_API_KEY").is_some() {
            "openai".into()
        } else {
            "none".into()
        }
    }));
    let model = env("AI_MODEL").unwrap_or_else(|| {
        match provider {
            AiProvider::Anthropic => "claude-sonnet-5-5",
            AiProvider::Mistral => "mistral-large-latest",
            _ => "gpt-4.1",
        }
        .into()
    });
    let trim_slashes = |s: String| s.trim_end_matches('/').to_string();
    let clamp = |v: Option<f64>, fallback: f64, lo: f64, hi: f64| {
        let v = v.map(f64::floor).filter(|x| *x != 0.0).unwrap_or(fallback);
        v.max(lo).min(hi)
    };
    let migrations_dir = env("CATALOG_MIGRATIONS_DIR").map(PathBuf::from);

    Config {
        // Même port et mêmes noms que l'API Node d'avant la 0.7 ; `RUST_*` (0.7.0) restent acceptés.
        port: env("API_PORT").or_else(|| env("RUST_PORT")).and_then(|p| p.parse().ok()).unwrap_or(4100),
        host: env("API_HOST").or_else(|| env("RUST_HOST")).unwrap_or_else(|| "0.0.0.0".into()),
        migrations_dir,
        dev,
        database_url: or("DATABASE_URL", "postgres://eodia:eodia@localhost:55435/eodia"),
        database_schema: or("DATABASE_SCHEMA", "eodia"),
        secret_key: secret_key_of(raw_key.as_deref()),
        trino_url: trim_slashes(or("TRINO_URL", "http://localhost:58080")),
        trino_service_user: or("TRINO_SERVICE_USER", "eodia-service"),
        trino_password: env("TRINO_PASSWORD"),
        trino_localhost_alias: env("TRINO_LOCALHOST_ALIAS").or_else(|| dev.then(|| "host.docker.internal".to_string())),
        opa_secret: or("OPA_SECRET", "dev-opa-secret"),
        cookie_secure: public_url.starts_with("https://"),
        session_days: n("SESSION_DAYS", "14").map(|v| v as i32).unwrap_or(14),
        max_rows: n("MAX_ROWS", "2000").map(|v| v as usize).unwrap_or(2000),
        query_timeout_ms: n("QUERY_TIMEOUT_MS", "120000").map(|v| v as u64).unwrap_or(120_000),
        default_cache_ttl: n("CACHE_TTL", "300").unwrap_or(300.0),
        cache_stale_ttl: n("CACHE_STALE_TTL", "604800").unwrap_or(0.0).max(0.0),
        sync_concurrency: clamp(n("SYNC_CONCURRENCY", "4"), 1.0, 1.0, 32.0) as usize,
        sync_query_timeout_ms: n("SYNC_QUERY_TIMEOUT_MS", "120000").filter(|v| *v != 0.0).unwrap_or(120_000.0).max(5_000.0) as u64,
        worker_concurrency: clamp(n("WORKER_CONCURRENCY", "3"), 1.0, 1.0, 16.0) as usize,
        oidc: env("OIDC_ISSUER").map(|issuer| Oidc {
            issuer,
            client_id: or("OIDC_CLIENT_ID", ""),
            client_secret: env("OIDC_CLIENT_SECRET"),
            label: or("OIDC_LABEL", "Se connecter avec SSO"),
            scopes: or("OIDC_SCOPES", "openid email profile"),
            attribute_claims: or("OIDC_ATTRIBUTE_CLAIMS", "").split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect(),
            groups_claim: env("OIDC_GROUPS_CLAIM"),
        }),
        password_login: or("PASSWORD_LOGIN", "1") != "0",
        basedb: env("BASEDB_SSO_SECRET").filter(|s| s.encode_utf16().count() >= 32).map(|secret| Basedb {
            secret: secret.into_bytes(),
            issuer: or("BASEDB_SSO_ISSUER", "basedb"),
            url: env("BASEDB_URL").map(trim_slashes),
            public_url: env("BASEDB_PUBLIC_URL").map(trim_slashes),
        }),
        // `(HOST_SSO_SECRET ?? '').length >= 32`: UTF-16 units, as JavaScript counts.
        host_app: env("HOST_SSO_SECRET").filter(|s| s.encode_utf16().count() >= 32).map(|secret| HostApp {
            secret: secret.into_bytes(),
            issuer: or("HOST_SSO_ISSUER", "host"),
            access_url: env("HOST_ACCESS_URL"),
            public_url: env("HOST_PUBLIC_URL").map(trim_slashes),
        }),
        base_path: normalize_base_path(env("INSIGHTS_BASE_PATH").as_deref()),
        render: env("RENDER_URL").map(|url| Render {
            url: url.strip_suffix('/').unwrap_or(&url).to_string(),
            page_url: {
                let p = or("RENDER_PAGE_URL", &public_url);
                p.strip_suffix('/').unwrap_or(&p).to_string()
            },
        }),
        smtp: env("SMTP_URL").map(|url| Smtp { url, from: or("SMTP_FROM", "eodia insights <noreply@localhost>") }),
        ai: Ai {
            provider,
            api_key: env("AI_API_KEY").or_else(|| env("ANTHROPIC_API_KEY")).or_else(|| env("OPENAI_API_KEY")),
            model,
            base_url: env("AI_BASE_URL"),
            hourly_quota: hourly_quota_of(env("AI_HOURLY_QUOTA").as_deref()),
            ssl_verify: !["false", "0", "no", "off"].contains(&or("AI_PROVIDER_SSL_VERIFY", "true").trim().to_lowercase().as_str()),
            openai_api: openai_api_of(env("AI_OPENAI_RESPONSE_TYPE").as_deref()),
            vision: !["false", "0", "no", "off"].contains(&or("AI_VISION", "true").trim().to_lowercase().as_str()),
        },
        demo: or("DEMO", if dev { "1" } else { "0" }) == "1",
        demo_public: or("DEMO_PUBLIC", "0") == "1",
        demo_sources: DemoSources {
            postgres_host: or("DEMO_PG_HOST", "localhost"),
            postgres_port: n("DEMO_PG_PORT", "55434").map(|v| v as u16).unwrap_or(55434),
            mongo_url: or("DEMO_MONGO_URL", "mongodb://localhost:57017/"),
        },
        in_process_worker: or("INPROCESS_WORKER", if dev { "1" } else { "0" }) == "1",
        map_tiles: env("MAP_TILES_URL").map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
        map_tiles_attribution: env("MAP_TILES_ATTRIBUTION").map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
        map_carto_key: env("MAP_CARTO_KEY").map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
        public_url,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(vars: &[(&str, &str)]) -> Config {
        let map: HashMap<String, String> = vars.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        load_from(|k| map.get(k).cloned(), None)
    }

    #[test]
    fn defaults_as_config_ts() {
        let c = with(&[]);
        assert_eq!(c.database_url, "postgres://eodia:eodia@localhost:55435/eodia");
        assert_eq!(c.trino_localhost_alias.as_deref(), Some("host.docker.internal"));
        assert_eq!(c.secret_key, sha256(b"eodia-insights-dev-key"));
        assert_eq!((c.session_days, c.max_rows, c.sync_concurrency, c.worker_concurrency), (14, 2000, 4, 3));
        assert!(c.demo && c.in_process_worker && c.password_login && !c.cookie_secure);
        assert_eq!(c.ai.provider, AiProvider::None);
        assert_eq!(c.ai.hourly_quota, None);
        assert!(c.basedb.is_none());
    }

    #[test]
    fn hourly_quota_unset_set_or_refused() {
        assert_eq!(with(&[("AI_HOURLY_QUOTA", "")]).ai.hourly_quota, None);
        assert_eq!(with(&[("AI_HOURLY_QUOTA", " 60 ")]).ai.hourly_quota, Some(60));
        for bad in ["0", "-5", "abc", "1.5"] {
            let r = std::panic::catch_unwind(|| with(&[("AI_HOURLY_QUOTA", bad)]));
            let message = r.err().and_then(|e| e.downcast::<String>().ok()).unwrap_or_default();
            assert!(message.starts_with("AI_HOURLY_QUOTA invalide"), "{bad}: {message}");
        }
    }

    #[test]
    fn openai_api_chat_by_default_or_responses() {
        assert_eq!(with(&[]).ai.openai_api, OpenAiApi::Chat);
        assert_eq!(with(&[("AI_OPENAI_RESPONSE_TYPE", " Responses ")]).ai.openai_api, OpenAiApi::Responses);
        assert_eq!(with(&[("AI_OPENAI_RESPONSE_TYPE", "chat-completions")]).ai.openai_api, OpenAiApi::Chat);
        let r = std::panic::catch_unwind(|| with(&[("AI_OPENAI_RESPONSE_TYPE", "assistants")]));
        let message = r.err().and_then(|e| e.downcast::<String>().ok()).unwrap_or_default();
        assert!(message.starts_with("AI_OPENAI_RESPONSE_TYPE invalide"), "{message}");
    }

    #[test]
    fn reads_values_as_config_ts() {
        let c = with(&[
            ("SECRET_KEY", &"ab".repeat(32)),
            ("SYNC_CONCURRENCY", "99"),
            ("WORKER_CONCURRENCY", "0"),
            ("SYNC_QUERY_TIMEOUT_MS", "10"),
            ("ANTHROPIC_API_KEY", "k"),
            ("HOST_SSO_SECRET", &"s".repeat(32)),
            ("HOST_PUBLIC_URL", "https://hote.example/"),
            ("INSIGHTS_BASE_PATH", "insights/"),
            ("PUBLIC_URL", "https://bi.example"),
            ("AI_PROVIDER_SSL_VERIFY", " Off "),
            ("NODE_ENV", "production"),
        ]);
        assert_eq!(c.secret_key, [0xab; 32]);
        assert_eq!((c.sync_concurrency, c.worker_concurrency, c.sync_query_timeout_ms), (32, 1, 5000));
        assert_eq!((c.ai.provider.as_str(), c.ai.model.as_str()), ("anthropic", "claude-sonnet-5-5"));
        assert!(c.ai_enabled() && !c.ai.ssl_verify && c.cookie_secure && !c.demo);
        assert_eq!(c.frame_ancestors(), Some("https://hote.example"));
        let host = c.host_app.as_ref().unwrap();
        assert_eq!((host.issuer.as_str(), host.access_url.as_deref()), ("host", None));
        assert_eq!(c.base_path, "/insights");
        assert_eq!(c.trino_localhost_alias, None);
    }
}
