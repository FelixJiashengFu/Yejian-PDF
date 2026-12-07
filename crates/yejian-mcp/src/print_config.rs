//! Platform configuration snippet generator for all 17+ US & Chinese AI clients
//! and agent platforms using the native single-binary `yejian-pdf-mcp`.

use anyhow::{Result, bail};
use serde_json::json;

/// All 17 canonical platform keys shown in help and emitted by `print-config all`.
pub const ALL_PLATFORMS: &[&str] = &[
    "claude-desktop",
    "claude-code",
    "cursor",
    "vscode",
    "windsurf",
    "cline",
    "codex",
    "gemini-cli",
    "zed",
    "cherry-studio",
    "trae",
    "lingma",
    "comate",
    "chatgpt",
    "dify",
    "coze",
    "antigravity",
];

/// Detect the path to the currently running `yejian-pdf-mcp` executable.
pub fn current_binary_path() -> String {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.canonicalize().ok().or(Some(p)))
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "yejian-pdf-mcp".to_string())
}

/// Build a ready-to-paste configuration snippet for the requested platform or `"all"`.
pub fn build_config_snippet(platform: &str, binary_path: Option<&str>) -> Result<String> {
    let key = platform.trim().to_ascii_lowercase();
    let bin = binary_path
        .map(ToString::to_string)
        .unwrap_or_else(current_binary_path);

    if key == "all" {
        let mut out = String::new();
        for (idx, p) in ALL_PLATFORMS.iter().enumerate() {
            if idx > 0 {
                out.push_str("\n\n");
            }
            out.push_str(&format!("===== {p} =====\n"));
            out.push_str(&build_single_platform(p, &bin)?);
        }
        return Ok(out);
    }

    build_single_platform(&key, &bin)
}

fn build_single_platform(key: &str, bin: &str) -> Result<String> {
    let rendered = match key {
        "claude-desktop" | "cursor" | "windsurf" | "trae" | "lingma" | "qoder" | "comate"
        | "codebuddy" | "gemini-cli" => serde_json::to_string_pretty(&json!({
            "mcpServers": {
                "yejian-pdf": {
                    "command": bin,
                    "args": []
                }
            }
        }))?,

        "antigravity" => serde_json::to_string_pretty(&json!({
            "mcpServers": {
                "yejian-pdf": {
                    "command": bin,
                    "args": [],
                    "env": {
                        "YEJIAN_MCP_TRANSPORT": "stdio"
                    }
                }
            },
            "note": "In Antigravity, yejian_open_reader automatically registers both the aux_pane side-pane reader and the global sidebar entrypoint (页间 PDF) using embedded ui://yejian-pdf/reader.html."
        }))?,

        "cline" | "roo" => serde_json::to_string_pretty(&json!({
            "mcpServers": {
                "yejian-pdf": {
                    "command": bin,
                    "args": [],
                    "disabled": false,
                    "autoApprove": [
                        "yejian_list_themes",
                        "yejian_get_product_info",
                        "yejian_pdf_info",
                        "yejian_get_outline",
                        "yejian_reading_stats"
                    ]
                }
            }
        }))?,

        "vscode" => serde_json::to_string_pretty(&json!({
            "servers": {
                "yejian-pdf": {
                    "type": "stdio",
                    "command": bin,
                    "args": []
                }
            }
        }))?,

        "zed" => serde_json::to_string_pretty(&json!({
            "context_servers": {
                "yejian-pdf": {
                    "command": {
                        "path": bin,
                        "args": []
                    },
                    "settings": {}
                }
            }
        }))?,

        "codex" => format!(
            "[mcp_servers.yejian-pdf]\ncommand = {}\nargs = []",
            serde_json::to_string(bin)?
        ),

        "claude-code" => format!(
            "claude mcp add yejian-pdf -- '{}'",
            bin.replace('\'', "'\\''")
        ),

        "cherry-studio" | "lobechat" => serde_json::to_string_pretty(&json!({
            "mcpServers": {
                "yejian-pdf-stdio": {
                    "name": "页间 PDF (Native Rust stdio)",
                    "type": "stdio",
                    "command": bin,
                    "args": []
                },
                "yejian-pdf-http": {
                    "name": "页间 PDF (Streamable HTTP)",
                    "type": "streamableHttp",
                    "url": "http://127.0.0.1:3333/mcp"
                },
                "yejian-pdf-sse": {
                    "name": "页间 PDF (Legacy SSE)",
                    "type": "sse",
                    "url": "http://127.0.0.1:3333/sse"
                }
            }
        }))?,

        "dify" | "coze" | "fastgpt" | "bailian" | "modelscope" | "yuanqi" | "volcengine"
        | "qianfan" | "chatgpt" => serde_json::to_string_pretty(&json!({
            "platform": key,
            "startServerCommand": format!(
                "{bin} --transport http --host 0.0.0.0 --port 3333 --api-key YOUR_SECRET_TOKEN"
            ),
            "streamableHttpUrl": "https://your-domain.example.com/mcp",
            "legacySseUrl": "https://your-domain.example.com/sse",
            "authHeader": "Authorization: Bearer YOUR_SECRET_TOKEN",
            "alternativeAuthHeader": "X-API-Key: YOUR_SECRET_TOKEN",
            "queryAuthFallback": "https://your-domain.example.com/sse?api_key=YOUR_SECRET_TOKEN",
            "healthCheckUrl": "https://your-domain.example.com/health",
            "discoveryUrl": "https://your-domain.example.com/.well-known/mcp.json"
        }))?,

        _ => bail!(
            "Unknown platform \"{key}\". Supported platforms: {}, all",
            ALL_PLATFORMS.join(", ")
        ),
    };

    Ok(rendered)
}
