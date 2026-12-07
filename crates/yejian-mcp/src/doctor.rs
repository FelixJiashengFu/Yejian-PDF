//! Self-diagnostic `yejian-pdf-mcp doctor` command checking PDF backend, embedded sample PDF,
//! embedded HiDPI Reader UI, local storage paths, and security configuration.

use std::fs;
use std::path::Path;

use yejian_core::{
    AnnotationStore, BackendKind, ImageOutputFormat, PdfEngine, ReadingMemoryStore,
    ReadingStatsStore, RenderPageRequest, ThemeRenderOptions, YEJIAN_RUST_VERSION,
    compose_page_on_scene, encode_image, resolve_background, resolve_paper_ink,
};

use crate::assets::{EMBEDDED_SAMPLE_PDF, SAMPLE_PDF_FILE_NAME, load_reader_html};
use crate::config::ServerConfig;

/// Single diagnostic check outcome.
#[derive(Debug, Clone)]
pub struct DoctorCheck {
    pub name: &'static str,
    pub ok: bool,
    pub detail: String,
}

/// Complete doctor report.
#[derive(Debug, Clone)]
pub struct DoctorReport {
    pub checks: Vec<DoctorCheck>,
    pub all_ok: bool,
}

/// Run all runtime & asset health checks against `config`.
pub fn run_doctor_checks(config: &ServerConfig) -> DoctorReport {
    let mut checks = Vec::new();

    // 1. Active PDF backend (PDFium vs Hayro fallback)
    let engine = PdfEngine::auto();
    let backend_kind = engine.backend_kind();
    let backend_detail = match backend_kind {
        BackendKind::Pdfium => {
            let lib_path = engine
                .pdfium_library_path()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "system-library".to_string());
            format!("pdfium (primary HiDPI engine, v{YEJIAN_RUST_VERSION}, lib={lib_path})")
        }
        BackendKind::HayroFallback => format!(
            "hayro-fallback (pure-Rust fallback active; run scripts/fetch-pdfium.sh to enable PDFium full text/bookmarks/image-mask features, v{YEJIAN_RUST_VERSION})"
        ),
    };
    checks.push(DoctorCheck {
        name: "Active PDF rendering backend",
        ok: true,
        detail: backend_detail,
    });

    // 2. Embedded sample PDF + HiDPI themed lossless PNG render
    let sample_check = (|| -> anyhow::Result<String> {
        let doc = engine.open_bytes(EMBEDDED_SAMPLE_PDF.to_vec(), SAMPLE_PDF_FILE_NAME, None)?;
        let req = RenderPageRequest::at_scale(1, 2.0).with_image_boxes(true);
        let paper_ink = resolve_paper_ink(Some("night"), None, None)?;
        let theme_opts = ThemeRenderOptions::new(paper_ink);
        let rendered = doc.render_page_themed(&req, &theme_opts)?;
        let bg = resolve_background(Some("starry_sky"))?.expect("starry_sky background must exist");
        let composed = compose_page_on_scene(&rendered.image, bg, 0.0, 0.0);
        let encoded = encode_image(&composed, ImageOutputFormat::Png)?;
        Ok(format!(
            "{} ({} bytes embedded, pages={}, themed HiDPI PNG={}x{}, {} bytes)",
            SAMPLE_PDF_FILE_NAME,
            EMBEDDED_SAMPLE_PDF.len(),
            doc.page_count(),
            encoded.width,
            encoded.height,
            encoded.bytes.len()
        ))
    })();

    match sample_check {
        Ok(detail) => checks.push(DoctorCheck {
            name: "Embedded sample PDF & HiDPI themed render",
            ok: true,
            detail,
        }),
        Err(err) => checks.push(DoctorCheck {
            name: "Embedded sample PDF & HiDPI themed render",
            ok: false,
            detail: err.to_string(),
        }),
    }

    // 3. Embedded MCP App UI HTML check
    let (ui_html, ui_source) = load_reader_html(config.app_html_path.as_deref());
    let has_doctype = ui_html.contains("<!DOCTYPE html>");
    let no_ext_script = !ui_html.contains("<script src=\"http");
    let ui_ok = ui_html.len() > 10_000 && has_doctype && no_ext_script;
    checks.push(DoctorCheck {
        name: "Embedded MCP App Reader UI (ui://yejian-pdf/reader.html)",
        ok: ui_ok,
        detail: format!(
            "source={ui_source}, size={} bytes ({:.1} KiB), offline={no_ext_script}",
            ui_html.len(),
            ui_html.len() as f64 / 1024.0
        ),
    });

    // 4. Local storage paths (reading-memory.json, annotations.json, reading-stats.json)
    let mem_store = ReadingMemoryStore::new(&config.data_dir);
    let ann_store = AnnotationStore::new(&config.data_dir);
    let stats_store = ReadingStatsStore::new(&config.data_dir);
    let storage_ok = probe_writable_dir(&config.data_dir);
    checks.push(DoctorCheck {
        name: "Local storage directory (memory / annotations / stats)",
        ok: storage_ok.is_ok(),
        detail: match storage_ok {
            Ok(()) => format!(
                "writable dir={} (memory={}, annotations={}, stats={})",
                config.data_dir.display(),
                mem_store
                    .storage_path()
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy(),
                ann_store
                    .storage_path()
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy(),
                stats_store
                    .storage_path()
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy(),
            ),
            Err(e) => format!("{}: {e}", config.data_dir.display()),
        },
    });

    // 5. Security configuration summary
    let allowed_desc = if config.allowed_dirs.is_empty() {
        "unrestricted (set YEJIAN_ALLOWED_DIRS to confine local paths)".to_string()
    } else {
        config
            .allowed_dirs
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(", ")
    };
    checks.push(DoctorCheck {
        name: "Security configuration",
        ok: true,
        detail: format!(
            "allowedDirs=[{allowed_desc}], remoteUrl={}, privateUrls={}, httpApiKey={}, maxPdfBytes={}",
            config.allow_remote_url,
            config.allow_private_urls,
            if config.api_key.is_some() {
                "configured"
            } else {
                "unset"
            },
            config.max_pdf_bytes
        ),
    });

    let all_ok = checks.iter().all(|c| c.ok);
    DoctorReport { checks, all_ok }
}

fn probe_writable_dir(dir: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    let probe = dir.join(format!(".yejian-doctor-probe-{}", std::process::id()));
    fs::write(&probe, b"ok")?;
    let _ = fs::remove_file(&probe);
    Ok(())
}

/// Format a human-readable doctor summary string.
pub fn format_doctor_report(report: &DoctorReport) -> String {
    let mut out = String::new();
    for check in &report.checks {
        out.push_str(&format!(
            "[{}] {}: {}\n",
            if check.ok { "OK" } else { "FAIL" },
            check.name,
            check.detail
        ));
    }
    out
}
