//! Strict newline-delimited JSON-RPC 2.0 `stdio` transport.
//!
//! `stdout` is strictly reserved for JSON-RPC frames — all logs and diagnostics
//! MUST be routed to `stderr`.

use std::sync::Arc;

use anyhow::Result;
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use crate::protocol::{McpServer, jsonrpc_error};

/// Run the MCP server over standard input / standard output until EOF.
pub async fn run_stdio_server(server: Arc<McpServer>) -> Result<()> {
    let stdin = tokio::io::stdin();
    let stdout = tokio::io::stdout();
    run_stdio_with_streams(server, stdin, stdout).await
}

/// Generic newline-delimited JSON-RPC loop over any `AsyncRead` + `AsyncWrite`
/// (reused by both production `stdio` and in-process integration tests).
pub async fn run_stdio_with_streams<R, W>(
    server: Arc<McpServer>,
    reader: R,
    mut writer: W,
) -> Result<()>
where
    R: tokio::io::AsyncRead + Unpin,
    W: tokio::io::AsyncWrite + Unpin,
{
    let mut lines = BufReader::new(reader).lines();

    while let Some(line) = lines.next_line().await? {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        let response = match serde_json::from_str::<Value>(trimmed) {
            Ok(payload) => server.handle_jsonrpc_value(payload).await,
            Err(err) => Some(jsonrpc_error(
                Value::Null,
                -32700,
                &format!("Parse error: {err}"),
            )),
        };

        if let Some(resp_val) = response {
            let mut serialized = serde_json::to_string(&resp_val)?;
            serialized.push('\n');
            writer.write_all(serialized.as_bytes()).await?;
            writer.flush().await?;
        }
    }

    Ok(())
}
