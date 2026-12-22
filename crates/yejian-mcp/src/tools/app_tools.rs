//! MCP App entrypoint (`yejian_open_reader`) and all 9 App-Only tools
//! (`_meta.ui.visibility = ["app"]`) aligned 100% with `mcp/ui/reader.html` wire protocol.

use std::path::Path;
use std::sync::Arc;

use anyhow::{Result, anyhow};
use futures::future::try_join_all;
use serde_json::{Map, Value, json};
use tokio::sync::Semaphore;
use yejian_core::{
    DocumentMemoryPatch, GlobalPreferencesPatch, ImageOutputFormat, PageRotation,
    RenderPageRequest, SearchOptions, ThemeRenderOptions, YejianError, encode_image,
    resolve_background, resolve_paper_ink, search_document,
};

use crate::pdf_loader::load_pdf_source;
use crate::protocol::McpServer;
use crate::render_cache::{CachedRender, RenderCacheKey, RenderSizingKey};
use crate::tools::core_tools::execute_bookmarks_notes_action;
use crate::tools::{
    count_outline_nodes, extract_pdf_source_args, get_opt_bool, get_opt_f32, get_opt_f64,
    get_opt_i32, get_opt_str, get_opt_str_raw, get_opt_u32, get_opt_u64,
};

// =============================================================================
// 14. yejian_open_reader (Model-Visible MCP App Entrypoint)
// =============================================================================
pub async fn tool_open_reader(server: &McpServer, args: &Map<String, Value>) -> Result<Value> {
    let memory_store = server.memory_store.clone();
    let (prefs, recent) = tokio::task::spawn_blocking(move || {
        (
            memory_store.get_preferences(),
            memory_store.list_documents(),
        )
    })
    .await?;

    let resolved_bg = match get_opt_str(args, "background") {
        Some(bg) => resolve_background(Some(&bg))?
            .map(|b| b.id.to_string())
            .unwrap_or_else(|| prefs.background.clone()),
        None => prefs.background.clone(),
    };
    let resolved_ink = match get_opt_str(args, "paper_ink") {
        Some(ink) => resolve_paper_ink(Some(&ink), None, None)?.id,
        None => prefs.paper_ink.clone(),
    };

    let file_path = get_opt_str(args, "file_path");
    let use_sample = get_opt_bool(args, "use_sample").unwrap_or(file_path.is_none());
    let initial_page = get_opt_u32(args, "page");
    let initial_zoom = get_opt_u32(args, "zoom")
        .unwrap_or(prefs.zoom)
        .clamp(25, 500);

    let target_label = match file_path.as_deref() {
        Some(fp) => Path::new(fp)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| fp.to_string()),
        None => "sample-yejian.pdf（内置阅读示例）".to_string(),
    };

    Ok(json!({
        "content": [{
            "type": "text",
            "text": format!(
                "已打开「页间 PDF」交互阅读器：{}（引擎: {}，背景: {}，纸墨: {}，最近记忆文档: {} 份）。",
                target_label,
                server.backend_name(),
                resolved_bg,
                resolved_ink,
                recent.len()
            )
        }],
        "structuredContent": {
            "initialFilePath": file_path.unwrap_or_default(),
            "initialUseSample": use_sample,
            "initialPage": initial_page,
            "initialBackground": resolved_bg,
            "initialPaperInk": resolved_ink,
            "initialZoom": initial_zoom,
            "recentCount": recent.len(),
            "backend": server.backend_name()
        }
    }))
}

// =============================================================================
// 15. yejian_app_bootstrap
// =============================================================================
pub async fn tool_app_bootstrap(server: &McpServer) -> Result<Value> {
    let memory_store = server.memory_store.clone();
    let (preferences, recent_docs) = tokio::task::spawn_blocking(move || {
        (
            memory_store.get_preferences(),
            memory_store.list_documents(),
        )
    })
    .await?;
    Ok(json!({
        "content": [{ "type": "text", "text": "ok" }],
        "structuredContent": {
            "preferences": preferences,
            "recentDocs": recent_docs,
            "backend": server.backend_name()
        }
    }))
}

// =============================================================================
// 16. yejian_app_open_pdf (alias: yejian_app_open_document)
// =============================================================================
pub async fn tool_app_open_pdf(server: &McpServer, args: &Map<String, Value>) -> Result<Value> {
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
    let memory_store = server.memory_store.clone();
    let (page_count, metadata, outline, saved_memory) = tokio::task::spawn_blocking(move || {
        let count = doc.page_count();
        let meta = doc.metadata().unwrap_or_default();
        let outline = doc.outline().unwrap_or_default();
        let saved = memory_store.get_document(doc.doc_key());
        (count, meta, outline, saved)
    })
    .await?;

    let doc_key = loaded.doc.doc_key().to_string();
    let file_name = loaded.doc.file_name().to_string();
    let file_size_bytes = loaded.doc.file_size_bytes();
    let backend = loaded.doc.backend_name();
    let doc_id = server.open_doc_cache.insert_or_reuse(loaded).await;

    Ok(json!({
        "content": [{ "type": "text", "text": format!("Opened {file_name}") }],
        "structuredContent": {
            "docId": doc_id,
            "docKey": doc_key,
            "fileName": file_name,
            "fileSizeBytes": file_size_bytes,
            "pageCount": page_count,
            "backend": backend,
            "metadata": metadata,
            "outline": outline,
            "savedMemory": saved_memory
        }
    }))
}

// =============================================================================
// 17. yejian_app_render_page
// =============================================================================
pub async fn tool_app_render_page(server: &McpServer, args: &Map<String, Value>) -> Result<Value> {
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
    let page =
        get_opt_u32(args, "page").ok_or_else(|| anyhow!("Missing required parameter \"page\""))?;
    if page == 0 || page > total_pages {
        return Err(YejianError::PageOutOfRange { page, total_pages }.into());
    }

    let zoom = get_opt_u32(args, "zoom").unwrap_or(100).clamp(25, 500);
    let dpr = get_opt_f32(args, "dpr")
        .or_else(|| get_opt_f32(args, "scale_factor"))
        .unwrap_or(2.0)
        .clamp(1.0, 3.0);
    let target_width = get_opt_u32(args, "target_width").map(|w| w.clamp(160, 8192));
    let rotation = PageRotation::from_degrees(get_opt_i32(args, "rotation").unwrap_or(0));

    let custom_paper = get_opt_str(args, "custom_paper_color");
    let custom_ink = get_opt_str(args, "custom_ink_color");
    let resolved_ink = resolve_paper_ink(
        get_opt_str(args, "paper_ink").as_deref(),
        custom_paper.as_deref(),
        custom_ink.as_deref(),
    )?;

    let mut theme_opts = ThemeRenderOptions::new(resolved_ink);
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

    let format_str = get_opt_str(args, "format").unwrap_or_else(|| "webp".to_string());
    let format = ImageOutputFormat::parse(&format_str).unwrap_or(ImageOutputFormat::Webp);

    let scale = ((zoom as f32 / 100.0) * 1.35 * dpr).clamp(0.5, 8.5);
    let sizing = match target_width {
        Some(tw) => RenderSizingKey::TargetWidth(tw),
        None => RenderSizingKey::from_scale(scale),
    };
    let cache_key = RenderCacheKey::for_page(
        loaded.doc.doc_key(),
        page,
        sizing,
        rotation,
        &theme_opts,
        format,
    );

    let cached = if let Some(hit) = server.render_cache.get(&cache_key) {
        hit
    } else {
        let doc = loaded.doc.clone();
        let theme_opts_for_render = theme_opts.clone();
        let rendered = tokio::task::spawn_blocking(move || -> Result<CachedRender> {
            let base_req = if let Some(tw) = target_width {
                RenderPageRequest::at_width(page, tw)
            } else {
                RenderPageRequest::at_scale(page, scale)
            };
            let req = base_req
                .with_rotation(rotation)
                .with_max_dimension(8192)
                .with_image_boxes(true);

            let bmp = doc.render_page_themed(&req, &theme_opts_for_render)?;
            let pw = bmp.width.max(1) as f32;
            let ph = bmp.height.max(1) as f32;
            let boxes: Vec<Value> = bmp
                .image_rects
                .iter()
                .map(|r| {
                    json!({
                        "x": r.x0 as f32 / pw,
                        "y": r.y0 as f32 / ph,
                        "w": r.width() as f32 / pw,
                        "h": r.height() as f32 / ph
                    })
                })
                .collect();
            let encoded = encode_image(&bmp.image, format)?;
            Ok(CachedRender {
                bytes: encoded.bytes,
                width: encoded.width,
                height: encoded.height,
                mime_type: encoded.mime_type,
                image_boxes: boxes,
            })
        })
        .await??;
        let rendered = Arc::new(rendered);
        server.render_cache.insert(cache_key, rendered.clone());
        rendered
    };

    let data_url = cached.to_data_url();

    Ok(json!({
        "content": [{ "type": "text", "text": format!("Page {page}/{total_pages}") }],
        "structuredContent": {
            "page": page,
            "totalPages": total_pages,
            "width": cached.width,
            "height": cached.height,
            "dpr": dpr,
            "scaleFactor": dpr,
            "themeApplied": true,
            "rotationApplied": true,
            "imageBoxes": cached.image_boxes,
            "mimeType": cached.mime_type,
            "dataUrl": data_url
        }
    }))
}

// =============================================================================
// 18. yejian_app_thumbnails (alias: yejian_app_render_thumbnails)
// =============================================================================
pub async fn tool_app_thumbnails(server: &McpServer, args: &Map<String, Value>) -> Result<Value> {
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
    let end_page = get_opt_u32(args, "end_page")
        .unwrap_or((start_page + 11).min(total_pages))
        .clamp(start_page, (start_page + 11).min(total_pages));
    let dpr = get_opt_f32(args, "dpr").unwrap_or(2.0).clamp(1.0, 3.0);
    let target_w = get_opt_u32(args, "width")
        .unwrap_or_else(|| (130.0 * dpr).round() as u32)
        .clamp(100, 600);
    let format_str = get_opt_str(args, "format").unwrap_or_else(|| "webp".to_string());
    let format = ImageOutputFormat::parse(&format_str).unwrap_or(ImageOutputFormat::Webp);

    let doc_key = loaded.doc.doc_key().to_string();
    let count = (end_page - start_page + 1) as usize;
    let mut results: Vec<Option<Arc<CachedRender>>> = vec![None; count];
    let mut missing: Vec<(usize, u32, RenderCacheKey)> = Vec::new();

    for (idx, p) in (start_page..=end_page).enumerate() {
        let key = RenderCacheKey::for_thumbnail(&doc_key, p, target_w, format);
        if let Some(hit) = server.render_cache.get(&key) {
            results[idx] = Some(hit);
        } else {
            missing.push((idx, p, key));
        }
    }

    if !missing.is_empty() {
        let max_concurrency = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            .clamp(1, 4);
        let semaphore = Arc::new(Semaphore::new(max_concurrency));
        let doc = loaded.doc.clone();

        let rendered_missing = try_join_all(missing.into_iter().map(|(idx, p, key)| {
            let sem = semaphore.clone();
            let doc = doc.clone();
            async move {
                let _permit = sem
                    .acquire_owned()
                    .await
                    .map_err(|e| anyhow!("thumbnail concurrency semaphore closed: {e}"))?;
                let rendered = tokio::task::spawn_blocking(move || -> Result<CachedRender> {
                    let req = RenderPageRequest::at_width(p, target_w);
                    let bmp = doc.render_page(&req)?;
                    let encoded = encode_image(&bmp.image, format)?;
                    Ok(CachedRender {
                        bytes: encoded.bytes,
                        width: encoded.width,
                        height: encoded.height,
                        mime_type: encoded.mime_type,
                        image_boxes: Vec::new(),
                    })
                })
                .await??;
                Ok::<(usize, RenderCacheKey, Arc<CachedRender>), anyhow::Error>((
                    idx,
                    key,
                    Arc::new(rendered),
                ))
            }
        }))
        .await?;

        for (idx, key, entry) in rendered_missing {
            server.render_cache.insert(key, entry.clone());
            results[idx] = Some(entry);
        }
    }

    let mut thumbnails = Vec::with_capacity(count);
    for (idx, p) in (start_page..=end_page).enumerate() {
        let entry = results[idx]
            .as_ref()
            .ok_or_else(|| anyhow!("Missing rendered thumbnail for page {p}"))?;
        thumbnails.push(json!({
            "page": p,
            "width": entry.width,
            "height": entry.height,
            "dataUrl": entry.to_data_url()
        }));
    }

    Ok(json!({
        "content": [{ "type": "text", "text": format!("Thumbnails {start_page}-{end_page}") }],
        "structuredContent": {
            "startPage": start_page,
            "endPage": end_page,
            "totalPages": total_pages,
            "thumbnails": thumbnails
        }
    }))
}

// =============================================================================
// 19. yejian_app_search
// =============================================================================
pub async fn tool_app_search(server: &McpServer, args: &Map<String, Value>) -> Result<Value> {
    let query = get_opt_str_raw(args, "query")
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("Missing required parameter \"query\""))?;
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
        max_matches: get_opt_u32(args, "max_matches").unwrap_or(25).clamp(1, 100) as usize,
        include_rects: true,
    };

    let doc = loaded.doc.clone();
    let res = tokio::task::spawn_blocking(move || search_document(&doc, &opts)).await??;

    // Shape `matches[].rects` with `{ x, y, w, h }` matching `mcp/ui/reader.html` highlight overlays!
    let ui_matches: Vec<Value> = res
        .matches
        .iter()
        .map(|m| {
            let rects: Vec<Value> = m
                .highlights
                .iter()
                .map(|h| {
                    json!({
                        "x": h.rect_norm.x,
                        "y": h.rect_norm.y,
                        "w": h.rect_norm.width,
                        "h": h.rect_norm.height
                    })
                })
                .collect();
            json!({
                "page": m.page,
                "count": m.count,
                "snippets": m.snippets,
                "rects": rects
            })
        })
        .collect();

    Ok(json!({
        "content": [{ "type": "text", "text": format!("{} matches", res.total_matches) }],
        "structuredContent": {
            "fileName": res.file_name,
            "docKey": res.doc_key,
            "query": res.query,
            "isRegex": res.is_regex,
            "caseSensitive": res.case_sensitive,
            "totalPages": res.total_pages,
            "searchedFrom": res.searched_from,
            "searchedTo": res.searched_to,
            "totalMatches": res.total_matches,
            "matches": ui_matches
        }
    }))
}

// =============================================================================
// 20. yejian_app_save_state (alias: yejian_app_save_memory)
// =============================================================================
pub async fn tool_app_save_state(server: &McpServer, args: &Map<String, Value>) -> Result<Value> {
    let background = get_opt_str(args, "background");
    let paper_ink = get_opt_str(args, "paper_ink");
    let custom_paper_color = get_opt_str(args, "custom_paper_color");
    let custom_ink_color = get_opt_str(args, "custom_ink_color");
    let zoom = get_opt_u32(args, "zoom");
    let dim_percent = get_opt_f32(args, "dim_percent");
    let blur_px = get_opt_f32(args, "blur_px");
    let preserve_images = get_opt_bool(args, "preserve_images");
    let contrast = get_opt_f32(args, "contrast");
    let gamma = get_opt_f32(args, "gamma");
    let sharpen = get_opt_f32(args, "sharpen");
    let language = get_opt_str(args, "language");

    let prefs_patch = GlobalPreferencesPatch {
        background: background.clone(),
        paper_ink: paper_ink.clone(),
        zoom,
        dim_percent,
        blur_px,
        custom_paper_color: custom_paper_color.clone(),
        custom_ink_color: custom_ink_color.clone(),
        preserve_images,
        contrast,
        gamma,
        sharpen,
        language,
        ..Default::default()
    };

    let doc_save = get_opt_str(args, "doc_key").map(|doc_key| {
        let rotation = get_opt_i32(args, "rotation").map(PageRotation::from_degrees);
        (
            doc_key,
            DocumentMemoryPatch {
                file_name: get_opt_str(args, "file_name"),
                file_size_bytes: get_opt_u64(args, "file_size_bytes"),
                last_page: get_opt_u32(args, "last_page"),
                total_pages: get_opt_u32(args, "total_pages"),
                scroll_ratio: get_opt_f64(args, "scroll_ratio"),
                zoom,
                background,
                paper_ink,
                custom_paper_color,
                custom_ink_color,
                note: get_opt_str(args, "note"),
                file_path: get_opt_str(args, "file_path"),
                rotation,
                preserve_images,
                smart_diagram_adaptive: None,
                contrast,
                gamma,
                sharpen,
            },
        )
    });

    let memory_store = server.memory_store.clone();
    let (preferences, document) = tokio::task::spawn_blocking(move || -> Result<_> {
        let preferences = memory_store.save_preferences(prefs_patch)?;
        let document = match doc_save {
            Some((doc_key, patch)) => Some(memory_store.save_document(&doc_key, patch)?),
            None => None,
        };
        Ok((preferences, document))
    })
    .await??;

    Ok(json!({
        "content": [{ "type": "text", "text": "saved" }],
        "structuredContent": {
            "saved": true,
            "preferences": preferences,
            "document": document
        }
    }))
}

// =============================================================================
// 21. yejian_app_get_outline
// =============================================================================
pub async fn tool_app_get_outline(server: &McpServer, args: &Map<String, Value>) -> Result<Value> {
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
    let outline = tokio::task::spawn_blocking(move || doc.outline()).await??;
    let total_items = count_outline_nodes(&outline);

    Ok(json!({
        "content": [{ "type": "text", "text": format!("{total_items} outline items") }],
        "structuredContent": {
            "docKey": loaded.doc.doc_key(),
            "totalItems": total_items,
            "outline": outline
        }
    }))
}

// =============================================================================
// 22. yejian_app_bookmarks_notes
// =============================================================================
pub async fn tool_app_bookmarks_notes(
    server: &McpServer,
    args: &Map<String, Value>,
) -> Result<Value> {
    let (summary, payload) = execute_bookmarks_notes_action(server, args).await?;
    Ok(json!({
        "content": [{ "type": "text", "text": summary }],
        "structuredContent": payload
    }))
}

// =============================================================================
// 23. yejian_app_read_pages
// =============================================================================
pub async fn tool_app_read_pages(server: &McpServer, args: &Map<String, Value>) -> Result<Value> {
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
    let end_page = get_opt_u32(args, "end_page")
        .unwrap_or(start_page)
        .clamp(start_page, total_pages);
    let max_chars = get_opt_u32(args, "max_chars")
        .unwrap_or(4_000)
        .clamp(200, 80_000) as usize;

    let doc = loaded.doc.clone();
    let (pages_vec, combined_text, truncated) =
        tokio::task::spawn_blocking(move || -> Result<(Vec<Value>, String, bool)> {
            let mut pages_json = Vec::new();
            let mut combined = String::new();
            let mut used = 0usize;
            let mut was_truncated = false;

            for p in start_page..=end_page {
                let text = doc.extract_plain_text(p)?;
                let trimmed = text.trim();
                let len = trimmed.chars().count();
                if used + len > max_chars && !pages_json.is_empty() {
                    was_truncated = true;
                    break;
                }
                let final_txt = if len > max_chars {
                    was_truncated = true;
                    trimmed.chars().take(max_chars).collect::<String>()
                } else {
                    trimmed.to_string()
                };
                used += final_txt.chars().count();
                if !combined.is_empty() {
                    combined.push_str("\n\n");
                }
                combined.push_str(&final_txt);
                pages_json.push(json!({ "page": p, "text": final_txt }));
                if was_truncated {
                    break;
                }
            }
            Ok((pages_json, combined, was_truncated))
        })
        .await??;

    Ok(json!({
        "content": [{ "type": "text", "text": combined_text.clone() }],
        "structuredContent": {
            "docKey": loaded.doc.doc_key(),
            "fileName": loaded.doc.file_name(),
            "startPage": start_page,
            "endPage": end_page,
            "totalPages": total_pages,
            "truncated": truncated,
            "text": combined_text,
            "pages": pages_vec
        }
    }))
}
