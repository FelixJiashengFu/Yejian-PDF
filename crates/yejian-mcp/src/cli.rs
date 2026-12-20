//! Command-line interface for `yejian-pdf-mcp` powered by `clap`.

use std::path::PathBuf;

use clap::{Parser, Subcommand};
use yejian_core::parse_allowed_dirs;

use crate::config::{HttpSessionMode, ServerConfig, TransportMode};
use crate::toolkit_cli::ToolkitCommand;

/// Single-binary Rust Universal MCP Server & PDF Toolkit for Yejian PDF (页间 PDF).
#[derive(Debug, Parser)]
#[command(
    name = "yejian-pdf-mcp",
    version,
    about = "Yejian PDF (页间 PDF) Native Rust MCP Server — stdio, Streamable HTTP (/mcp), Legacy SSE (/sse), HiDPI MCP App UI, and PDF Toolkit"
)]
pub struct Cli {
    /// Transport mode: stdio or http (overrides YEJIAN_MCP_TRANSPORT)
    #[arg(long, value_name = "MODE")]
    pub transport: Option<String>,

    /// Shortcut for --transport stdio
    #[arg(long, default_value_t = false)]
    pub stdio: bool,

    /// Shortcut for --transport http
    #[arg(long, default_value_t = false)]
    pub http: bool,

    /// Streamable HTTP session mode: auto, stateful, or stateless
    #[arg(long, value_name = "MODE")]
    pub http_mode: Option<String>,

    /// HTTP bind host (default: 127.0.0.1)
    #[arg(long, value_name = "IP")]
    pub host: Option<String>,

    /// HTTP listen port (default: 3333)
    #[arg(long, value_name = "PORT")]
    pub port: Option<u16>,

    /// Optional API key protecting /mcp, /sse, /messages (Bearer / X-API-Key / ?api_key=)
    #[arg(long, value_name = "TOKEN")]
    pub api_key: Option<String>,

    /// Prefer application/json over SSE stream on POST /mcp
    #[arg(long, default_value_t = false)]
    pub json_response: bool,

    /// Comma/colon (POSIX) or semicolon/comma (Windows) separated local directory allowlist
    #[arg(long, value_name = "DIRS")]
    pub allowed_dirs: Option<String>,

    /// Explicitly allow starting HTTP transport on a non-loopback host without an API key (unsafe)
    #[arg(long, default_value_t = false)]
    pub allow_unauthenticated_non_loopback: bool,

    /// Explicitly allow starting HTTP transport on a non-loopback host without YEJIAN_ALLOWED_DIRS (unsafe)
    #[arg(long, default_value_t = false)]
    pub allow_unrestricted_non_loopback_dirs: bool,

    /// Override local data directory for reading-memory.json, annotations.json, reading-stats.json
    #[arg(long, value_name = "DIR")]
    pub data_dir: Option<PathBuf>,

    /// Optional runtime override path for MCP App Reader HTML (defaults to embedded reader.html)
    #[arg(long, value_name = "PATH")]
    pub app_html: Option<PathBuf>,

    #[command(subcommand)]
    pub command: Option<CliCommand>,
}

#[derive(Debug, Subcommand)]
pub enum CliCommand {
    /// Run diagnostics on PDF backend (PDFium/Hayro), sample PDF, embedded UI, storage, and security
    Doctor,
    /// Print ready-to-paste MCP client configuration for 17+ US/CN platforms (or "all")
    PrintConfig {
        /// Platform name: claude-desktop, claude-code, cursor, vscode, windsurf, cline, codex,
        /// gemini-cli, zed, cherry-studio, trae, lingma, comate, chatgpt, dify, coze, antigravity, or all
        platform: String,
    },
    /// Fast native CLI access to the Yejian PDF toolkit (inspect, extract, split, merge, rotate, render, search, verify-sha256)
    Toolkit {
        #[command(subcommand)]
        action: ToolkitCommand,
    },
}

impl Cli {
    /// Merge parsed CLI flags onto `ServerConfig::from_env()`.
    pub fn into_server_config(&self) -> anyhow::Result<ServerConfig> {
        let mut cfg = ServerConfig::from_env();

        if self.stdio {
            cfg.transport = TransportMode::Stdio;
        }
        if self.http {
            cfg.transport = TransportMode::Http;
        }
        if let Some(ref t) = self.transport {
            cfg.transport = TransportMode::parse(t).ok_or_else(|| {
                anyhow::anyhow!("Invalid --transport \"{t}\". Expected stdio or http.")
            })?;
        }
        if let Some(ref hm) = self.http_mode {
            cfg.http_mode = HttpSessionMode::parse(hm).ok_or_else(|| {
                anyhow::anyhow!(
                    "Invalid --http-mode \"{hm}\". Expected auto, stateful, or stateless."
                )
            })?;
        }
        if let Some(ref host) = self.host {
            let trimmed = host.trim();
            if !trimmed.is_empty() {
                cfg.host = trimmed.to_string();
            }
        }
        if let Some(port) = self.port {
            cfg.port = port;
        }
        if let Some(ref key) = self.api_key {
            let trimmed = key.trim();
            if !trimmed.is_empty() {
                cfg.api_key = Some(trimmed.to_string());
            }
        }
        if self.json_response {
            cfg.json_response_only = true;
        }
        if let Some(ref dirs) = self.allowed_dirs {
            cfg.allowed_dirs = parse_allowed_dirs(dirs);
        }
        if self.allow_unauthenticated_non_loopback {
            cfg.allow_unauthenticated_non_loopback = true;
        }
        if self.allow_unrestricted_non_loopback_dirs {
            cfg.allow_unrestricted_non_loopback_dirs = true;
        }
        if let Some(ref data_dir) = self.data_dir {
            cfg.data_dir = data_dir.clone();
        }
        if let Some(ref app_html) = self.app_html {
            cfg.app_html_path = Some(app_html.clone());
        }

        Ok(cfg)
    }
}
