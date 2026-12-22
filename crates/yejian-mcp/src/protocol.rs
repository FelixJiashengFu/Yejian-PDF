//! Native JSON-RPC 2.0 MCP Server core (`McpServer`) shared across stdio,
//! Streamable HTTP (`/mcp`), and Legacy SSE (`/sse` + `/messages`).

use std::sync::Arc;
use std::time::Duration;

use reqwest::redirect::Policy;
use serde_json::{Map, Value, json};
use yejian_core::{
    AnnotationStore, PdfEngine, ReadingMemoryStore, ReadingStatsStore, YEJIAN_RUST_VERSION,
};

use crate::config::ServerConfig;
use crate::pdf_loader::OpenDocCache;
use crate::prompts;
use crate::render_cache::RenderCache;
use crate::resources;
use crate::tools;

/// Supported MCP protocol versions (negotiated during `initialize`).
pub(crate) const SUPPORTED_PROTOCOL_VERSIONS: &[&str] =
    &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

const DEFAULT_PROTOCOL_VERSION: &str = "2025-03-26";

/// Shared runtime state for the Yejian PDF MCP Server.
pub struct McpServer {
    pub config: ServerConfig,
    pub engine: Arc<PdfEngine>,
    pub http_client: reqwest::Client,
    pub memory_store: ReadingMemoryStore,
    pub annotation_store: AnnotationStore,
    pub stats_store: ReadingStatsStore,
    pub open_doc_cache: OpenDocCache,
    pub render_cache: RenderCache,
}

impl McpServer {
    /// Construct a new `McpServer` backed by `PdfEngine::auto()` (PDFium primary + Hayro fallback).
    pub fn new(config: ServerConfig) -> Self {
        let engine = Arc::new(PdfEngine::auto());
        Self::with_engine(config, engine)
    }

    /// Construct a new `McpServer` sharing an existing `PdfEngine`.
    pub fn with_engine(config: ServerConfig, engine: Arc<PdfEngine>) -> Self {
        let http_client = reqwest::Client::builder()
            .redirect(Policy::none())
            .timeout(Duration::from_secs(20))
            .user_agent("yejian-pdf-mcp/2.0")
            .no_proxy()
            .build()
            .expect("failed to build shared HTTP client");
        let memory_store = ReadingMemoryStore::new(&config.data_dir);
        let annotation_store = AnnotationStore::new(&config.data_dir);
        let stats_store = ReadingStatsStore::new(&config.data_dir);
        Self {
            config,
            engine,
            http_client,
            memory_store,
            annotation_store,
            stats_store,
            open_doc_cache: OpenDocCache::new(6),
            render_cache: RenderCache::default(),
        }
    }

    /// Active PDF backend identifier (`"pdfium"` or `"hayro-fallback"`).
    pub fn backend_name(&self) -> &'static str {
        self.engine.backend_name()
    }

    /// Total registered tools exposed via `tools/list`.
    pub fn tool_count(&self) -> usize {
        tools::TOOL_COUNT
    }

    /// Total registered resources exposed via `resources/list`.
    pub fn resource_count(&self) -> usize {
        9
    }

    /// Total registered prompts exposed via `prompts/list`.
    pub fn prompt_count(&self) -> usize {
        3
    }

    /// Process a raw JSON-RPC 2.0 payload (single object OR batch array).
    /// Returns `None` when the payload consists solely of JSON-RPC notifications.
    pub async fn handle_jsonrpc_value(&self, payload: Value) -> Option<Value> {
        match payload {
            Value::Array(items) => {
                if items.is_empty() {
                    return Some(jsonrpc_error(
                        Value::Null,
                        -32600,
                        "Invalid Request: empty batch",
                    ));
                }
                let mut responses = Vec::with_capacity(items.len());
                for item in items {
                    if let Some(resp) = self.handle_single_message(item).await {
                        responses.push(resp);
                    }
                }
                if responses.is_empty() {
                    None
                } else {
                    Some(Value::Array(responses))
                }
            }
            single => self.handle_single_message(single).await,
        }
    }

    async fn handle_single_message(&self, msg: Value) -> Option<Value> {
        let Some(obj) = msg.as_object() else {
            return Some(jsonrpc_error(
                Value::Null,
                -32600,
                "Invalid Request: JSON-RPC message must be an object",
            ));
        };

        let id = obj.get("id").cloned();
        let is_notification = id.is_none();

        let Some(method) = obj.get("method").and_then(Value::as_str) else {
            if is_notification {
                return None;
            }
            return Some(jsonrpc_error(
                id.unwrap_or(Value::Null),
                -32600,
                "Invalid Request: missing string \"method\"",
            ));
        };

        let params = obj
            .get("params")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();

        // Notifications never produce a response frame
        if method.starts_with("notifications/") || is_notification {
            return None;
        }

        let req_id = id.unwrap_or(Value::Null);
        let outcome = self.dispatch_method(method, &params).await;

        Some(match outcome {
            Ok(result) => json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "result": result
            }),
            Err((code, message)) => jsonrpc_error(req_id, code, &message),
        })
    }

    async fn dispatch_method(
        &self,
        method: &str,
        params: &Map<String, Value>,
    ) -> std::result::Result<Value, (i64, String)> {
        match method {
            "initialize" => {
                let requested = params
                    .get("protocolVersion")
                    .and_then(Value::as_str)
                    .unwrap_or(DEFAULT_PROTOCOL_VERSION);
                let negotiated = if SUPPORTED_PROTOCOL_VERSIONS.contains(&requested) {
                    requested
                } else {
                    DEFAULT_PROTOCOL_VERSION
                };
                Ok(json!({
                    "protocolVersion": negotiated,
                    "capabilities": {
                        "tools": { "listChanged": false },
                        "resources": { "subscribe": false, "listChanged": false },
                        "prompts": { "listChanged": false }
                    },
                    "serverInfo": {
                        "name": "yejian-pdf-mcp",
                        "title": "Yejian PDF (页间 PDF) Native Rust MCP Server",
                        "version": YEJIAN_RUST_VERSION
                    },
                    "instructions": "Yejian PDF (页间 PDF) Native Rust MCP Server: HiDPI PDFium/Hayro rendering, 24 backgrounds x 15 paper-ink themes with Smart Image Preservation, TOC outline, regex search, bookmarks/highlights/notes, PDF toolkit (split/merge/extract/rotate), reading stats, and embedded HiDPI interactive reader (ui://yejian-pdf/reader.html)."
                }))
            }
            "ping" => Ok(json!({})),
            "logging/setLevel" => Ok(json!({})),
            "tools/list" => Ok(tools::list_tools()),
            "tools/call" => {
                let name = params
                    .get("name")
                    .and_then(Value::as_str)
                    .ok_or_else(|| (-32602, "Invalid params: missing tool \"name\"".to_string()))?;
                let args = params
                    .get("arguments")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                tools::call_tool(self, name, &args).await
            }
            "resources/list" => Ok(resources::list_resources()),
            "resources/templates/list" => Ok(json!({ "resourceTemplates": [] })),
            "resources/read" => {
                let uri = params.get("uri").and_then(Value::as_str).ok_or_else(|| {
                    (
                        -32602,
                        "Invalid params: missing resource \"uri\"".to_string(),
                    )
                })?;
                resources::read_resource(uri, &self.config, &self.memory_store)
                    .await
                    .map_err(|msg| (-32002, msg))
            }
            "prompts/list" => Ok(prompts::list_prompts()),
            "prompts/get" => {
                let name = params.get("name").and_then(Value::as_str).ok_or_else(|| {
                    (
                        -32602,
                        "Invalid params: missing prompt \"name\"".to_string(),
                    )
                })?;
                let args = params
                    .get("arguments")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                prompts::get_prompt(name, &args).map_err(|msg| (-32602, msg))
            }
            other => Err((-32601, format!("Method not found: {other}"))),
        }
    }
}

/// Check if a JSON-RPC value (object or batch) contains an `initialize` request.
pub fn contains_initialize_request(payload: &Value) -> bool {
    match payload {
        Value::Object(obj) => obj
            .get("method")
            .and_then(Value::as_str)
            .is_some_and(|m| m == "initialize"),
        Value::Array(items) => items.iter().any(contains_initialize_request),
        _ => false,
    }
}

/// Build a canonical JSON-RPC 2.0 error object.
pub fn jsonrpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message
        }
    })
}
