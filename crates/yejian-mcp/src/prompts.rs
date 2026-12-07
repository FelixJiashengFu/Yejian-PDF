//! All 3 MCP Prompts (`yejian_start_reading`, `yejian_recommend_appearance`, `yejian_verify_download`).

use serde_json::{Map, Value, json};

/// Return the full `prompts/list` payload.
pub fn list_prompts() -> Value {
    json!({
        "prompts": [
            {
                "name": "yejian_start_reading",
                "title": "Start Focused PDF Reading / 开始专注阅读 PDF",
                "description": "Inspect a PDF, check saved reading progress, and render the active page in Yejian style.",
                "arguments": [
                    {
                        "name": "file_path",
                        "description": "Optional local PDF path; omit to use built-in sample",
                        "required": false
                    },
                    {
                        "name": "goal",
                        "description": "What you want to read or study",
                        "required": false
                    }
                ]
            },
            {
                "name": "yejian_recommend_appearance",
                "title": "Recommend Background & Paper-Ink / 推荐背景与纸墨搭配",
                "description": "Pick an optimal combination from Yejian 360 preset themes based on lighting and document type.",
                "arguments": [
                    {
                        "name": "environment",
                        "description": "Lighting / mood e.g. 深夜、白天、雨天、护眼",
                        "required": false
                    },
                    {
                        "name": "document_type",
                        "description": "Document type e.g. 彩色论文图表、小说、代码讲义",
                        "required": false
                    }
                ]
            },
            {
                "name": "yejian_verify_download",
                "title": "Verify Yejian PDF Installer / 校验安装包完整性",
                "description": "Check Windows or macOS v1.1.0 release info and verify local SHA-256 checksum.",
                "arguments": [
                    {
                        "name": "file_path",
                        "description": "Local downloaded .exe or .dmg path",
                        "required": false
                    }
                ]
            }
        ]
    })
}

/// Render a prompt by name with optional arguments.
pub fn get_prompt(name: &str, args: &Map<String, Value>) -> std::result::Result<Value, String> {
    let get_str = |k: &str| -> Option<String> {
        args.get(k)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
    };

    match name {
        "yejian_start_reading" => {
            let file_path = get_str("file_path");
            let goal = get_str("goal");
            let text = match file_path {
                Some(fp) => {
                    let goal_suffix = goal
                        .map(|g| format!("本次阅读目标：{g}"))
                        .unwrap_or_default();
                    format!(
                        "请用页间 PDF 工具打开本地文档 \"{fp}\"：1) 调用 yejian_pdf_info 查看页数、目录与是否有已保存阅读记忆；2) 提取第 1 页或上次记忆页码的文本；3) 根据文档类型推荐合适的背景与纸墨组合。{goal_suffix}"
                    )
                }
                None => "请调用 yejian_pdf_info (use_sample=true) 与 yejian_render_page (use_sample=true, background=\"starry_sky\", paper_ink=\"night\") 展示页间 PDF 的阅读示例与功能亮点。".to_string(),
            };
            Ok(json!({
                "description": "Start Focused PDF Reading / 开始专注阅读 PDF",
                "messages": [{
                    "role": "user",
                    "content": { "type": "text", "text": text }
                }]
            }))
        }
        "yejian_recommend_appearance" => {
            let env = get_str("environment").unwrap_or_else(|| "日常".to_string());
            let doc_type = get_str("document_type").unwrap_or_else(|| "通用文档".to_string());
            let text = format!(
                "请调用 yejian_list_themes，根据阅读环境（{env}）和文档类型（{doc_type}），从 24 种阅读背景和 15 种页面纸墨中推荐 3 组最适合的搭配，并说明智能保图（preserve_images）、双色调重着色或原色的注意事项。"
            );
            Ok(json!({
                "description": "Recommend Background & Paper-Ink / 推荐背景与纸墨搭配",
                "messages": [{
                    "role": "user",
                    "content": { "type": "text", "text": text }
                }]
            }))
        }
        "yejian_verify_download" => {
            let text = match get_str("file_path") {
                Some(fp) => format!(
                    "请调用 yejian_get_product_info 并传入 verify_file_path=\"{fp}\"，核对本地安装包的 SHA-256 校验值与官方 v1.1.0 发布文件是否一致，并给出对应的安装注意事项。"
                ),
                None => "请调用 yejian_get_product_info (section=\"downloads\") 列出页间 PDF 1.1.0 Windows 与 Mac 安装包的官方下载地址、文件大小、SHA-256 校验值与平台说明。".to_string(),
            };
            Ok(json!({
                "description": "Verify Yejian PDF Installer / 校验安装包完整性",
                "messages": [{
                    "role": "user",
                    "content": { "type": "text", "text": text }
                }]
            }))
        }
        other => Err(format!("Prompt not found: {other}")),
    }
}
