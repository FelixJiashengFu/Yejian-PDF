//! Binary entrypoint for `yejian-pdf-mcp`.
//!
//! All diagnostic logging is strictly routed to `stderr` so `stdio` mode keeps
//! `stdout` 100% pure newline-delimited JSON-RPC 2.0.

use std::sync::Arc;

use anyhow::Result;
use clap::Parser;
use tracing_subscriber::EnvFilter;
use yejian_core::YEJIAN_RUST_VERSION;
use yejian_mcp::cli::{Cli, CliCommand};
use yejian_mcp::config::TransportMode;
use yejian_mcp::doctor::{format_doctor_report, run_doctor_checks};
use yejian_mcp::print_config::build_config_snippet;
use yejian_mcp::protocol::McpServer;
use yejian_mcp::toolkit_cli::run_toolkit_command;
use yejian_mcp::transport_http::start_http_server;
use yejian_mcp::transport_stdio::run_stdio_server;

#[tokio::main]
async fn main() -> Result<()> {
    // Route all tracing output strictly to stderr (never pollute stdout in stdio mode!)
    let env_filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("warn"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(env_filter)
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .try_init();

    let cli = Cli::parse();
    let config = cli.into_server_config()?;

    if let Some(cmd) = cli.command {
        match cmd {
            CliCommand::Doctor => {
                let report = run_doctor_checks(&config);
                print!("{}", format_doctor_report(&report));
                if !report.all_ok {
                    std::process::exit(1);
                }
                return Ok(());
            }
            CliCommand::PrintConfig { platform } => {
                let snippet = build_config_snippet(&platform, None)?;
                println!("{snippet}");
                return Ok(());
            }
            CliCommand::Toolkit { action } => {
                let output = run_toolkit_command(action)?;
                println!("{output}");
                return Ok(());
            }
        }
    }

    let server = Arc::new(McpServer::new(config.clone()));

    match config.transport {
        TransportMode::Stdio => {
            run_stdio_server(server).await?;
        }
        TransportMode::Http => {
            let running = start_http_server(Arc::clone(&server)).await?;
            eprintln!(
                "Yejian PDF MCP Server v{YEJIAN_RUST_VERSION} (backend={}) listening on {}",
                server.backend_name(),
                running.url
            );
            eprintln!(
                "  Streamable HTTP : {}/mcp (mode={})",
                running.url,
                config.http_mode.as_str()
            );
            eprintln!("  Reader UI       : {}/reader", running.url);
            eprintln!("  Legacy SSE      : {}/sse", running.url);
            eprintln!("  Health check    : {}/health", running.url);
            eprintln!("  Discovery card  : {}/.well-known/mcp.json", running.url);
            eprintln!(
                "  Auth            : {}",
                if config.api_key.is_some() {
                    "Enabled (Bearer / X-API-Key / ?api_key=)"
                } else {
                    "Disabled (local dev)"
                }
            );
            eprintln!(
                "  Allowed dirs    : {}",
                if config.allowed_dirs.is_empty() {
                    "Unrestricted (set YEJIAN_ALLOWED_DIRS to confine local paths)".to_string()
                } else {
                    config
                        .allowed_dirs
                        .iter()
                        .map(|p| p.display().to_string())
                        .collect::<Vec<_>>()
                        .join(", ")
                }
            );
            if config.api_key.is_none() || config.allowed_dirs.is_empty() {
                eprintln!(
                    "  Security notice : Set YEJIAN_MCP_API_KEY and YEJIAN_ALLOWED_DIRS before exposing HTTP outside loopback."
                );
            }

            wait_for_shutdown_signal().await;
            running.shutdown().await;
        }
    }

    Ok(())
}

async fn wait_for_shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut sigterm = signal(SignalKind::terminate()).ok();
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = async {
                if let Some(ref mut s) = sigterm {
                    let _ = s.recv().await;
                } else {
                    std::future::pending::<()>().await;
                }
            } => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}
