//! Strict flat LLM-agnostic JSON Schemas for all 23 MCP tools.
//!
//! Hard invariants enforced across US & Chinese LLM tool-calling validators
//! (Claude, OpenAI/Codex, Gemini, Qwen, DeepSeek, Doubao, GLM, Ernie, Hunyuan):
//! - Tool names match `^[a-z][a-z0-9_]{0,39}$`
//! - Top-level `inputSchema.type === "object"`
//! - ONLY primitive property types (`string`, `number`, `integer`, `boolean`)
//! - ZERO `$ref`, `$defs`, `definitions`, `oneOf`, `anyOf`, `allOf`, `not`, `const`,
//!   `nullable`, `array`, or nested `object` properties anywhere in the schema tree!
//! - Every property has a non-empty `description` (> 2 chars).

use serde_json::{Map, Value, json};

use crate::assets::APP_UI_URI;

/// Total tools advertised in `tools/list`:
/// 9 core v1.1.0 + 4 new model-visible + 1 MCP App entrypoint + 9 app-only = 23.
pub const TOOL_COUNT: usize = 23;

fn pdf_source_props() -> Vec<(&'static str, Value)> {
    vec![
        (
            "file_path",
            json!({
                "type": "string",
                "description": "Local file path: PDF, EPUB, DOCX, FB2, Markdown, HTML, SVG, CBZ or a picture / 本地文件路径：PDF、EPUB、DOCX、FB2、Markdown、HTML、SVG、CBZ 或图片"
            }),
        ),
        (
            "pdf_url",
            json!({
                "type": "string",
                "description": "Public http/https URL of a PDF (SSRF-guarded) / 公开 PDF 链接"
            }),
        ),
        (
            "pdf_base64",
            json!({
                "type": "string",
                "description": "Base64-encoded PDF bytes / Base64 编码的 PDF 内容"
            }),
        ),
        (
            "use_sample",
            json!({
                "type": "boolean",
                "description": "Set true to open built-in embedded Yejian sample PDF / 设为 true 打开内置示例 PDF"
            }),
        ),
        (
            "password",
            json!({
                "type": "string",
                "description": "Password for encrypted PDF (never bypassed) / 加密 PDF 密码"
            }),
        ),
    ]
}

fn app_doc_source_props() -> Vec<(&'static str, Value)> {
    vec![
        (
            "doc_id",
            json!({
                "type": "string",
                "description": "Cached open document ID returned by yejian_app_open_pdf"
            }),
        ),
        (
            "file_path",
            json!({
                "type": "string",
                "description": "Fallback local file path (PDF, EPUB, DOCX, FB2, Markdown, HTML, SVG, CBZ or a picture)"
            }),
        ),
        (
            "use_sample",
            json!({
                "type": "boolean",
                "description": "Fallback built-in sample PDF flag"
            }),
        ),
        (
            "password",
            json!({
                "type": "string",
                "description": "Optional password for encrypted PDF"
            }),
        ),
    ]
}

fn flat_schema(props: Vec<(&'static str, Value)>, required: &[&str]) -> Value {
    let mut map = Map::new();
    for (k, v) in props {
        map.insert(k.to_string(), v);
    }
    if required.is_empty() {
        json!({
            "type": "object",
            "properties": Value::Object(map)
        })
    } else {
        json!({
            "type": "object",
            "properties": Value::Object(map),
            "required": required
        })
    }
}

fn app_only_meta() -> Value {
    json!({
        "ui": {
            "resourceUri": APP_UI_URI,
            "visibility": ["app"]
        }
    })
}

/// Build the complete `tools/list` JSON response for all 23 tools.
pub fn build_tools_list() -> Value {
    let mut tools: Vec<Value> = Vec::with_capacity(TOOL_COUNT);

    // =========================================================================
    // A. 9 Core v1.1.0 Tools (100% backward-compatible + v2.0 clarity upgrades)
    // =========================================================================

    // 1. yejian_list_themes
    tools.push(json!({
        "name": "yejian_list_themes",
        "title": "List Yejian Backgrounds & Paper-Ink Themes / 列出阅读背景与纸墨配色",
        "description": "List all 24 reading backgrounds (solid/gradient/texture/atmosphere) and 15 paper-ink themes (360 preset combinations) with optional scenario recommendations. 列出页间 PDF 全部 24 种阅读背景与 15 种页面纸墨配色（360 种预设搭配）及场景推荐。",
        "inputSchema": flat_schema(vec![
            ("group", json!({
                "type": "string",
                "enum": ["all", "solid", "gradient", "texture", "atmosphere"],
                "description": "Filter backgrounds by group: all, solid, gradient, texture, atmosphere / 按背景分组筛选"
            })),
            ("polarity", json!({
                "type": "string",
                "enum": ["all", "light", "dark"],
                "description": "Filter presets by light or dark tone / 按浅色或深色筛选"
            })),
            ("scenario", json!({
                "type": "string",
                "description": "Optional reading scenario keyword e.g. night, chart, study, parchment / 可选阅读场景关键词"
            })),
        ], &[]),
        "annotations": {
            "readOnlyHint": true,
            "destructiveHint": false,
            "idempotentHint": true,
            "openWorldHint": false
        }
    }));

    // 2. yejian_get_product_info
    tools.push(json!({
        "name": "yejian_get_product_info",
        "title": "Get Yejian PDF Product Info & Verify Installer / 获取产品信息与校验安装包",
        "description": "Get Yejian PDF v2.0 Rust Edition & v1.1.0 release info, Windows/Mac download URLs, exact file sizes, SHA-256 checksums, keyboard shortcuts, and scope boundaries; optionally verify a local file against official SHA-256 checksums. 获取页间 PDF 产品信息、下载地址、SHA-256 校验值与快捷键，或校验本地安装包。",
        "inputSchema": flat_schema(vec![
            ("section", json!({
                "type": "string",
                "enum": ["all", "downloads", "shortcuts", "features", "limitations"],
                "description": "Information section to return / 要返回的产品信息板块"
            })),
            ("verify_file_path", json!({
                "type": "string",
                "description": "Optional local installer/file path to compute and compare SHA-256 checksum / 可选本地安装包路径，计算并比对官方 SHA-256"
            })),
        ], &[]),
        "annotations": {
            "readOnlyHint": true,
            "destructiveHint": false,
            "idempotentHint": true,
            "openWorldHint": false
        }
    }));

    // 3. yejian_pdf_info
    {
        let mut props = pdf_source_props();
        props.push((
            "include_outline",
            json!({
                "type": "boolean",
                "description": "Include bookmark outline array (default true) / 是否返回书签目录"
            }),
        ));
        tools.push(json!({
            "name": "yejian_pdf_info",
            "title": "Inspect PDF Metadata & Outline / 查看 PDF 元信息与目录",
            "description": "Open a PDF locally via native Rust PDFium/Hayro engine and return page count, active backend, document metadata, page dimensions, outline count, bookmark outline, and saved reading memory. Pass one of file_path, pdf_url, pdf_base64, or use_sample=true. 本地解析 PDF，返回页数、渲染引擎、元信息、书签目录与本机阅读记忆。",
            "inputSchema": flat_schema(props, &[]),
            "annotations": {
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": true
            }
        }));
    }

    // 4. yejian_read_pages
    {
        let mut props = pdf_source_props();
        props.extend([
            ("start_page", json!({
                "type": "integer",
                "minimum": 1,
                "description": "1-based start page (default 1) / 起始页码（从 1 开始）"
            })),
            ("end_page", json!({
                "type": "integer",
                "minimum": 1,
                "description": "1-based end page (default start_page+4) / 结束页码"
            })),
            ("max_chars", json!({
                "type": "integer",
                "minimum": 500,
                "maximum": 80000,
                "description": "Maximum extracted characters (default 16000) / 最大输出字符数"
            })),
            ("save_progress", json!({
                "type": "boolean",
                "description": "Save last read page into local reading memory (default false) / 是否将当前结束页写入本机阅读记忆"
            })),
        ]);
        tools.push(json!({
            "name": "yejian_read_pages",
            "title": "Read PDF Page Text / 提取 PDF 页面文本",
            "description": "Extract clean line-ordered text from a range of PDF pages using the native Rust PDF engine, optionally updating local reading progress memory. 使用本地原生引擎提取指定页码范围的文本内容，可选自动保存阅读页码记忆。",
            "inputSchema": flat_schema(props, &[]),
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": true
            }
        }));
    }

    // 5. yejian_search_pdf
    {
        let mut props = pdf_source_props();
        props.extend([
            ("query", json!({
                "type": "string",
                "minLength": 1,
                "description": "Keyword, phrase, or regex pattern to search / 要搜索的关键词、短语或正则表达式"
            })),
            ("case_sensitive", json!({
                "type": "boolean",
                "description": "Case-sensitive search (default false) / 是否区分大小写"
            })),
            ("regex", json!({
                "type": "boolean",
                "description": "Treat query as a regular expression (default false) / 是否启用正则匹配"
            })),
            ("start_page", json!({
                "type": "integer",
                "minimum": 1,
                "description": "1-based start page / 起始页码"
            })),
            ("end_page", json!({
                "type": "integer",
                "minimum": 1,
                "description": "1-based end page / 结束页码"
            })),
            ("max_matches", json!({
                "type": "integer",
                "minimum": 1,
                "maximum": 100,
                "description": "Maximum matched pages to return (default 30) / 最大返回命中页数"
            })),
        ]);
        tools.push(json!({
            "name": "yejian_search_pdf",
            "title": "Search Text Inside PDF / 搜索 PDF 内文关键词与正则",
            "description": "Search for keywords or regular expressions across PDF pages locally and return matching page numbers, context snippets, and normalized highlight bounding boxes. 本地全文检索 PDF（支持大小写与正则），返回命中页码、上下文与高亮坐标。",
            "inputSchema": flat_schema(props, &["query"]),
            "annotations": {
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": true
            }
        }));
    }

    // 6. yejian_render_page
    {
        let mut props = pdf_source_props();
        props.extend([
            ("page", json!({
                "type": "integer",
                "minimum": 1,
                "description": "1-based page number (default 1) / 要渲染的页码"
            })),
            ("zoom", json!({
                "type": "integer",
                "minimum": 25,
                "maximum": 500,
                "description": "Zoom percentage 25-500 (default 100) / 缩放比例 25-500"
            })),
            ("dpr", json!({
                "type": "number",
                "minimum": 1.0,
                "maximum": 3.0,
                "description": "HiDPI device pixel ratio 1.0-3.0 (default 2.0 for crisp Retina output) / 高分倍率（默认 2.0）"
            })),
            ("scale_factor", json!({
                "type": "number",
                "minimum": 1.0,
                "maximum": 3.0,
                "description": "Alias for dpr scale multiplier 1.0-3.0 / 高分缩放倍率别名"
            })),
            ("dpi", json!({
                "type": "integer",
                "minimum": 72,
                "maximum": 600,
                "description": "Optional explicit render DPI 72-600 (overrides zoom*dpr when set) / 可选指定渲染 DPI"
            })),
            ("background", json!({
                "type": "string",
                "description": "Background ID/Chinese name (24 presets e.g. rice_paper, starry_sky, 星空, or \"none\") / 阅读背景 ID 或中文名"
            })),
            ("paper_ink", json!({
                "type": "string",
                "description": "Paper-ink ID/Chinese name (15 presets e.g. original, night, parchment, 羊皮纸, or \"custom\") / 纸墨 ID 或中文名"
            })),
            ("custom_paper_color", json!({
                "type": "string",
                "description": "Custom paper hex color e.g. #FAF3E0 (when paper_ink=custom) / 自定义纸张十六进制颜色"
            })),
            ("custom_ink_color", json!({
                "type": "string",
                "description": "Custom ink hex color e.g. #2B2118 (when paper_ink=custom) / 自定义文字十六进制颜色"
            })),
            ("preserve_images", json!({
                "type": "boolean",
                "description": "Smart Image Preservation keeping embedded photos/charts vivid under dark/tinted paper-ink (default true) / 智能保图（默认 true）"
            })),
            ("contrast", json!({
                "type": "number",
                "minimum": 0.7,
                "maximum": 1.5,
                "description": "Tonal contrast multiplier 0.7-1.5 (default 1.0) / 对比度调节 0.7-1.5"
            })),
            ("gamma", json!({
                "type": "number",
                "minimum": 0.7,
                "maximum": 1.4,
                "description": "Gamma curve adjustment 0.7-1.4 (default 1.0) / 伽马调节 0.7-1.4"
            })),
            ("sharpen", json!({
                "type": "number",
                "minimum": 0.0,
                "maximum": 1.0,
                "description": "Edge-preserving unsharp mask strength 0.0-1.0 (default 0.0) / 文字锐化强度 0.0-1.0"
            })),
            ("rotation", json!({
                "type": "integer",
                "enum": [0, 90, 180, 270],
                "description": "Clockwise page rotation in degrees: 0, 90, 180, 270 (default 0) / 顺时针旋转角度"
            })),
            ("dim_percent", json!({
                "type": "number",
                "minimum": 0,
                "maximum": 60,
                "description": "Background dimming 0-60% (default 0) / 背景暗度 0-60%"
            })),
            ("blur_px", json!({
                "type": "number",
                "minimum": 0,
                "maximum": 16,
                "description": "Real Gaussian background blur 0-16 px (default 0) / 背景真高斯虚化 0-16 像素"
            })),
            ("include_scene", json!({
                "type": "boolean",
                "description": "Wrap page inside Yejian background scene (default true) / 是否渲染带背景氛围的阅读场景（默认 true）"
            })),
            ("format", json!({
                "type": "string",
                "enum": ["png", "jpeg", "webp"],
                "description": "Output image format (default lossless png) / 输出图片格式（默认无损 png）"
            })),
            ("output_path", json!({
                "type": "string",
                "description": "Optional local file path to save the rendered image instead of returning inline base64 / 可选本地保存路径"
            })),
            ("save_progress", json!({
                "type": "boolean",
                "description": "Save page and appearance to local reading memory (default false) / 是否同步保存阅读位置与外观偏好"
            })),
        ]);
        tools.push(json!({
            "name": "yejian_render_page",
            "title": "Render HiDPI PDF Page with Yejian Theme / 高清渲染页间主题单页",
            "description": "Render a razor-sharp HiDPI lossless PNG (or JPEG/WebP) of a PDF page with any of Yejian PDF 24 backgrounds, 15 paper-ink themes or custom colors, Smart Image Preservation, contrast/gamma/sharpen, rotation, and real Gaussian background blur. 按页间 24 种背景、15 种纸墨、智能保图与高分无损 PNG 渲染 PDF 单页。",
            "inputSchema": flat_schema(props, &[]),
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": true
            }
        }));
    }

    // 7. yejian_render_thumbnails
    {
        let mut props = pdf_source_props();
        props.extend([
            ("start_page", json!({
                "type": "integer",
                "minimum": 1,
                "description": "1-based start page (default 1) / 起始页码"
            })),
            ("end_page", json!({
                "type": "integer",
                "minimum": 1,
                "description": "1-based end page (max 16 pages per grid) / 结束页码（单次最多 16 页）"
            })),
            ("columns", json!({
                "type": "integer",
                "minimum": 2,
                "maximum": 4,
                "description": "Grid columns 2-4 (default 3) / 缩略图列数 2-4"
            })),
            ("dpr", json!({
                "type": "number",
                "minimum": 1.0,
                "maximum": 3.0,
                "description": "HiDPI scale factor for crisp thumbnails (default 2.0) / 缩略图高分倍率（默认 2.0）"
            })),
            ("background", json!({
                "type": "string",
                "description": "Background ID or Chinese name / 阅读背景 ID 或中文名"
            })),
            ("paper_ink", json!({
                "type": "string",
                "description": "Paper-ink ID or Chinese name / 纸墨 ID 或中文名"
            })),
            ("preserve_images", json!({
                "type": "boolean",
                "description": "Smart Image Preservation for themed thumbnails (default true) / 智能保图（默认 true）"
            })),
            ("format", json!({
                "type": "string",
                "enum": ["png", "jpeg", "webp"],
                "description": "Output image format (default lossless png) / 输出图片格式"
            })),
            ("output_path", json!({
                "type": "string",
                "description": "Optional local file path to save thumbnail grid image / 可选本地保存路径"
            })),
        ]);
        tools.push(json!({
            "name": "yejian_render_thumbnails",
            "title": "Render HiDPI PDF Page Thumbnail Grid / 渲染高清逐页缩略图目录",
            "description": "Render a crisp HiDPI lossless visual page thumbnail contact sheet (like Yejian PDF T shortcut) for up to 16 pages with background, paper-ink theme, and Smart Image Preservation applied. 生成高清逐页缩略图网格总览。",
            "inputSchema": flat_schema(props, &[]),
            "annotations": {
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": true
            }
        }));
    }

    // 8. yejian_reading_memory
    tools.push(json!({
        "name": "yejian_reading_memory",
        "title": "Manage Local Reading Memory & Preferences / 管理本机阅读记忆与外观偏好",
        "description": "Get, save, list, or delete local reading progress (last page, zoom, background, paper-ink, clarity settings, note) keyed by fileName::fileSize, or update default appearance preferences. 管理本机阅读页码记忆与默认背景/纸墨/缩放偏好。",
        "inputSchema": flat_schema(vec![
            ("action", json!({
                "type": "string",
                "enum": ["get", "save", "list", "delete", "get_preferences", "save_preferences"],
                "description": "Memory action to perform / 操作类型"
            })),
            ("doc_key", json!({
                "type": "string",
                "description": "Document key (fileName::fileSizeBytes), or pass file_name + file_size_bytes / 文档唯一键"
            })),
            ("file_name", json!({
                "type": "string",
                "description": "File name used with file_size_bytes when doc_key is omitted / 文件名"
            })),
            ("file_size_bytes", json!({
                "type": "integer",
                "minimum": 0,
                "description": "File size in bytes / 文件精确字节数"
            })),
            ("last_page", json!({
                "type": "integer",
                "minimum": 1,
                "description": "Last read 1-based page number / 上次阅读页码"
            })),
            ("total_pages", json!({
                "type": "integer",
                "minimum": 1,
                "description": "Total document pages / 文档总页数"
            })),
            ("scroll_ratio", json!({
                "type": "number",
                "minimum": 0.0,
                "maximum": 1.0,
                "description": "Relative vertical offset inside page (0.0-1.0) / 页内相对位置 0.0-1.0"
            })),
            ("zoom", json!({
                "type": "integer",
                "minimum": 25,
                "maximum": 500,
                "description": "Preferred zoom 25-500% / 缩放比例"
            })),
            ("background", json!({
                "type": "string",
                "description": "Background ID or Chinese name / 阅读背景"
            })),
            ("paper_ink", json!({
                "type": "string",
                "description": "Paper-ink ID or Chinese name / 页面纸墨"
            })),
            ("custom_paper_color", json!({
                "type": "string",
                "description": "Custom paper hex color / 自定义纸张颜色"
            })),
            ("custom_ink_color", json!({
                "type": "string",
                "description": "Custom ink hex color / 自定义文字颜色"
            })),
            ("dim_percent", json!({
                "type": "number",
                "minimum": 0,
                "maximum": 60,
                "description": "Background dimming 0-60% (for preferences) / 背景暗度"
            })),
            ("blur_px", json!({
                "type": "number",
                "minimum": 0,
                "maximum": 16,
                "description": "Background blur 0-16px (for preferences) / 背景虚化"
            })),
            ("preserve_images", json!({
                "type": "boolean",
                "description": "Preferred Smart Image Preservation flag / 是否开启智能保图"
            })),
            ("contrast", json!({
                "type": "number",
                "minimum": 0.7,
                "maximum": 1.5,
                "description": "Preferred contrast 0.7-1.5 / 对比度偏好"
            })),
            ("sharpen", json!({
                "type": "number",
                "minimum": 0.0,
                "maximum": 1.0,
                "description": "Preferred sharpen 0.0-1.0 / 锐化偏好"
            })),
            ("note", json!({
                "type": "string",
                "description": "Optional short reading note / 可选阅读备注"
            })),
        ], &["action"]),
        "annotations": {
            "readOnlyHint": false,
            "destructiveHint": false,
            "idempotentHint": true,
            "openWorldHint": false
        }
    }));

    // 9. yejian_export_reader_html
    {
        let mut props = pdf_source_props();
        props.extend([
            ("start_page", json!({
                "type": "integer",
                "minimum": 1,
                "description": "1-based start page (default 1) / 起始页码"
            })),
            ("end_page", json!({
                "type": "integer",
                "minimum": 1,
                "description": "1-based end page (max 12 pages) / 结束页码（最多 12 页）"
            })),
            ("background", json!({
                "type": "string",
                "description": "Initial background ID or Chinese name / 初始背景"
            })),
            ("paper_ink", json!({
                "type": "string",
                "description": "Initial paper-ink ID or Chinese name / 初始纸墨"
            })),
            ("custom_paper_color", json!({
                "type": "string",
                "description": "Custom paper hex color / 自定义纸张颜色"
            })),
            ("custom_ink_color", json!({
                "type": "string",
                "description": "Custom ink hex color / 自定义文字颜色"
            })),
            ("zoom", json!({
                "type": "integer",
                "minimum": 50,
                "maximum": 400,
                "description": "Initial zoom 50-400% (default 100) / 初始缩放"
            })),
            ("dpr", json!({
                "type": "number",
                "minimum": 1.0,
                "maximum": 3.0,
                "description": "HiDPI Retina PNG render multiplier (default 2.0) / 高分倍率（默认 2.0）"
            })),
            ("preserve_images", json!({
                "type": "boolean",
                "description": "Enable Smart Image Preservation in exported HTML (default true) / 智能保图（默认 true）"
            })),
            ("dim_percent", json!({
                "type": "number",
                "minimum": 0,
                "maximum": 60,
                "description": "Initial background dim 0-60% / 初始背景暗度"
            })),
            ("blur_px", json!({
                "type": "number",
                "minimum": 0,
                "maximum": 16,
                "description": "Initial background blur 0-16px / 初始背景虚化"
            })),
            ("rotation", json!({
                "type": "integer",
                "enum": [0, 90, 180, 270],
                "description": "Page rotation degrees (default 0) / 页面旋转角度"
            })),
            ("output_path", json!({
                "type": "string",
                "description": "Optional local .html path to write file / 可选本地 .html 保存路径"
            })),
        ]);
        tools.push(json!({
            "name": "yejian_export_reader_html",
            "title": "Export Offline HiDPI Interactive Yejian HTML Reader / 导出高清离线交互式 HTML 阅读页",
            "description": "Generate a self-contained, zero-network offline HTML5 reader with 2x Retina lossless PNG pages, Smart Image Preservation, all 24 backgrounds, 15 paper-inks, TOC outline, search, and bookmarks. 生成 2x 高分无损 PNG 离线单文件交互阅读页。",
            "inputSchema": flat_schema(props, &[]),
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": true
            }
        }));
    }

    // =========================================================================
    // B. 4 NEW Model-Visible Power Tools
    // =========================================================================

    // 10. yejian_get_outline
    tools.push(json!({
        "name": "yejian_get_outline",
        "title": "Extract PDF Table of Contents / 提取 PDF 层次化目录大纲",
        "description": "Extract the full hierarchical Table of Contents (bookmarks outline tree) and flattened index with 1-based page destinations from a PDF document. 提取 PDF 文档完整的层次化书签目录树与页码映射。",
        "inputSchema": flat_schema(pdf_source_props(), &[]),
        "annotations": {
            "readOnlyHint": true,
            "destructiveHint": false,
            "idempotentHint": true,
            "openWorldHint": true
        }
    }));

    // 11. yejian_bookmarks_notes
    tools.push(json!({
        "name": "yejian_bookmarks_notes",
        "title": "Manage Bookmarks, Highlights & Notes / 管理书签、高亮摘录与笔记导出",
        "description": "List, add, or remove local PDF bookmarks, multi-color text highlights, and page/margin notes stored in annotations.json, or export all reading notes to clean Markdown. 管理本机书签、多色高亮与页面笔记，支持导出结构化 Markdown。",
        "inputSchema": flat_schema(vec![
            ("action", json!({
                "type": "string",
                "enum": [
                    "list",
                    "add_bookmark",
                    "remove_bookmark",
                    "add_highlight",
                    "remove_highlight",
                    "add_note",
                    "save_note",
                    "delete_note",
                    "export_markdown"
                ],
                "description": "Annotation operation to perform / 书签与笔记操作类型"
            })),
            ("doc_key", json!({
                "type": "string",
                "description": "Document identity key (fileName::fileSizeBytes) / 文档唯一键"
            })),
            ("file_name", json!({
                "type": "string",
                "description": "Optional file name (used with file_size_bytes when doc_key is omitted) / 文件名"
            })),
            ("file_size_bytes", json!({
                "type": "integer",
                "minimum": 0,
                "description": "Optional exact byte size (used with file_name when doc_key is omitted) / 文件字节数"
            })),
            ("page", json!({
                "type": "integer",
                "minimum": 1,
                "description": "1-based page number for bookmark, highlight, or note / 1 基页码"
            })),
            ("title", json!({
                "type": "string",
                "description": "Bookmark title or document title for export_markdown / 书签标题或导出标题"
            })),
            ("bookmark_id", json!({
                "type": "string",
                "description": "Specific bookmark UUID for remove_bookmark (optional if page is provided) / 要删除的书签 ID"
            })),
            ("highlight_id", json!({
                "type": "string",
                "description": "Specific highlight UUID for remove_highlight / 要删除的高亮 ID"
            })),
            ("note_id", json!({
                "type": "string",
                "description": "Specific note UUID for delete_note (optional if page is provided) / 要删除的笔记 ID"
            })),
            ("color", json!({
                "type": "string",
                "enum": ["yellow", "green", "blue", "pink", "purple", "orange"],
                "description": "Highlight color palette for add_highlight (default yellow) / 高亮颜色"
            })),
            ("quote", json!({
                "type": "string",
                "description": "Quoted excerpt text for add_highlight / 高亮摘录原文"
            })),
            ("note", json!({
                "type": "string",
                "description": "Note content for add_note, save_note, or optional comment on add_highlight / 笔记或批注内容"
            })),
            ("output_path", json!({
                "type": "string",
                "description": "Optional local .md file path to write Markdown output on export_markdown / 可选导出 Markdown 文件路径"
            })),
        ], &["action"]),
        "annotations": {
            "readOnlyHint": false,
            "destructiveHint": false,
            "idempotentHint": false,
            "openWorldHint": false
        }
    }));

    // 12. yejian_pdf_toolkit
    tools.push(json!({
        "name": "yejian_pdf_toolkit",
        "title": "PDF Toolkit (Inspect, Extract, Split, Merge, Rotate) / PDF 原生工具箱",
        "description": "Perform fast native PDF inspection (version, encryption, embedded fonts, SHA-256) and manipulation (extract page ranges, split into chunks/pages, merge multiple PDFs with bookmarks, rotate pages) locally via lopdf. 本地快速执行 PDF 结构检查、提取、拆分、合并与旋转。",
        "inputSchema": flat_schema(vec![
            ("action", json!({
                "type": "string",
                "enum": ["inspect", "extract", "split", "merge", "rotate"],
                "description": "Toolkit operation: inspect, extract, split, merge, or rotate / 工具箱操作类型"
            })),
            ("file_path", json!({
                "type": "string",
                "description": "Source local file (for inspect, extract, split, rotate): PDF, or a book, document or picture that is set as a PDF first / 源文件路径，电子书、文稿和图片会先排成 PDF"
            })),
            ("file_paths", json!({
                "type": "string",
                "description": "Comma-separated list of 2+ local files in merge order (for action=merge); books, documents and pictures are set as PDF first / 合并用的逗号分隔文件路径列表，非 PDF 会先排成 PDF"
            })),
            ("output_path", json!({
                "type": "string",
                "description": "Destination local PDF path (for extract, merge, rotate) / 输出 PDF 文件路径"
            })),
            ("output_dir", json!({
                "type": "string",
                "description": "Destination directory path for split output PDFs (for action=split) / 拆分输出目录"
            })),
            ("pages", json!({
                "type": "string",
                "description": "1-based page range spec e.g. \"1-3,5\" (extract/rotate) or semicolon-separated ranges \"1-2;3-5\" (split_mode=ranges) / 页码范围字符串"
            })),
            ("split_mode", json!({
                "type": "string",
                "enum": ["single", "every", "ranges"],
                "description": "Split strategy: single (1 page per PDF), every (fixed chunk size), or ranges (custom ranges) / 拆分模式"
            })),
            ("every_n_pages", json!({
                "type": "integer",
                "minimum": 1,
                "description": "Pages per chunk when split_mode=every (default 1) / 每份页数"
            })),
            ("degrees", json!({
                "type": "integer",
                "enum": [0, 90, 180, 270, -90],
                "description": "Clockwise rotation degrees for action=rotate (e.g. 90, 180, 270, -90) / 顺时针旋转角度"
            })),
            ("add_bookmarks", json!({
                "type": "boolean",
                "description": "Add top-level bookmarks for each merged PDF (default true) / 合并时是否为每个文档添加书签"
            })),
        ], &["action"]),
        "annotations": {
            "readOnlyHint": false,
            "destructiveHint": false,
            "idempotentHint": false,
            "openWorldHint": false
        }
    }));

    // 13. yejian_reading_stats
    tools.push(json!({
        "name": "yejian_reading_stats",
        "title": "Reading Statistics & Session History / 阅读统计与历史记录",
        "description": "View global reading analytics summary, recent books list, per-book progress/pace stats, or record a completed reading session in reading-stats.json. 查看阅读时长、阅读速度、最近书籍与记录阅读会话。",
        "inputSchema": flat_schema(vec![
            ("action", json!({
                "type": "string",
                "enum": ["summary", "recent", "book", "record_session"],
                "description": "Reading stats action: summary, recent, book, or record_session / 统计操作类型"
            })),
            ("doc_key", json!({
                "type": "string",
                "description": "Document identity key (fileName::fileSizeBytes) for book or record_session / 文档唯一键"
            })),
            ("file_name", json!({
                "type": "string",
                "description": "File name for record_session / 文档文件名"
            })),
            ("file_path", json!({
                "type": "string",
                "description": "Optional local file path for record_session / 可选本地路径"
            })),
            ("total_pages", json!({
                "type": "integer",
                "minimum": 1,
                "description": "Document total pages for record_session / 文档总页数"
            })),
            ("duration_secs", json!({
                "type": "integer",
                "minimum": 1,
                "description": "Reading session duration in seconds for record_session / 本次阅读时长（秒）"
            })),
            ("start_page", json!({
                "type": "integer",
                "minimum": 1,
                "description": "1-based start page for record_session / 起始页码"
            })),
            ("end_page", json!({
                "type": "integer",
                "minimum": 1,
                "description": "1-based end page for record_session / 结束页码"
            })),
            ("visited_pages", json!({
                "type": "string",
                "description": "Optional comma-separated visited pages/ranges e.g. \"1-4,7\" for record_session / 可选已读页码列表"
            })),
            ("limit", json!({
                "type": "integer",
                "minimum": 1,
                "maximum": 100,
                "description": "Maximum recent items to return (default 10) / 返回条数上限"
            })),
        ], &["action"]),
        "annotations": {
            "readOnlyHint": false,
            "destructiveHint": false,
            "idempotentHint": false,
            "openWorldHint": false
        }
    }));

    // =========================================================================
    // C. 1 Model-Visible MCP App Entrypoint Tool
    // =========================================================================

    // 14. yejian_open_reader
    tools.push(json!({
        "name": "yejian_open_reader",
        "title": "Yejian PDF · 页间 PDF",
        "description": "Open the interactive HiDPI Yejian PDF reader panel in Antigravity sidebar, side pane, or inline view with 24 reading backgrounds, 15 paper-ink themes, Smart Image Preservation, TOC outline, thumbnails, bookmarks/notes, search, and reading memory. 打开交互式「页间 PDF」高清阅读器面板。",
        "inputSchema": flat_schema(vec![
            ("file_path", json!({
                "type": "string",
                "description": "Optional local PDF file path to open / 可选要打开的本地 PDF 路径"
            })),
            ("use_sample", json!({
                "type": "boolean",
                "description": "Open built-in Yejian sample PDF when file_path is omitted / 是否打开内置示例 PDF"
            })),
            ("page", json!({
                "type": "integer",
                "minimum": 1,
                "description": "Optional initial 1-based page number / 可选初始页码"
            })),
            ("background", json!({
                "type": "string",
                "description": "Optional initial background ID or Chinese name / 可选初始阅读背景"
            })),
            ("paper_ink", json!({
                "type": "string",
                "description": "Optional initial paper-ink ID or Chinese name / 可选初始页面纸墨"
            })),
            ("zoom", json!({
                "type": "integer",
                "minimum": 25,
                "maximum": 500,
                "description": "Optional initial zoom 25-500% / 可选初始缩放比例"
            })),
        ], &[]),
        "_meta": {
            "ui": {
                "resourceUri": APP_UI_URI
            },
            "com.google.antigravity/ui": {
                "entrypoints": [
                    { "type": "aux_pane", "title": "页间 PDF" },
                    { "type": "global", "title": "页间 PDF" }
                ]
            }
        },
        "annotations": {
            "readOnlyHint": true,
            "destructiveHint": false,
            "idempotentHint": true,
            "openWorldHint": false
        }
    }));

    // =========================================================================
    // D. 9 MCP App-Only Tools (`_meta.ui.visibility = ["app"]`)
    // =========================================================================

    // 15. yejian_app_bootstrap
    tools.push(json!({
        "name": "yejian_app_bootstrap",
        "title": "App Bootstrap",
        "description": "Load saved appearance preferences, clarity defaults, and recent reading memory for the interactive Yejian PDF UI.",
        "inputSchema": flat_schema(vec![], &[]),
        "_meta": app_only_meta()
    }));

    // 16. yejian_app_open_pdf (alias yejian_app_open_document dispatched transparently)
    tools.push(json!({
        "name": "yejian_app_open_pdf",
        "title": "App Open PDF",
        "description": "Open and cache a PDF source (local path, base64 upload, or built-in sample) for interactive Yejian UI reading.",
        "inputSchema": flat_schema(vec![
            ("file_path", json!({ "type": "string", "description": "Local PDF file path" })),
            ("pdf_base64", json!({ "type": "string", "description": "Base64-encoded PDF bytes" })),
            ("file_name", json!({ "type": "string", "description": "Original file name for uploaded PDF" })),
            ("use_sample", json!({ "type": "boolean", "description": "Open built-in embedded sample PDF" })),
            ("password", json!({ "type": "string", "description": "Optional password for encrypted PDF" })),
        ], &[]),
        "_meta": app_only_meta()
    }));

    // 17. yejian_app_render_page
    {
        let mut props = app_doc_source_props();
        props.extend([
            ("page", json!({
                "type": "integer",
                "minimum": 1,
                "description": "1-based page number to render"
            })),
            ("zoom", json!({
                "type": "integer",
                "minimum": 25,
                "maximum": 500,
                "description": "Requested zoom percentage 25-500 (default 100)"
            })),
            ("dpr", json!({
                "type": "number",
                "minimum": 1.0,
                "maximum": 3.0,
                "description": "Device pixel ratio 1.0-3.0 for 1:1 HiDPI rendering (default 2.0)"
            })),
            ("scale_factor", json!({
                "type": "number",
                "minimum": 1.0,
                "maximum": 3.0,
                "description": "Alias for dpr scale multiplier 1.0-3.0"
            })),
            ("target_width", json!({
                "type": "integer",
                "minimum": 160,
                "maximum": 8192,
                "description": "Exact target physical pixel width for 1:1 display lock"
            })),
            ("target_height", json!({
                "type": "integer",
                "minimum": 160,
                "maximum": 12000,
                "description": "Optional target physical pixel height hint"
            })),
            ("paper_ink", json!({
                "type": "string",
                "description": "Paper-ink theme ID/name or custom (default original)"
            })),
            ("custom_paper_color", json!({
                "type": "string",
                "description": "Custom paper hex color when paper_ink=custom"
            })),
            ("custom_ink_color", json!({
                "type": "string",
                "description": "Custom ink hex color when paper_ink=custom"
            })),
            ("preserve_images", json!({
                "type": "boolean",
                "description": "Smart Image Preservation keeping raster figures vivid (default true)"
            })),
            ("smart_diagram_adaptive", json!({
                "type": "boolean",
                "description": "Soften white chart backgrounds into dark paper while preserving colored data lines (default false)"
            })),
            ("contrast", json!({
                "type": "number",
                "minimum": 0.7,
                "maximum": 1.5,
                "description": "Contrast multiplier 0.7-1.5 (default 1.0)"
            })),
            ("gamma", json!({
                "type": "number",
                "minimum": 0.7,
                "maximum": 1.4,
                "description": "Gamma curve 0.7-1.4 (default 1.0)"
            })),
            ("sharpen", json!({
                "type": "number",
                "minimum": 0.0,
                "maximum": 1.0,
                "description": "Unsharp mask strength 0.0-1.0 (default 0.0)"
            })),
            ("rotation", json!({
                "type": "integer",
                "enum": [0, 90, 180, 270],
                "description": "Clockwise view rotation: 0, 90, 180, 270 (default 0)"
            })),
            ("format", json!({
                "type": "string",
                "enum": ["png", "jpeg", "webp"],
                "description": "Output image format (default webp; png for lossless PNG)"
            })),
        ]);
        tools.push(json!({
            "name": "yejian_app_render_page",
            "title": "App Render HiDPI Page",
            "description": "Render a single PDF page at exact HiDPI physical resolution with server-side Rust linear-light theming, Smart Image Preservation, contrast/sharpen, and WebP/PNG output.",
            "inputSchema": flat_schema(props, &["page"]),
            "_meta": app_only_meta()
        }));
    }

    // 18. yejian_app_thumbnails (alias yejian_app_render_thumbnails dispatched transparently)
    {
        let mut props = app_doc_source_props();
        props.extend([
            (
                "start_page",
                json!({
                    "type": "integer",
                    "minimum": 1,
                    "description": "1-based start page (default 1)"
                }),
            ),
            (
                "end_page",
                json!({
                    "type": "integer",
                    "minimum": 1,
                    "description": "1-based end page (max 12 per batch)"
                }),
            ),
            (
                "dpr",
                json!({
                    "type": "number",
                    "minimum": 1.0,
                    "maximum": 3.0,
                    "description": "Device pixel ratio for Retina thumbnails (default 2.0)"
                }),
            ),
            (
                "width",
                json!({
                    "type": "integer",
                    "minimum": 100,
                    "maximum": 600,
                    "description": "Target physical thumbnail width in pixels"
                }),
            ),
            (
                "format",
                json!({
                    "type": "string",
                    "enum": ["png", "jpeg", "webp"],
                    "description": "Output thumbnail image format (default webp)"
                }),
            ),
        ]);
        tools.push(json!({
            "name": "yejian_app_thumbnails",
            "title": "App Thumbnails",
            "description": "Render crisp HiDPI page thumbnails in batches of up to 12 for the Yejian thumbnail drawer (default WebP).",
            "inputSchema": flat_schema(props, &[]),
            "_meta": app_only_meta()
        }));
    }

    // 19. yejian_app_search
    {
        let mut props = app_doc_source_props();
        props.extend([
            (
                "query",
                json!({
                    "type": "string",
                    "minLength": 1,
                    "description": "Search keyword or regex pattern"
                }),
            ),
            (
                "case_sensitive",
                json!({
                    "type": "boolean",
                    "description": "Enable case-sensitive search (default false)"
                }),
            ),
            (
                "regex",
                json!({
                    "type": "boolean",
                    "description": "Treat query as regular expression (default false)"
                }),
            ),
            (
                "start_page",
                json!({
                    "type": "integer",
                    "minimum": 1,
                    "description": "Optional 1-based start page"
                }),
            ),
            (
                "end_page",
                json!({
                    "type": "integer",
                    "minimum": 1,
                    "description": "Optional 1-based end page"
                }),
            ),
            (
                "max_matches",
                json!({
                    "type": "integer",
                    "minimum": 1,
                    "maximum": 100,
                    "description": "Maximum matched pages (default 25)"
                }),
            ),
        ]);
        tools.push(json!({
            "name": "yejian_app_search",
            "title": "App Search PDF",
            "description": "Search text inside the active PDF (literal or regex) and return matched snippets and normalized on-page highlight boxes for the Yejian UI.",
            "inputSchema": flat_schema(props, &["query"]),
            "_meta": app_only_meta()
        }));
    }

    // 20. yejian_app_save_state (alias yejian_app_save_memory dispatched transparently)
    tools.push(json!({
        "name": "yejian_app_save_state",
        "title": "App Save State",
        "description": "Persist reading position, appearance preferences, and clarity controls from the Yejian UI into local reading-memory.json.",
        "inputSchema": flat_schema(vec![
            ("doc_key", json!({ "type": "string", "description": "Document identity key" })),
            ("file_name", json!({ "type": "string", "description": "Document file name" })),
            ("file_path", json!({ "type": "string", "description": "Optional local file path" })),
            ("file_size_bytes", json!({ "type": "integer", "minimum": 0, "description": "File size in bytes" })),
            ("last_page", json!({ "type": "integer", "minimum": 1, "description": "Last viewed 1-based page" })),
            ("total_pages", json!({ "type": "integer", "minimum": 1, "description": "Total pages" })),
            ("scroll_ratio", json!({ "type": "number", "minimum": 0.0, "maximum": 1.0, "description": "Vertical scroll ratio 0.0-1.0" })),
            ("zoom", json!({ "type": "integer", "minimum": 25, "maximum": 500, "description": "Zoom percentage 25-500" })),
            ("background", json!({ "type": "string", "description": "Background preset ID" })),
            ("paper_ink", json!({ "type": "string", "description": "Paper-ink theme ID" })),
            ("custom_paper_color", json!({ "type": "string", "description": "Custom paper hex color" })),
            ("custom_ink_color", json!({ "type": "string", "description": "Custom ink hex color" })),
            ("dim_percent", json!({ "type": "number", "minimum": 0, "maximum": 60, "description": "Background dimming 0-60%" })),
            ("blur_px", json!({ "type": "number", "minimum": 0, "maximum": 16, "description": "Background blur 0-16px" })),
            ("preserve_images", json!({ "type": "boolean", "description": "Smart Image Preservation flag" })),
            ("smart_diagram_adaptive", json!({ "type": "boolean", "description": "Adaptive diagram background softening flag" })),
            ("contrast", json!({ "type": "number", "minimum": 0.7, "maximum": 1.5, "description": "Contrast multiplier 0.7-1.5" })),
            ("gamma", json!({ "type": "number", "minimum": 0.7, "maximum": 1.4, "description": "Gamma curve 0.7-1.4" })),
            ("sharpen", json!({ "type": "number", "minimum": 0.0, "maximum": 1.0, "description": "Sharpen strength 0.0-1.0" })),
            ("rotation", json!({ "type": "integer", "enum": [0, 90, 180, 270], "description": "View rotation in degrees" })),
            ("language", json!({ "type": "string", "description": "Interface language preference (zh-CN or en)" })),
            ("ui_scale", json!({ "type": "number", "minimum": 1.0, "maximum": 2.0, "description": "Interface chrome scale 1.0-2.0" })),
            ("note", json!({ "type": "string", "description": "Optional short note" })),
        ], &[]),
        "_meta": app_only_meta()
    }));

    // 21. yejian_app_get_outline
    tools.push(json!({
        "name": "yejian_app_get_outline",
        "title": "App Get Outline",
        "description": "Retrieve the hierarchical TOC outline tree for the active document in the Yejian UI.",
        "inputSchema": flat_schema(app_doc_source_props(), &[]),
        "_meta": app_only_meta()
    }));

    // 22. yejian_app_bookmarks_notes
    tools.push(json!({
        "name": "yejian_app_bookmarks_notes",
        "title": "App Bookmarks & Notes",
        "description": "Load, save, remove, or export bookmarks and page notes for the active document in the Yejian UI.",
        "inputSchema": flat_schema(vec![
            ("action", json!({
                "type": "string",
                "enum": [
                    "list",
                    "add_bookmark",
                    "remove_bookmark",
                    "save_note",
                    "add_note",
                    "delete_note",
                    "add_highlight",
                    "remove_highlight",
                    "export_markdown"
                ],
                "description": "Bookmark/note action to execute"
            })),
            ("doc_key", json!({ "type": "string", "description": "Document identity key" })),
            ("page", json!({ "type": "integer", "minimum": 1, "description": "1-based page number" })),
            ("title", json!({ "type": "string", "description": "Bookmark or document title" })),
            ("note", json!({ "type": "string", "description": "Note text content" })),
            ("bookmark_id", json!({ "type": "string", "description": "Optional bookmark ID" })),
            ("note_id", json!({ "type": "string", "description": "Optional note ID" })),
            ("highlight_id", json!({ "type": "string", "description": "Optional highlight ID" })),
            ("color", json!({
                "type": "string",
                "enum": ["yellow", "green", "blue", "pink", "purple", "orange"],
                "description": "Optional highlight color"
            })),
            ("quote", json!({ "type": "string", "description": "Optional highlight quote text" })),
        ], &["action", "doc_key"]),
        "_meta": app_only_meta()
    }));

    // 23. yejian_app_read_pages
    {
        let mut props = app_doc_source_props();
        props.extend([
            (
                "start_page",
                json!({
                    "type": "integer",
                    "minimum": 1,
                    "description": "1-based start page (default 1)"
                }),
            ),
            (
                "end_page",
                json!({
                    "type": "integer",
                    "minimum": 1,
                    "description": "1-based end page (default start_page)"
                }),
            ),
            (
                "max_chars",
                json!({
                    "type": "integer",
                    "minimum": 200,
                    "maximum": 80000,
                    "description": "Maximum characters to extract (default 4000)"
                }),
            ),
        ]);
        tools.push(json!({
            "name": "yejian_app_read_pages",
            "title": "App Read Pages",
            "description": "Extract clean page text from the active document for the Yejian UI AI summary bridge.",
            "inputSchema": flat_schema(props, &[]),
            "_meta": app_only_meta()
        }));
    }

    debug_assert_eq!(tools.len(), TOOL_COUNT);
    json!({ "tools": tools })
}
