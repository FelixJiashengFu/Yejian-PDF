//! All 9 MCP Resources: 8 `yejian://` domain resources + `ui://yejian-pdf/reader.html`.

use serde_json::{Value, json};
use yejian_core::{BACKGROUNDS, DocKey, PAPER_INKS, ReadingMemoryStore, read_product_doc};

use crate::assets::{APP_UI_MIME_TYPE, APP_UI_URI, load_reader_html};
use crate::config::ServerConfig;

/// Return the full `resources/list` payload (all 9 resources).
pub fn list_resources() -> Value {
    json!({
        "resources": [
            {
                "uri": "yejian://docs/readme",
                "name": "Yejian PDF README",
                "description": "Yejian PDF project introduction / 页间 PDF 产品主页说明",
                "mimeType": "text/markdown"
            },
            {
                "uri": "yejian://docs/features",
                "name": "Yejian PDF Features (zh-CN)",
                "description": "Complete Yejian PDF feature guide / 完整功能与使用说明",
                "mimeType": "text/markdown"
            },
            {
                "uri": "yejian://docs/install",
                "name": "Yejian PDF Install Guide (zh-CN)",
                "description": "Windows & macOS installation and verification guide / 下载与安装说明",
                "mimeType": "text/markdown"
            },
            {
                "uri": "yejian://docs/video-script",
                "name": "Yejian PDF Video Script",
                "description": "Product introduction video script / 产品介绍视频文字稿",
                "mimeType": "text/markdown"
            },
            {
                "uri": "yejian://releases/checksums",
                "name": "Yejian PDF 1.1.0 SHA-256 Checksums",
                "description": "Official SHA-256 checksums for v1.1.0 release assets / 1.1.0 发布校验值",
                "mimeType": "text/plain"
            },
            {
                "uri": "yejian://presets/backgrounds",
                "name": "Yejian 24 Reading Backgrounds",
                "description": "All 24 Yejian PDF reading background presets / 24 种阅读背景 JSON 清单",
                "mimeType": "application/json"
            },
            {
                "uri": "yejian://presets/paper-inks",
                "name": "Yejian 15 Paper-Ink Themes",
                "description": "All 15 Yejian PDF paper-ink presets / 15 种页面纸墨 JSON 清单",
                "mimeType": "application/json"
            },
            {
                "uri": "yejian://memory/state",
                "name": "Yejian Local Reading Memory State",
                "description": "Current local reading progress & preferences store / 本机阅读位置与偏好存储状态",
                "mimeType": "application/json"
            },
            {
                "uri": APP_UI_URI,
                "name": "Yejian PDF Reader UI",
                "description": "Interactive HiDPI Yejian PDF reader UI with 24 backgrounds, 15 paper-ink themes, Smart Image Preservation, TOC outline, thumbnails, bookmarks/notes, and search.",
                "mimeType": APP_UI_MIME_TYPE,
                "_meta": {
                    "ui": {
                        "prefersBorder": false
                    }
                }
            }
        ]
    })
}

/// Read one MCP resource by URI. Returns `Err(message)` when the URI is unknown.
pub async fn read_resource(
    uri: &str,
    config: &ServerConfig,
    memory_store: &ReadingMemoryStore,
) -> std::result::Result<Value, String> {
    let repo_root = config.repo_root.clone();
    match uri {
        "yejian://docs/readme" => {
            let doc = tokio::task::spawn_blocking(move || {
                read_product_doc(DocKey::Readme, repo_root.as_deref())
            })
            .await
            .map_err(|e| format!("Blocking task failed: {e}"))?;
            Ok(json!({
                "contents": [{ "uri": uri, "mimeType": "text/markdown", "text": doc.content }]
            }))
        }
        "yejian://docs/features" => {
            let doc = tokio::task::spawn_blocking(move || {
                read_product_doc(DocKey::Features, repo_root.as_deref())
            })
            .await
            .map_err(|e| format!("Blocking task failed: {e}"))?;
            Ok(json!({
                "contents": [{ "uri": uri, "mimeType": "text/markdown", "text": doc.content }]
            }))
        }
        "yejian://docs/install" => {
            let doc = tokio::task::spawn_blocking(move || {
                read_product_doc(DocKey::Install, repo_root.as_deref())
            })
            .await
            .map_err(|e| format!("Blocking task failed: {e}"))?;
            Ok(json!({
                "contents": [{ "uri": uri, "mimeType": "text/markdown", "text": doc.content }]
            }))
        }
        "yejian://docs/video-script" => {
            let doc = tokio::task::spawn_blocking(move || {
                read_product_doc(DocKey::VideoScript, repo_root.as_deref())
            })
            .await
            .map_err(|e| format!("Blocking task failed: {e}"))?;
            Ok(json!({
                "contents": [{ "uri": uri, "mimeType": "text/markdown", "text": doc.content }]
            }))
        }
        "yejian://releases/checksums" => {
            let doc = tokio::task::spawn_blocking(move || {
                read_product_doc(DocKey::Checksums, repo_root.as_deref())
            })
            .await
            .map_err(|e| format!("Blocking task failed: {e}"))?;
            Ok(json!({
                "contents": [{ "uri": uri, "mimeType": "text/plain", "text": doc.content }]
            }))
        }
        "yejian://presets/backgrounds" => {
            let text = serde_json::to_string_pretty(BACKGROUNDS).unwrap_or_else(|_| "[]".into());
            Ok(json!({
                "contents": [{ "uri": uri, "mimeType": "application/json", "text": text }]
            }))
        }
        "yejian://presets/paper-inks" => {
            let text = serde_json::to_string_pretty(PAPER_INKS).unwrap_or_else(|_| "[]".into());
            Ok(json!({
                "contents": [{ "uri": uri, "mimeType": "application/json", "text": text }]
            }))
        }
        "yejian://memory/state" => {
            let store = memory_store.clone();
            let state = tokio::task::spawn_blocking(move || store.load_state())
                .await
                .map_err(|e| format!("Blocking task failed: {e}"))?;
            let text = serde_json::to_string_pretty(&state).unwrap_or_else(|_| "{}".into());
            Ok(json!({
                "contents": [{ "uri": uri, "mimeType": "application/json", "text": text }]
            }))
        }
        APP_UI_URI => {
            let app_html_path = config.app_html_path.clone();
            let (html, _source) =
                tokio::task::spawn_blocking(move || load_reader_html(app_html_path.as_deref()))
                    .await
                    .map_err(|e| format!("Blocking task failed: {e}"))?;
            Ok(json!({
                "contents": [{
                    "uri": APP_UI_URI,
                    "mimeType": APP_UI_MIME_TYPE,
                    "text": html,
                    "_meta": {
                        "ui": {
                            "prefersBorder": false
                        }
                    }
                }]
            }))
        }
        other => Err(format!("Resource not found: {other}")),
    }
}
