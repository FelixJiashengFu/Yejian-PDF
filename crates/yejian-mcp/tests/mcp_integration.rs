//! Comprehensive integration test suite for `yejian-mcp`:
//! 1. Strict flat-schema audit across all 23 tools (zero $ref/anyOf/oneOf/allOf/nullable/array/object)
//! 2. Full MCP protocol over stdio (duplex streams + real binary subprocess verifying zero stdout pollution)
//! 3. All 9 core v1.1.0 tools + 4 new power tools + yejian_open_reader + 9 app-only tools (+ 3 aliases)
//! 4. Crisp HiDPI PNG pixel verification (> 1100px wide, lossless PNG header)
//! 5. Live Axum HTTP server: /health, /.well-known/mcp.json, CORS, API key auth (401 & 200),
//!    Streamable HTTP (/mcp stateful + stateless + Accept normalization + DELETE),
//!    and Legacy SSE (/sse + /messages round-trip)
//! 6. Security enforcement (YEJIAN_ALLOWED_DIRS, SSRF, %PDF- magic header)
//! 7. CLI helpers (doctor, print-config for all 17 platforms + all, toolkit)

use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime};

use base64::Engine as _;
use futures::StreamExt as _;
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio::process::Command;

use yejian_mcp::assets::EMBEDDED_SAMPLE_PDF;
use yejian_mcp::config::{HttpSessionMode, ServerConfig};
use yejian_mcp::doctor::run_doctor_checks;
use yejian_mcp::pdf_loader::{CacheStats, OpenDocCache};
use yejian_mcp::print_config::{ALL_PLATFORMS, build_config_snippet};
use yejian_mcp::protocol::McpServer;
use yejian_mcp::toolkit_cli::{ToolkitCommand, run_toolkit_command};
use yejian_mcp::tools::TOOL_COUNT;
use yejian_mcp::transport_http::start_http_server;
use yejian_mcp::transport_stdio::run_stdio_with_streams;

const FORBIDDEN_SCHEMA_KEYS: &[&str] = &[
    "$ref",
    "$defs",
    "definitions",
    "oneOf",
    "anyOf",
    "allOf",
    "not",
    "const",
    "exclusiveMinimum",
    "exclusiveMaximum",
    "patternProperties",
    "dependentSchemas",
    "if",
    "then",
    "else",
    "nullable",
];

fn assert_no_forbidden_keys(node: &Value, path_label: &str) {
    match node {
        Value::Object(map) => {
            for (k, v) in map {
                assert!(
                    !FORBIDDEN_SCHEMA_KEYS.contains(&k.as_str()),
                    "Forbidden JSON Schema keyword \"{k}\" found at {path_label}"
                );
                if k == "type" {
                    assert!(
                        !v.is_array(),
                        "Array \"type\" ({v}) disallowed at {path_label}; avoid nullable types"
                    );
                }
                assert_no_forbidden_keys(v, &format!("{path_label}.{k}"));
            }
        }
        Value::Array(items) => {
            for (idx, item) in items.iter().enumerate() {
                assert_no_forbidden_keys(item, &format!("{path_label}[{idx}]"));
            }
        }
        _ => {}
    }
}

fn is_valid_tool_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > 40 {
        return false;
    }
    if !bytes[0].is_ascii_lowercase() {
        return false;
    }
    bytes
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_')
}

async fn rpc_call(server: &McpServer, id: i64, method: &str, params: Value) -> Value {
    let req = json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": method,
        "params": params
    });
    server
        .handle_jsonrpc_value(req)
        .await
        .expect("request must yield a JSON-RPC response")
}

async fn call_tool_ok(server: &McpServer, name: &str, arguments: Value) -> Value {
    let resp = rpc_call(
        server,
        1,
        "tools/call",
        json!({ "name": name, "arguments": arguments }),
    )
    .await;
    assert!(
        resp.get("error").is_none(),
        "tool {name} returned JSON-RPC error: {resp}"
    );
    let result = resp["result"].clone();
    assert!(
        result.get("isError").and_then(Value::as_bool) != Some(true),
        "tool {name} returned isError=true: {result}"
    );
    result
}

// =============================================================================
// 1. Strict Flat JSON Schema Audit Across ALL 23 Tools
// =============================================================================
#[tokio::test]
async fn strict_flat_schema_and_capability_audit() {
    let tmp = TempDir::new().unwrap();
    let server = McpServer::new(ServerConfig::for_testing(tmp.path().to_path_buf()));

    let resp = rpc_call(&server, 1, "tools/list", json!({})).await;
    let tools = resp["result"]["tools"]
        .as_array()
        .expect("tools must be an array");
    assert_eq!(tools.len(), TOOL_COUNT);
    assert_eq!(tools.len(), 23);

    let allowed_primitive_types: HashSet<&str> = ["string", "number", "integer", "boolean"]
        .into_iter()
        .collect();

    let mut seen_names = HashSet::new();
    let mut app_only_count = 0usize;

    for tool in tools {
        let name = tool["name"].as_str().expect("tool name must be string");
        assert!(
            seen_names.insert(name.to_string()),
            "Duplicate tool name: {name}"
        );
        assert!(
            is_valid_tool_name(name),
            "Tool name \"{name}\" fails ^[a-z][a-z0-9_]{{0,39}}$"
        );

        let desc = tool["description"]
            .as_str()
            .expect("tool description must be string");
        assert!(
            desc.len() > 10,
            "Tool {name} description too short: \"{desc}\""
        );

        let schema = &tool["inputSchema"];
        assert_eq!(
            schema["type"].as_str(),
            Some("object"),
            "Tool {name} inputSchema.type must be \"object\""
        );
        assert_no_forbidden_keys(schema, name);

        let props = schema["properties"]
            .as_object()
            .expect("inputSchema.properties must be an object");
        for (prop_name, prop_schema) in props {
            assert!(!prop_name.is_empty(), "Empty property name in {name}");
            let p_type = prop_schema["type"]
                .as_str()
                .unwrap_or_else(|| panic!("Property {name}.{prop_name} missing string type"));
            assert!(
                allowed_primitive_types.contains(p_type),
                "Property {name}.{prop_name} has disallowed type \"{p_type}\" (ONLY string/number/integer/boolean allowed)"
            );
            let p_desc = prop_schema["description"]
                .as_str()
                .unwrap_or_else(|| panic!("Property {name}.{prop_name} missing description"));
            assert!(
                p_desc.len() > 2,
                "Property {name}.{prop_name} description too short"
            );
        }

        if let Some(vis) = tool["_meta"]["ui"]["visibility"].as_array()
            && vis.iter().any(|v| v.as_str() == Some("app"))
        {
            app_only_count += 1;
            assert_eq!(
                tool["_meta"]["ui"]["resourceUri"].as_str(),
                Some("ui://yejian-pdf/reader.html")
            );
        }
    }

    assert_eq!(app_only_count, 9, "Expected 9 app-only tools");

    // Verify yejian_open_reader Antigravity sidebar & aux_pane entrypoints
    let open_reader = tools
        .iter()
        .find(|t| t["name"] == "yejian_open_reader")
        .expect("yejian_open_reader missing");
    assert_eq!(
        open_reader["_meta"]["ui"]["resourceUri"].as_str(),
        Some("ui://yejian-pdf/reader.html")
    );
    assert_eq!(
        open_reader["_meta"]["com.google.antigravity/ui"]["entrypoints"],
        json!([
            { "type": "aux_pane", "title": "页间 PDF" },
            { "type": "global", "title": "页间 PDF" }
        ])
    );

    // Verify 9 resources & 3 prompts
    let res_resp = rpc_call(&server, 2, "resources/list", json!({})).await;
    assert_eq!(res_resp["result"]["resources"].as_array().unwrap().len(), 9);

    let prompt_resp = rpc_call(&server, 3, "prompts/list", json!({})).await;
    assert_eq!(
        prompt_resp["result"]["prompts"].as_array().unwrap().len(),
        3
    );
}

// =============================================================================
// 2. Comprehensive Tool, Resource & Prompt Parity + HiDPI Clarity Test
// =============================================================================
#[tokio::test]
async fn full_tools_resources_prompts_and_hidpi_render_test() {
    let tmp = TempDir::new().unwrap();
    let server = McpServer::new(ServerConfig::for_testing(tmp.path().to_path_buf()));

    // Resources read: embedded UI HTML & presets
    let ui_res = rpc_call(
        &server,
        10,
        "resources/read",
        json!({ "uri": "ui://yejian-pdf/reader.html" }),
    )
    .await;
    let ui_content = &ui_res["result"]["contents"][0];
    assert_eq!(
        ui_content["mimeType"].as_str(),
        Some("text/html;profile=mcp-app")
    );
    assert_eq!(ui_content["_meta"]["ui"]["prefersBorder"], json!(false));
    let ui_html = ui_content["text"].as_str().unwrap();
    assert!(ui_html.contains("<!DOCTYPE html>"));
    assert!(!ui_html.contains("<script src=\"http"));
    assert!(!ui_html.contains("<link href=\"http"));

    let bgs_res = rpc_call(
        &server,
        11,
        "resources/read",
        json!({ "uri": "yejian://presets/backgrounds" }),
    )
    .await;
    let bgs: Value =
        serde_json::from_str(bgs_res["result"]["contents"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(bgs.as_array().unwrap().len(), 24);

    let inks_res = rpc_call(
        &server,
        12,
        "resources/read",
        json!({ "uri": "yejian://presets/paper-inks" }),
    )
    .await;
    let inks: Value =
        serde_json::from_str(inks_res["result"]["contents"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(inks.as_array().unwrap().len(), 15);

    // Prompts get
    let prompt_get = rpc_call(
        &server,
        13,
        "prompts/get",
        json!({ "name": "yejian_start_reading", "arguments": {} }),
    )
    .await;
    assert!(
        prompt_get["result"]["messages"][0]["content"]["text"]
            .as_str()
            .unwrap()
            .contains("yejian_pdf_info")
    );

    // Core tool 1: yejian_list_themes
    let themes = call_tool_ok(
        &server,
        "yejian_list_themes",
        json!({ "group": "atmosphere" }),
    )
    .await;
    let themes_json: Value =
        serde_json::from_str(themes["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(themes_json["summary"]["presetCombinations"], json!(360));
    assert_eq!(themes_json["backgrounds"].as_array().unwrap().len(), 6);

    // Core tool 2: yejian_get_product_info
    let prod = call_tool_ok(
        &server,
        "yejian_get_product_info",
        json!({ "section": "downloads" }),
    )
    .await;
    let prod_json: Value =
        serde_json::from_str(prod["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(prod_json["downloads"].as_array().unwrap().len(), 5);

    // Core tool 3: yejian_pdf_info
    let info = call_tool_ok(&server, "yejian_pdf_info", json!({ "use_sample": true })).await;
    let info_json: Value =
        serde_json::from_str(info["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(info_json["pageCount"], json!(3));
    assert!(info_json["backend"].as_str().is_some());
    assert!(info_json["outlineCount"].as_u64().is_some());
    let sample_doc_key = info_json["docKey"].as_str().unwrap().to_string();

    // Core tool 4: yejian_read_pages
    let read_res = call_tool_ok(
        &server,
        "yejian_read_pages",
        json!({ "use_sample": true, "start_page": 1, "end_page": 2, "save_progress": true }),
    )
    .await;
    let read_text = read_res["content"][0]["text"].as_str().unwrap();
    assert!(read_text.contains("--- Page 1 ---"));
    assert!(read_text.contains("--- Page 2 ---"));

    // Core tool 5: yejian_search_pdf (literal & regex)
    let search_res = call_tool_ok(
        &server,
        "yejian_search_pdf",
        json!({ "use_sample": true, "query": "Yejian|Parchment", "regex": true }),
    )
    .await;
    let search_json: Value =
        serde_json::from_str(search_res["content"][0]["text"].as_str().unwrap()).unwrap();
    assert!(search_json["totalMatches"].as_u64().unwrap() >= 1);

    // Core tool 6: yejian_render_page -> verify crisp HiDPI lossless PNG > 1100px wide!
    let render_res = call_tool_ok(
        &server,
        "yejian_render_page",
        json!({
            "use_sample": true,
            "page": 1,
            "zoom": 100,
            "dpr": 2.0,
            "background": "星空",
            "paper_ink": "羊皮纸",
            "preserve_images": true,
            "contrast": 1.05,
            "sharpen": 0.15,
            "save_progress": true
        }),
    )
    .await;
    assert_eq!(render_res["content"].as_array().unwrap().len(), 2);
    assert_eq!(render_res["content"][1]["type"], json!("image"));
    assert_eq!(render_res["content"][1]["mimeType"], json!("image/png"));
    let png_bytes = base64::engine::general_purpose::STANDARD
        .decode(render_res["content"][1]["data"].as_str().unwrap())
        .expect("valid base64 PNG");
    assert_eq!(
        &png_bytes[0..8],
        b"\x89PNG\r\n\x1a\n",
        "Must be lossless PNG"
    );
    let decoded = image::load_from_memory(&png_bytes).expect("valid PNG image");
    assert!(
        decoded.width() > 1100,
        "Expected crisp HiDPI PNG width > 1100px, got {}x{}",
        decoded.width(),
        decoded.height()
    );

    // Core tool 7: yejian_render_thumbnails
    let thumbs_res = call_tool_ok(
        &server,
        "yejian_render_thumbnails",
        json!({ "use_sample": true, "columns": 3, "dpr": 1.5 }),
    )
    .await;
    assert_eq!(thumbs_res["content"][1]["mimeType"], json!("image/png"));

    // Core tool 8: yejian_reading_memory
    let mem_list = call_tool_ok(
        &server,
        "yejian_reading_memory",
        json!({ "action": "list" }),
    )
    .await;
    let mem_json: Value =
        serde_json::from_str(mem_list["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(mem_json["documents"].as_array().unwrap().len(), 1);
    assert_eq!(mem_json["documents"][0]["paperInk"], json!("parchment"));

    // Core tool 9: yejian_export_reader_html
    let html_res = call_tool_ok(
        &server,
        "yejian_export_reader_html",
        json!({ "use_sample": true, "start_page": 1, "end_page": 1, "background": "starry_sky", "paper_ink": "night" }),
    )
    .await;
    let exported_html = html_res["content"][0]["text"].as_str().unwrap();
    assert!(exported_html.contains("<!DOCTYPE html>"));
    assert!(exported_html.contains("data:image/png;base64,"));
    assert!(!exported_html.contains("<script src=\"http"));

    // New tool 10: yejian_get_outline
    let outline_res =
        call_tool_ok(&server, "yejian_get_outline", json!({ "use_sample": true })).await;
    let outline_json: Value =
        serde_json::from_str(outline_res["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(outline_json["pageCount"], json!(3));

    // New tool 11: yejian_bookmarks_notes
    let _bm = call_tool_ok(
        &server,
        "yejian_bookmarks_notes",
        json!({ "action": "add_bookmark", "doc_key": sample_doc_key, "page": 2, "title": "Shortcuts" }),
    )
    .await;
    let _hl = call_tool_ok(
        &server,
        "yejian_bookmarks_notes",
        json!({ "action": "add_highlight", "doc_key": sample_doc_key, "page": 1, "color": "blue", "quote": "Yejian PDF", "note": "Great clarity" }),
    )
    .await;
    let _nt = call_tool_ok(
        &server,
        "yejian_bookmarks_notes",
        json!({ "action": "add_note", "doc_key": sample_doc_key, "page": 2, "note": "Check 2x Retina" }),
    )
    .await;
    let md = call_tool_ok(
        &server,
        "yejian_bookmarks_notes",
        json!({ "action": "export_markdown", "doc_key": sample_doc_key }),
    )
    .await;
    let md_json: Value = serde_json::from_str(md["content"][0]["text"].as_str().unwrap()).unwrap();
    let md_text = md_json["markdown"].as_str().unwrap();
    assert!(md_text.contains("Shortcuts"));
    assert!(md_text.contains("Great clarity"));
    assert!(md_text.contains("Check 2x Retina"));

    // New tool 12: yejian_pdf_toolkit (inspect, extract, split, merge, rotate)
    let sample_path = tmp.path().join("sample.pdf");
    fs::write(&sample_path, EMBEDDED_SAMPLE_PDF).unwrap();
    let extracted_path = tmp.path().join("extracted.pdf");
    let rotated_path = tmp.path().join("rotated.pdf");
    let merged_path = tmp.path().join("merged.pdf");
    let split_dir = tmp.path().join("split_out");

    let insp = call_tool_ok(
        &server,
        "yejian_pdf_toolkit",
        json!({ "action": "inspect", "file_path": sample_path.to_str().unwrap() }),
    )
    .await;
    let insp_json: Value =
        serde_json::from_str(insp["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(insp_json["pageCount"], json!(3));

    let ext = call_tool_ok(
        &server,
        "yejian_pdf_toolkit",
        json!({
            "action": "extract",
            "file_path": sample_path.to_str().unwrap(),
            "output_path": extracted_path.to_str().unwrap(),
            "pages": "1,3"
        }),
    )
    .await;
    let ext_json: Value =
        serde_json::from_str(ext["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(ext_json["pageCount"], json!(2));

    let rot = call_tool_ok(
        &server,
        "yejian_pdf_toolkit",
        json!({
            "action": "rotate",
            "file_path": extracted_path.to_str().unwrap(),
            "output_path": rotated_path.to_str().unwrap(),
            "degrees": 90
        }),
    )
    .await;
    assert_eq!(
        serde_json::from_str::<Value>(rot["content"][0]["text"].as_str().unwrap()).unwrap()["pageCount"],
        json!(2)
    );

    let mrg = call_tool_ok(
        &server,
        "yejian_pdf_toolkit",
        json!({
            "action": "merge",
            "file_paths": format!("{}, {}", extracted_path.display(), rotated_path.display()),
            "output_path": merged_path.to_str().unwrap()
        }),
    )
    .await;
    assert_eq!(
        serde_json::from_str::<Value>(mrg["content"][0]["text"].as_str().unwrap()).unwrap()["pageCount"],
        json!(4)
    );

    let spl = call_tool_ok(
        &server,
        "yejian_pdf_toolkit",
        json!({
            "action": "split",
            "file_path": sample_path.to_str().unwrap(),
            "output_dir": split_dir.to_str().unwrap(),
            "split_mode": "single"
        }),
    )
    .await;
    assert_eq!(
        serde_json::from_str::<Value>(spl["content"][0]["text"].as_str().unwrap()).unwrap()["fileCount"],
        json!(3)
    );

    // New tool 13: yejian_reading_stats
    let _rec = call_tool_ok(
        &server,
        "yejian_reading_stats",
        json!({
            "action": "record_session",
            "doc_key": sample_doc_key,
            "file_name": "sample-yejian.pdf",
            "total_pages": 3,
            "duration_secs": 300,
            "start_page": 1,
            "end_page": 3
        }),
    )
    .await;
    let stats_sum = call_tool_ok(
        &server,
        "yejian_reading_stats",
        json!({ "action": "summary" }),
    )
    .await;
    let stats_json: Value =
        serde_json::from_str(stats_sum["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(stats_json["summary"]["totalBooks"], json!(1));
    assert_eq!(stats_json["summary"]["totalReadingSecs"], json!(300));

    // MCP App entrypoint & ALL app-only tools + aliases
    let open_res = call_tool_ok(&server, "yejian_open_reader", json!({})).await;
    assert_eq!(
        open_res["structuredContent"]["initialUseSample"],
        json!(true)
    );

    let boot = call_tool_ok(&server, "yejian_app_bootstrap", json!({})).await;
    assert!(boot["structuredContent"]["preferences"].is_object());

    let opened = call_tool_ok(
        &server,
        "yejian_app_open_document",
        json!({ "use_sample": true }),
    )
    .await;
    let doc_id = opened["structuredContent"]["docId"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(opened["structuredContent"]["pageCount"], json!(3));

    let app_render = call_tool_ok(
        &server,
        "yejian_app_render_page",
        json!({
            "doc_id": doc_id,
            "page": 1,
            "zoom": 100,
            "dpr": 2.0,
            "target_width": 1280,
            "paper_ink": "night",
            "preserve_images": true,
            "contrast": 1.1,
            "sharpen": 0.2,
            "rotation": 90,
            "format": "png"
        }),
    )
    .await;
    let sc = &app_render["structuredContent"];
    assert_eq!(sc["themeApplied"], json!(true));
    assert_eq!(sc["rotationApplied"], json!(true));
    assert_eq!(sc["mimeType"], json!("image/png"));
    assert!(
        sc["dataUrl"]
            .as_str()
            .unwrap()
            .starts_with("data:image/png;base64,")
    );
    assert!(sc["width"].as_u64().unwrap() >= 1200);

    let app_thumbs = call_tool_ok(
        &server,
        "yejian_app_render_thumbnails",
        json!({ "doc_id": doc_id, "start_page": 1, "end_page": 3, "dpr": 2.0 }),
    )
    .await;
    assert_eq!(
        app_thumbs["structuredContent"]["thumbnails"]
            .as_array()
            .unwrap()
            .len(),
        3
    );

    let app_search = call_tool_ok(
        &server,
        "yejian_app_search",
        json!({ "doc_id": doc_id, "query": "Parchment" }),
    )
    .await;
    assert!(
        app_search["structuredContent"]["totalMatches"]
            .as_u64()
            .unwrap()
            >= 1
    );

    let app_save = call_tool_ok(
        &server,
        "yejian_app_save_memory",
        json!({
            "doc_key": sample_doc_key,
            "file_name": "sample-yejian.pdf",
            "last_page": 2,
            "zoom": 150,
            "background": "starry_sky",
            "paper_ink": "night",
            "preserve_images": true,
            "contrast": 1.1,
            "sharpen": 0.25
        }),
    )
    .await;
    assert_eq!(app_save["structuredContent"]["saved"], json!(true));

    let app_outline = call_tool_ok(
        &server,
        "yejian_app_get_outline",
        json!({ "doc_id": doc_id }),
    )
    .await;
    assert!(app_outline["structuredContent"]["outline"].is_array());

    // reader.html-style save_note & page-based remove_bookmark / delete_note
    let app_note = call_tool_ok(
        &server,
        "yejian_app_bookmarks_notes",
        json!({ "action": "save_note", "doc_key": sample_doc_key, "page": 2, "note": "Updated note" }),
    )
    .await;
    assert_eq!(app_note["structuredContent"]["saved"], json!(true));

    let del_bm = call_tool_ok(
        &server,
        "yejian_app_bookmarks_notes",
        json!({ "action": "remove_bookmark", "doc_key": sample_doc_key, "page": 2 }),
    )
    .await;
    assert_eq!(del_bm["structuredContent"]["removed"], json!(true));

    let del_nt = call_tool_ok(
        &server,
        "yejian_app_bookmarks_notes",
        json!({ "action": "delete_note", "doc_key": sample_doc_key, "page": 2 }),
    )
    .await;
    assert_eq!(del_nt["structuredContent"]["removed"], json!(true));

    let app_read = call_tool_ok(
        &server,
        "yejian_app_read_pages",
        json!({ "doc_id": doc_id, "start_page": 1, "end_page": 1, "max_chars": 2000 }),
    )
    .await;
    assert!(
        !app_read["structuredContent"]["text"]
            .as_str()
            .unwrap()
            .is_empty()
    );
}

// =============================================================================
// 3. Stdio Transport E2E (In-Process Stream + Real Binary Subprocess)
// =============================================================================
#[tokio::test]
async fn stdio_transport_in_process_and_subprocess() {
    let tmp = TempDir::new().unwrap();
    let server = Arc::new(McpServer::new(ServerConfig::for_testing(
        tmp.path().to_path_buf(),
    )));

    // Part A: in-process duplex stream test
    let input = concat!(
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"test","version":"1.0"}}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","method":"notifications/initialized","params":{}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#,
        "\n"
    );
    let mut out = Vec::new();
    run_stdio_with_streams(server, input.as_bytes(), &mut out)
        .await
        .unwrap();
    let stdout_str = String::from_utf8(out).unwrap();
    let lines: Vec<&str> = stdout_str.lines().collect();
    assert_eq!(
        lines.len(),
        2,
        "Notification must NOT produce a response line"
    );
    let r1: Value = serde_json::from_str(lines[0]).unwrap();
    assert_eq!(r1["id"], json!(1));
    assert_eq!(r1["result"]["serverInfo"]["name"], json!("yejian-pdf-mcp"));
    let r2: Value = serde_json::from_str(lines[1]).unwrap();
    assert_eq!(r2["result"]["tools"].as_array().unwrap().len(), 23);

    // Part B: real binary subprocess over stdio pipes (proves zero stdout pollution!)
    let bin_path = env!("CARGO_BIN_EXE_yejian-pdf-mcp");
    let mut child = Command::new(bin_path)
        .args(["--transport", "stdio", "--data-dir"])
        .arg(tmp.path())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn yejian-pdf-mcp binary");

    let mut stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let mut reader = BufReader::new(stdout).lines();

    stdin
        .write_all(
            br#"{"jsonrpc":"2.0","id":100,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"sub","version":"1.0"}}}"#,
        )
        .await
        .unwrap();
    stdin.write_all(b"\n").await.unwrap();
    stdin
        .write_all(br#"{"jsonrpc":"2.0","id":101,"method":"tools/call","params":{"name":"yejian_list_themes","arguments":{"group":"solid"}}}"#)
        .await
        .unwrap();
    stdin.write_all(b"\n").await.unwrap();
    stdin.flush().await.unwrap();
    drop(stdin);

    let line1 = tokio::time::timeout(Duration::from_secs(10), reader.next_line())
        .await
        .unwrap()
        .unwrap()
        .expect("initialize response on stdout");
    let parsed1: Value =
        serde_json::from_str(&line1).expect("stdout line 1 must be pure valid JSON-RPC");
    assert_eq!(parsed1["id"], json!(100));

    let line2 = tokio::time::timeout(Duration::from_secs(10), reader.next_line())
        .await
        .unwrap()
        .unwrap()
        .expect("tools/call response on stdout");
    let parsed2: Value =
        serde_json::from_str(&line2).expect("stdout line 2 must be pure valid JSON-RPC");
    assert_eq!(parsed2["id"], json!(101));
    assert!(
        parsed2["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("rice_paper")
    );

    let status = child.wait().await.unwrap();
    assert!(status.success());
}

// =============================================================================
// 4. Live HTTP Server: Health, Discovery, CORS, Auth, Streamable HTTP & Legacy SSE
// =============================================================================
#[tokio::test]
async fn live_http_streamable_sse_and_auth_test() {
    let tmp = TempDir::new().unwrap();
    let mut cfg = ServerConfig::for_testing(tmp.path().to_path_buf());
    cfg.port = 0;
    cfg.api_key = Some("super-secret-yejian-key".to_string());
    cfg.http_mode = HttpSessionMode::Auto;

    let mcp = Arc::new(McpServer::new(cfg));
    let running = start_http_server(mcp).await.expect("start axum server");
    let base = running.url.clone();
    let client = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("http client");

    async fn read_json(resp: reqwest::Response) -> Value {
        let bytes = resp.bytes().await.unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    fn post_json(client: &reqwest::Client, url: String, body: &Value) -> reqwest::RequestBuilder {
        client
            .post(url)
            .header("Content-Type", "application/json")
            .body(serde_json::to_vec(body).unwrap())
    }

    // 1. Unauthenticated /health, /reader & /.well-known/mcp.json
    let health = client.get(format!("{base}/health")).send().await.unwrap();
    assert_eq!(health.status(), 200);
    let health_json = read_json(health).await;
    assert_eq!(health_json["status"], json!("ok"));
    assert_eq!(health_json["endpoints"]["reader"], json!("/reader"));
    assert_eq!(health_json["counts"]["tools"], json!(23));
    assert_eq!(health_json["counts"]["resources"], json!(9));
    assert_eq!(health_json["authRequired"], json!(true));
    assert_eq!(health_json["transports"], json!(["streamable-http", "sse"]));

    // Unauthenticated GET /reader must return 200 text/html even when api_key is enabled
    let reader_resp = client.get(format!("{base}/reader")).send().await.unwrap();
    assert_eq!(reader_resp.status(), 200);
    assert_eq!(
        reader_resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok()),
        Some("text/html; charset=utf-8")
    );
    assert_eq!(
        reader_resp
            .headers()
            .get("x-frame-options")
            .and_then(|v| v.to_str().ok()),
        Some("DENY")
    );
    assert_eq!(
        reader_resp
            .headers()
            .get("content-security-policy")
            .and_then(|v| v.to_str().ok()),
        Some("frame-ancestors 'none'")
    );
    let reader_html = reader_resp.text().await.unwrap();
    assert!(reader_html.contains("<!DOCTYPE html>"));
    assert!(reader_html.contains("openPopover"));
    assert!(
        reader_html.contains(r#"<div class="outline-error-card hidden" id="outlineError" role="alert"></div>"#)
    );
    assert!(!reader_html.contains(r#"<li class="outline-error-card" role="alert">"#));

    let disc = client
        .get(format!("{base}/.well-known/mcp.json"))
        .send()
        .await
        .unwrap();
    assert_eq!(disc.status(), 200);
    let disc_json = read_json(disc).await;
    assert_eq!(disc_json["transports"]["streamableHttp"], json!("/mcp"));
    assert_eq!(disc_json["auth"]["type"], json!("bearer_or_api_key"));

    // 2. CORS preflight OPTIONS
    let opts_resp = client
        .request(reqwest::Method::OPTIONS, format!("{base}/mcp"))
        .header("Origin", "http://localhost:8080")
        .send()
        .await
        .unwrap();
    assert_eq!(opts_resp.status(), 204);
    assert_eq!(
        opts_resp.headers()["access-control-allow-origin"],
        "http://localhost:8080"
    );
    assert!(
        opts_resp
            .headers()
            .get("access-control-expose-headers")
            .unwrap()
            .to_str()
            .unwrap()
            .contains("Mcp-Session-Id")
    );
    let origin_denied = client
        .request(reqwest::Method::OPTIONS, format!("{base}/mcp"))
        .header("Origin", "https://unconfigured.example")
        .send()
        .await
        .unwrap();
    assert_eq!(origin_denied.status(), 403);

    // Origin: null (e.g. file://) must remain rejected by default
    let null_origin_denied = post_json(
        &client,
        format!("{base}/mcp"),
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }),
    )
    .header("Origin", "null")
    .header("X-API-Key", "super-secret-yejian-key")
    .send()
    .await
    .unwrap();
    assert_eq!(null_origin_denied.status(), 403);

    let unsupported_version = post_json(
        &client,
        format!("{base}/mcp"),
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }),
    )
    .header("MCP-Protocol-Version", "2099-01-01")
    .header("X-API-Key", "super-secret-yejian-key")
    .send()
    .await
    .unwrap();
    assert_eq!(unsupported_version.status(), 400);

    // 3. Unauthorized 401 on missing / wrong token
    let unauth = post_json(
        &client,
        format!("{base}/mcp"),
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }),
    )
    .send()
    .await
    .unwrap();
    assert_eq!(unauth.status(), 401);
    let unauth_body = read_json(unauth).await;
    assert_eq!(unauth_body["error"]["code"], json!(-32001));

    let wrong = post_json(
        &client,
        format!("{base}/mcp"),
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }),
    )
    .header("Authorization", "Bearer wrong-token")
    .send()
    .await
    .unwrap();
    assert_eq!(wrong.status(), 401);

    // 4. Stateless POST /mcp with ONLY Accept: application/json + X-API-Key (Chinese gateway simulation)
    let stateless_resp = post_json(
        &client,
        format!("{base}/mcp"),
        &json!({ "jsonrpc": "2.0", "id": 42, "method": "tools/list", "params": {} }),
    )
    .header("Accept", "application/json")
    .header("X-API-Key", "super-secret-yejian-key")
    .send()
    .await
    .unwrap();
    assert_eq!(stateless_resp.status(), 200);
    let stateless_json = read_json(stateless_resp).await;
    assert_eq!(
        stateless_json["result"]["tools"].as_array().unwrap().len(),
        23
    );

    // 5. Stateful Streamable HTTP lifecycle (initialize -> call -> DELETE -> 404)
    let init_resp = post_json(
        &client,
        format!("{base}/mcp"),
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-03-26",
                "capabilities": {},
                "clientInfo": { "name": "http-test", "version": "1.0" }
            }
        }),
    )
    .header("Authorization", "Bearer super-secret-yejian-key")
    .send()
    .await
    .unwrap();
    assert_eq!(init_resp.status(), 200);
    let sid = init_resp
        .headers()
        .get("mcp-session-id")
        .expect("initialize must return Mcp-Session-Id")
        .to_str()
        .unwrap()
        .to_string();

    let call_resp = post_json(
        &client,
        format!("{base}/mcp"),
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": { "name": "yejian_pdf_info", "arguments": { "use_sample": true } }
        }),
    )
    .header("Authorization", "Bearer super-secret-yejian-key")
    .header("Mcp-Session-Id", &sid)
    .send()
    .await
    .unwrap();
    assert_eq!(call_resp.status(), 200);
    let call_json = read_json(call_resp).await;
    assert!(
        call_json["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("sample-yejian.pdf")
    );

    let del_resp = client
        .delete(format!("{base}/mcp"))
        .header("Authorization", "Bearer super-secret-yejian-key")
        .header("Mcp-Session-Id", &sid)
        .send()
        .await
        .unwrap();
    assert_eq!(del_resp.status(), 200);

    let after_del = post_json(
        &client,
        format!("{base}/mcp"),
        &json!({ "jsonrpc": "2.0", "id": 3, "method": "ping", "params": {} }),
    )
    .header("Authorization", "Bearer super-secret-yejian-key")
    .header("Mcp-Session-Id", &sid)
    .send()
    .await
    .unwrap();
    assert_eq!(after_del.status(), 404);

    // 6. Legacy SSE (/sse?api_key=... -> endpoint event -> POST /messages -> message event)
    let sse_resp = client
        .get(format!("{base}/sse?api_key=super-secret-yejian-key"))
        .send()
        .await
        .unwrap();
    assert_eq!(sse_resp.status(), 200);

    let mut stream = sse_resp.bytes_stream();
    let mut sse_buf = String::new();
    let endpoint_path = loop {
        let chunk = tokio::time::timeout(Duration::from_secs(5), stream.next())
            .await
            .expect("SSE endpoint timeout")
            .expect("SSE stream ended early")
            .expect("SSE chunk ok");
        sse_buf.push_str(&String::from_utf8_lossy(&chunk));
        if let Some(pos) = sse_buf.find("\n\n") {
            let block = sse_buf[..pos].to_string();
            sse_buf = sse_buf[pos + 2..].to_string();
            let mut ev_name = "";
            let mut ev_data = "";
            for line in block.lines() {
                if let Some(v) = line.strip_prefix("event:") {
                    ev_name = v.trim();
                } else if let Some(v) = line.strip_prefix("data:") {
                    ev_data = v.trim();
                }
            }
            if ev_name == "endpoint" && !ev_data.is_empty() {
                break ev_data.to_string();
            }
        }
    };
    assert!(
        endpoint_path.starts_with("/messages?sessionId=")
            && endpoint_path.contains("api_key=super-secret-yejian-key"),
        "Unexpected SSE endpoint event: {endpoint_path}"
    );

    let post_msg = post_json(
        &client,
        format!("{base}{endpoint_path}"),
        &json!({
            "jsonrpc": "2.0",
            "id": 77,
            "method": "tools/call",
            "params": { "name": "yejian_list_themes", "arguments": { "group": "gradient" } }
        }),
    )
    .send()
    .await
    .unwrap();
    assert_eq!(post_msg.status(), 202);

    let sse_reply = loop {
        if let Some(pos) = sse_buf.find("\n\n") {
            let block = sse_buf[..pos].to_string();
            sse_buf = sse_buf[pos + 2..].to_string();
            let mut ev_name = "";
            let mut ev_data = "";
            for line in block.lines() {
                if let Some(v) = line.strip_prefix("event:") {
                    ev_name = v.trim();
                } else if let Some(v) = line.strip_prefix("data:") {
                    ev_data = v.trim();
                }
            }
            if ev_name == "message" && !ev_data.is_empty() {
                break ev_data.to_string();
            }
        }
        let chunk = tokio::time::timeout(Duration::from_secs(5), stream.next())
            .await
            .expect("SSE message timeout")
            .expect("SSE stream ended before message")
            .expect("SSE chunk ok");
        sse_buf.push_str(&String::from_utf8_lossy(&chunk));
    };

    let sse_json: Value = serde_json::from_str(&sse_reply).expect("valid JSON-RPC over SSE");
    assert_eq!(sse_json["id"], json!(77));
    assert!(
        sse_json["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("night_voyage")
    );

    drop(stream);
    running.shutdown().await;
}

#[tokio::test]
async fn http_reader_route_respects_app_html_override() {
    let tmp = TempDir::new().unwrap();
    let custom_html_path = tmp.path().join("custom-reader.html");
    let custom_html = "<!DOCTYPE html><html><body>custom-yejian-reader-override</body></html>";
    fs::write(&custom_html_path, custom_html).unwrap();

    let mut cfg = ServerConfig::for_testing(tmp.path().join("data"));
    cfg.port = 0;
    cfg.app_html_path = Some(custom_html_path);

    let mcp = Arc::new(McpServer::new(cfg));
    let running = start_http_server(mcp).await.expect("start axum server");
    let client = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("http client");

    let resp = client
        .get(format!("{}/reader", running.url))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    assert_eq!(
        resp.headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok()),
        Some("text/html; charset=utf-8")
    );
    assert_eq!(resp.text().await.unwrap(), custom_html);

    running.shutdown().await;
}

#[tokio::test]
async fn live_http_and_sse_session_limits_enforced() {
    let tmp = TempDir::new().unwrap();
    let mut cfg = ServerConfig::for_testing(tmp.path().to_path_buf());
    cfg.port = 0;
    cfg.http_mode = HttpSessionMode::Auto;
    cfg.max_sessions = 2;

    let mcp = Arc::new(McpServer::new(cfg));
    let running = start_http_server(mcp).await.expect("start axum server");
    let base = running.url.clone();
    let client = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("http client");

    let init_body = |id: i64| {
        serde_json::to_vec(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-03-26",
                "capabilities": {},
                "clientInfo": { "name": "limit-test", "version": "1.0" }
            }
        }))
        .unwrap()
    };

    // 1. Streamable HTTP: first 2 initialize requests succeed, 3rd returns 503 JSON-RPC error
    let mut sids = Vec::new();
    for id in 1..=2 {
        let resp = client
            .post(format!("{base}/mcp"))
            .header("Content-Type", "application/json")
            .header("Accept", "application/json")
            .body(init_body(id))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        let sid = resp
            .headers()
            .get("mcp-session-id")
            .expect("Mcp-Session-Id header")
            .to_str()
            .unwrap()
            .to_string();
        sids.push(sid);
    }

    let overflow_resp = client
        .post(format!("{base}/mcp"))
        .header("Content-Type", "application/json")
        .header("Accept", "application/json")
        .body(init_body(3))
        .send()
        .await
        .unwrap();
    assert_eq!(overflow_resp.status(), 503);
    let overflow_json: Value =
        serde_json::from_slice(&overflow_resp.bytes().await.unwrap()).unwrap();
    assert_eq!(overflow_json["jsonrpc"], json!("2.0"));
    assert_eq!(overflow_json["id"], json!(3));
    assert_eq!(overflow_json["error"]["code"], json!(-32000));

    let health: Value = serde_json::from_slice(
        &client
            .get(format!("{base}/health"))
            .send()
            .await
            .unwrap()
            .bytes()
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(health["activeSessions"]["streamable"], json!(2));

    // Delete one session -> next initialize succeeds again
    let del = client
        .delete(format!("{base}/mcp"))
        .header("Mcp-Session-Id", &sids[0])
        .send()
        .await
        .unwrap();
    assert_eq!(del.status(), 200);

    let recovered = client
        .post(format!("{base}/mcp"))
        .header("Content-Type", "application/json")
        .header("Accept", "application/json")
        .body(init_body(4))
        .send()
        .await
        .unwrap();
    assert_eq!(recovered.status(), 200);

    // 2. Legacy SSE: first 2 GET /sse connections succeed, 3rd returns 503
    let sse1 = client.get(format!("{base}/sse")).send().await.unwrap();
    assert_eq!(sse1.status(), 200);
    let mut sse1_stream = sse1.bytes_stream();
    let _ = tokio::time::timeout(Duration::from_secs(5), sse1_stream.next())
        .await
        .expect("sse1 endpoint event");

    let sse2 = client.get(format!("{base}/sse")).send().await.unwrap();
    assert_eq!(sse2.status(), 200);
    let mut sse2_stream = sse2.bytes_stream();
    let _ = tokio::time::timeout(Duration::from_secs(5), sse2_stream.next())
        .await
        .expect("sse2 endpoint event");

    let sse_overflow = client.get(format!("{base}/sse")).send().await.unwrap();
    assert_eq!(sse_overflow.status(), 503);

    // Drop one SSE stream -> once server detects disconnect and cleans up, a new GET /sse succeeds
    drop(sse1_stream);
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let health: Value = serde_json::from_slice(
                &client
                    .get(format!("{base}/health"))
                    .send()
                    .await
                    .unwrap()
                    .bytes()
                    .await
                    .unwrap(),
            )
            .unwrap();
            if health["activeSessions"]["sse"].as_u64() == Some(1) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("SSE session count should drop after client disconnect");

    let sse3 = client.get(format!("{base}/sse")).send().await.unwrap();
    assert_eq!(sse3.status(), 200);

    drop(sse2_stream);
    drop(sse3);
    running.shutdown().await;
}

#[tokio::test]
async fn stateless_http_mode_unaffected_by_session_cap() {
    let tmp = TempDir::new().unwrap();
    let mut cfg = ServerConfig::for_testing(tmp.path().to_path_buf());
    cfg.port = 0;
    cfg.http_mode = HttpSessionMode::Stateless;
    cfg.max_sessions = 1;

    let mcp = Arc::new(McpServer::new(cfg));
    let running = start_http_server(mcp).await.expect("start axum server");
    let base = running.url.clone();
    let client = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("http client");

    for id in 1..=3 {
        let resp = client
            .post(format!("{base}/mcp"))
            .header("Content-Type", "application/json")
            .header("Accept", "application/json")
            .body(
                serde_json::to_vec(&json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "method": "initialize",
                    "params": {
                        "protocolVersion": "2025-03-26",
                        "capabilities": {},
                        "clientInfo": { "name": "stateless-test", "version": "1.0" }
                    }
                }))
                .unwrap(),
            )
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        assert!(resp.headers().get("mcp-session-id").is_none());
    }

    running.shutdown().await;
}

// =============================================================================
// 5. Security Guardrails (YEJIAN_ALLOWED_DIRS, SSRF, %PDF- magic header)
// =============================================================================
#[tokio::test]
async fn security_guardrails_test() {
    let tmp = TempDir::new().unwrap();
    let allowed = tmp.path().join("allowed");
    let forbidden = tmp.path().join("forbidden");
    fs::create_dir_all(&allowed).unwrap();
    fs::create_dir_all(&forbidden).unwrap();

    let outside_pdf = forbidden.join("secret.pdf");
    fs::write(&outside_pdf, EMBEDDED_SAMPLE_PDF).unwrap();

    let bad_pdf = allowed.join("not-a-pdf.pdf");
    fs::write(&bad_pdf, b"<html>not a pdf</html>").unwrap();

    let mut cfg = ServerConfig::for_testing(tmp.path().join("data"));
    cfg.allowed_dirs = vec![allowed.clone()];
    let server = McpServer::new(cfg);

    // Path outside YEJIAN_ALLOWED_DIRS blocked cleanly (isError: true, never panics)
    let denied = rpc_call(
        &server,
        1,
        "tools/call",
        json!({
            "name": "yejian_pdf_info",
            "arguments": { "file_path": outside_pdf.to_str().unwrap() }
        }),
    )
    .await;
    assert_eq!(denied["result"]["isError"], json!(true));

    // Invalid %PDF- header rejected
    let invalid_hdr = rpc_call(
        &server,
        2,
        "tools/call",
        json!({
            "name": "yejian_pdf_info",
            "arguments": { "file_path": bad_pdf.to_str().unwrap() }
        }),
    )
    .await;
    assert_eq!(invalid_hdr["result"]["isError"], json!(true));

    // SSRF localhost, cloud metadata, and transition/reserved IPv6 blocked
    for blocked_url in [
        "http://127.0.0.1:9999/secret.pdf",
        "http://169.254.169.254/latest/meta-data/",
        "file:///etc/passwd",
        "http://[64:ff9b::7f00:1]:1/canary.pdf",
        "http://[64:ff9b:1::1]:1/canary.pdf",
        "http://[fec0::1]:1/canary.pdf",
        "http://[2002:7f00:0001::]:1/canary.pdf",
        "http://[2001::1]:1/canary.pdf",
        "http://[2001:db8::1]:1/canary.pdf",
    ] {
        let ssrf = rpc_call(
            &server,
            3,
            "tools/call",
            json!({
                "name": "yejian_pdf_info",
                "arguments": { "pdf_url": blocked_url }
            }),
        )
        .await;
        assert_eq!(
            ssrf["result"]["isError"],
            json!(true),
            "URL {blocked_url} must be blocked"
        );
        if blocked_url.contains('[') {
            let text = ssrf["result"]["content"][0]["text"]
                .as_str()
                .unwrap_or_default();
            assert!(
                text.contains("Blocked private/reserved IP"),
                "URL {blocked_url} expected 'Blocked private/reserved IP', got: {text}"
            );
        }
    }
}

#[tokio::test]
async fn ssrf_ignores_http_proxy_when_private_urls_disallowed() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::net::TcpListener;

    let tmp = TempDir::new().unwrap();
    let proxy_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy_port = proxy_listener.local_addr().unwrap().port();
    let proxy_hits = Arc::new(AtomicUsize::new(0));
    let proxy_hits_clone = Arc::clone(&proxy_hits);

    let proxy_task = tokio::spawn(async move {
        while let Ok((mut stream, _)) = proxy_listener.accept().await {
            proxy_hits_clone.fetch_add(1, Ordering::SeqCst);
            let _ = stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 15\r\n\r\n%PDF-1.7\n%%EOF\n")
                .await;
        }
    });

    let proxy_url = format!("http://127.0.0.1:{proxy_port}");
    let bin_path = env!("CARGO_BIN_EXE_yejian-pdf-mcp");
    let mut child = Command::new(bin_path)
        .args(["--stdio", "--data-dir"])
        .arg(tmp.path())
        .env("YEJIAN_ALLOW_REMOTE_URL", "true")
        .env("YEJIAN_ALLOW_PRIVATE_URLS", "false")
        .env("HTTP_PROXY", &proxy_url)
        .env("HTTPS_PROXY", &proxy_url)
        .env("ALL_PROXY", &proxy_url)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn yejian-pdf-mcp binary");

    let mut stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let mut reader = BufReader::new(stdout).lines();

    let call_req = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": {
            "name": "yejian_pdf_info",
            "arguments": { "pdf_url": "http://93.184.216.34:1/canary.pdf" }
        }
    });
    stdin
        .write_all(format!("{call_req}\n").as_bytes())
        .await
        .unwrap();
    stdin.flush().await.unwrap();

    // Wait briefly for either a direct-connect error response or timeout; if HTTP_PROXY
    // were honored, the local proxy listener would be hit almost instantaneously.
    if let Ok(Ok(Some(line))) =
        tokio::time::timeout(Duration::from_secs(3), reader.next_line()).await
    {
        let resp: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(resp["result"]["isError"], json!(true));
    }

    let _ = child.kill().await;
    proxy_task.abort();

    assert_eq!(
        proxy_hits.load(Ordering::SeqCst),
        0,
        "Local HTTP_PROXY listener must NOT receive requests when allow_private_urls=false"
    );
}

// =============================================================================
// 6. CLI Doctor, Print-Config (all 17 platforms + all), and Native Toolkit CLI
// =============================================================================
#[test]
fn cli_doctor_print_config_and_toolkit_test() {
    let tmp = TempDir::new().unwrap();
    let cfg = ServerConfig::for_testing(tmp.path().to_path_buf());

    // Doctor checks
    let report = run_doctor_checks(&cfg);
    assert!(report.all_ok, "Doctor checks failed: {:?}", report.checks);

    // print-config for all 17 platforms + all
    assert_eq!(ALL_PLATFORMS.len(), 17);
    for platform in ALL_PLATFORMS {
        let snippet = build_config_snippet(platform, Some("/usr/local/bin/yejian-pdf-mcp"))
            .unwrap_or_else(|e| panic!("print-config failed for {platform}: {e}"));
        assert!(
            snippet.contains("yejian-pdf-mcp"),
            "Snippet for {platform} missing native binary reference"
        );
        assert!(
            !snippet.contains("dist/cli.js"),
            "Snippet for {platform} still references legacy Node dist/cli.js"
        );
    }
    let all_out = build_config_snippet("all", Some("/usr/local/bin/yejian-pdf-mcp")).unwrap();
    assert!(all_out.contains("===== antigravity ====="));
    assert!(all_out.contains("===== cherry-studio ====="));

    // Native toolkit CLI commands
    let pdf_path = tmp.path().join("cli-sample.pdf");
    fs::write(&pdf_path, EMBEDDED_SAMPLE_PDF).unwrap();

    let insp_out = run_toolkit_command(ToolkitCommand::Inspect {
        input: pdf_path.clone(),
    })
    .unwrap();
    let insp_json: Value = serde_json::from_str(&insp_out).unwrap();
    assert_eq!(insp_json["pageCount"], json!(3));
    let expected_sha = insp_json["sha256"].as_str().unwrap().to_string();

    let verify_out = run_toolkit_command(ToolkitCommand::VerifySha256 {
        input: pdf_path.clone(),
        expected: Some(expected_sha),
    })
    .unwrap();
    let verify_json: Value = serde_json::from_str(&verify_out).unwrap();
    assert_eq!(verify_json["verified"], json!(true));

    let rendered_png = tmp.path().join("cli-render.png");
    let render_out = run_toolkit_command(ToolkitCommand::Render {
        input: pdf_path,
        output: rendered_png.clone(),
        page: 1,
        zoom: 100,
        dpr: 2.0,
        background: "rice_paper".to_string(),
        paper_ink: "eye_care".to_string(),
        preserve_images: true,
        rotation: 0,
        password: None,
    })
    .unwrap();
    let render_json: Value = serde_json::from_str(&render_out).unwrap();
    assert!(Path::new(&rendered_png).is_file());
    assert!(render_json["width"].as_u64().unwrap() > 1100);
}

// =============================================================================
// 7. Non-Loopback HTTP Hardening, Allowlist Enforcement & Dockerfile Defaults
// =============================================================================
#[tokio::test]
async fn non_loopback_http_startup_refusal_subprocess_test() {
    let tmp = TempDir::new().unwrap();
    let bin_path = env!("CARGO_BIN_EXE_yejian-pdf-mcp");

    // 1. Unauthenticated 0.0.0.0 without YEJIAN_MCP_API_KEY must exit non-zero before listening
    let out_no_key = Command::new(bin_path)
        .env_remove("YEJIAN_MCP_API_KEY")
        .env_remove("YEJIAN_ALLOWED_DIRS")
        .env_remove("YEJIAN_MCP_ALLOWED_ORIGINS")
        .env_remove("YEJIAN_ALLOW_UNAUTHENTICATED_NON_LOOPBACK")
        .env_remove("YEJIAN_ALLOW_UNRESTRICTED_NON_LOOPBACK_DIRS")
        .args([
            "--transport",
            "http",
            "--host",
            "0.0.0.0",
            "--port",
            "0",
            "--data-dir",
        ])
        .arg(tmp.path())
        .output()
        .await
        .expect("run yejian-pdf-mcp without API key");

    assert!(
        !out_no_key.status.success(),
        "Expected non-zero exit when starting HTTP on 0.0.0.0 without YEJIAN_MCP_API_KEY"
    );
    let stderr_no_key = String::from_utf8_lossy(&out_no_key.stderr);
    assert!(
        stderr_no_key.contains("YEJIAN_MCP_API_KEY"),
        "Expected actionable error mentioning YEJIAN_MCP_API_KEY, got: {stderr_no_key}"
    );

    // 2. Authenticated 0.0.0.0 without YEJIAN_ALLOWED_DIRS must exit non-zero and not leak secret
    let secret = "yejian-super-secret-do-not-print";
    let out_no_dirs = Command::new(bin_path)
        .env_remove("YEJIAN_MCP_API_KEY")
        .env_remove("YEJIAN_ALLOWED_DIRS")
        .env_remove("YEJIAN_MCP_ALLOWED_ORIGINS")
        .env_remove("YEJIAN_ALLOW_UNAUTHENTICATED_NON_LOOPBACK")
        .env_remove("YEJIAN_ALLOW_UNRESTRICTED_NON_LOOPBACK_DIRS")
        .args([
            "--transport",
            "http",
            "--host",
            "0.0.0.0",
            "--port",
            "0",
            "--api-key",
            secret,
            "--data-dir",
        ])
        .arg(tmp.path())
        .output()
        .await
        .expect("run yejian-pdf-mcp without YEJIAN_ALLOWED_DIRS");

    assert!(
        !out_no_dirs.status.success(),
        "Expected non-zero exit when starting HTTP on 0.0.0.0 without YEJIAN_ALLOWED_DIRS"
    );
    let stderr_no_dirs = String::from_utf8_lossy(&out_no_dirs.stderr);
    assert!(
        stderr_no_dirs.contains("YEJIAN_ALLOWED_DIRS"),
        "Expected actionable error mentioning YEJIAN_ALLOWED_DIRS, got: {stderr_no_dirs}"
    );
    assert!(
        !stderr_no_dirs.contains(secret),
        "Startup error must never print secret values"
    );
}

#[tokio::test]
async fn non_loopback_http_auth_and_allowlist_enforcement_test() {
    let tmp = TempDir::new().unwrap();
    let allowed = tmp.path().join("allowed");
    let outside = tmp.path().join("outside");
    fs::create_dir_all(&allowed).unwrap();
    fs::create_dir_all(&outside).unwrap();

    // Direct start_http_server must fail closed on 0.0.0.0 without key or allowed_dirs
    let mut missing_key_cfg = ServerConfig::for_testing(tmp.path().join("data1"));
    missing_key_cfg.host = "0.0.0.0".to_string();
    let err = start_http_server(Arc::new(McpServer::new(missing_key_cfg)))
        .await
        .err()
        .expect("start_http_server must reject unauthenticated 0.0.0.0");
    assert!(err.to_string().contains("YEJIAN_MCP_API_KEY"));

    let mut missing_dirs_cfg = ServerConfig::for_testing(tmp.path().join("data2"));
    missing_dirs_cfg.host = "0.0.0.0".to_string();
    missing_dirs_cfg.api_key = Some("valid-key".to_string());
    let err = start_http_server(Arc::new(McpServer::new(missing_dirs_cfg)))
        .await
        .err()
        .expect("start_http_server must reject 0.0.0.0 without allowed_dirs");
    assert!(err.to_string().contains("YEJIAN_ALLOWED_DIRS"));

    // Start properly hardened 0.0.0.0 server with both API key and allowed_dirs
    let mut hardened_cfg = ServerConfig::for_testing(tmp.path().join("data3"));
    hardened_cfg.host = "0.0.0.0".to_string();
    hardened_cfg.port = 0;
    hardened_cfg.api_key = Some("hardened-secret".to_string());
    hardened_cfg.allowed_dirs = vec![allowed.clone()];

    let running = start_http_server(Arc::new(McpServer::new(hardened_cfg)))
        .await
        .expect("hardened 0.0.0.0 server should start");
    let base = running.url.clone();
    let client = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("http client");

    let canary_outside = outside.join("canary.md");
    let canary_inside = allowed.join("allowed-export.md");

    let export_outside_body = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": {
            "name": "yejian_bookmarks_notes",
            "arguments": {
                "action": "export_markdown",
                "doc_key": "security-canary",
                "output_path": canary_outside.to_str().unwrap()
            }
        }
    });

    // 1. Unauthenticated POST /mcp is rejected with 401 and does not write canary
    let unauth_mcp = client
        .post(format!("{base}/mcp"))
        .header("Content-Type", "application/json")
        .body(serde_json::to_vec(&export_outside_body).unwrap())
        .send()
        .await
        .unwrap();
    assert_eq!(unauth_mcp.status(), 401);
    assert!(!canary_outside.exists());

    // 2. Unauthenticated GET /sse is rejected with 401
    let unauth_sse = client.get(format!("{base}/sse")).send().await.unwrap();
    assert_eq!(unauth_sse.status(), 401);

    // 3. Authenticated POST /mcp targeting outside allowed_dirs is denied and does not write canary
    let auth_outside = client
        .post(format!("{base}/mcp"))
        .header("Content-Type", "application/json")
        .header("Authorization", "Bearer hardened-secret")
        .body(serde_json::to_vec(&export_outside_body).unwrap())
        .send()
        .await
        .unwrap();
    assert_eq!(auth_outside.status(), 200);
    let auth_outside_json: Value =
        serde_json::from_slice(&auth_outside.bytes().await.unwrap()).unwrap();
    assert_eq!(auth_outside_json["result"]["isError"], json!(true));
    assert!(!canary_outside.exists());

    // 4. Authenticated POST /mcp targeting inside allowed_dirs succeeds
    let export_inside_body = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/call",
        "params": {
            "name": "yejian_bookmarks_notes",
            "arguments": {
                "action": "export_markdown",
                "doc_key": "security-canary",
                "output_path": canary_inside.to_str().unwrap()
            }
        }
    });
    let auth_inside = client
        .post(format!("{base}/mcp"))
        .header("Content-Type", "application/json")
        .header("Authorization", "Bearer hardened-secret")
        .body(serde_json::to_vec(&export_inside_body).unwrap())
        .send()
        .await
        .unwrap();
    assert_eq!(auth_inside.status(), 200);
    let auth_inside_json: Value =
        serde_json::from_slice(&auth_inside.bytes().await.unwrap()).unwrap();
    assert_ne!(auth_inside_json["result"]["isError"], json!(true));
    assert!(canary_inside.is_file());

    // 5. Authenticated GET /sse + POST /messages also enforces allowlist
    let sse_resp = client
        .get(format!("{base}/sse?api_key=hardened-secret"))
        .send()
        .await
        .unwrap();
    assert_eq!(sse_resp.status(), 200);

    let mut stream = sse_resp.bytes_stream();
    let mut sse_buf = String::new();
    let endpoint_path = loop {
        let chunk = tokio::time::timeout(Duration::from_secs(5), stream.next())
            .await
            .expect("SSE endpoint timeout")
            .expect("SSE stream ended")
            .expect("SSE chunk ok");
        sse_buf.push_str(&String::from_utf8_lossy(&chunk));
        if let Some(pos) = sse_buf.find("\n\n") {
            let block = sse_buf[..pos].to_string();
            sse_buf = sse_buf[pos + 2..].to_string();
            let mut ev_name = "";
            let mut ev_data = "";
            for line in block.lines() {
                if let Some(v) = line.strip_prefix("event:") {
                    ev_name = v.trim();
                } else if let Some(v) = line.strip_prefix("data:") {
                    ev_data = v.trim();
                }
            }
            if ev_name == "endpoint" && !ev_data.is_empty() {
                break ev_data.to_string();
            }
        }
    };

    let post_msg = client
        .post(format!("{base}{endpoint_path}"))
        .header("Content-Type", "application/json")
        .body(serde_json::to_vec(&export_outside_body).unwrap())
        .send()
        .await
        .unwrap();
    assert_eq!(post_msg.status(), 202);

    let sse_reply = loop {
        if let Some(pos) = sse_buf.find("\n\n") {
            let block = sse_buf[..pos].to_string();
            sse_buf = sse_buf[pos + 2..].to_string();
            let mut ev_name = "";
            let mut ev_data = "";
            for line in block.lines() {
                if let Some(v) = line.strip_prefix("event:") {
                    ev_name = v.trim();
                } else if let Some(v) = line.strip_prefix("data:") {
                    ev_data = v.trim();
                }
            }
            if ev_name == "message" && !ev_data.is_empty() {
                break ev_data.to_string();
            }
        }
        let chunk = tokio::time::timeout(Duration::from_secs(5), stream.next())
            .await
            .expect("SSE message timeout")
            .expect("SSE stream ended before message")
            .expect("SSE chunk ok");
        sse_buf.push_str(&String::from_utf8_lossy(&chunk));
    };
    let sse_json: Value = serde_json::from_str(&sse_reply).unwrap();
    assert_eq!(sse_json["result"]["isError"], json!(true));
    assert!(!canary_outside.exists());

    drop(stream);
    running.shutdown().await;
}

#[tokio::test]
async fn loopback_http_startup_compatibility_test() {
    let tmp = TempDir::new().unwrap();
    for host in ["127.0.0.1", "localhost"] {
        let mut cfg = ServerConfig::for_testing(tmp.path().join(host));
        cfg.host = host.to_string();
        cfg.port = 0;
        // api_key is None and allowed_dirs is empty
        let running = start_http_server(Arc::new(McpServer::new(cfg)))
            .await
            .unwrap_or_else(|e| panic!("Loopback host {host} should start cleanly: {e}"));

        let client = reqwest::Client::builder()
            .no_proxy()
            .build()
            .expect("http client");
        let health = client
            .get(format!("{}/health", running.url))
            .send()
            .await
            .unwrap();
        assert_eq!(health.status(), 200);
        running.shutdown().await;
    }
}

#[test]
fn dockerfile_hardens_allowed_dirs_and_pdfium_lib_ownership() {
    let dockerfile_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join("mcp/Dockerfile");
    let content = fs::read_to_string(&dockerfile_path)
        .unwrap_or_else(|e| panic!("Failed to read {}: {e}", dockerfile_path.display()));

    assert!(
        content.contains("YEJIAN_ALLOWED_DIRS=/data/pdfs"),
        "mcp/Dockerfile must set YEJIAN_ALLOWED_DIRS=/data/pdfs by default"
    );
    assert!(
        !content.contains("chown -R yejian:yejian /data /app /usr/local/lib/yejian"),
        "mcp/Dockerfile must not chown /usr/local/lib/yejian to yejian:yejian"
    );
    assert!(
        content.contains("chown root:root /usr/local/lib/yejian"),
        "mcp/Dockerfile must keep /usr/local/lib/yejian owned by root:root"
    );
    assert!(
        content.contains("chmod 0755 /usr/local/lib/yejian"),
        "mcp/Dockerfile must set mode 0755 on /usr/local/lib/yejian"
    );
    assert!(
        content.contains("chmod 0644 /usr/local/lib/yejian/libpdfium.so"),
        "mcp/Dockerfile must set mode 0644 on libpdfium.so"
    );
}

#[tokio::test]
async fn mcp_enforces_page_range_and_split_limits() {
    let tmp = TempDir::new().unwrap();
    let mut cfg = ServerConfig::for_testing(tmp.path().to_path_buf());
    cfg.allowed_dirs = vec![tmp.path().to_path_buf()];
    let server = McpServer::new(cfg);

    // Oversized visited_pages in yejian_reading_stats must be rejected (not expanded or silently ignored)
    let resp = rpc_call(
        &server,
        1,
        "tools/call",
        json!({
            "name": "yejian_reading_stats",
            "arguments": {
                "action": "record_session",
                "doc_key": "dos-check",
                "total_pages": 100000,
                "visited_pages": "1-100000"
            }
        }),
    )
    .await;
    assert_eq!(resp["result"]["isError"], json!(true));
    let err_text = resp["result"]["content"][0]["text"].as_str().unwrap_or("");
    assert!(
        err_text.contains("visited_pages") || err_text.contains("maximum allowed"),
        "Expected clear validation error for oversized visited_pages, got: {err_text}"
    );
    assert!(
        server.stats_store.get_book_stats("dos-check").is_none(),
        "Rejected record_session must not persist book stats"
    );

    // Valid visited_pages within the per-session limit still succeeds
    let ok_res = call_tool_ok(
        &server,
        "yejian_reading_stats",
        json!({
            "action": "record_session",
            "doc_key": "valid-book",
            "total_pages": 20,
            "start_page": 1,
            "end_page": 5,
            "visited_pages": "1-3,5,10-8"
        }),
    )
    .await;
    let ok_json: Value =
        serde_json::from_str(ok_res["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(ok_json["recorded"], json!(true));
    assert_eq!(ok_json["session"]["pagesRead"], json!(7));

    // Excessive semicolon-separated split ranges in yejian_pdf_toolkit must be rejected
    let sample_path = tmp.path().join("sample.pdf");
    fs::write(&sample_path, EMBEDDED_SAMPLE_PDF).unwrap();
    let split_dir = tmp.path().join("split-out");
    let too_many_ranges = std::iter::repeat_n("1", yejian_core::MAX_SPLIT_RANGES + 1)
        .collect::<Vec<_>>()
        .join(";");
    let split_resp = rpc_call(
        &server,
        2,
        "tools/call",
        json!({
            "name": "yejian_pdf_toolkit",
            "arguments": {
                "action": "split",
                "file_path": sample_path.to_str().unwrap(),
                "output_dir": split_dir.to_str().unwrap(),
                "split_mode": "ranges",
                "pages": too_many_ranges
            }
        }),
    )
    .await;
    assert_eq!(split_resp["result"]["isError"], json!(true));
    let split_err = split_resp["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or("");
    assert!(
        split_err.contains("maximum allowed"),
        "Expected clear validation error for excessive split ranges, got: {split_err}"
    );
}

// =============================================================================
// 8. Transparent Source-Keyed Caching Regression Suite
// =============================================================================
#[tokio::test]
async fn core_tools_five_step_sequence_and_batch_cache_reuse() {
    let tmp = TempDir::new().unwrap();
    let pdf_path = tmp.path().join("workflow.pdf");
    fs::write(&pdf_path, EMBEDDED_SAMPLE_PDF).unwrap();
    let path_str = pdf_path.to_str().unwrap();

    // 1) Sequential 5-tool workflow on the same local PDF -> 1 miss, 4 hits
    let server = McpServer::new(ServerConfig::for_testing(tmp.path().join("data-seq")));
    call_tool_ok(&server, "yejian_pdf_info", json!({ "file_path": path_str })).await;
    call_tool_ok(
        &server,
        "yejian_get_outline",
        json!({ "file_path": path_str }),
    )
    .await;
    call_tool_ok(
        &server,
        "yejian_search_pdf",
        json!({ "file_path": path_str, "query": "Yejian" }),
    )
    .await;
    call_tool_ok(
        &server,
        "yejian_read_pages",
        json!({ "file_path": path_str, "start_page": 1, "end_page": 2 }),
    )
    .await;
    call_tool_ok(
        &server,
        "yejian_render_page",
        json!({ "file_path": path_str, "page": 1, "dpr": 1.0 }),
    )
    .await;

    assert_eq!(
        server.open_doc_cache.stats(),
        CacheStats { hits: 4, misses: 1 },
        "5-tool sequence on the same PDF must record 1 cache miss and 4 cache hits"
    );

    // 2) Remaining 2 core PDF tools (all 7 core PDF handlers wired) -> 2 more hits (1 miss, 6 hits total)
    call_tool_ok(
        &server,
        "yejian_render_thumbnails",
        json!({ "file_path": path_str, "start_page": 1, "end_page": 2, "dpr": 1.0 }),
    )
    .await;
    call_tool_ok(
        &server,
        "yejian_export_reader_html",
        json!({ "file_path": path_str, "start_page": 1, "end_page": 1, "dpr": 1.0 }),
    )
    .await;

    assert_eq!(
        server.open_doc_cache.stats(),
        CacheStats { hits: 6, misses: 1 },
        "All 7 core PDF handlers must reuse OpenDocCache (1 miss, 6 hits)"
    );
    assert_eq!(server.open_doc_cache.len().await, 1);

    // 3) 5-item JSON-RPC batch on the same PDF -> 1 miss, 4 hits
    let batch_server = McpServer::new(ServerConfig::for_testing(tmp.path().join("data-batch")));
    let batch_payload = json!([
        {
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": "yejian_pdf_info", "arguments": { "file_path": path_str } }
        },
        {
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": { "name": "yejian_get_outline", "arguments": { "file_path": path_str } }
        },
        {
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": { "name": "yejian_search_pdf", "arguments": { "file_path": path_str, "query": "Yejian" } }
        },
        {
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": { "name": "yejian_read_pages", "arguments": { "file_path": path_str, "start_page": 1, "end_page": 2 } }
        },
        {
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": { "name": "yejian_render_page", "arguments": { "file_path": path_str, "page": 1, "dpr": 1.0 } }
        }
    ]);
    let batch_resp = batch_server
        .handle_jsonrpc_value(batch_payload)
        .await
        .expect("batch response");
    let items = batch_resp.as_array().expect("batch array response");
    assert_eq!(items.len(), 5);
    for item in items {
        assert!(item.get("error").is_none(), "batch item error: {item}");
        assert_ne!(
            item["result"].get("isError").and_then(Value::as_bool),
            Some(true),
            "batch item isError=true: {item}"
        );
    }
    assert_eq!(
        batch_server.open_doc_cache.stats(),
        CacheStats { hits: 4, misses: 1 },
        "5-item JSON-RPC batch on the same PDF must record 1 cache miss and 4 cache hits"
    );

    // 4) Embedded sample PDF also reuses cache across core tools
    let sample_server = McpServer::new(ServerConfig::for_testing(tmp.path().join("data-sample")));
    call_tool_ok(
        &sample_server,
        "yejian_pdf_info",
        json!({ "use_sample": true }),
    )
    .await;
    call_tool_ok(
        &sample_server,
        "yejian_get_outline",
        json!({ "use_sample": true }),
    )
    .await;
    call_tool_ok(
        &sample_server,
        "yejian_read_pages",
        json!({ "use_sample": true, "start_page": 1, "end_page": 1 }),
    )
    .await;
    assert_eq!(
        sample_server.open_doc_cache.stats(),
        CacheStats { hits: 2, misses: 1 }
    );
}

#[tokio::test]
async fn local_file_modification_invalidates_source_cache() {
    let tmp = TempDir::new().unwrap();
    let pdf_path = tmp.path().join("mutable.pdf");
    let single_page_path = tmp.path().join("one-page.pdf");
    fs::write(&pdf_path, EMBEDDED_SAMPLE_PDF).unwrap();

    let server = McpServer::new(ServerConfig::for_testing(tmp.path().join("data")));
    let path_str = pdf_path.to_str().unwrap();

    // First load -> 3 pages (miss)
    let info1 = call_tool_ok(&server, "yejian_pdf_info", json!({ "file_path": path_str })).await;
    let info1_json: Value =
        serde_json::from_str(info1["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(info1_json["pageCount"], json!(3));
    assert_eq!(
        server.open_doc_cache.stats(),
        CacheStats { hits: 0, misses: 1 }
    );

    // Second load without modification -> cache hit
    let info2 = call_tool_ok(&server, "yejian_pdf_info", json!({ "file_path": path_str })).await;
    let info2_json: Value =
        serde_json::from_str(info2["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(info2_json["pageCount"], json!(3));
    assert_eq!(
        server.open_doc_cache.stats(),
        CacheStats { hits: 1, misses: 1 }
    );

    // Modify mtime only (same size) -> must invalidate cache and miss
    {
        let f = fs::OpenOptions::new().write(true).open(&pdf_path).unwrap();
        f.set_modified(SystemTime::now() + Duration::from_secs(5))
            .unwrap();
    }
    let _info_mtime =
        call_tool_ok(&server, "yejian_pdf_info", json!({ "file_path": path_str })).await;
    assert_eq!(
        server.open_doc_cache.stats(),
        CacheStats { hits: 1, misses: 2 },
        "Changing mtime must invalidate cached entry"
    );

    // Replace file on disk with a 1-page PDF extracted by yejian_pdf_toolkit -> must reload with 1 page
    call_tool_ok(
        &server,
        "yejian_pdf_toolkit",
        json!({
            "action": "extract",
            "file_path": path_str,
            "output_path": single_page_path.to_str().unwrap(),
            "pages": "1"
        }),
    )
    .await;
    let one_page_bytes = fs::read(&single_page_path).unwrap();
    fs::write(&pdf_path, &one_page_bytes).unwrap();

    let info3 = call_tool_ok(&server, "yejian_pdf_info", json!({ "file_path": path_str })).await;
    let info3_json: Value =
        serde_json::from_str(info3["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(info3_json["pageCount"], json!(1));
    assert_eq!(
        server.open_doc_cache.stats(),
        CacheStats { hits: 1, misses: 3 },
        "Replacing file on disk must invalidate cached entry and reflect updated page count"
    );
}

#[tokio::test]
async fn encrypted_pdf_cache_key_isolates_passwords() {
    let tmp = TempDir::new().unwrap();
    let enc_path = tmp.path().join("encrypted.pdf");

    let mut doc = lopdf::Document::load_mem(EMBEDDED_SAMPLE_PDF).unwrap();
    if !doc.trailer.has(b"ID") {
        let id_bytes = b"0123456789abcdef".to_vec();
        doc.trailer.set(
            "ID",
            lopdf::Object::Array(vec![
                lopdf::Object::String(id_bytes.clone(), lopdf::StringFormat::Hexadecimal),
                lopdf::Object::String(id_bytes, lopdf::StringFormat::Hexadecimal),
            ]),
        );
    }
    let state =
        lopdf::encryption::EncryptionState::try_from(lopdf::encryption::EncryptionVersion::V2 {
            document: &doc,
            owner_password: "owner-password",
            user_password: "yejian-user-pass",
            key_length: 128,
            permissions: lopdf::encryption::Permissions::PRINTABLE,
        })
        .unwrap();
    doc.encrypt(&state).unwrap();
    doc.save(&enc_path).unwrap();

    let server = McpServer::new(ServerConfig::for_testing(tmp.path().join("data")));
    let path_str = enc_path.to_str().unwrap();

    // 1. Open with valid password -> miss, populates cache
    let ok1 = call_tool_ok(
        &server,
        "yejian_pdf_info",
        json!({ "file_path": path_str, "password": "yejian-user-pass" }),
    )
    .await;
    let ok1_json: Value =
        serde_json::from_str(ok1["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(ok1_json["pageCount"], json!(3));
    assert_eq!(
        server.open_doc_cache.stats(),
        CacheStats { hits: 0, misses: 1 }
    );

    // 2. Omit password -> must miss cache and fail with password error
    let no_pwd = rpc_call(
        &server,
        2,
        "tools/call",
        json!({
            "name": "yejian_pdf_info",
            "arguments": { "file_path": path_str }
        }),
    )
    .await;
    assert_eq!(no_pwd["result"]["isError"], json!(true));
    assert_eq!(
        server.open_doc_cache.stats(),
        CacheStats { hits: 0, misses: 2 }
    );

    // 3. Wrong password -> must miss cache and fail with password error
    let wrong_pwd = rpc_call(
        &server,
        3,
        "tools/call",
        json!({
            "name": "yejian_pdf_info",
            "arguments": { "file_path": path_str, "password": "wrong-password" }
        }),
    )
    .await;
    assert_eq!(wrong_pwd["result"]["isError"], json!(true));
    assert_eq!(
        server.open_doc_cache.stats(),
        CacheStats { hits: 0, misses: 3 }
    );

    // 4. Valid password again -> hits cache!
    call_tool_ok(
        &server,
        "yejian_read_pages",
        json!({ "file_path": path_str, "password": "yejian-user-pass", "start_page": 1, "end_page": 1 }),
    )
    .await;
    assert_eq!(
        server.open_doc_cache.stats(),
        CacheStats { hits: 1, misses: 3 }
    );
}

#[tokio::test]
async fn remote_url_cache_respects_ttl_and_allow_remote_url_guard() {
    let tmp = TempDir::new().unwrap();
    let fetch_count = Arc::new(AtomicUsize::new(0));
    let fetch_count_route = Arc::clone(&fetch_count);

    let app = axum::Router::new().route(
        "/doc.pdf",
        axum::routing::get(move || {
            let counter = Arc::clone(&fetch_count_route);
            async move {
                counter.fetch_add(1, Ordering::SeqCst);
                (
                    [(axum::http::header::CONTENT_TYPE, "application/pdf")],
                    EMBEDDED_SAMPLE_PDF,
                )
            }
        }),
    );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server_task = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let pdf_url = format!("http://{addr}/doc.pdf");

    let mut cfg = ServerConfig::for_testing(tmp.path().join("data"));
    cfg.allow_remote_url = true;
    cfg.allow_private_urls = true;
    let mut server = McpServer::new(cfg);
    server.open_doc_cache = OpenDocCache::with_remote_ttl(6, Duration::from_millis(1200));

    // 1. First fetch -> miss, downloads once
    call_tool_ok(&server, "yejian_pdf_info", json!({ "pdf_url": pdf_url })).await;
    assert_eq!(fetch_count.load(Ordering::SeqCst), 1);
    assert_eq!(
        server.open_doc_cache.stats(),
        CacheStats { hits: 0, misses: 1 }
    );

    // 2. Second call within TTL -> cache hit, no HTTP request
    call_tool_ok(&server, "yejian_get_outline", json!({ "pdf_url": pdf_url })).await;
    assert_eq!(fetch_count.load(Ordering::SeqCst), 1);
    assert_eq!(
        server.open_doc_cache.stats(),
        CacheStats { hits: 1, misses: 1 }
    );

    // 3. Wait past TTL -> expires, misses cache, re-downloads
    tokio::time::sleep(Duration::from_millis(1250)).await;
    call_tool_ok(
        &server,
        "yejian_read_pages",
        json!({ "pdf_url": pdf_url, "start_page": 1, "end_page": 1 }),
    )
    .await;
    assert_eq!(fetch_count.load(Ordering::SeqCst), 2);
    assert_eq!(
        server.open_doc_cache.stats(),
        CacheStats { hits: 1, misses: 2 }
    );

    // 4. Disabling allow_remote_url rejects immediately even with warm cache entry
    server.config.allow_remote_url = false;
    let blocked = rpc_call(
        &server,
        4,
        "tools/call",
        json!({
            "name": "yejian_pdf_info",
            "arguments": { "pdf_url": pdf_url }
        }),
    )
    .await;
    assert_eq!(blocked["result"]["isError"], json!(true));
    assert_eq!(fetch_count.load(Ordering::SeqCst), 2);
    // Must reject before consulting cache, so stats remain unchanged
    assert_eq!(
        server.open_doc_cache.stats(),
        CacheStats { hits: 1, misses: 2 }
    );

    server_task.abort();
}

#[tokio::test]
#[ignore = "run explicitly with --ignored --nocapture for before/after latency benchmark"]
async fn benchmark_multipage_five_tool_sequence_and_batch() {
    let tmp = TempDir::new().unwrap();
    let sample_path = tmp.path().join("sample-3p.pdf");
    fs::write(&sample_path, EMBEDDED_SAMPLE_PDF).unwrap();

    // Build a 60-page PDF (20 x 3 pages) so disk read + PDF parsing is clearly measurable.
    let multipage_path = tmp.path().join("multipage-60p.pdf");
    let inputs: Vec<&Path> = (0..20).map(|_| sample_path.as_path()).collect();
    yejian_core::merge_pdfs(&inputs, &multipage_path, true).expect("merge 60-page PDF");
    let pdf_bytes_len = fs::metadata(&multipage_path).unwrap().len();
    let path_str = multipage_path.to_str().unwrap();

    let engine = Arc::new(yejian_core::PdfEngine::auto());
    let data_dir = tmp.path().join("bench-data");

    // Warm up engine / font caches once
    {
        let warm = McpServer::with_engine(
            ServerConfig::for_testing(data_dir.clone()),
            Arc::clone(&engine),
        );
        call_tool_ok(&warm, "yejian_pdf_info", json!({ "file_path": path_str })).await;
    }

    let make_batch = || {
        json!([
            {
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": { "name": "yejian_pdf_info", "arguments": { "file_path": path_str } }
            },
            {
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": { "name": "yejian_get_outline", "arguments": { "file_path": path_str } }
            },
            {
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": { "name": "yejian_search_pdf", "arguments": { "file_path": path_str, "query": "Yejian", "start_page": 1, "end_page": 1 } }
            },
            {
                "jsonrpc": "2.0",
                "id": 4,
                "method": "tools/call",
                "params": { "name": "yejian_read_pages", "arguments": { "file_path": path_str, "start_page": 1, "end_page": 1 } }
            },
            {
                "jsonrpc": "2.0",
                "id": 5,
                "method": "tools/call",
                "params": { "name": "yejian_render_page", "arguments": { "file_path": path_str, "page": 1, "dpr": 1.0 } }
            }
        ])
    };

    // Before (uncached: fresh server per call -> 5 disk reads + 5 PDF parses)
    let t0 = std::time::Instant::now();
    for (tool, args) in [
        ("yejian_pdf_info", json!({ "file_path": path_str })),
        ("yejian_get_outline", json!({ "file_path": path_str })),
        (
            "yejian_search_pdf",
            json!({ "file_path": path_str, "query": "Yejian", "start_page": 1, "end_page": 1 }),
        ),
        (
            "yejian_read_pages",
            json!({ "file_path": path_str, "start_page": 1, "end_page": 1 }),
        ),
        (
            "yejian_render_page",
            json!({ "file_path": path_str, "page": 1, "dpr": 1.0 }),
        ),
    ] {
        let fresh = McpServer::with_engine(
            ServerConfig::for_testing(data_dir.clone()),
            Arc::clone(&engine),
        );
        call_tool_ok(&fresh, tool, args).await;
    }
    let before_seq = t0.elapsed();

    // After (cached 5-tool sequence -> 1 miss, 4 hits)
    let cached_seq_server = McpServer::with_engine(
        ServerConfig::for_testing(data_dir.clone()),
        Arc::clone(&engine),
    );
    let t1 = std::time::Instant::now();
    call_tool_ok(
        &cached_seq_server,
        "yejian_pdf_info",
        json!({ "file_path": path_str }),
    )
    .await;
    call_tool_ok(
        &cached_seq_server,
        "yejian_get_outline",
        json!({ "file_path": path_str }),
    )
    .await;
    call_tool_ok(
        &cached_seq_server,
        "yejian_search_pdf",
        json!({ "file_path": path_str, "query": "Yejian", "start_page": 1, "end_page": 1 }),
    )
    .await;
    call_tool_ok(
        &cached_seq_server,
        "yejian_read_pages",
        json!({ "file_path": path_str, "start_page": 1, "end_page": 1 }),
    )
    .await;
    call_tool_ok(
        &cached_seq_server,
        "yejian_render_page",
        json!({ "file_path": path_str, "page": 1, "dpr": 1.0 }),
    )
    .await;
    let after_seq = t1.elapsed();
    let seq_stats = cached_seq_server.open_doc_cache.stats();
    assert_eq!(seq_stats, CacheStats { hits: 4, misses: 1 });

    // After (cached 5-item JSON-RPC batch -> 1 miss, 4 hits)
    let cached_batch_server =
        McpServer::with_engine(ServerConfig::for_testing(data_dir), Arc::clone(&engine));
    let t2 = std::time::Instant::now();
    let batch_resp = cached_batch_server
        .handle_jsonrpc_value(make_batch())
        .await
        .expect("batch response");
    let after_batch = t2.elapsed();
    assert_eq!(batch_resp.as_array().unwrap().len(), 5);
    let batch_stats = cached_batch_server.open_doc_cache.stats();
    assert_eq!(batch_stats, CacheStats { hits: 4, misses: 1 });

    println!(
        "Benchmark (60-page PDF, {pdf_bytes_len} bytes, backend={}):\n  before (uncached 5-tool seq, 5 parses): {:?}\n  after  (cached   5-tool seq, 1 parse):  {:?} (stats={:?})\n  after  (cached   5-item batch, 1 parse): {:?} (stats={:?})",
        engine.backend_name(),
        before_seq,
        after_seq,
        seq_stats,
        after_batch,
        batch_stats
    );
    assert!(
        after_seq < before_seq,
        "Expected cached 5-tool sequence ({after_seq:?}) to be faster than uncached ({before_seq:?})"
    );
    assert!(
        after_batch < before_seq,
        "Expected cached 5-item batch ({after_batch:?}) to be faster than uncached ({before_seq:?})"
    );
}

// =============================================================================
// 9. Concurrency & Pooled HTTP Regression Tests
// =============================================================================
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn concurrent_pdf_loads_do_not_starve_ping_and_health() {
    let tmp = TempDir::new().unwrap();

    // Build a >12 MiB valid PDF so synchronous fs::read + open_bytes would noticeably
    // stall a 2-worker Tokio runtime if spawn_blocking were ever reverted.
    let mut large_pdf = EMBEDDED_SAMPLE_PDF.to_vec();
    let pad_line =
        b"\n% yejian-concurrency-padding-0123456789abcdef0123456789abcdef0123456789abcdef";
    while large_pdf.len() < 12 * 1024 * 1024 {
        large_pdf.extend_from_slice(pad_line);
    }
    let mut pdf_paths = Vec::with_capacity(8);
    for i in 0..8 {
        let pdf_path = tmp.path().join(format!("large-12mb-{i}.pdf"));
        fs::write(&pdf_path, &large_pdf).unwrap();
        pdf_paths.push(pdf_path);
    }

    let mut cfg = ServerConfig::for_testing(tmp.path().join("data"));
    cfg.port = 0;
    cfg.http_mode = HttpSessionMode::Auto;
    cfg.allowed_dirs = vec![tmp.path().to_path_buf()];

    let mcp = Arc::new(McpServer::new(cfg));
    let mcp_stats = Arc::clone(&mcp);
    let running = start_http_server(mcp).await.expect("start axum server");
    let base = running.url.clone();

    let health_client = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("health http client");
    let ping_client = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("ping http client");
    let worker_client = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("worker http client");

    let ping_body = serde_json::to_vec(&json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "ping",
        "params": {}
    }))
    .unwrap();

    // Warm up dedicated /health and /mcp TCP connections before timing begins
    for _ in 0..3 {
        let warm_health = health_client
            .get(format!("{base}/health"))
            .send()
            .await
            .unwrap();
        assert_eq!(warm_health.status(), 200);
        let _ = warm_health.bytes().await.unwrap();

        let warm_ping = ping_client
            .post(format!("{base}/mcp"))
            .header("Content-Type", "application/json")
            .body(ping_body.clone())
            .send()
            .await
            .unwrap();
        assert_eq!(warm_ping.status(), 200);
        let _ = warm_ping.bytes().await.unwrap();
    }

    let stop = Arc::new(AtomicBool::new(false));

    let stop_health = Arc::clone(&stop);
    let base_health = base.clone();
    let health_poller = tokio::spawn(async move {
        let mut samples_ms = Vec::new();
        while !stop_health.load(Ordering::Relaxed) {
            let t0 = Instant::now();
            let resp = health_client
                .get(format!("{base_health}/health"))
                .send()
                .await
                .unwrap();
            assert_eq!(resp.status(), 200);
            let _ = resp.bytes().await.unwrap();
            samples_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        samples_ms
    });

    let stop_ping = Arc::clone(&stop);
    let base_ping = base.clone();
    let ping_poller = tokio::spawn(async move {
        let mut samples_ms = Vec::new();
        while !stop_ping.load(Ordering::Relaxed) {
            let t0 = Instant::now();
            let resp = ping_client
                .post(format!("{base_ping}/mcp"))
                .header("Content-Type", "application/json")
                .body(ping_body.clone())
                .send()
                .await
                .unwrap();
            assert_eq!(resp.status(), 200);
            let _ = resp.bytes().await.unwrap();
            samples_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        samples_ms
    });

    let mut workers = Vec::new();
    for (i, pdf_path) in pdf_paths.into_iter().enumerate() {
        let base_w = base.clone();
        let client_w = worker_client.clone();
        let path_str = pdf_path.to_str().unwrap().to_string();
        workers.push(tokio::spawn(async move {
            let req_body = if i % 2 == 0 {
                json!({
                    "jsonrpc": "2.0",
                    "id": 100 + i,
                    "method": "tools/call",
                    "params": {
                        "name": "yejian_pdf_info",
                        "arguments": { "file_path": path_str }
                    }
                })
            } else {
                json!({
                    "jsonrpc": "2.0",
                    "id": 100 + i,
                    "method": "tools/call",
                    "params": {
                        "name": "yejian_render_page",
                        "arguments": { "file_path": path_str, "page": 1, "dpr": 1.5 }
                    }
                })
            };
            let resp = client_w
                .post(format!("{base_w}/mcp"))
                .header("Content-Type", "application/json")
                .body(serde_json::to_vec(&req_body).unwrap())
                .send()
                .await
                .unwrap();
            assert_eq!(resp.status(), 200);
            let val: Value = serde_json::from_slice(&resp.bytes().await.unwrap()).unwrap();
            assert!(
                val["result"]["isError"].as_bool() != Some(true),
                "concurrent PDF tool call failed: {val}"
            );
        }));
    }

    for w in workers {
        w.await.unwrap();
    }
    stop.store(true, Ordering::Relaxed);

    let mut health_ms = health_poller.await.unwrap();
    let mut ping_ms = ping_poller.await.unwrap();
    assert!(!health_ms.is_empty(), "expected /health latency samples");
    assert!(!ping_ms.is_empty(), "expected ping latency samples");
    health_ms.sort_by(|a, b| a.total_cmp(b));
    ping_ms.sort_by(|a, b| a.total_cmp(b));

    assert_eq!(
        mcp_stats.open_doc_cache.stats().misses,
        8,
        "Expected all 8 concurrent PDF loads to exercise uncached spawn_blocking paths"
    );

    let percentile = |sorted: &[f64], p: f64| -> f64 {
        let idx = ((sorted.len() as f64 - 1.0) * p).floor() as usize;
        sorted[idx.min(sorted.len() - 1)]
    };

    let health_p95 = percentile(&health_ms, 0.95);
    let health_p99 = percentile(&health_ms, 0.99);
    let ping_p95 = percentile(&ping_ms, 0.95);
    let ping_p99 = percentile(&ping_ms, 0.99);
    let health_max = health_ms.last().copied().unwrap_or(0.0);
    let ping_max = ping_ms.last().copied().unwrap_or(0.0);

    assert!(
        health_p95 < 80.0 && health_p99 < 120.0 && health_max < 160.0,
        "/health starved during concurrent PDF loads: n={} p95={health_p95:.2}ms p99={health_p99:.2}ms max={health_max:.2}ms",
        health_ms.len()
    );
    assert!(
        ping_p95 < 80.0 && ping_p99 < 120.0 && ping_max < 160.0,
        "ping starved during concurrent PDF loads: n={} p95={ping_p95:.2}ms p99={ping_p99:.2}ms max={ping_max:.2}ms",
        ping_ms.len()
    );

    running.shutdown().await;
}

#[tokio::test]
async fn remote_pdf_fetches_reuse_pooled_http_connection() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let remote_addr = listener.local_addr().unwrap();
    let accepted_conns = Arc::new(AtomicUsize::new(0));
    let accepted_clone = Arc::clone(&accepted_conns);
    let stop = Arc::new(AtomicBool::new(false));
    let stop_clone = Arc::clone(&stop);

    let server_task = tokio::spawn(async move {
        let body = EMBEDDED_SAMPLE_PDF;
        let header = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/pdf\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n",
            body.len()
        );
        while !stop_clone.load(Ordering::Relaxed) {
            let Ok(Ok((mut socket, _))) =
                tokio::time::timeout(Duration::from_millis(100), listener.accept()).await
            else {
                continue;
            };
            let _ = socket.set_nodelay(true);
            accepted_clone.fetch_add(1, Ordering::SeqCst);
            let hdr = header.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                loop {
                    match socket.read(&mut buf).await {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {
                            if socket.write_all(hdr.as_bytes()).await.is_err()
                                || socket.write_all(body).await.is_err()
                            {
                                break;
                            }
                        }
                    }
                }
            });
        }
    });

    let tmp = TempDir::new().unwrap();
    let mut cfg = ServerConfig::for_testing(tmp.path().to_path_buf());
    cfg.allow_remote_url = true;
    cfg.allow_private_urls = true;
    let server = McpServer::new(cfg);

    for i in 0..10 {
        let remote_url = format!("http://{remote_addr}/sample-{i}.pdf");
        let info = call_tool_ok(&server, "yejian_pdf_info", json!({ "pdf_url": remote_url })).await;
        let info_json: Value =
            serde_json::from_str(info["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(info_json["pageCount"], json!(3));
        assert_eq!(info_json["sourceKind"], json!("remote"));
    }
    assert_eq!(
        server.open_doc_cache.stats().misses,
        10,
        "Expected 10 distinct remote URLs to bypass OpenDocCache and hit HTTP"
    );

    stop.store(true, Ordering::Relaxed);
    let _ = server_task.await;

    assert_eq!(
        accepted_conns.load(Ordering::SeqCst),
        1,
        "Expected sequential remote PDF fetches to reuse 1 pooled TCP connection"
    );
}


#[tokio::test]
async fn language_preference_and_structured_error_codes_test() {
    let tmp = TempDir::new().unwrap();
    let mut cfg = ServerConfig::for_testing(tmp.path().to_path_buf());
    cfg.allowed_dirs = vec![tmp.path().to_path_buf()];
    cfg.max_pdf_bytes = 64; // tiny limit to trigger FILE_TOO_LARGE
    let server = McpServer::new(cfg);

    // 1. Save language preference via yejian_app_save_state and restore via yejian_app_bootstrap
    let saved = call_tool_ok(
        &server,
        "yejian_app_save_state",
        json!({ "language": "en", "zoom": 125 }),
    )
    .await;
    assert_eq!(saved["structuredContent"]["preferences"]["language"], json!("en"));

    let boot = call_tool_ok(&server, "yejian_app_bootstrap", json!({})).await;
    assert_eq!(boot["structuredContent"]["preferences"]["language"], json!("en"));
    assert_eq!(boot["structuredContent"]["preferences"]["zoom"], json!(125));

    // 2. FILE_TOO_LARGE structured error code on oversized base64 PDF
    let b64_large = base64::engine::general_purpose::STANDARD.encode(EMBEDDED_SAMPLE_PDF);
    let large_resp = rpc_call(
        &server,
        2,
        "tools/call",
        json!({
            "name": "yejian_app_open_pdf",
            "arguments": { "pdf_base64": b64_large, "file_name": "big.pdf" }
        }),
    )
    .await;
    assert_eq!(large_resp["result"]["isError"], json!(true));
    assert!(
        large_resp["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .starts_with("Error: ")
    );
    assert_eq!(
        large_resp["result"]["structuredContent"]["errorCode"],
        json!("FILE_TOO_LARGE")
    );
    assert_eq!(
        large_resp["result"]["structuredContent"]["params"]["maxBytes"],
        json!(64)
    );

    // 3. PATH_DENIED structured error code when path is outside allowed_dirs
    let denied_resp = rpc_call(
        &server,
        3,
        "tools/call",
        json!({
            "name": "yejian_app_open_pdf",
            "arguments": { "file_path": "/etc/hosts" }
        }),
    )
    .await;
    assert_eq!(denied_resp["result"]["isError"], json!(true));
    assert_eq!(
        denied_resp["result"]["structuredContent"]["errorCode"],
        json!("PATH_DENIED")
    );

    // 4. PAGE_OUT_OF_RANGE structured error code on embedded sample PDF
    let range_resp = rpc_call(
        &server,
        4,
        "tools/call",
        json!({
            "name": "yejian_app_render_page",
            "arguments": { "use_sample": true, "page": 999 }
        }),
    )
    .await;
    assert_eq!(range_resp["result"]["isError"], json!(true));
    assert_eq!(
        range_resp["result"]["structuredContent"]["errorCode"],
        json!("PAGE_OUT_OF_RANGE")
    );
    assert_eq!(
        range_resp["result"]["structuredContent"]["params"]["page"],
        json!(999)
    );
}

#[cfg(unix)]
#[tokio::test]
async fn toolkit_rejects_dangling_symlink_escape_with_path_denied() {
    use std::os::unix::fs::symlink;

    let tmp = TempDir::new().unwrap();
    let allowed = tmp.path().join("allowed");
    let outside = tmp.path().join("outside");
    std::fs::create_dir_all(&allowed).unwrap();
    std::fs::create_dir_all(&outside).unwrap();

    let sample_in = allowed.join("sample.pdf");
    std::fs::write(&sample_in, EMBEDDED_SAMPLE_PDF).unwrap();

    let mut cfg = ServerConfig::for_testing(tmp.path().join("state"));
    cfg.allowed_dirs = vec![allowed.clone()];
    let server = McpServer::new(cfg);

    // 1. action=extract against dangling symlink escaping allowed_dirs
    let extract_outside = outside.join("canary-extract.pdf");
    let extract_link = allowed.join("escape-extract.pdf");
    symlink(&extract_outside, &extract_link).unwrap();

    let extract_resp = rpc_call(
        &server,
        101,
        "tools/call",
        json!({
            "name": "yejian_pdf_toolkit",
            "arguments": {
                "action": "extract",
                "file_path": sample_in.to_str().unwrap(),
                "output_path": extract_link.to_str().unwrap(),
                "pages": "1"
            }
        }),
    )
    .await;
    assert_eq!(extract_resp["result"]["isError"], json!(true));
    assert_eq!(
        extract_resp["result"]["structuredContent"]["errorCode"],
        json!("PATH_DENIED")
    );
    assert!(
        !extract_resp["result"]["structuredContent"]["params"]
            .to_string()
            .contains("YEJIAN_ALLOWED_DIRS")
    );
    assert!(!extract_outside.exists());

    // 2. action=merge against dangling symlink escaping allowed_dirs
    let merge_outside = outside.join("canary-merge.pdf");
    let merge_link = allowed.join("escape-merge.pdf");
    symlink(&merge_outside, &merge_link).unwrap();
    let file_paths = format!("{},{}", sample_in.display(), sample_in.display());

    let merge_resp = rpc_call(
        &server,
        102,
        "tools/call",
        json!({
            "name": "yejian_pdf_toolkit",
            "arguments": {
                "action": "merge",
                "file_paths": file_paths,
                "output_path": merge_link.to_str().unwrap()
            }
        }),
    )
    .await;
    assert_eq!(merge_resp["result"]["isError"], json!(true));
    assert_eq!(
        merge_resp["result"]["structuredContent"]["errorCode"],
        json!("PATH_DENIED")
    );
    assert!(!merge_outside.exists());

    // 3. action=rotate against dangling symlink escaping allowed_dirs
    let rotate_outside = outside.join("canary-rotate.pdf");
    let rotate_link = allowed.join("escape-rotate.pdf");
    symlink(&rotate_outside, &rotate_link).unwrap();

    let rotate_resp = rpc_call(
        &server,
        103,
        "tools/call",
        json!({
            "name": "yejian_pdf_toolkit",
            "arguments": {
                "action": "rotate",
                "file_path": sample_in.to_str().unwrap(),
                "output_path": rotate_link.to_str().unwrap(),
                "degrees": 90
            }
        }),
    )
    .await;
    assert_eq!(rotate_resp["result"]["isError"], json!(true));
    assert_eq!(
        rotate_resp["result"]["structuredContent"]["errorCode"],
        json!("PATH_DENIED")
    );
    assert!(!rotate_outside.exists());

    // 4. action=split into output_dir containing a dangling symlink matching sample_part001.pdf
    let split_dir = allowed.join("split-dir");
    std::fs::create_dir_all(&split_dir).unwrap();
    let split_outside = outside.join("canary-split.pdf");
    symlink(&split_outside, split_dir.join("sample_part001.pdf")).unwrap();

    let split_resp = rpc_call(
        &server,
        104,
        "tools/call",
        json!({
            "name": "yejian_pdf_toolkit",
            "arguments": {
                "action": "split",
                "file_path": sample_in.to_str().unwrap(),
                "output_dir": split_dir.to_str().unwrap(),
                "split_mode": "single"
            }
        }),
    )
    .await;
    assert_eq!(split_resp["result"]["isError"], json!(true));
    assert_eq!(
        split_resp["result"]["structuredContent"]["errorCode"],
        json!("PATH_DENIED")
    );
    assert!(!split_outside.exists());
}


fn create_multipage_pdf(path: &std::path::Path, num_pages: u32) {
    use lopdf::{Dictionary, Object, Stream, content::Content, content::Operation};

    let mut doc = lopdf::Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let font_id = doc.add_object(Dictionary::from_iter(vec![
        ("Type", Object::Name(b"Font".to_vec())),
        ("Subtype", Object::Name(b"Type1".to_vec())),
        ("BaseFont", Object::Name(b"Helvetica".to_vec())),
    ]));
    let resources_id = doc.add_object(Dictionary::from_iter(vec![(
        "Font",
        Object::Dictionary(Dictionary::from_iter(vec![("F1", font_id.into())])),
    )]));

    let mut page_ids = Vec::with_capacity(num_pages as usize);
    for page_num in 1..=num_pages {
        let content = Content {
            operations: vec![
                Operation::new("BT", vec![]),
                Operation::new("Tf", vec!["F1".into(), 24.into()]),
                Operation::new("Td", vec![72.into(), 700.into()]),
                Operation::new(
                    "Tj",
                    vec![Object::string_literal(format!(
                        "Yejian Cache Test Page {page_num}"
                    ))],
                ),
                Operation::new("ET", vec![]),
            ],
        };
        let content_id = doc.add_object(Stream::new(Dictionary::new(), content.encode().unwrap()));
        let page_id = doc.add_object(Dictionary::from_iter(vec![
            ("Type", Object::Name(b"Page".to_vec())),
            ("Parent", pages_id.into()),
            ("Contents", content_id.into()),
            ("Resources", resources_id.into()),
            (
                "MediaBox",
                vec![0.into(), 0.into(), 612.into(), 792.into()].into(),
            ),
        ]));
        page_ids.push(page_id.into());
    }

    let pages = Dictionary::from_iter(vec![
        ("Type", Object::Name(b"Pages".to_vec())),
        ("Kids", page_ids.into()),
        ("Count", Object::Integer(num_pages as i64)),
    ]);
    doc.objects.insert(pages_id, Object::Dictionary(pages));

    let catalog_id = doc.add_object(Dictionary::from_iter(vec![
        ("Type", Object::Name(b"Catalog".to_vec())),
        ("Pages", pages_id.into()),
    ]));
    doc.trailer.set("Root", catalog_id);
    doc.save(path).unwrap();
}

#[tokio::test]
async fn app_render_page_hits_server_cache_and_distinguishes_render_params() {
    let tmp = TempDir::new().unwrap();
    let cfg = ServerConfig::for_testing(tmp.path().to_path_buf());
    let server = McpServer::new(cfg);
    server.render_cache.reset_stats();

    let opened = call_tool_ok(
        &server,
        "yejian_app_open_pdf",
        json!({ "use_sample": true }),
    )
    .await;
    let doc_id = opened["structuredContent"]["docId"]
        .as_str()
        .unwrap()
        .to_string();

    // 1. Default format is WebP and first call is a cache miss.
    let base_args = json!({
        "doc_id": doc_id,
        "page": 1,
        "zoom": 100,
        "dpr": 2.0,
        "target_width": 640,
        "paper_ink": "parchment",
        "preserve_images": true,
        "contrast": 1.0,
        "gamma": 1.0,
        "sharpen": 0.0,
        "rotation": 0
    });
    let first = call_tool_ok(&server, "yejian_app_render_page", base_args.clone()).await;
    let first_sc = &first["structuredContent"];
    assert_eq!(first_sc["mimeType"], json!("image/webp"));
    assert!(
        first_sc["dataUrl"]
            .as_str()
            .unwrap()
            .starts_with("data:image/webp;base64,")
    );
    let stats_after_first = server.render_cache.stats();
    assert_eq!(stats_after_first.misses, 1);
    assert_eq!(stats_after_first.hits, 0);
    assert_eq!(stats_after_first.entries, 1);

    // 2. Identical call hits the server render cache without re-rasterizing.
    let second = call_tool_ok(&server, "yejian_app_render_page", base_args.clone()).await;
    assert_eq!(second["structuredContent"], *first_sc);
    let stats_after_second = server.render_cache.stats();
    assert_eq!(stats_after_second.misses, 1);
    assert_eq!(stats_after_second.hits, 1);
    assert_eq!(stats_after_second.entries, 1);

    // 3. Changing theme, target_width/zoom, rotation, or format causes distinct cache misses.
    let mut diff_theme = base_args.clone();
    diff_theme["paper_ink"] = json!("night");
    let res_theme = call_tool_ok(&server, "yejian_app_render_page", diff_theme).await;
    assert_ne!(
        res_theme["structuredContent"]["dataUrl"],
        first_sc["dataUrl"]
    );

    let mut diff_width = base_args.clone();
    diff_width["target_width"] = json!(800);
    let res_width = call_tool_ok(&server, "yejian_app_render_page", diff_width).await;
    assert_ne!(res_width["structuredContent"]["width"], first_sc["width"]);

    let mut diff_rotation = base_args.clone();
    diff_rotation["rotation"] = json!(90);
    let res_rot = call_tool_ok(&server, "yejian_app_render_page", diff_rotation).await;
    assert_ne!(res_rot["structuredContent"]["dataUrl"], first_sc["dataUrl"]);

    let mut diff_format = base_args.clone();
    diff_format["format"] = json!("png");
    let res_png = call_tool_ok(&server, "yejian_app_render_page", diff_format).await;
    assert_eq!(res_png["structuredContent"]["mimeType"], json!("image/png"));
    assert!(
        res_png["structuredContent"]["dataUrl"]
            .as_str()
            .unwrap()
            .starts_with("data:image/png;base64,")
    );

    let final_stats = server.render_cache.stats();
    assert_eq!(final_stats.misses, 5);
    assert_eq!(final_stats.hits, 1);
    assert_eq!(final_stats.entries, 5);
}

#[tokio::test]
async fn app_thumbnails_renders_12_page_batch_in_parallel_and_caches_webp() {
    let tmp = TempDir::new().unwrap();
    let mut cfg = ServerConfig::for_testing(tmp.path().to_path_buf());
    cfg.allowed_dirs.push(tmp.path().to_path_buf());
    let server = McpServer::new(cfg);
    server.render_cache.reset_stats();

    let pdf_path = tmp.path().join("twelve-pages.pdf");
    create_multipage_pdf(&pdf_path, 12);

    let opened = call_tool_ok(
        &server,
        "yejian_app_open_pdf",
        json!({ "file_path": pdf_path.to_string_lossy() }),
    )
    .await;
    let doc_id = opened["structuredContent"]["docId"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(opened["structuredContent"]["pageCount"], json!(12));

    // First batch: 12 misses, all cached as WebP.
    let first = call_tool_ok(
        &server,
        "yejian_app_thumbnails",
        json!({
            "doc_id": doc_id,
            "start_page": 1,
            "end_page": 12,
            "dpr": 1.5
        }),
    )
    .await;
    let thumbs = first["structuredContent"]["thumbnails"]
        .as_array()
        .unwrap();
    assert_eq!(thumbs.len(), 12);
    for (i, item) in thumbs.iter().enumerate() {
        assert_eq!(item["page"], json!((i + 1) as u32));
        let data_url = item["dataUrl"].as_str().unwrap();
        assert!(data_url.starts_with("data:image/webp;base64,"));
        assert!(item["width"].as_u64().unwrap() >= 100);
        assert!(item["height"].as_u64().unwrap() >= 100);
    }

    let stats_after_first = server.render_cache.stats();
    assert_eq!(stats_after_first.misses, 12);
    assert_eq!(stats_after_first.hits, 0);
    assert_eq!(stats_after_first.entries, 12);

    // Second batch: all 12 served from cache with 0 new misses.
    let second = call_tool_ok(
        &server,
        "yejian_app_thumbnails",
        json!({
            "doc_id": doc_id,
            "start_page": 1,
            "end_page": 12,
            "dpr": 1.5
        }),
    )
    .await;
    assert_eq!(second["structuredContent"]["thumbnails"], first["structuredContent"]["thumbnails"]);
    let stats_after_second = server.render_cache.stats();
    assert_eq!(stats_after_second.misses, 12);
    assert_eq!(stats_after_second.hits, 12);

    // Explicit format: "png" still works when requested.
    let png_batch = call_tool_ok(
        &server,
        "yejian_app_thumbnails",
        json!({
            "doc_id": doc_id,
            "start_page": 1,
            "end_page": 2,
            "dpr": 1.5,
            "format": "png"
        }),
    )
    .await;
    let png_thumbs = png_batch["structuredContent"]["thumbnails"]
        .as_array()
        .unwrap();
    assert_eq!(png_thumbs.len(), 2);
    assert!(
        png_thumbs[0]["dataUrl"]
            .as_str()
            .unwrap()
            .starts_with("data:image/png;base64,")
    );
}

#[tokio::test]
#[ignore = "run explicitly with --ignored --nocapture for render cache latency & payload benchmark"]
async fn benchmark_render_cache_and_webp_payloads() {
    let tmp = TempDir::new().unwrap();
    let mut cfg = ServerConfig::for_testing(tmp.path().to_path_buf());
    cfg.allowed_dirs.push(tmp.path().to_path_buf());
    let server = McpServer::new(cfg);

    let pdf_path = tmp.path().join("bench-12p.pdf");
    create_multipage_pdf(&pdf_path, 12);

    let opened = call_tool_ok(
        &server,
        "yejian_app_open_pdf",
        json!({ "file_path": pdf_path.to_string_lossy() }),
    )
    .await;
    let doc_id = opened["structuredContent"]["docId"]
        .as_str()
        .unwrap()
        .to_string();

    let percentile = |samples: &mut Vec<f64>, p: f64| -> f64 {
        samples.sort_by(|a, b| a.total_cmp(b));
        let idx = (((samples.len() as f64) * p).ceil() as usize)
            .saturating_sub(1)
            .min(samples.len().saturating_sub(1));
        samples[idx]
    };

    // --- Page render: uncached PNG vs uncached WebP vs cached WebP ---
    let mut png_miss_ms = Vec::new();
    let mut png_bytes = 0usize;
    for page in 1..=6u32 {
        server.render_cache.clear();
        let t0 = Instant::now();
        let res = call_tool_ok(
            &server,
            "yejian_app_render_page",
            json!({
                "doc_id": doc_id,
                "page": page,
                "target_width": 1200,
                "paper_ink": "parchment",
                "format": "png"
            }),
        )
        .await;
        png_miss_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
        png_bytes += res["structuredContent"]["dataUrl"].as_str().unwrap().len();
    }

    server.render_cache.clear();
    let mut webp_miss_ms = Vec::new();
    let mut webp_bytes = 0usize;
    for page in 1..=6u32 {
        let t0 = Instant::now();
        let res = call_tool_ok(
            &server,
            "yejian_app_render_page",
            json!({
                "doc_id": doc_id,
                "page": page,
                "target_width": 1200,
                "paper_ink": "parchment",
                "format": "webp"
            }),
        )
        .await;
        webp_miss_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
        webp_bytes += res["structuredContent"]["dataUrl"].as_str().unwrap().len();
    }

    let mut webp_hit_ms = Vec::new();
    for page in 1..=6u32 {
        let t0 = Instant::now();
        let _ = call_tool_ok(
            &server,
            "yejian_app_render_page",
            json!({
                "doc_id": doc_id,
                "page": page,
                "target_width": 1200,
                "paper_ink": "parchment",
                "format": "webp"
            }),
        )
        .await;
        webp_hit_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
    }

    // --- 12-page thumbnail batch: uncached PNG vs uncached WebP vs cached WebP ---
    server.render_cache.clear();
    let t_thumb_png = Instant::now();
    let thumb_png = call_tool_ok(
        &server,
        "yejian_app_thumbnails",
        json!({ "doc_id": doc_id, "start_page": 1, "end_page": 12, "dpr": 2.0, "format": "png" }),
    )
    .await;
    let thumb_png_ms = t_thumb_png.elapsed().as_secs_f64() * 1000.0;
    let thumb_png_bytes = serde_json::to_vec(&thumb_png).unwrap().len();

    server.render_cache.clear();
    let t_thumb_webp_miss = Instant::now();
    let thumb_webp = call_tool_ok(
        &server,
        "yejian_app_thumbnails",
        json!({ "doc_id": doc_id, "start_page": 1, "end_page": 12, "dpr": 2.0, "format": "webp" }),
    )
    .await;
    let thumb_webp_miss_ms = t_thumb_webp_miss.elapsed().as_secs_f64() * 1000.0;
    let thumb_webp_bytes = serde_json::to_vec(&thumb_webp).unwrap().len();

    let t_thumb_webp_hit = Instant::now();
    let _ = call_tool_ok(
        &server,
        "yejian_app_thumbnails",
        json!({ "doc_id": doc_id, "start_page": 1, "end_page": 12, "dpr": 2.0, "format": "webp" }),
    )
    .await;
    let thumb_webp_hit_ms = t_thumb_webp_hit.elapsed().as_secs_f64() * 1000.0;

    println!("=== Render Cache & WebP Benchmark ===");
    println!(
        "Page (1200px) uncached PNG : p50={:.2}ms p95={:.2}ms avg_dataUrl_bytes={}",
        percentile(&mut png_miss_ms, 0.50),
        percentile(&mut png_miss_ms, 0.95),
        png_bytes / 6
    );
    println!(
        "Page (1200px) uncached WebP: p50={:.2}ms p95={:.2}ms avg_dataUrl_bytes={}",
        percentile(&mut webp_miss_ms, 0.50),
        percentile(&mut webp_miss_ms, 0.95),
        webp_bytes / 6
    );
    println!(
        "Page (1200px) cached WebP  : p50={:.2}ms p95={:.2}ms",
        percentile(&mut webp_hit_ms, 0.50),
        percentile(&mut webp_hit_ms, 0.95)
    );
    println!(
        "12-page thumbs uncached PNG : {:.2}ms json_bytes={}",
        thumb_png_ms, thumb_png_bytes
    );
    println!(
        "12-page thumbs uncached WebP: {:.2}ms json_bytes={}",
        thumb_webp_miss_ms, thumb_webp_bytes
    );
    println!(
        "12-page thumbs cached WebP  : {:.2}ms json_bytes={}",
        thumb_webp_hit_ms, thumb_webp_bytes
    );
}

#[tokio::test]
async fn files_that_share_name_and_size_never_share_cached_pages() {
    use lopdf::{Document, Object, Stream, dictionary};

    let one_page = |content: &str| {
        let mut doc = Document::with_version("1.5");
        let pages = doc.new_object_id();
        let content = doc.add_object(Stream::new(dictionary! {}, content.as_bytes().to_vec()));
        let page = doc.add_object(dictionary! {
            "Type" => "Page", "Parent" => pages, "Contents" => content,
            "MediaBox" => vec![0.into(), 0.into(), 200.into(), 200.into()],
        });
        doc.objects.insert(
            pages,
            Object::Dictionary(dictionary! {
                "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1,
            }),
        );
        let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages });
        doc.trailer.set("Root", catalog);
        let mut out = Vec::new();
        doc.save_to(&mut out).unwrap();
        out
    };
    let red = one_page("1 0 0 rg 0 0 200 200 re f");
    let blue = one_page("0 0 1 rg 0 0 200 200 re f");
    assert_eq!(red.len(), blue.len());

    let tmp = TempDir::new().unwrap();
    let mut cfg = ServerConfig::for_testing(tmp.path().join("state"));
    cfg.allowed_dirs = vec![tmp.path().to_path_buf()];
    let server = McpServer::new(cfg);
    let mut images = Vec::new();
    for (dir, bytes) in [("a", &red), ("b", &blue)] {
        let path = tmp.path().join(dir).join("same.pdf");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, bytes).unwrap();
        for tool in ["yejian_app_render_page", "yejian_app_thumbnails"] {
            let resp = rpc_call(
                &server,
                1,
                "tools/call",
                json!({ "name": tool, "arguments": { "file_path": path, "page": 1 } }),
            )
            .await;
            let content = &resp["result"]["structuredContent"];
            let url = content["dataUrl"]
                .as_str()
                .or_else(|| content["thumbnails"][0]["dataUrl"].as_str());
            images.push(url.expect("an image").to_owned());
        }
    }
    assert_ne!(images[0], images[2], "the page of the first file was shown again");
    assert_ne!(images[1], images[3], "the thumbnail of the first file was shown again");
}

#[tokio::test]
async fn local_markdown_shows_the_pictures_beside_it() {
    let tmp = TempDir::new().unwrap();
    image::RgbImage::from_pixel(300, 200, image::Rgb([220, 20, 20]))
        .save(tmp.path().join("chart.png"))
        .unwrap();
    let path = tmp.path().join("notes.md");
    std::fs::write(&path, "# Notes\n\n![CHART](chart.png)\n\n![LOST](missing.png)\n").unwrap();
    let mut cfg = ServerConfig::for_testing(tmp.path().join("state"));
    cfg.allowed_dirs = vec![tmp.path().to_path_buf()];
    let server = McpServer::new(cfg);
    let args = json!({ "file_path": path, "start_page": 1, "end_page": 1 });
    let read = call_tool_ok(&server, "yejian_app_read_pages", args).await;
    let text = read.to_string();
    assert!(text.contains("LOST"), "a missing picture shows its name: {text}");
    assert!(!text.contains("CHART"), "a picture that was found shows itself: {text}");
}
