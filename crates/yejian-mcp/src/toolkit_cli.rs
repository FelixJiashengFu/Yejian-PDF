//! Fast native CLI subcommands (`yejian-pdf-mcp toolkit ...`) powered by `yejian-core`.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::Subcommand;
use serde_json::json;
use yejian_core::{
    ImageOutputFormat, MAX_SPLIT_RANGES, PageRotation, PdfEngine, RenderPageRequest, SearchOptions,
    SplitMode, ThemeRenderOptions, atomic_write_file, compose_page_on_scene, compute_file_sha256,
    encode_image, extract_pages, inspect_pdf_details, merge_pdfs, resolve_background,
    resolve_paper_ink, rotate_pages_and_save, search_document, split_pdf, verify_file_sha256,
    verify_release_asset,
};

/// Subcommands under `yejian-pdf-mcp toolkit`.
#[derive(Debug, Subcommand)]
pub enum ToolkitCommand {
    /// Inspect PDF version, encryption, metadata, embedded fonts, and SHA-256
    Inspect {
        /// Path to the local PDF file
        input: PathBuf,
    },
    /// Extract selected 1-based page ranges (e.g. "1-3,5,8-10") into a new PDF
    Extract {
        /// Source PDF file
        input: PathBuf,
        /// Destination PDF file
        #[arg(short, long)]
        output: PathBuf,
        /// 1-based page range spec, e.g. "1-3,5"
        #[arg(short, long)]
        pages: String,
    },
    /// Split a PDF into single pages, every N pages, or custom ranges
    Split {
        /// Source PDF file
        input: PathBuf,
        /// Destination directory for split PDFs
        #[arg(short, long)]
        output_dir: PathBuf,
        /// Split mode: "single", "every", or "ranges"
        #[arg(short, long, default_value = "single")]
        mode: String,
        /// Chunk size when --mode every (default 1)
        #[arg(long, default_value_t = 1)]
        every: u32,
        /// Semicolon-separated page ranges when --mode ranges, e.g. "1-2;3-5"
        #[arg(long)]
        ranges: Option<String>,
    },
    /// Merge two or more PDFs into a single PDF
    Merge {
        /// Output merged PDF path
        #[arg(short, long)]
        output: PathBuf,
        /// Add filename bookmarks for each merged PDF
        #[arg(long, default_value_t = true)]
        bookmarks: bool,
        /// Input PDF files in merge order
        #[arg(required = true, num_args = 2..)]
        inputs: Vec<PathBuf>,
    },
    /// Rotate all or selected pages by 0/90/180/270 degrees and save
    Rotate {
        /// Source PDF file
        input: PathBuf,
        /// Destination PDF file
        #[arg(short, long)]
        output: PathBuf,
        /// Rotation degrees clockwise (90, 180, 270, or -90)
        #[arg(short, long)]
        degrees: i32,
        /// Optional page range spec (default: all pages)
        #[arg(short, long)]
        pages: Option<String>,
    },
    /// Render a single PDF page with optional Yejian theme & background to PNG/JPEG/WebP
    Render {
        /// Source PDF file
        input: PathBuf,
        /// Destination image path (.png, .jpg, .webp)
        #[arg(short, long)]
        output: PathBuf,
        /// 1-based page number
        #[arg(short, long, default_value_t = 1)]
        page: u32,
        /// Zoom percentage (25..=500)
        #[arg(short, long, default_value_t = 100)]
        zoom: u32,
        /// Device pixel ratio / scale factor (1.0..=3.0)
        #[arg(long, default_value_t = 2.0)]
        dpr: f32,
        /// Background preset ID/name or "none"
        #[arg(long, default_value = "rice_paper")]
        background: String,
        /// Paper-ink preset ID/name or "custom"
        #[arg(long, default_value = "original")]
        paper_ink: String,
        /// Preserve embedded raster images & colored charts
        #[arg(long, default_value_t = true)]
        preserve_images: bool,
        /// Clockwise rotation (0, 90, 180, 270)
        #[arg(long, default_value_t = 0)]
        rotation: i32,
        /// Optional password for encrypted PDF
        #[arg(long)]
        password: Option<String>,
    },
    /// Search a PDF using literal or regex matching
    Search {
        /// Source PDF file
        input: PathBuf,
        /// Search query string or regex pattern
        query: String,
        /// Enable case-sensitive matching
        #[arg(long, default_value_t = false)]
        case_sensitive: bool,
        /// Treat query as a regular expression
        #[arg(long, default_value_t = false)]
        regex: bool,
        /// Optional password for encrypted PDF
        #[arg(long)]
        password: Option<String>,
    },
    /// Compute SHA-256 checksum or verify against expected hex / official v1.1.0 release assets
    VerifySha256 {
        /// Local file path to hash/verify
        input: PathBuf,
        /// Optional expected SHA-256 hex digest (omit to compare against official v1.1.0 release assets)
        #[arg(short, long)]
        expected: Option<String>,
    },
}

/// Execute a `toolkit` CLI subcommand and return formatted JSON output.
pub fn run_toolkit_command(cmd: ToolkitCommand) -> Result<String> {
    match cmd {
        ToolkitCommand::Inspect { input } => {
            let details = inspect_pdf_details(&input)?;
            Ok(serde_json::to_string_pretty(&details)?)
        }
        ToolkitCommand::Extract {
            input,
            output,
            pages,
        } => {
            let summary = extract_pages(&input, &output, &pages)?;
            Ok(serde_json::to_string_pretty(&summary)?)
        }
        ToolkitCommand::Split {
            input,
            output_dir,
            mode,
            every,
            ranges,
        } => {
            let split_mode = match mode.trim().to_ascii_lowercase().as_str() {
                "single" | "single_pages" => SplitMode::SinglePages,
                "every" | "every_n" | "chunk" => SplitMode::EveryNPages(every.max(1)),
                "ranges" => {
                    let raw = ranges.context("--ranges is required when --mode ranges")?;
                    let mut parsed = Vec::new();
                    for part in raw.split(';').map(str::trim).filter(|s| !s.is_empty()) {
                        if parsed.len() >= MAX_SPLIT_RANGES {
                            bail!(
                                "--ranges exceeds maximum allowed {MAX_SPLIT_RANGES} semicolon-separated ranges"
                            );
                        }
                        parsed.push(part.to_string());
                    }
                    if parsed.is_empty() {
                        bail!("--ranges must contain at least one range (separated by ';')");
                    }
                    SplitMode::Ranges(parsed)
                }
                other => bail!("Unknown split mode \"{other}\". Use single, every, or ranges."),
            };
            let outputs = split_pdf(&input, &output_dir, split_mode)?;
            Ok(serde_json::to_string_pretty(&json!({
                "outputDir": output_dir,
                "fileCount": outputs.len(),
                "files": outputs
            }))?)
        }
        ToolkitCommand::Merge {
            output,
            bookmarks,
            inputs,
        } => {
            let refs: Vec<&Path> = inputs.iter().map(PathBuf::as_path).collect();
            let summary = merge_pdfs(&refs, &output, bookmarks)?;
            Ok(serde_json::to_string_pretty(&summary)?)
        }
        ToolkitCommand::Rotate {
            input,
            output,
            degrees,
            pages,
        } => {
            let summary = rotate_pages_and_save(&input, &output, pages.as_deref(), degrees)?;
            Ok(serde_json::to_string_pretty(&summary)?)
        }
        ToolkitCommand::Render {
            input,
            output,
            page,
            zoom,
            dpr,
            background,
            paper_ink,
            preserve_images,
            rotation,
            password,
        } => {
            let engine = PdfEngine::auto();
            let doc = engine.open_file(&input, password.as_deref())?;
            let clamped_zoom = zoom.clamp(25, 500);
            let clamped_dpr = dpr.clamp(1.0, 3.0);
            let scale = ((clamped_zoom as f32 / 100.0) * 1.35 * clamped_dpr).clamp(0.5, 8.0);
            let req = RenderPageRequest::at_scale(page, scale)
                .with_rotation(PageRotation::from_degrees(rotation))
                .with_image_boxes(true);
            let resolved_ink = resolve_paper_ink(Some(&paper_ink), None, None)?;
            let mut opts = ThemeRenderOptions::new(resolved_ink);
            opts.preserve_images = preserve_images;
            let rendered = doc.render_page_themed(&req, &opts)?;
            let bg = resolve_background(Some(&background))?;
            let final_img = if let Some(preset) = bg {
                compose_page_on_scene(&rendered.image, preset, 0.0, 0.0)
            } else {
                rendered.image
            };
            let format = output
                .extension()
                .and_then(|e| e.to_str())
                .and_then(ImageOutputFormat::parse)
                .unwrap_or(ImageOutputFormat::Png);
            let encoded = encode_image(&final_img, format)?;
            atomic_write_file(&output, &encoded.bytes)?;
            Ok(serde_json::to_string_pretty(&json!({
                "outputPath": output,
                "backend": doc.backend_name(),
                "page": page,
                "totalPages": doc.page_count(),
                "width": encoded.width,
                "height": encoded.height,
                "format": encoded.format.as_str(),
                "sizeBytes": encoded.bytes.len()
            }))?)
        }
        ToolkitCommand::Search {
            input,
            query,
            case_sensitive,
            regex,
            password,
        } => {
            let engine = PdfEngine::auto();
            let doc = engine.open_file(&input, password.as_deref())?;
            let mut opts = if regex {
                SearchOptions::regex_query(query)
            } else {
                SearchOptions::literal(query)
            };
            opts.case_sensitive = case_sensitive;
            let res = search_document(&doc, &opts)?;
            Ok(serde_json::to_string_pretty(&res)?)
        }
        ToolkitCommand::VerifySha256 { input, expected } => {
            if let Some(exp) = expected {
                let info = compute_file_sha256(&input)?;
                let matched = verify_file_sha256(&input, &exp)?;
                Ok(serde_json::to_string_pretty(&json!({
                    "filePath": info.file_path,
                    "fileName": info.file_name,
                    "sizeBytes": info.size_bytes,
                    "actualSha256": info.sha256,
                    "expectedSha256": exp.trim().to_ascii_lowercase(),
                    "verified": matched
                }))?)
            } else {
                let res = verify_release_asset(&input)?;
                Ok(serde_json::to_string_pretty(&res)?)
            }
        }
    }
}
