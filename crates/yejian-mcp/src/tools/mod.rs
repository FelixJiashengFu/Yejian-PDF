//! Tool dispatcher and shared argument/result helpers.

pub mod app_tools;
pub mod core_tools;
pub mod schemas;

use serde_json::{Map, Value, json};
use yejian_core::OutlineNode;

use crate::pdf_loader::PdfSourceArgs;
use crate::protocol::McpServer;

pub use schemas::TOOL_COUNT;

/// Build `tools/list` response.
pub fn list_tools() -> Value {
    schemas::build_tools_list()
}

/// Dispatch `tools/call`. Tool-level errors are returned cleanly with `isError: true`;
/// unknown tool names return JSON-RPC `-32602` Invalid params.
pub async fn call_tool(
    server: &McpServer,
    name: &str,
    args: &Map<String, Value>,
) -> std::result::Result<Value, (i64, String)> {
    let outcome: anyhow::Result<Value> = match name {
        // 9 Core v1.1.0 tools
        "yejian_list_themes" => core_tools::tool_list_themes(args),
        "yejian_get_product_info" => core_tools::tool_get_product_info(server, args).await,
        "yejian_pdf_info" => core_tools::tool_pdf_info(server, args).await,
        "yejian_read_pages" => core_tools::tool_read_pages(server, args).await,
        "yejian_search_pdf" => core_tools::tool_search_pdf(server, args).await,
        "yejian_render_page" => core_tools::tool_render_page(server, args).await,
        "yejian_render_thumbnails" => core_tools::tool_render_thumbnails(server, args).await,
        "yejian_reading_memory" => core_tools::tool_reading_memory(server, args).await,
        "yejian_export_reader_html" => core_tools::tool_export_reader_html(server, args).await,

        // 4 NEW Model-Visible Power tools
        "yejian_get_outline" => core_tools::tool_get_outline(server, args).await,
        "yejian_bookmarks_notes" => core_tools::tool_bookmarks_notes(server, args).await,
        "yejian_pdf_toolkit" => core_tools::tool_pdf_toolkit(server, args).await,
        "yejian_reading_stats" => core_tools::tool_reading_stats(server, args).await,

        // 1 Model-Visible MCP App Entrypoint tool
        "yejian_open_reader" => app_tools::tool_open_reader(server, args).await,

        // 9 App-Only tools (+ transparent wire-protocol aliases from reader.html)
        "yejian_app_bootstrap" => app_tools::tool_app_bootstrap(server).await,
        "yejian_app_open_pdf" | "yejian_app_open_document" => {
            app_tools::tool_app_open_pdf(server, args).await
        }
        "yejian_app_render_page" => app_tools::tool_app_render_page(server, args).await,
        "yejian_app_thumbnails" | "yejian_app_render_thumbnails" => {
            app_tools::tool_app_thumbnails(server, args).await
        }
        "yejian_app_search" => app_tools::tool_app_search(server, args).await,
        "yejian_app_save_state" | "yejian_app_save_memory" => {
            app_tools::tool_app_save_state(server, args).await
        }
        "yejian_app_get_outline" => app_tools::tool_app_get_outline(server, args).await,
        "yejian_app_bookmarks_notes" => app_tools::tool_app_bookmarks_notes(server, args).await,
        "yejian_app_read_pages" => app_tools::tool_app_read_pages(server, args).await,

        other => {
            return Err((-32602, format!("Unknown tool: {other}")));
        }
    };

    Ok(match outcome {
        Ok(val) => val,
        Err(err) => tool_error(&err.to_string()),
    })
}

pub fn text_result(text: impl Into<String>) -> Value {
    json!({
        "content": [{
            "type": "text",
            "text": text.into()
        }]
    })
}

pub fn tool_error(message: &str) -> Value {
    json!({
        "content": [{
            "type": "text",
            "text": format!("Error: {message}")
        }],
        "isError": true
    })
}

pub fn get_opt_str(args: &Map<String, Value>, key: &str) -> Option<String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

pub fn get_opt_str_raw(args: &Map<String, Value>, key: &str) -> Option<String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(ToString::to_string)
}

pub fn get_opt_bool(args: &Map<String, Value>, key: &str) -> Option<bool> {
    args.get(key).and_then(Value::as_bool)
}

pub fn get_opt_u64(args: &Map<String, Value>, key: &str) -> Option<u64> {
    args.get(key).and_then(|v| {
        v.as_u64()
            .or_else(|| v.as_i64().and_then(|n| u64::try_from(n).ok()))
            .or_else(|| v.as_f64().filter(|f| *f >= 0.0).map(|f| f.round() as u64))
    })
}

pub fn get_opt_u32(args: &Map<String, Value>, key: &str) -> Option<u32> {
    get_opt_u64(args, key).and_then(|n| u32::try_from(n).ok())
}

pub fn get_opt_i32(args: &Map<String, Value>, key: &str) -> Option<i32> {
    args.get(key).and_then(|v| {
        v.as_i64()
            .and_then(|n| i32::try_from(n).ok())
            .or_else(|| v.as_f64().map(|f| f.round() as i32))
    })
}

pub fn get_opt_f64(args: &Map<String, Value>, key: &str) -> Option<f64> {
    args.get(key).and_then(Value::as_f64)
}

pub fn get_opt_f32(args: &Map<String, Value>, key: &str) -> Option<f32> {
    get_opt_f64(args, key).map(|v| v as f32)
}

pub fn extract_pdf_source_args(args: &Map<String, Value>) -> PdfSourceArgs {
    PdfSourceArgs {
        doc_id: get_opt_str(args, "doc_id"),
        file_path: get_opt_str(args, "file_path"),
        pdf_url: get_opt_str(args, "pdf_url"),
        pdf_base64: get_opt_str(args, "pdf_base64"),
        file_name: get_opt_str(args, "file_name"),
        use_sample: get_opt_bool(args, "use_sample").unwrap_or(false),
        password: get_opt_str_raw(args, "password").filter(|s| !s.is_empty()),
    }
}

pub fn count_outline_nodes(nodes: &[OutlineNode]) -> usize {
    nodes
        .iter()
        .map(|n| 1 + count_outline_nodes(&n.children))
        .sum()
}
