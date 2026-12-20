//! Server configuration, environment variable parsing, and CLI options.

use std::path::{Path, PathBuf};

use yejian_core::{DEFAULT_MAX_PDF_BYTES, default_data_dir, parse_allowed_dirs};

/// Default maximum number of active sessions per HTTP/SSE session table.
pub const DEFAULT_MAX_SESSIONS: usize = 1024;
/// Minimum allowed value for `ServerConfig.max_sessions`.
pub const MIN_MAX_SESSIONS: usize = 1;
/// Maximum allowed value for `ServerConfig.max_sessions`.
pub const MAX_MAX_SESSIONS: usize = 65_536;

/// Active MCP transport mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TransportMode {
    #[default]
    Stdio,
    Http,
}

impl TransportMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Stdio => "stdio",
            Self::Http => "http",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "stdio" => Some(Self::Stdio),
            "http" | "sse" | "streamable-http" => Some(Self::Http),
            _ => None,
        }
    }
}

/// Session handling mode for Streamable HTTP (`POST /mcp`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HttpSessionMode {
    /// `initialize` creates stateful UUID sessions; non-init requests without `Mcp-Session-Id`
    /// execute cleanly as stateless one-shot JSON responses.
    #[default]
    Auto,
    /// Strictly requires `Mcp-Session-Id` on all non-`initialize` requests.
    Stateful,
    /// Every request executes as a stateless one-shot JSON response.
    Stateless,
}

impl HttpSessionMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Stateful => "stateful",
            Self::Stateless => "stateless",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "stateful" => Some(Self::Stateful),
            "stateless" => Some(Self::Stateless),
            _ => None,
        }
    }
}

/// Complete runtime configuration for `yejian-pdf-mcp`.
#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub transport: TransportMode,
    pub http_mode: HttpSessionMode,
    pub host: String,
    pub port: u16,
    pub api_key: Option<String>,
    pub json_response_only: bool,
    pub allowed_origins: Vec<String>,
    pub allowed_dirs: Vec<PathBuf>,
    pub allow_unauthenticated_non_loopback: bool,
    pub allow_unrestricted_non_loopback_dirs: bool,
    pub allow_remote_url: bool,
    pub allow_private_urls: bool,
    pub data_dir: PathBuf,
    pub max_pdf_bytes: usize,
    pub max_sessions: usize,
    pub app_html_path: Option<PathBuf>,
    pub repo_root: Option<PathBuf>,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self::from_env()
    }
}

impl ServerConfig {
    /// Load configuration from `YEJIAN_*` environment variables with safe defaults.
    pub fn from_env() -> Self {
        let transport = std::env::var("YEJIAN_MCP_TRANSPORT")
            .ok()
            .and_then(|v| TransportMode::parse(&v))
            .unwrap_or(TransportMode::Stdio);

        let http_mode = std::env::var("YEJIAN_MCP_HTTP_MODE")
            .ok()
            .and_then(|v| HttpSessionMode::parse(&v))
            .unwrap_or(HttpSessionMode::Auto);

        let host = std::env::var("YEJIAN_MCP_HOST")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "127.0.0.1".to_string());

        let port = std::env::var("YEJIAN_MCP_PORT")
            .ok()
            .and_then(|s| s.trim().parse::<u16>().ok())
            .unwrap_or(3333);

        let api_key = std::env::var("YEJIAN_MCP_API_KEY")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let json_response_only = parse_env_bool("YEJIAN_JSON_RESPONSE", false);

        let allowed_origins = std::env::var("YEJIAN_MCP_ALLOWED_ORIGINS")
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|origin| !origin.is_empty())
            .map(str::to_owned)
            .collect();

        let allowed_dirs = std::env::var("YEJIAN_ALLOWED_DIRS")
            .ok()
            .map(|raw| parse_allowed_dirs(&raw))
            .unwrap_or_default();

        let allow_unauthenticated_non_loopback =
            parse_env_bool("YEJIAN_ALLOW_UNAUTHENTICATED_NON_LOOPBACK", false);
        let allow_unrestricted_non_loopback_dirs =
            parse_env_bool("YEJIAN_ALLOW_UNRESTRICTED_NON_LOOPBACK_DIRS", false);

        let allow_remote_url = parse_env_bool("YEJIAN_ALLOW_REMOTE_URL", true);
        let allow_private_urls = parse_env_bool("YEJIAN_ALLOW_PRIVATE_URLS", false);

        let data_dir = default_data_dir();

        let max_pdf_bytes = std::env::var("YEJIAN_MAX_PDF_BYTES")
            .ok()
            .and_then(|s| s.trim().parse::<usize>().ok())
            .map(|n| n.max(1024 * 1024))
            .unwrap_or(DEFAULT_MAX_PDF_BYTES);

        let max_sessions = parse_max_sessions(std::env::var("YEJIAN_MCP_MAX_SESSIONS").ok().as_deref());

        let app_html_path = std::env::var("YEJIAN_APP_HTML")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);

        let repo_root = detect_repo_root();

        Self {
            transport,
            http_mode,
            host,
            port,
            api_key,
            json_response_only,
            allowed_origins,
            allowed_dirs,
            allow_unauthenticated_non_loopback,
            allow_unrestricted_non_loopback_dirs,
            allow_remote_url,
            allow_private_urls,
            data_dir,
            max_pdf_bytes,
            max_sessions,
            app_html_path,
            repo_root,
        }
    }

    /// Create an isolated configuration pointing to a specific `data_dir` (ideal for tests).
    pub fn for_testing(data_dir: PathBuf) -> Self {
        Self {
            transport: TransportMode::Stdio,
            http_mode: HttpSessionMode::Auto,
            host: "127.0.0.1".to_string(),
            port: 0,
            api_key: None,
            json_response_only: false,
            allowed_origins: Vec::new(),
            allowed_dirs: Vec::new(),
            allow_unauthenticated_non_loopback: false,
            allow_unrestricted_non_loopback_dirs: false,
            allow_remote_url: true,
            allow_private_urls: false,
            data_dir,
            max_pdf_bytes: DEFAULT_MAX_PDF_BYTES,
            max_sessions: DEFAULT_MAX_SESSIONS,
            app_html_path: None,
            repo_root: detect_repo_root(),
        }
    }
}

pub(crate) fn parse_max_sessions(raw: Option<&str>) -> usize {
    raw.and_then(|s| s.trim().parse::<usize>().ok())
        .map(|n| n.clamp(MIN_MAX_SESSIONS, MAX_MAX_SESSIONS))
        .unwrap_or(DEFAULT_MAX_SESSIONS)
}

fn parse_env_bool(key: &str, default: bool) -> bool {
    match std::env::var(key) {
        Ok(raw) => match raw.trim().to_ascii_lowercase().as_str() {
            "1" | "true" | "yes" | "on" => true,
            "0" | "false" | "no" | "off" => false,
            _ => default,
        },
        Err(_) => default,
    }
}

/// Auto-detect the Yejian-PDF repository root by walking ancestors of `current_dir`
/// and `current_exe` looking for `README.md` + `SHA256SUMS.txt`.
pub fn detect_repo_root() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd);
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(parent) = exe.parent()
    {
        candidates.push(parent.to_path_buf());
    }
    for start in candidates {
        let mut cursor: Option<&Path> = Some(start.as_path());
        for _ in 0..8 {
            let Some(dir) = cursor else {
                break;
            };
            if dir.join("README.md").is_file() && dir.join("SHA256SUMS.txt").is_file() {
                return Some(dir.to_path_buf());
            }
            cursor = dir.parent();
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_max_sessions_defaults_and_clamps() {
        assert_eq!(parse_max_sessions(None), DEFAULT_MAX_SESSIONS);
        assert_eq!(parse_max_sessions(Some("")), DEFAULT_MAX_SESSIONS);
        assert_eq!(parse_max_sessions(Some("not-a-number")), DEFAULT_MAX_SESSIONS);
        assert_eq!(parse_max_sessions(Some("-5")), DEFAULT_MAX_SESSIONS);
        assert_eq!(parse_max_sessions(Some("0")), MIN_MAX_SESSIONS);
        assert_eq!(parse_max_sessions(Some(" 256 ")), 256);
        assert_eq!(parse_max_sessions(Some("999999")), MAX_MAX_SESSIONS);
    }
}
