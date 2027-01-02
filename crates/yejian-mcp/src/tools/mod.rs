//! Tool dispatcher and shared argument/result helpers.

pub mod app_tools;
pub mod core_tools;
pub mod schemas;

use serde_json::{Map, Value, json};
use yejian_core::{
    OutlineNode, ThemeRenderOptions, YejianDocument, YejianError, resolve_paper_ink,
};

use crate::pdf_loader::{LoadedPdf, PdfSourceArgs, load_pdf_source};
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
        Err(err) => tool_error_from_anyhow(&err),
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

pub fn tool_error_with_code(message: &str, error_code: &str, params: Value) -> Value {
    json!({
        "content": [{
            "type": "text",
            "text": format!("Error: {message}")
        }],
        "structuredContent": {
            "errorCode": error_code,
            "params": params
        },
        "isError": true
    })
}

/// Map a [`YejianError`] variant to a stable `(errorCode, safeParams)` pair
/// suitable for client-side localization without leaking internal paths,
/// environment variable names, or stack traces.
pub fn yejian_error_to_code_and_params(err: &YejianError) -> (&'static str, Value) {
    match err {
        YejianError::PasswordRequired => ("PASSWORD_REQUIRED", json!({})),
        YejianError::InvalidPassword => ("INVALID_PASSWORD", json!({})),
        YejianError::FileTooLarge {
            actual_bytes,
            max_bytes,
        } => {
            let max_mb = ((*max_bytes as f64) / (1024.0 * 1024.0)).max(0.1);
            let actual_mb = ((*actual_bytes as f64) / (1024.0 * 1024.0)).max(0.01);
            (
                "FILE_TOO_LARGE",
                json!({
                    "actualBytes": actual_bytes,
                    "maxBytes": max_bytes,
                    "actualMb": (actual_mb * 10.0).round() / 10.0,
                    "maxMb": (max_mb * 10.0).round() / 10.0,
                }),
            )
        }
        YejianError::InvalidPdf(_) => ("INVALID_PDF", json!({})),
        YejianError::Import { kind, .. } => ("IMPORT_FAILED", json!({ "reason": kind.code() })),
        YejianError::ProtectedBook => ("PROTECTED_BOOK", json!({})),
        YejianError::PageOutOfRange { page, total_pages } => (
            "PAGE_OUT_OF_RANGE",
            json!({
                "page": page,
                "totalPages": total_pages,
            }),
        ),
        YejianError::UnknownBackground { input, .. } => {
            ("UNKNOWN_BACKGROUND", json!({ "input": input }))
        }
        YejianError::UnknownPaperInk { input, .. } => {
            ("UNKNOWN_PAPER_INK", json!({ "input": input }))
        }
        YejianError::InvalidColor(value) => ("INVALID_COLOR", json!({ "value": value })),
        YejianError::PathDenied { .. } => ("PATH_DENIED", json!({})),
        YejianError::InvalidPath(_) => ("INVALID_PATH", json!({})),
        YejianError::SsrfBlocked { .. } => ("SSRF_BLOCKED", json!({})),
        YejianError::InvalidUrl { .. } => ("INVALID_URL", json!({})),
        YejianError::InvalidRegex { .. } => ("INVALID_REGEX", json!({})),
        YejianError::InvalidPageRange { spec, .. } => {
            ("INVALID_PAGE_RANGE", json!({ "spec": spec }))
        }
        YejianError::Backend(_) => ("BACKEND_ERROR", json!({})),
        YejianError::Toolkit(_) => ("TOOLKIT_ERROR", json!({})),
        YejianError::Cancelled => ("CANCELLED", json!({})),
        YejianError::Image(_) => ("IMAGE_ERROR", json!({})),
        YejianError::Storage(_) => ("STORAGE_ERROR", json!({})),
        YejianError::Io(io_err) => match io_err.kind() {
            std::io::ErrorKind::NotFound => ("FILE_NOT_FOUND", json!({})),
            std::io::ErrorKind::PermissionDenied => ("PERMISSION_DENIED", json!({})),
            _ => ("IO_ERROR", json!({})),
        },
        YejianError::Json(_) => ("SERIALIZATION_ERROR", json!({})),
    }
}

/// Convert an `anyhow::Error` from a tool handler into a backward-compatible MCP
/// error payload containing `isError: true`, `content[0].text`, and
/// `structuredContent.errorCode`.
pub fn tool_error_from_anyhow(err: &anyhow::Error) -> Value {
    let message = err.to_string();
    for cause in err.chain() {
        if let Some(yejian_err) = cause.downcast_ref::<YejianError>() {
            let (code, params) = yejian_error_to_code_and_params(yejian_err);
            return tool_error_with_code(&message, code, params);
        }
    }
    tool_error_with_code(&message, "INTERNAL_ERROR", json!({}))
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

pub(crate) async fn load_pdf_for_tool(
    server: &McpServer,
    args: &Map<String, Value>,
) -> std::result::Result<LoadedPdf, YejianError> {
    let source_args = extract_pdf_source_args(args);
    load_pdf_source(
        &source_args,
        &server.config,
        &server.engine,
        &server.http_client,
        Some(&server.open_doc_cache),
    )
    .await
}

pub(crate) struct ParsedThemeRenderOptions {
    pub theme_opts: ThemeRenderOptions,
    pub custom_paper_color: Option<String>,
    pub custom_ink_color: Option<String>,
}

pub(crate) fn parse_theme_render_options(
    args: &Map<String, Value>,
) -> std::result::Result<ParsedThemeRenderOptions, YejianError> {
    let custom_paper_color = get_opt_str(args, "custom_paper_color");
    let custom_ink_color = get_opt_str(args, "custom_ink_color");
    let resolved_ink = resolve_paper_ink(
        get_opt_str(args, "paper_ink").as_deref(),
        custom_paper_color.as_deref(),
        custom_ink_color.as_deref(),
    )?;

    let mut theme_opts = ThemeRenderOptions::new(resolved_ink);
    theme_opts.preserve_images = get_opt_bool(args, "preserve_images").unwrap_or(true);
    theme_opts.smart_diagram_adaptive =
        get_opt_bool(args, "smart_diagram_adaptive").unwrap_or(false);
    if let Some(c) = get_opt_f32(args, "contrast") {
        theme_opts.contrast = c;
    }
    if let Some(g) = get_opt_f32(args, "gamma") {
        theme_opts.gamma = g;
    }
    if let Some(s) = get_opt_f32(args, "sharpen") {
        theme_opts.sharpen = s;
    }

    Ok(ParsedThemeRenderOptions {
        theme_opts: theme_opts.clamped(),
        custom_paper_color,
        custom_ink_color,
    })
}

pub(crate) async fn extract_page_text_range(
    doc: YejianDocument,
    start_page: u32,
    end_page: u32,
    max_chars: usize,
    trim_before_count: bool,
) -> anyhow::Result<(Vec<(u32, String)>, bool)> {
    tokio::task::spawn_blocking(move || -> anyhow::Result<(Vec<(u32, String)>, bool)> {
        let mut results = Vec::new();
        let mut used = 0usize;
        let mut was_truncated = false;
        for p in start_page..=end_page {
            let raw = doc.extract_plain_text(p)?;
            let text = if trim_before_count {
                raw.trim().to_string()
            } else {
                raw
            };
            let char_len = text.chars().count();
            if used + char_len > max_chars && !results.is_empty() {
                was_truncated = true;
                break;
            }
            if char_len > max_chars {
                let clipped: String = text.chars().take(max_chars).collect();
                results.push((p, clipped));
                was_truncated = true;
                break;
            }
            used += char_len;
            results.push((p, text));
        }
        Ok((results, was_truncated))
    })
    .await?
}

pub fn count_outline_nodes(nodes: &[OutlineNode]) -> usize {
    nodes
        .iter()
        .map(|n| 1 + count_outline_nodes(&n.children))
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_yejian_error_variants_to_structured_error_codes() {
        let cases: Vec<(YejianError, &str)> = vec![
            (YejianError::PasswordRequired, "PASSWORD_REQUIRED"),
            (YejianError::InvalidPassword, "INVALID_PASSWORD"),
            (
                YejianError::FileTooLarge {
                    actual_bytes: 20 * 1024 * 1024,
                    max_bytes: 10 * 1024 * 1024,
                },
                "FILE_TOO_LARGE",
            ),
            (YejianError::InvalidPdf("bad header".into()), "INVALID_PDF"),
            (
                YejianError::PageOutOfRange {
                    page: 9,
                    total_pages: 4,
                },
                "PAGE_OUT_OF_RANGE",
            ),
            (
                YejianError::PathDenied {
                    path: "/etc/passwd".into(),
                },
                "PATH_DENIED",
            ),
            (
                YejianError::SsrfBlocked {
                    url: "http://127.0.0.1/secret.pdf".into(),
                    reason: "loopback".into(),
                },
                "SSRF_BLOCKED",
            ),
            (
                YejianError::Io(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "missing",
                )),
                "FILE_NOT_FOUND",
            ),
        ];

        for (err, expected_code) in cases {
            let anyhow_err: anyhow::Error = err.into();
            let payload = tool_error_from_anyhow(&anyhow_err);
            assert_eq!(payload["isError"], json!(true));
            assert!(
                payload["content"][0]["text"]
                    .as_str()
                    .unwrap()
                    .starts_with("Error: ")
            );
            assert_eq!(payload["structuredContent"]["errorCode"], json!(expected_code));
        }

        // Verify safe numeric parameters for FILE_TOO_LARGE and PAGE_OUT_OF_RANGE
        let large = tool_error_from_anyhow(
            &YejianError::FileTooLarge {
                actual_bytes: 25 * 1024 * 1024,
                max_bytes: 10 * 1024 * 1024,
            }
            .into(),
        );
        assert_eq!(large["structuredContent"]["params"]["maxMb"], json!(10.0));
        assert_eq!(large["structuredContent"]["params"]["actualMb"], json!(25.0));

        let range = tool_error_from_anyhow(
            &YejianError::PageOutOfRange {
                page: 12,
                total_pages: 5,
            }
            .into(),
        );
        assert_eq!(range["structuredContent"]["params"]["page"], json!(12));
        assert_eq!(range["structuredContent"]["params"]["totalPages"], json!(5));

        // Verify PATH_DENIED does not leak YEJIAN_ALLOWED_DIRS in structured params
        let denied = tool_error_from_anyhow(
            &YejianError::PathDenied {
                path: "/secret/file.pdf".into(),
            }
            .into(),
        );
        let params_str = denied["structuredContent"]["params"].to_string();
        assert!(!params_str.contains("YEJIAN_ALLOWED_DIRS"));
        assert!(!params_str.contains("/secret/file.pdf"));

        // Verify wrapped anyhow error still downcasts YejianError via error chain
        let wrapped = anyhow::Error::new(YejianError::InvalidPassword).context("while opening");
        let wrapped_payload = tool_error_from_anyhow(&wrapped);
        assert_eq!(
            wrapped_payload["structuredContent"]["errorCode"],
            json!("INVALID_PASSWORD")
        );

        // Non-YejianError falls back to INTERNAL_ERROR
        let generic = tool_error_from_anyhow(&anyhow::anyhow!("unexpected boom"));
        assert_eq!(generic["isError"], json!(true));
        assert_eq!(
            generic["structuredContent"]["errorCode"],
            json!("INTERNAL_ERROR")
        );
    }

    #[test]
    fn parse_theme_render_options_defaults_overrides_and_clamps() {
        let empty = Map::new();
        let defaults = parse_theme_render_options(&empty).expect("default options should parse");
        assert_eq!(defaults.theme_opts.paper_ink.id, "original");
        assert!(defaults.theme_opts.preserve_images);
        assert_eq!(defaults.theme_opts.contrast, 1.0);
        assert_eq!(defaults.theme_opts.gamma, 1.0);
        assert_eq!(defaults.theme_opts.sharpen, 0.0);
        assert!(defaults.custom_paper_color.is_none());
        assert!(defaults.custom_ink_color.is_none());

        let mut custom = Map::new();
        custom.insert("paper_ink".into(), json!("custom"));
        custom.insert("custom_paper_color".into(), json!("#112233"));
        custom.insert("custom_ink_color".into(), json!("#ddeeff"));
        custom.insert("preserve_images".into(), json!(false));
        custom.insert("contrast".into(), json!(9.0));
        custom.insert("gamma".into(), json!(0.1));
        custom.insert("sharpen".into(), json!(5.0));

        let parsed = parse_theme_render_options(&custom).expect("custom options should parse");
        assert_eq!(parsed.theme_opts.paper_ink.id, "custom");
        assert_eq!(parsed.custom_paper_color.as_deref(), Some("#112233"));
        assert_eq!(parsed.custom_ink_color.as_deref(), Some("#ddeeff"));
        assert!(!parsed.theme_opts.preserve_images);
        let mut expected = ThemeRenderOptions::new(parsed.theme_opts.paper_ink.clone());
        expected.preserve_images = false;
        expected.contrast = 9.0;
        expected.gamma = 0.1;
        expected.sharpen = 5.0;
        let expected = expected.clamped();
        assert_eq!(parsed.theme_opts.contrast, expected.contrast);
        assert_eq!(parsed.theme_opts.gamma, expected.gamma);
        assert_eq!(parsed.theme_opts.sharpen, expected.sharpen);

        let mut invalid = Map::new();
        invalid.insert("paper_ink".into(), json!("nonexistent_ink_preset"));
        assert!(matches!(
            parse_theme_render_options(&invalid),
            Err(YejianError::UnknownPaperInk { .. })
        ));
    }

    fn build_two_page_padded_pdf() -> Vec<u8> {
        use lopdf::{Document, Object, Stream, dictionary};

        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let font_id = doc.add_object(dictionary! {
            "Type" => "Font",
            "Subtype" => "Type1",
            "BaseFont" => "Helvetica",
        });
        let resources_id = doc.add_object(dictionary! {
            "Font" => dictionary! {
                "F1" => font_id,
            },
        });

        let mut kids = Vec::new();
        for text in ["        Hello        ", "        World        "] {
            let content = format!("BT /F1 12 Tf 72 720 Td ({text}) Tj ET");
            let content_id = doc.add_object(Stream::new(dictionary! {}, content.into_bytes()));
            let page_id = doc.add_object(dictionary! {
                "Type" => "Page",
                "Parent" => pages_id,
                "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
                "Resources" => resources_id,
                "Contents" => content_id,
            });
            kids.push(Object::Reference(page_id));
        }

        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => kids,
                "Count" => 2,
            }),
        );
        let catalog_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", catalog_id);

        let mut out = Vec::new();
        doc.save_to(&mut out).expect("save synthetic pdf");
        out
    }

    #[tokio::test]
    async fn extract_page_text_range_respects_trim_before_count_modes() {
        let engine = yejian_core::PdfEngine::auto();
        let pdf_bytes = build_two_page_padded_pdf();
        let doc = engine
            .open_bytes(pdf_bytes, "padded.pdf", None)
            .expect("open synthetic pdf");

        let raw_p1 = doc.extract_plain_text(1).expect("extract page 1");
        let raw_p2 = doc.extract_plain_text(2).expect("extract page 2");
        let trimmed_p1_len = raw_p1.trim().chars().count();
        let trimmed_p2_len = raw_p2.trim().chars().count();
        let raw_p1_len = raw_p1.chars().count();
        let raw_p2_len = raw_p2.chars().count();
        let trimmed_total = trimmed_p1_len + trimmed_p2_len;
        assert!(
            raw_p1_len + raw_p2_len > trimmed_total,
            "expected padded synthetic PDF to have untrimmed whitespace: p1={raw_p1:?}, p2={raw_p2:?}"
        );

        // Budget fits both trimmed pages, even though untrimmed text is longer.
        let (trimmed_pages, trimmed_truncated) =
            extract_page_text_range(doc.clone(), 1, 2, trimmed_total, true)
                .await
                .expect("trim_before_count=true");
        assert!(!trimmed_truncated);
        assert_eq!(trimmed_pages.len(), 2);
        assert_eq!(trimmed_pages[0], (1, raw_p1.trim().to_string()));
        assert_eq!(trimmed_pages[1], (2, raw_p2.trim().to_string()));

        // Verify trim_before_count=false counts raw characters before trimming.
        let (raw_pages, raw_truncated) =
            extract_page_text_range(doc.clone(), 1, 2, trimmed_total, false)
                .await
                .expect("trim_before_count=false");
        assert!(raw_truncated);
        assert_eq!(raw_pages.len(), 1);
        assert_eq!(raw_pages[0].0, 1);

        // Single-page clipping works in both modes.
        let (clipped_raw, was_clipped_raw) = extract_page_text_range(doc.clone(), 1, 2, 3, false)
            .await
            .expect("clip raw");
        assert!(was_clipped_raw);
        assert_eq!(clipped_raw.len(), 1);
        assert_eq!(clipped_raw[0].1.chars().count(), 3);

        let (clipped_trim, was_clipped_trim) = extract_page_text_range(doc, 1, 2, 3, true)
            .await
            .expect("clip trimmed");
        assert!(was_clipped_trim);
        assert_eq!(clipped_trim.len(), 1);
        assert_eq!(clipped_trim[0], (1, "Hel".to_string()));
    }

    #[test]
    fn import_errors_map_to_import_failed_with_structured_reason() {
        for kind in yejian_core::ImportErrorKind::ALL {
            let err = YejianError::import_with_detail(kind, "internal/path/secret.xml");
            let (code, params) = yejian_error_to_code_and_params(&err);
            assert_eq!(code, "IMPORT_FAILED");
            assert_eq!(params["reason"], json!(kind.code()));
            assert!(
                !params.to_string().contains("secret.xml"),
                "safeParams must not leak internal detail: {params}"
            );
        }
    }
}
