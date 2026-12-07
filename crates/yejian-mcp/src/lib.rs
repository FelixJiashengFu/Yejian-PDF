//! `yejian-mcp` — Single-binary native Rust Universal MCP Server & PDF Toolkit
//! for **Yejian PDF (页间 PDF) v2.0 Rust Edition**.

pub mod assets;
pub mod cli;
pub mod config;
pub mod doctor;
pub mod pdf_loader;
pub mod print_config;
pub mod prompts;
pub mod protocol;
pub mod resources;
pub mod toolkit_cli;
pub mod tools;
pub mod transport_http;
pub mod transport_stdio;

pub use config::{HttpSessionMode, ServerConfig, TransportMode};
pub use protocol::McpServer;
pub use transport_http::{HttpAppState, RunningHttpServer, build_router, start_http_server};
pub use transport_stdio::{run_stdio_server, run_stdio_with_streams};
