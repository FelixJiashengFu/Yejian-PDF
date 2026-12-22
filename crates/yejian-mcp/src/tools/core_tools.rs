//! Implementations of the 9 Core v1.1.0 tools (with v2.0 HiDPI/clarity upgrades)
//! plus the 4 NEW Model-Visible Power Tools:
//! - `yejian_get_outline`
//! - `yejian_bookmarks_notes`
//! - `yejian_pdf_toolkit`
//! - `yejian_reading_stats`

use std::path::PathBuf;

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine as _;
use serde_json::{Map, Value, json};
use yejian_core::{
    BACKGROUNDS, BackgroundGroup, DocumentMemoryPatch, GlobalPreferencesPatch, HighlightColor,
    HtmlExportOptions, ImageOutputFormat, KEYBOARD_SHORTCUTS, MAX_SPLIT_RANGES, NewReadingSession,
    PAPER_INKS, PRESET_COMBINATIONS_COUNT, PRODUCT_SCOPE, PageRotation, Polarity, RELEASE_ASSETS,
    RenderPageRequest, SearchOptions, SplitMode, ThemeRenderOptions, YEJIAN_LEGACY_RELEASE_VERSION,
    YEJIAN_RELEASE_TAG_URL, YEJIAN_REPO_URL, YEJIAN_RUST_VERSION, atomic_write_file,
    compose_page_on_scene, compose_thumbnail_grid, encode_image, export_interactive_reader_html,
    extract_pages, filter_backgrounds, filter_paper_inks, flatten_outline, inspect_pdf_details,
    make_doc_key, merge_pdfs, now_iso8601, parse_page_ranges_with_limit, recommend_themes,
    resolve_background, resolve_paper_ink, resolve_safe_local_path, rotate_pages_and_save,
    search_document, split_pdf, verify_release_asset,
};

/// Maximum number of expanded pages accepted in a single `record_session` MCP call.
const MAX_SESSION_VISITED_PAGES: usize = 1_000;

use crate::pdf_loader::{format_bytes, load_pdf_source, require_document_path};
use crate::protocol::McpServer;
use crate::tools::{
    count_outline_nodes, extract_pdf_source_args, get_opt_bool, get_opt_f32, get_opt_f64,
    get_opt_i32, get_opt_str, get_opt_str_raw, get_opt_u32, get_opt_u64, text_result,
};

// =============================================================================
// 1. yejian_list_themes
// =============================================================================
pub fn tool_list_themes(args: &Map<String, Value>) -> Result<Value> {
    let group_str = get_opt_str(args, "group").unwrap_or_else(|| "all".to_string());
    let polarity_str = get_opt_str(args, "polarity").unwrap_or_else(|| "all".to_string());
    let scenario = get_opt_str(args, "scenario");

    let group_filter = if group_str.eq_ignore_ascii_case("all") {
        None
    } else {
        Some(BackgroundGroup::parse(&group_str).ok_or_else(|| {
            anyhow!(
                "Invalid group \"{group_str}\". Expected all, solid, gradient, texture, or atmosphere."
            )
        })?)
    };

    let polarity_filter = if polarity_str.eq_ignore_ascii_case("all") {
        None
    } else {
        Some(Polarity::parse(&polarity_str).ok_or_else(|| {
            anyhow!("Invalid polarity \"{polarity_str}\". Expected all, light, or dark.")
        })?)
    };

    let bgs = filter_backgrounds(group_filter, polarity_filter);
    let inks = filter_paper_inks(polarity_filter);
    let recs = recommend_themes(scenario.as_deref());

    let bg_json: Vec<Value> = bgs
        .into_iter()
        .map(|b| {
            json!({
                "id": b.id,
                "nameZh": b.name_zh,
                "nameEn": b.name_en,
                "group": b.group,
                "groupZh": b.group_zh,
                "polarity": b.polarity,
                "baseColor": b.base_color,
                "descriptionZh": b.description_zh,
                "descriptionEn": b.description_en
            })
        })
        .collect();

    let ink_json: Vec<Value> = inks
        .into_iter()
        .map(|p| {
            json!({
                "id": p.id,
                "nameZh": p.name_zh,
                "nameEn": p.name_en,
                "mode": p.mode,
                "polarity": p.polarity,
                "paperColor": p.paper_color,
                "inkColor": p.ink_color,
                "descriptionZh": p.description_zh,
                "descriptionEn": p.description_en,
                "caveatZh": p.caveat_zh
            })
        })
        .collect();

    let payload = json!({
        "summary": {
            "totalBackgrounds": BACKGROUNDS.len(),
            "totalPaperInks": PAPER_INKS.len(),
            "presetCombinations": PRESET_COMBINATIONS_COUNT,
            "note": "360 represents 24 backgrounds x 15 paper-ink combinations; custom backgrounds (0-60% dim, real 0-16px Gaussian blur), custom paper/ink hex colors, and Smart Image Preservation (preserve_images) are also supported."
        },
        "backgrounds": bg_json,
        "paperInks": ink_json,
        "recommendations": recs
    });

    Ok(text_result(serde_json::to_string_pretty(&payload)?))
}

// =============================================================================
// 2. yejian_get_product_info
// =============================================================================
pub async fn tool_get_product_info(server: &McpServer, args: &Map<String, Value>) -> Result<Value> {
    let section = get_opt_str(args, "section").unwrap_or_else(|| "all".to_string());
    let mut obj = Map::new();
    obj.insert("product".into(), json!("Yejian PDF (页间 PDF)"));
    obj.insert("version".into(), json!(YEJIAN_RUST_VERSION));
    obj.insert(
        "legacyReleaseVersion".into(),
        json!(YEJIAN_LEGACY_RELEASE_VERSION),
    );
    obj.insert("edition".into(), json!(PRODUCT_SCOPE.edition));
    obj.insert("backend".into(), json!(server.backend_name()));
    obj.insert("repository".into(), json!(YEJIAN_REPO_URL));
    obj.insert("releaseUrl".into(), json!(YEJIAN_RELEASE_TAG_URL));

    match section.as_str() {
        "all" | "downloads" | "shortcuts" | "features" | "limitations" => {}
        other => bail!(
            "Invalid section \"{other}\". Expected all, downloads, shortcuts, features, or limitations."
        ),
    }

    if section == "all" || section == "downloads" {
        obj.insert("downloads".into(), serde_json::to_value(RELEASE_ASSETS)?);
    }
    if section == "all" || section == "shortcuts" {
        obj.insert(
            "shortcuts".into(),
            serde_json::to_value(KEYBOARD_SHORTCUTS)?,
        );
    }
    if section == "all" || section == "features" {
        obj.insert("features".into(), json!(PRODUCT_SCOPE.included_zh));
        obj.insert("newInV2Rust".into(), json!(PRODUCT_SCOPE.new_in_v2_rust_zh));
    }
    if section == "all" || section == "limitations" {
        obj.insert(
            "limitations".into(),
            json!(PRODUCT_SCOPE.legacy_v110_limitations_zh),
        );
    }

    if let Some(verify_path) = get_opt_str(args, "verify_file_path") {
        let allowed_dirs = server.config.allowed_dirs.clone();
        let verification = tokio::task::spawn_blocking(move || -> Result<_> {
            let safe_path = resolve_safe_local_path(&verify_path, &allowed_dirs)?;
            Ok(verify_release_asset(&safe_path)?)
        })
        .await??;
        obj.insert("verification".into(), serde_json::to_value(verification)?);
    }

    Ok(text_result(serde_json::to_string_pretty(&Value::Object(
        obj,
    ))?))
}

// =============================================================================
// 3. yejian_pdf_info
// =============================================================================
pub async fn tool_pdf_info(server: &McpServer, args: &Map<String, Value>) -> Result<Value> {
    let source_args = extract_pdf_source_args(args);
    let include_outline = get_opt_bool(args, "include_outline").unwrap_or(true);
    let loaded = load_pdf_source(
        &source_args,
        &server.config,
        &server.engine,
        &server.http_client,
        Some(&server.open_doc_cache),
    )
    .await?;

    let doc = loaded.doc.clone();
    let memory_store = server.memory_store.clone();
    let (page_count, page1_size, metadata, outline_tree, saved_memory) =
        tokio::task::spawn_blocking(move || {
            let count = doc.page_count();
            let size1 = if count >= 1 {
                doc.page_size_pt(1).ok()
            } else {
                None
            };
            let meta = doc.metadata().unwrap_or_default();
            let outline = doc.outline().unwrap_or_default();
            let saved = memory_store.get_document(doc.doc_key());
            (count, size1, meta, outline, saved)
        })
        .await?;

    let outline_count = count_outline_nodes(&outline_tree);
    let outline_flat = if include_outline {
        flatten_outline(&outline_tree, 120)
    } else {
        Vec::new()
    };

    let payload = json!({
        "fileName": loaded.doc.file_name(),
        "fileSizeBytes": loaded.doc.file_size_bytes(),
        "fileSizeFormatted": format_bytes(loaded.doc.file_size_bytes()),
        "docKey": loaded.doc.doc_key(),
        "sourceKind": loaded.source_kind,
        "backend": loaded.doc.backend_name(),
        "pageCount": page_count,
        "page1SizePt": page1_size,
        "metadata": metadata,
        "outlineCount": outline_count,
        "outline": outline_flat,
        "savedMemory": saved_memory
    });

    Ok(text_result(serde_json::to_string_pretty(&payload)?))
}

// =============================================================================
// 4. yejian_read_pages
// =============================================================================
pub async fn tool_read_pages(server: &McpServer, args: &Map<String, Value>) -> Result<Value> {
    let source_args = extract_pdf_source_args(args);
    let loaded = load_pdf_source(
        &source_args,
        &server.config,
        &server.engine,
        &server.http_client,
        Some(&server.open_doc_cache),
    )
    .await?;

    let total_pages = loaded.doc.page_count().max(1);
    let start_page = get_opt_u32(args, "start_page")
        .unwrap_or(1)
        .clamp(1, total_pages);
    let default_end = (start_page + 4).min(total_pages);
    let end_page = get_opt_u32(args, "end_page")
        .unwrap_or(default_end)
        .clamp(start_page, total_pages);
    let max_chars = get_opt_u32(args, "max_chars")
        .unwrap_or(16_000)
        .clamp(500, 80_000) as usize;
    let save_progress = get_opt_bool(args, "save_progress").unwrap_or(false);

    let doc = loaded.doc.clone();
    let (pages_out, truncated) =
        tokio::task::spawn_blocking(move || -> Result<(Vec<(u32, String)>, bool)> {
            let mut results = Vec::new();
            let mut used = 0usize;
            let mut was_truncated = false;
            for p in start_page..=end_page {
                let text = doc.extract_plain_text(p)?;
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
        .await??;

    if save_progress && let Some(&(last_read, _)) = pages_out.last() {
        let memory_store = server.memory_store.clone();
        let doc_key = loaded.doc.doc_key().to_string();
        let patch = DocumentMemoryPatch {
            file_name: Some(loaded.doc.file_name().to_string()),
            file_size_bytes: Some(loaded.doc.file_size_bytes()),
            last_page: Some(last_read),
            total_pages: Some(total_pages),
            file_path: loaded.local_file_path.clone(),
            ..Default::default()
        };
        let _ =
            tokio::task::spawn_blocking(move || memory_store.save_document(&doc_key, patch)).await;
    }

    let actual_end = pages_out.last().map(|(p, _)| *p).unwrap_or(end_page);
    let mut header_parts = vec![
        format!(
            "File: {} ({})",
            loaded.doc.file_name(),
            loaded.doc.doc_key()
        ),
        format!("Pages: {start_page}-{actual_end} / {total_pages}"),
    ];
    if truncated {
        header_parts.push("Note: Output truncated due to max_chars budget.".to_string());
    }

    let body = pages_out
        .into_iter()
        .map(|(p, text)| {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                format!("--- Page {p} ---\n(No selectable text on this page)")
            } else {
                format!("--- Page {p} ---\n{trimmed}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n\n");

    Ok(text_result(format!(
        "{}\n\n{}",
        header_parts.join(" | "),
        body
    )))
}

// =============================================================================
// 5. yejian_search_pdf
// =============================================================================
pub async fn tool_search_pdf(server: &McpServer, args: &Map<String, Value>) -> Result<Value> {
    let query = get_opt_str_raw(args, "query")
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("Missing required parameter \"query\" / 缺少搜索关键词 query"))?;
    let source_args = extract_pdf_source_args(args);
    let loaded = load_pdf_source(
        &source_args,
        &server.config,
        &server.engine,
        &server.http_client,
        Some(&server.open_doc_cache),
    )
    .await?;

    let opts = SearchOptions {
        query,
        case_sensitive: get_opt_bool(args, "case_sensitive").unwrap_or(false),
        regex: get_opt_bool(args, "regex").unwrap_or(false),
        start_page: get_opt_u32(args, "start_page"),
        end_page: get_opt_u32(args, "end_page"),
        max_matches: get_opt_u32(args, "max_matches").unwrap_or(30).clamp(1, 100) as usize,
        include_rects: true,
    };

    let doc = loaded.doc.clone();
    let res = tokio::task::spawn_blocking(move || search_document(&doc, &opts)).await??;
    Ok(text_result(serde_json::to_string_pretty(&res)?))
}

// =============================================================================
// 6. yejian_render_page
// =============================================================================
pub async fn tool_render_page(server: &McpServer, args: &Map<String, Value>) -> Result<Value> {
    let source_args = extract_pdf_source_args(args);
    let loaded = load_pdf_source(
        &source_args,
        &server.config,
        &server.engine,
        &server.http_client,
        Some(&server.open_doc_cache),
    )
    .await?;

    let total_pages = loaded.doc.page_count().max(1);
    let page = get_opt_u32(args, "page").unwrap_or(1);
    if page == 0 || page > total_pages {
        return Err(yejian_core::YejianError::PageOutOfRange { page, total_pages }.into());
    }

    let zoom = get_opt_u32(args, "zoom").unwrap_or(100).clamp(25, 500);
    let dpr = get_opt_f32(args, "dpr")
        .or_else(|| get_opt_f32(args, "scale_factor"))
        .unwrap_or(2.0)
        .clamp(1.0, 3.0);
    let explicit_dpi = get_opt_u32(args, "dpi").map(|d| d.clamp(72, 600));

    let scale = match explicit_dpi {
        Some(dpi) => (dpi as f32 / 72.0).clamp(0.5, 8.5),
        None => ((zoom as f32 / 100.0) * 1.35 * dpr).clamp(0.5, 8.5),
    };

    let rotation = PageRotation::from_degrees(get_opt_i32(args, "rotation").unwrap_or(0));
    let include_scene = get_opt_bool(args, "include_scene").unwrap_or(true);
    let bg_arg = get_opt_str_raw(args, "background");
    let bg_preset = if include_scene {
        resolve_background(bg_arg.as_deref())?
    } else {
        None
    };

    let custom_paper = get_opt_str(args, "custom_paper_color");
    let custom_ink = get_opt_str(args, "custom_ink_color");
    let resolved_ink = resolve_paper_ink(
        get_opt_str(args, "paper_ink").as_deref(),
        custom_paper.as_deref(),
        custom_ink.as_deref(),
    )?;

    let mut theme_opts = ThemeRenderOptions::new(resolved_ink.clone());
    theme_opts.preserve_images = get_opt_bool(args, "preserve_images").unwrap_or(true);
    if let Some(c) = get_opt_f32(args, "contrast") {
        theme_opts.contrast = c;
    }
    if let Some(g) = get_opt_f32(args, "gamma") {
        theme_opts.gamma = g;
    }
    if let Some(s) = get_opt_f32(args, "sharpen") {
        theme_opts.sharpen = s;
    }
    let theme_opts = theme_opts.clamped();

    let dim_percent = get_opt_f32(args, "dim_percent")
        .unwrap_or(0.0)
        .clamp(0.0, 60.0);
    let blur_px = get_opt_f32(args, "blur_px").unwrap_or(0.0).clamp(0.0, 16.0);
    let format_str = get_opt_str(args, "format").unwrap_or_else(|| "png".to_string());
    let format = ImageOutputFormat::parse(&format_str)
        .ok_or_else(|| anyhow!("Unsupported format \"{format_str}\". Use png, jpeg, or webp."))?;
    let output_path = get_opt_str(args, "output_path");
    let save_progress = get_opt_bool(args, "save_progress").unwrap_or(false);

    let doc = loaded.doc.clone();
    let theme_opts_render = theme_opts.clone();
    let allowed_dirs = server.config.allowed_dirs.clone();
    let (width, height, encoded_format, mime_type, byte_len, saved_out, b64) =
        tokio::task::spawn_blocking(move || -> Result<_> {
            let req = RenderPageRequest::at_scale(page, scale)
                .with_rotation(rotation)
                .with_image_boxes(theme_opts_render.preserve_images);
            let bmp = doc.render_page_themed(&req, &theme_opts_render)?;
            let composed = if let Some(bg) = bg_preset {
                compose_page_on_scene(&bmp.image, bg, dim_percent, blur_px)
            } else {
                bmp.image
            };
            let encoded = encode_image(&composed, format)?;
            let byte_len = encoded.bytes.len();
            if let Some(out_raw) = output_path {
                let safe_out = resolve_safe_local_path(&out_raw, &allowed_dirs)?;
                atomic_write_file(&safe_out, &encoded.bytes)?;
                Ok((
                    encoded.width,
                    encoded.height,
                    encoded.format,
                    encoded.mime_type,
                    byte_len,
                    Some(safe_out),
                    None,
                ))
            } else {
                let b64 = base64::engine::general_purpose::STANDARD.encode(&encoded.bytes);
                Ok((
                    encoded.width,
                    encoded.height,
                    encoded.format,
                    encoded.mime_type,
                    byte_len,
                    None,
                    Some(b64),
                ))
            }
        })
        .await??;

    if save_progress {
        let memory_store = server.memory_store.clone();
        let doc_key = loaded.doc.doc_key().to_string();
        let patch = DocumentMemoryPatch {
            file_name: Some(loaded.doc.file_name().to_string()),
            file_size_bytes: Some(loaded.doc.file_size_bytes()),
            last_page: Some(page),
            total_pages: Some(total_pages),
            zoom: Some(zoom),
            background: Some(bg_preset.map(|b| b.id).unwrap_or("none").to_string()),
            paper_ink: Some(resolved_ink.id.clone()),
            custom_paper_color: custom_paper,
            custom_ink_color: custom_ink,
            file_path: loaded.local_file_path.clone(),
            rotation: Some(rotation),
            preserve_images: Some(theme_opts.preserve_images),
            contrast: Some(theme_opts.contrast),
            gamma: Some(theme_opts.gamma),
            sharpen: Some(theme_opts.sharpen),
            ..Default::default()
        };
        let _ =
            tokio::task::spawn_blocking(move || memory_store.save_document(&doc_key, patch)).await;
    }

    let bg_label = match bg_preset {
        Some(bg) => format!("{}({})", bg.id, bg.name_zh),
        None => "none".to_string(),
    };
    let summary = format!(
        "Rendered {} page {}/{}, backend={}, size={}x{}, zoom={}%, dpr={:.2}, rotation={}°, background={}, paperInk={}({}), preserveImages={}, format={}, bytes={}",
        loaded.doc.file_name(),
        page,
        total_pages,
        loaded.doc.backend_name(),
        width,
        height,
        zoom,
        dpr,
        rotation.degrees(),
        bg_label,
        resolved_ink.id,
        resolved_ink.name_zh,
        theme_opts.preserve_images,
        encoded_format.as_str(),
        format_bytes(byte_len as u64)
    );

    if let Some(safe_out) = saved_out {
        return Ok(text_result(format!(
            "{summary}\nSaved to: {}",
            safe_out.display()
        )));
    }

    Ok(json!({
        "content": [
            { "type": "text", "text": summary },
            { "type": "image", "data": b64.unwrap_or_default(), "mimeType": mime_type }
        ]
    }))
}

// =============================================================================
// 7. yejian_render_thumbnails
// =============================================================================
pub async fn tool_render_thumbnails(
    server: &McpServer,
    args: &Map<String, Value>,
) -> Result<Value> {
    let source_args = extract_pdf_source_args(args);
    let loaded = load_pdf_source(
        &source_args,
        &server.config,
        &server.engine,
        &server.http_client,
        Some(&server.open_doc_cache),
    )
    .await?;

    let total_pages = loaded.doc.page_count().max(1);
    let start_page = get_opt_u32(args, "start_page")
        .unwrap_or(1)
        .clamp(1, total_pages);
    let default_end = (start_page + 8).min(total_pages);
    let end_page = get_opt_u32(args, "end_page")
        .unwrap_or(default_end)
        .clamp(start_page, (start_page + 15).min(total_pages));
    let columns = get_opt_u32(args, "columns").unwrap_or(3).clamp(2, 4);
    let dpr = get_opt_f32(args, "dpr").unwrap_or(2.0).clamp(1.0, 3.0);
    let bg_preset = resolve_background(get_opt_str_raw(args, "background").as_deref())?
        .unwrap_or(&BACKGROUNDS[0]);
    let resolved_ink = resolve_paper_ink(get_opt_str(args, "paper_ink").as_deref(), None, None)?;
    let mut theme_opts = ThemeRenderOptions::new(resolved_ink);
    theme_opts.preserve_images = get_opt_bool(args, "preserve_images").unwrap_or(true);
    let format_str = get_opt_str(args, "format").unwrap_or_else(|| "png".to_string());
    let format = ImageOutputFormat::parse(&format_str)
        .ok_or_else(|| anyhow!("Unsupported format \"{format_str}\". Use png, jpeg, or webp."))?;
    let output_path = get_opt_str(args, "output_path");

    let thumb_width = (220.0 * dpr).round().clamp(160.0, 720.0) as u32;
    let doc = loaded.doc.clone();
    let allowed_dirs = server.config.allowed_dirs.clone();
    let (width, height, mime_type, byte_len, saved_out, b64) =
        tokio::task::spawn_blocking(move || -> Result<_> {
            let mut thumbs = Vec::with_capacity((end_page - start_page + 1) as usize);
            for p in start_page..=end_page {
                let req = RenderPageRequest::at_width(p, thumb_width)
                    .with_image_boxes(theme_opts.preserve_images);
                let bmp = doc.render_page_themed(&req, &theme_opts)?;
                thumbs.push((p, bmp.image));
            }
            let grid_img = compose_thumbnail_grid(&thumbs, columns, bg_preset);
            let encoded = encode_image(&grid_img, format)?;
            let byte_len = encoded.bytes.len();
            if let Some(out_raw) = output_path {
                let safe_out = resolve_safe_local_path(&out_raw, &allowed_dirs)?;
                atomic_write_file(&safe_out, &encoded.bytes)?;
                Ok((
                    encoded.width,
                    encoded.height,
                    encoded.mime_type,
                    byte_len,
                    Some(safe_out),
                    None,
                ))
            } else {
                let b64 = base64::engine::general_purpose::STANDARD.encode(&encoded.bytes);
                Ok((
                    encoded.width,
                    encoded.height,
                    encoded.mime_type,
                    byte_len,
                    None,
                    Some(b64),
                ))
            }
        })
        .await??;

    let summary = format!(
        "Thumbnail grid for {}: pages {start_page}-{end_page} of {total_pages} ({width}x{height}, dpr={dpr:.2}, {})",
        loaded.doc.file_name(),
        format_bytes(byte_len as u64)
    );

    if let Some(safe_out) = saved_out {
        return Ok(text_result(format!(
            "{summary}\nSaved to: {}",
            safe_out.display()
        )));
    }

    Ok(json!({
        "content": [
            { "type": "text", "text": summary },
            { "type": "image", "data": b64.unwrap_or_default(), "mimeType": mime_type }
        ]
    }))
}

// =============================================================================
// 8. yejian_reading_memory
// =============================================================================
pub async fn tool_reading_memory(server: &McpServer, args: &Map<String, Value>) -> Result<Value> {
    let action = get_opt_str(args, "action")
        .ok_or_else(|| anyhow!("Missing required parameter \"action\""))?;

    let resolve_doc_key = || -> Result<String> {
        if let Some(k) = get_opt_str(args, "doc_key") {
            return Ok(k);
        }
        if let (Some(name), Some(size)) = (
            get_opt_str(args, "file_name"),
            get_opt_u64(args, "file_size_bytes"),
        ) {
            return Ok(make_doc_key(&name, size));
        }
        bail!(
            "Provide doc_key or both file_name and file_size_bytes / 请提供 doc_key，或同时提供 file_name 与 file_size_bytes"
        );
    };

    let normalized_bg = match get_opt_str_raw(args, "background") {
        Some(raw) if !raw.trim().is_empty() => Some(
            resolve_background(Some(&raw))?
                .map(|b| b.id)
                .unwrap_or("none")
                .to_string(),
        ),
        _ => None,
    };
    let custom_paper = get_opt_str(args, "custom_paper_color");
    let custom_ink = get_opt_str(args, "custom_ink_color");
    let normalized_ink = match get_opt_str(args, "paper_ink") {
        Some(raw) => {
            Some(resolve_paper_ink(Some(&raw), custom_paper.as_deref(), custom_ink.as_deref())?.id)
        }
        None => None,
    };

    let store = server.memory_store.clone();
    let payload = match action.as_str() {
        "list" => {
            tokio::task::spawn_blocking(move || {
                let docs = store.list_documents();
                let prefs = store.get_preferences();
                json!({
                    "storagePath": store.storage_path(),
                    "preferences": prefs,
                    "documents": docs
                })
            })
            .await?
        }
        "get" => {
            let key = resolve_doc_key()?;
            tokio::task::spawn_blocking(move || {
                let doc = store.get_document(&key);
                json!({
                    "docKey": key,
                    "found": doc.is_some(),
                    "document": doc
                })
            })
            .await?
        }
        "save" => {
            let key = resolve_doc_key()?;
            let patch = DocumentMemoryPatch {
                file_name: get_opt_str(args, "file_name"),
                file_size_bytes: get_opt_u64(args, "file_size_bytes"),
                last_page: get_opt_u32(args, "last_page"),
                total_pages: get_opt_u32(args, "total_pages"),
                scroll_ratio: get_opt_f64(args, "scroll_ratio"),
                zoom: get_opt_u32(args, "zoom"),
                background: normalized_bg,
                paper_ink: normalized_ink,
                custom_paper_color: custom_paper,
                custom_ink_color: custom_ink,
                note: get_opt_str(args, "note"),
                preserve_images: get_opt_bool(args, "preserve_images"),
                contrast: get_opt_f32(args, "contrast"),
                sharpen: get_opt_f32(args, "sharpen"),
                ..Default::default()
            };
            let saved =
                tokio::task::spawn_blocking(move || store.save_document(&key, patch)).await??;
            json!({ "saved": true, "document": saved })
        }
        "delete" => {
            let key = resolve_doc_key()?;
            let key_clone = key.clone();
            let deleted =
                tokio::task::spawn_blocking(move || store.delete_document(&key_clone)).await??;
            json!({ "docKey": key, "deleted": deleted })
        }
        "get_preferences" => {
            tokio::task::spawn_blocking(move || {
                let prefs = store.get_preferences();
                json!({
                    "storagePath": store.storage_path(),
                    "preferences": prefs
                })
            })
            .await?
        }
        "save_preferences" => {
            let patch = GlobalPreferencesPatch {
                background: normalized_bg,
                paper_ink: normalized_ink,
                zoom: get_opt_u32(args, "zoom"),
                dim_percent: get_opt_f32(args, "dim_percent"),
                blur_px: get_opt_f32(args, "blur_px"),
                custom_paper_color: custom_paper,
                custom_ink_color: custom_ink,
                preserve_images: get_opt_bool(args, "preserve_images"),
                contrast: get_opt_f32(args, "contrast"),
                sharpen: get_opt_f32(args, "sharpen"),
                ..Default::default()
            };
            let prefs =
                tokio::task::spawn_blocking(move || store.save_preferences(patch)).await??;
            json!({ "saved": true, "preferences": prefs })
        }
        other => bail!("Invalid action \"{other}\" for yejian_reading_memory"),
    };

    Ok(text_result(serde_json::to_string_pretty(&payload)?))
}

// =============================================================================
// 9. yejian_export_reader_html
// =============================================================================
pub async fn tool_export_reader_html(
    server: &McpServer,
    args: &Map<String, Value>,
) -> Result<Value> {
    let source_args = extract_pdf_source_args(args);
    let loaded = load_pdf_source(
        &source_args,
        &server.config,
        &server.engine,
        &server.http_client,
        Some(&server.open_doc_cache),
    )
    .await?;
    let output_path = get_opt_str(args, "output_path");

    let opts = HtmlExportOptions {
        start_page: get_opt_u32(args, "start_page").unwrap_or(1),
        end_page: get_opt_u32(args, "end_page"),
        max_pages: Some(12),
        background: get_opt_str(args, "background").or_else(|| Some("rice_paper".to_string())),
        paper_ink: get_opt_str(args, "paper_ink").or_else(|| Some("original".to_string())),
        custom_paper_color: get_opt_str(args, "custom_paper_color"),
        custom_ink_color: get_opt_str(args, "custom_ink_color"),
        zoom: get_opt_u32(args, "zoom").unwrap_or(100),
        dpr: get_opt_f32(args, "dpr").unwrap_or(2.0),
        dim_percent: get_opt_f32(args, "dim_percent").unwrap_or(0.0),
        blur_px: get_opt_f32(args, "blur_px").unwrap_or(0.0),
        preserve_images: get_opt_bool(args, "preserve_images").unwrap_or(true),
        rotation: PageRotation::from_degrees(get_opt_i32(args, "rotation").unwrap_or(0)),
    };

    let doc = loaded.doc.clone();
    let allowed_dirs = server.config.allowed_dirs.clone();
    let (exported, saved_out) = tokio::task::spawn_blocking(move || -> Result<_> {
        let exported = export_interactive_reader_html(&doc, &opts)?;
        let saved_out = if let Some(out_raw) = output_path {
            let safe_out = resolve_safe_local_path(&out_raw, &allowed_dirs)?;
            atomic_write_file(&safe_out, exported.html.as_bytes())?;
            Some(safe_out)
        } else {
            None
        };
        Ok((exported, saved_out))
    })
    .await??;

    if let Some(safe_out) = saved_out {
        return Ok(text_result(format!(
            "Exported interactive HiDPI Yejian HTML reader for {} (pages {}-{}/{}, {}) to: {}",
            loaded.doc.file_name(),
            exported.start_page,
            exported.end_page,
            exported.total_pages,
            format_bytes(exported.byte_len as u64),
            safe_out.display()
        )));
    }

    Ok(text_result(exported.html))
}

// =============================================================================
// 10. yejian_get_outline (NEW Model-Visible Tool)
// =============================================================================
pub async fn tool_get_outline(server: &McpServer, args: &Map<String, Value>) -> Result<Value> {
    let source_args = extract_pdf_source_args(args);
    let loaded = load_pdf_source(
        &source_args,
        &server.config,
        &server.engine,
        &server.http_client,
        Some(&server.open_doc_cache),
    )
    .await?;
    let doc = loaded.doc.clone();
    let outline_tree = tokio::task::spawn_blocking(move || doc.outline()).await??;
    let total_items = count_outline_nodes(&outline_tree);
    let flat_outline = flatten_outline(&outline_tree, 500);

    let payload = json!({
        "fileName": loaded.doc.file_name(),
        "docKey": loaded.doc.doc_key(),
        "pageCount": loaded.doc.page_count(),
        "backend": loaded.doc.backend_name(),
        "outlineCount": total_items,
        "outline": outline_tree,
        "flatOutline": flat_outline
    });

    Ok(text_result(serde_json::to_string_pretty(&payload)?))
}

// =============================================================================
// 11. yejian_bookmarks_notes (NEW Model-Visible Tool)
// =============================================================================
pub fn parse_highlight_color(raw: Option<&str>) -> HighlightColor {
    match raw.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("green") => HighlightColor::Green,
        Some("blue") => HighlightColor::Blue,
        Some("pink") => HighlightColor::Pink,
        Some("purple") => HighlightColor::Purple,
        Some("orange") => HighlightColor::Orange,
        _ => HighlightColor::Yellow,
    }
}

pub async fn execute_bookmarks_notes_action(
    server: &McpServer,
    args: &Map<String, Value>,
) -> Result<(String, Value)> {
    let action = get_opt_str(args, "action")
        .ok_or_else(|| anyhow!("Missing required parameter \"action\""))?;

    let doc_key = if let Some(k) = get_opt_str(args, "doc_key") {
        k
    } else if let (Some(name), Some(size)) = (
        get_opt_str(args, "file_name"),
        get_opt_u64(args, "file_size_bytes"),
    ) {
        make_doc_key(&name, size)
    } else {
        bail!("Provide doc_key or both file_name and file_size_bytes");
    };

    let store = server.annotation_store.clone();
    let allowed_dirs = server.config.allowed_dirs.clone();
    let args_owned = args.clone();

    tokio::task::spawn_blocking(move || -> Result<(String, Value)> {
        match action.as_str() {
            "list" => {
                let ann = store.get_document_annotations(&doc_key);
                let payload = json!({
                    "storagePath": store.storage_path(),
                    "docKey": ann.doc_key,
                    "bookmarks": ann.bookmarks,
                    "highlights": ann.highlights,
                    "notes": ann.notes
                });
                Ok(("ok".to_string(), payload))
            }
            "add_bookmark" => {
                let page = get_opt_u32(&args_owned, "page").unwrap_or(1).max(1);
                let title =
                    get_opt_str(&args_owned, "title").unwrap_or_else(|| format!("第 {page} 页"));
                let entry = store.add_bookmark(&doc_key, page, title)?;
                let ann = store.get_document_annotations(&doc_key);
                Ok((
                    format!("Added bookmark on page {page}"),
                    json!({
                        "added": true,
                        "bookmark": entry,
                        "bookmarks": ann.bookmarks
                    }),
                ))
            }
            "remove_bookmark" => {
                let removed = if let Some(id) = get_opt_str(&args_owned, "bookmark_id") {
                    store.remove_bookmark(&doc_key, &id)?
                } else if let Some(page) = get_opt_u32(&args_owned, "page") {
                    let existing = store.get_document_annotations(&doc_key);
                    let mut any = false;
                    for bm in existing.bookmarks.into_iter().filter(|b| b.page == page) {
                        if store.remove_bookmark(&doc_key, &bm.id)? {
                            any = true;
                        }
                    }
                    any
                } else {
                    bail!("Provide bookmark_id or page for remove_bookmark");
                };
                let ann = store.get_document_annotations(&doc_key);
                Ok((
                    format!("remove_bookmark removed={removed}"),
                    json!({ "removed": removed, "bookmarks": ann.bookmarks }),
                ))
            }
            "add_highlight" => {
                let page = get_opt_u32(&args_owned, "page").unwrap_or(1).max(1);
                let quote = get_opt_str(&args_owned, "quote")
                    .ok_or_else(|| anyhow!("Parameter \"quote\" is required for add_highlight"))?;
                let color = parse_highlight_color(get_opt_str(&args_owned, "color").as_deref());
                let note = get_opt_str(&args_owned, "note");
                let entry = store.add_highlight(&doc_key, page, color, quote, note, Vec::new())?;
                Ok((
                    format!("Added highlight on page {page}"),
                    json!({ "added": true, "highlight": entry }),
                ))
            }
            "remove_highlight" => {
                let id = get_opt_str(&args_owned, "highlight_id").ok_or_else(|| {
                    anyhow!("Parameter \"highlight_id\" is required for remove_highlight")
                })?;
                let removed = store.remove_highlight(&doc_key, &id)?;
                Ok((
                    format!("remove_highlight removed={removed}"),
                    json!({ "removed": removed, "highlightId": id }),
                ))
            }
            "add_note" => {
                let page = get_opt_u32(&args_owned, "page").unwrap_or(1).max(1);
                let content = get_opt_str(&args_owned, "note")
                    .ok_or_else(|| anyhow!("Parameter \"note\" is required for add_note"))?;
                let entry = store.add_note(&doc_key, page, content, None)?;
                let ann = store.get_document_annotations(&doc_key);
                Ok((
                    format!("Added note on page {page}"),
                    json!({ "added": true, "note": entry, "notes": ann.notes }),
                ))
            }
            "save_note" => {
                // Upsert note for a page (used by reader.html's per-page note editor)
                let page = get_opt_u32(&args_owned, "page").unwrap_or(1).max(1);
                let content = get_opt_str(&args_owned, "note")
                    .ok_or_else(|| anyhow!("Parameter \"note\" is required for save_note"))?;
                let existing = store.get_document_annotations(&doc_key);
                let saved = if let Some(first) = existing.notes.iter().find(|n| n.page == page) {
                    store
                        .update_note(&doc_key, &first.id, content)?
                        .context("Failed to update note")?
                } else {
                    store.add_note(&doc_key, page, content, None)?
                };
                let ann = store.get_document_annotations(&doc_key);
                Ok((
                    format!("Saved note on page {page}"),
                    json!({ "saved": true, "note": saved, "notes": ann.notes }),
                ))
            }
            "delete_note" => {
                let removed = if let Some(id) = get_opt_str(&args_owned, "note_id") {
                    store.remove_note(&doc_key, &id)?
                } else if let Some(page) = get_opt_u32(&args_owned, "page") {
                    let existing = store.get_document_annotations(&doc_key);
                    let mut any = false;
                    for n in existing.notes.into_iter().filter(|n| n.page == page) {
                        if store.remove_note(&doc_key, &n.id)? {
                            any = true;
                        }
                    }
                    any
                } else {
                    bail!("Provide note_id or page for delete_note");
                };
                let ann = store.get_document_annotations(&doc_key);
                Ok((
                    format!("delete_note removed={removed}"),
                    json!({ "removed": removed, "notes": ann.notes }),
                ))
            }
            "export_markdown" => {
                let doc_title = get_opt_str(&args_owned, "title")
                    .or_else(|| doc_key.split("::").next().map(ToString::to_string))
                    .unwrap_or_else(|| doc_key.clone());
                let markdown = store.export_notes_markdown(&doc_key, &doc_title);
                if let Some(out_raw) = get_opt_str(&args_owned, "output_path") {
                    let safe_out = resolve_safe_local_path(&out_raw, &allowed_dirs)?;
                    atomic_write_file(&safe_out, markdown.as_bytes())?;
                    return Ok((
                        format!("Exported Markdown to {}", safe_out.display()),
                        json!({
                            "docKey": doc_key,
                            "savedTo": safe_out.display().to_string(),
                            "bytes": markdown.len(),
                            "markdown": markdown
                        }),
                    ));
                }
                Ok((
                    markdown.clone(),
                    json!({
                        "docKey": doc_key,
                        "bytes": markdown.len(),
                        "markdown": markdown
                    }),
                ))
            }
            other => bail!("Invalid action \"{other}\" for bookmarks/notes tool"),
        }
    })
    .await?
}

pub async fn tool_bookmarks_notes(server: &McpServer, args: &Map<String, Value>) -> Result<Value> {
    let (_summary, payload) = execute_bookmarks_notes_action(server, args).await?;
    Ok(text_result(serde_json::to_string_pretty(&payload)?))
}

// =============================================================================
// 12. yejian_pdf_toolkit (NEW Model-Visible Tool)
// =============================================================================
pub async fn tool_pdf_toolkit(server: &McpServer, args: &Map<String, Value>) -> Result<Value> {
    let action = get_opt_str(args, "action")
        .ok_or_else(|| anyhow!("Missing required parameter \"action\""))?;
    let allowed = server.config.allowed_dirs.clone();

    match action.as_str() {
        "inspect" => {
            let raw = get_opt_str(args, "file_path")
                .ok_or_else(|| anyhow!("Parameter \"file_path\" is required for action=inspect"))?;
            let details = tokio::task::spawn_blocking(move || -> Result<_> {
                let safe = resolve_safe_local_path(&raw, &allowed)?;
                require_document_path(&safe)?;
                Ok(inspect_pdf_details(&safe)?)
            })
            .await??;
            Ok(text_result(serde_json::to_string_pretty(&details)?))
        }
        "extract" => {
            let raw_in = get_opt_str(args, "file_path")
                .ok_or_else(|| anyhow!("Parameter \"file_path\" is required for action=extract"))?;
            let raw_out = get_opt_str(args, "output_path").ok_or_else(|| {
                anyhow!("Parameter \"output_path\" is required for action=extract")
            })?;
            let pages = get_opt_str(args, "pages")
                .ok_or_else(|| anyhow!("Parameter \"pages\" is required for action=extract"))?;
            let summary = tokio::task::spawn_blocking(move || -> Result<_> {
                let safe_in = resolve_safe_local_path(&raw_in, &allowed)?;
                require_document_path(&safe_in)?;
                let safe_out = resolve_safe_local_path(&raw_out, &allowed)?;
                Ok(extract_pages(&safe_in, &safe_out, &pages)?)
            })
            .await??;
            Ok(text_result(serde_json::to_string_pretty(&summary)?))
        }
        "split" => {
            let raw_in = get_opt_str(args, "file_path")
                .ok_or_else(|| anyhow!("Parameter \"file_path\" is required for action=split"))?;
            let raw_dir = get_opt_str(args, "output_dir")
                .ok_or_else(|| anyhow!("Parameter \"output_dir\" is required for action=split"))?;
            let split_mode_str =
                get_opt_str(args, "split_mode").unwrap_or_else(|| "single".to_string());
            let split_mode = match split_mode_str.as_str() {
                "single" => SplitMode::SinglePages,
                "every" => {
                    SplitMode::EveryNPages(get_opt_u32(args, "every_n_pages").unwrap_or(1).max(1))
                }
                "ranges" => {
                    let raw_ranges = get_opt_str(args, "pages").ok_or_else(|| {
                        anyhow!(
                            "Parameter \"pages\" (semicolon-separated ranges e.g. \"1-2;3-4\") is required when split_mode=ranges"
                        )
                    })?;
                    let mut parsed = Vec::new();
                    for part in raw_ranges
                        .split(';')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        if parsed.len() >= MAX_SPLIT_RANGES {
                            bail!(
                                "Parameter \"pages\" exceeds maximum allowed {MAX_SPLIT_RANGES} semicolon-separated ranges"
                            );
                        }
                        parsed.push(part.to_string());
                    }
                    if parsed.is_empty() {
                        bail!("No valid ranges provided in \"pages\"");
                    }
                    SplitMode::Ranges(parsed)
                }
                other => bail!("Invalid split_mode \"{other}\". Use single, every, or ranges."),
            };
            let (out_dir_display, outputs) = tokio::task::spawn_blocking(move || -> Result<_> {
                let safe_in = resolve_safe_local_path(&raw_in, &allowed)?;
                require_document_path(&safe_in)?;
                let safe_dir = resolve_safe_local_path(&raw_dir, &allowed)?;
                let out_dir_display = safe_dir.display().to_string();
                let outputs = split_pdf(&safe_in, &safe_dir, split_mode)?;
                Ok((out_dir_display, outputs))
            })
            .await??;
            let payload = json!({
                "outputDir": out_dir_display,
                "fileCount": outputs.len(),
                "files": outputs
            });
            Ok(text_result(serde_json::to_string_pretty(&payload)?))
        }
        "merge" => {
            let raw_list = get_opt_str(args, "file_paths").ok_or_else(|| {
                anyhow!(
                    "Parameter \"file_paths\" (comma-separated paths) is required for action=merge"
                )
            })?;
            let raw_out = get_opt_str(args, "output_path")
                .ok_or_else(|| anyhow!("Parameter \"output_path\" is required for action=merge"))?;
            let raw_items: Vec<String> = raw_list
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .collect();
            if raw_items.len() < 2 {
                bail!(
                    "action=merge requires at least 2 comma-separated PDF paths in \"file_paths\""
                );
            }
            let add_bookmarks = get_opt_bool(args, "add_bookmarks").unwrap_or(true);
            let summary = tokio::task::spawn_blocking(move || -> Result<_> {
                let mut safe_inputs: Vec<PathBuf> = Vec::with_capacity(raw_items.len());
                for item in &raw_items {
                    let safe = resolve_safe_local_path(item, &allowed)?;
                    require_document_path(&safe)?;
                    safe_inputs.push(safe);
                }
                let safe_out = resolve_safe_local_path(&raw_out, &allowed)?;
                let refs: Vec<&std::path::Path> =
                    safe_inputs.iter().map(PathBuf::as_path).collect();
                Ok(merge_pdfs(&refs, &safe_out, add_bookmarks)?)
            })
            .await??;
            Ok(text_result(serde_json::to_string_pretty(&summary)?))
        }
        "rotate" => {
            let raw_in = get_opt_str(args, "file_path")
                .ok_or_else(|| anyhow!("Parameter \"file_path\" is required for action=rotate"))?;
            let raw_out = get_opt_str(args, "output_path").ok_or_else(|| {
                anyhow!("Parameter \"output_path\" is required for action=rotate")
            })?;
            let degrees = get_opt_i32(args, "degrees")
                .ok_or_else(|| anyhow!("Parameter \"degrees\" is required for action=rotate"))?;
            let pages = get_opt_str(args, "pages");
            let summary = tokio::task::spawn_blocking(move || -> Result<_> {
                let safe_in = resolve_safe_local_path(&raw_in, &allowed)?;
                require_document_path(&safe_in)?;
                let safe_out = resolve_safe_local_path(&raw_out, &allowed)?;
                Ok(rotate_pages_and_save(
                    &safe_in,
                    &safe_out,
                    pages.as_deref(),
                    degrees,
                )?)
            })
            .await??;
            Ok(text_result(serde_json::to_string_pretty(&summary)?))
        }
        other => bail!("Invalid action \"{other}\" for yejian_pdf_toolkit"),
    }
}

// =============================================================================
// 13. yejian_reading_stats (NEW Model-Visible Tool)
// =============================================================================
pub async fn tool_reading_stats(server: &McpServer, args: &Map<String, Value>) -> Result<Value> {
    let action = get_opt_str(args, "action")
        .ok_or_else(|| anyhow!("Missing required parameter \"action\""))?;
    let limit = get_opt_u32(args, "limit").unwrap_or(10).clamp(1, 100) as usize;
    let store = server.stats_store.clone();

    let payload = match action.as_str() {
        "summary" => {
            tokio::task::spawn_blocking(move || {
                let summary = store.summary(limit);
                json!({
                    "storagePath": store.storage_path(),
                    "summary": summary
                })
            })
            .await?
        }
        "recent" => {
            tokio::task::spawn_blocking(move || {
                let books = store.recent_books(limit);
                json!({
                    "storagePath": store.storage_path(),
                    "recentBooks": books
                })
            })
            .await?
        }
        "book" => {
            let doc_key = get_opt_str(args, "doc_key")
                .ok_or_else(|| anyhow!("Parameter \"doc_key\" is required for action=book"))?;
            tokio::task::spawn_blocking(move || {
                let stats = store.get_book_stats(&doc_key);
                let progress_ratio = stats.as_ref().map(|b| b.progress_ratio());
                let avg_secs_per_page = stats.as_ref().map(|b| b.avg_secs_per_page());
                json!({
                    "docKey": doc_key,
                    "found": stats.is_some(),
                    "book": stats,
                    "progressRatio": progress_ratio,
                    "avgSecsPerPage": avg_secs_per_page
                })
            })
            .await?
        }
        "record_session" => {
            let doc_key = get_opt_str(args, "doc_key").ok_or_else(|| {
                anyhow!("Parameter \"doc_key\" is required for action=record_session")
            })?;
            let file_name = get_opt_str(args, "file_name")
                .or_else(|| doc_key.split("::").next().map(ToString::to_string))
                .unwrap_or_else(|| "document.pdf".to_string());
            let total_pages = get_opt_u32(args, "total_pages").unwrap_or(1).max(1);
            let duration_secs = get_opt_u64(args, "duration_secs").unwrap_or(60).max(1);
            let start_page = get_opt_u32(args, "start_page").unwrap_or(1).max(1);
            let end_page = get_opt_u32(args, "end_page").unwrap_or(start_page).max(1);
            let visited_pages = match get_opt_str(args, "visited_pages") {
                Some(spec) => parse_page_ranges_with_limit(
                    &spec,
                    total_pages.max(end_page),
                    MAX_SESSION_VISITED_PAGES,
                )
                .map_err(|e| anyhow!("Invalid \"visited_pages\": {e}"))?,
                None => {
                    let lo = start_page.min(end_page);
                    let hi = start_page.max(end_page);
                    if hi - lo <= 200 {
                        (lo..=hi).collect()
                    } else {
                        vec![start_page, end_page]
                    }
                }
            };
            let now = now_iso8601();
            let new_session = NewReadingSession {
                doc_key: doc_key.clone(),
                file_name,
                file_path: get_opt_str(args, "file_path"),
                total_pages,
                started_at: now.clone(),
                ended_at: now,
                duration_secs,
                start_page,
                end_page,
                visited_pages,
            };
            tokio::task::spawn_blocking(move || -> Result<Value> {
                let session = store.record_session(new_session)?;
                let book = store.get_book_stats(&doc_key);
                Ok(json!({
                    "recorded": true,
                    "session": session,
                    "book": book
                }))
            })
            .await??
        }
        other => bail!("Invalid action \"{other}\" for yejian_reading_stats"),
    };

    Ok(text_result(serde_json::to_string_pretty(&payload)?))
}
