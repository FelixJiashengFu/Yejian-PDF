//! PDF manipulation & inspection toolkit powered by `lopdf 0.48.0`:
//! - Parse page ranges (`"1-3,5,8-10"`)
//! - Extract page ranges into a new PDF
//! - Split a PDF into single pages, fixed-size chunks, or custom ranges
//! - Merge multiple PDFs with clean object renumbering & optional file bookmarks
//! - Rotate pages (0/90/180/270) and save
//! - Inspect PDF version, encryption, metadata, and embedded fonts
//! - Compute & verify SHA-256 file checksums

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{BufWriter, Read as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use lopdf::{Bookmark, Dictionary, Document, Object, ObjectId};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::backend::PdfMetadata;
use crate::error::{Result, YejianError};
use crate::import::SourceFormat;
use crate::security;

/// Summary returned after creating or modifying a PDF via toolkit operations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolkitOutputSummary {
    pub output_path: PathBuf,
    pub page_count: u32,
    pub size_bytes: u64,
    pub sha256: String,
}

/// Strategy for splitting a PDF into multiple output files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SplitMode {
    /// Emit one PDF file per page.
    SinglePages,
    /// Emit chunks of at most `n` pages each (`n >= 1`).
    EveryNPages(u32),
    /// Emit one PDF file per page-range spec (e.g. `["1-3", "4-6", "7"]`).
    Ranges(Vec<String>),
}

/// Information about a font referenced in a PDF document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EmbeddedFontInfo {
    pub name: String,
    pub subtype: String,
    pub embedded: bool,
}

/// Detailed structural inspection report for a PDF file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetailedPdfInfo {
    pub file_path: String,
    pub file_name: String,
    pub file_size_bytes: u64,
    pub sha256: String,
    pub pdf_version: String,
    pub page_count: u32,
    pub is_encrypted: bool,
    pub metadata: PdfMetadata,
    pub fonts: Vec<EmbeddedFontInfo>,
}

/// SHA-256 checksum info for any local file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileChecksumInfo {
    pub file_path: String,
    pub file_name: String,
    pub size_bytes: u64,
    pub sha256: String,
}

/// Compute lowercase hex SHA-256 checksum and file size for `path`.
pub fn compute_file_sha256(path: &Path) -> Result<FileChecksumInfo> {
    let meta = fs::metadata(path)?;
    if !meta.is_file() {
        return Err(YejianError::InvalidPath(format!(
            "Not a regular file: {}",
            path.display()
        )));
    }
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let sha256 = hex::encode(hasher.finalize());
    let file_name = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();

    Ok(FileChecksumInfo {
        file_path: path.display().to_string(),
        file_name,
        size_bytes: meta.len(),
        sha256,
    })
}

/// Verify that `path`'s SHA-256 digest matches `expected_hex` (case-insensitive).
pub fn verify_file_sha256(path: &Path, expected_hex: &str) -> Result<bool> {
    let info = compute_file_sha256(path)?;
    let expected = expected_hex.trim().to_ascii_lowercase();
    Ok(crate::security::timing_safe_equal_strings(
        &info.sha256,
        &expected,
    ))
}

/// Maximum number of comma-separated segments accepted by [`parse_page_ranges`].
pub const MAX_PAGE_RANGE_SEGMENTS: usize = 1024;

/// Default maximum number of expanded pages returned by [`parse_page_ranges`].
pub const MAX_EXPANDED_PAGES: usize = 10_000;

/// Maximum number of range parts accepted by [`split_pdf`] in [`SplitMode::Ranges`].
pub const MAX_SPLIT_RANGES: usize = 256;

/// Parse a 1-based page range specification (e.g. `"1-3,5,8-10"`) against `total_pages`,
/// enforcing [`MAX_PAGE_RANGE_SEGMENTS`] and [`MAX_EXPANDED_PAGES`].
pub fn parse_page_ranges(spec: &str, total_pages: u32) -> Result<Vec<u32>> {
    parse_page_ranges_with_limit(spec, total_pages, MAX_EXPANDED_PAGES)
}

/// Parse a 1-based page range specification (e.g. `"1-3,5,8-10"`) against `total_pages`,
/// rejecting inputs with more than [`MAX_PAGE_RANGE_SEGMENTS`] comma-separated segments or
/// more than `max_pages` total expanded pages.
pub fn parse_page_ranges_with_limit(
    spec: &str,
    total_pages: u32,
    max_pages: usize,
) -> Result<Vec<u32>> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return Err(YejianError::InvalidPageRange {
            spec: spec.to_string(),
            reason: "Page range cannot be empty / 页码范围不能为空".to_string(),
        });
    }
    if total_pages == 0 {
        return Err(YejianError::InvalidPageRange {
            spec: spec.to_string(),
            reason: "Document has 0 pages".to_string(),
        });
    }
    if max_pages == 0 {
        return Err(YejianError::InvalidPageRange {
            spec: spec.to_string(),
            reason: "Maximum allowed page count must be at least 1".to_string(),
        });
    }

    let mut pages = Vec::new();
    let mut segment_count = 0usize;
    for part in trimmed.split(',') {
        segment_count += 1;
        if segment_count > MAX_PAGE_RANGE_SEGMENTS {
            return Err(YejianError::InvalidPageRange {
                spec: format!("{segment_count} segments"),
                reason: format!(
                    "Page range exceeds maximum allowed {MAX_PAGE_RANGE_SEGMENTS} segments"
                ),
            });
        }
        let token = part.trim();
        if token.is_empty() {
            continue;
        }
        if let Some((a_str, b_str)) = token.split_once('-') {
            let start: u32 = a_str
                .trim()
                .parse()
                .map_err(|_| YejianError::InvalidPageRange {
                    spec: spec.to_string(),
                    reason: format!("Invalid start page \"{a_str}\""),
                })?;
            let end: u32 = b_str
                .trim()
                .parse()
                .map_err(|_| YejianError::InvalidPageRange {
                    spec: spec.to_string(),
                    reason: format!("Invalid end page \"{b_str}\""),
                })?;
            if start == 0 || end == 0 || start > total_pages || end > total_pages {
                return Err(YejianError::InvalidPageRange {
                    spec: spec.to_string(),
                    reason: format!("Range {start}-{end} outside 1..={total_pages}"),
                });
            }
            let (lo, hi) = if start <= end {
                (start, end)
            } else {
                (end, start)
            };
            let range_len = u64::from(hi) - u64::from(lo) + 1;
            let remaining = max_pages.saturating_sub(pages.len()) as u64;
            if range_len > remaining {
                return Err(YejianError::InvalidPageRange {
                    spec: spec.to_string(),
                    reason: format!(
                        "Page range expands to more than the maximum allowed {max_pages} pages"
                    ),
                });
            }
            if start <= end {
                for p in start..=end {
                    pages.push(p);
                }
            } else {
                for p in (end..=start).rev() {
                    pages.push(p);
                }
            }
        } else {
            let p: u32 = token.parse().map_err(|_| YejianError::InvalidPageRange {
                spec: spec.to_string(),
                reason: format!("Invalid page number \"{token}\""),
            })?;
            if p == 0 || p > total_pages {
                return Err(YejianError::InvalidPageRange {
                    spec: spec.to_string(),
                    reason: format!("Page {p} outside 1..={total_pages}"),
                });
            }
            if pages.len() >= max_pages {
                return Err(YejianError::InvalidPageRange {
                    spec: spec.to_string(),
                    reason: format!(
                        "Page range expands to more than the maximum allowed {max_pages} pages"
                    ),
                });
            }
            pages.push(p);
        }
    }

    if pages.is_empty() {
        return Err(YejianError::InvalidPageRange {
            spec: spec.to_string(),
            reason: "No valid pages parsed".to_string(),
        });
    }

    Ok(pages)
}

fn ensure_parent_dir(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    Ok(())
}

struct HashingSink<W: std::io::Write> {
    inner: W,
    hasher: Sha256,
    bytes_written: u64,
}

impl<W: std::io::Write> std::io::Write for HashingSink<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let written = self.inner.write(buf)?;
        self.hasher.update(&buf[..written]);
        self.bytes_written += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

struct HashingWriter<W: std::io::Write> {
    buffered: BufWriter<HashingSink<W>>,
}

impl<W: std::io::Write> HashingWriter<W> {
    fn new(inner: W) -> Self {
        let sink = HashingSink {
            inner,
            hasher: Sha256::new(),
            bytes_written: 0,
        };
        Self {
            buffered: BufWriter::with_capacity(64 * 1024, sink),
        }
    }

    fn finish_into_inner(mut self) -> std::io::Result<(W, u64, String)> {
        std::io::Write::flush(&mut self.buffered)?;
        let sink = self.buffered.into_inner().map_err(|e| e.into_error())?;
        let sha256 = hex::encode(sink.hasher.finalize());
        Ok((sink.inner, sink.bytes_written, sha256))
    }

    #[cfg(test)]
    fn finish(self) -> std::io::Result<(u64, String)> {
        let (_, size_bytes, sha256) = self.finish_into_inner()?;
        Ok((size_bytes, sha256))
    }
}

impl<W: std::io::Write> std::io::Write for HashingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.buffered.write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.buffered.flush()
    }
}

/// Serialize a PDF document to a sibling temporary file (created with `create_new(true)` so
/// symlinks are never followed), sync it to disk, and atomically rename it onto `output`.
fn save_pdf_atomically(
    doc: &mut Document,
    output: &Path,
    action_label: &str,
) -> Result<(u64, String)> {
    ensure_parent_dir(output)?;

    let parent = match output.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let file_name = output
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "output.pdf".to_string());
    let tmp_name = format!(
        ".{file_name}.tmp-{}-{}",
        std::process::id(),
        &Uuid::new_v4().simple().to_string()[..8]
    );
    let tmp_path = parent.join(tmp_name);

    let write_res = (|| -> std::io::Result<(u64, String)> {
        let file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        let mut writer = HashingWriter::new(file);
        doc.save_to(&mut writer)?;
        let (file, size_bytes, sha256) = writer.finish_into_inner()?;
        file.sync_all()?;
        Ok((size_bytes, sha256))
    })();

    let (size_bytes, sha256) = match write_res {
        Ok(res) => res,
        Err(err) => {
            let _ = fs::remove_file(&tmp_path);
            return Err(YejianError::Toolkit(format!(
                "Failed to save {action_label} PDF: {err}"
            )));
        }
    };

    if let Err(err) = fs::rename(&tmp_path, output) {
        let _ = fs::remove_file(&tmp_path);
        return Err(YejianError::Toolkit(format!(
            "Failed to save {action_label} PDF: {err}"
        )));
    }

    Ok((size_bytes, sha256))
}

fn collect_object_refs(obj: &Object, stack: &mut Vec<ObjectId>) {
    match obj {
        Object::Reference(id) => stack.push(*id),
        Object::Array(arr) => {
            for item in arr {
                collect_object_refs(item, stack);
            }
        }
        Object::Dictionary(dict) => {
            for (_, val) in dict.iter() {
                collect_object_refs(val, stack);
            }
        }
        Object::Stream(stream) => {
            for (_, val) in stream.dict.iter() {
                collect_object_refs(val, stack);
            }
        }
        _ => {}
    }
}

/// Clone only the objects reachable from `doc.trailer` when pages in `deleted_page_ids`
/// are excluded, leaving minimal `/Page` stubs for deleted pages so `delete_pages` can
/// traverse and update the `Pages` tree identically to a full `doc.clone()`.
fn clone_doc_for_pages(doc: &Document, deleted_page_ids: &BTreeSet<ObjectId>) -> Document {
    const MAX_FAST_CLONE_OBJECT_ID: usize = 1_000_000;

    let max_id = doc
        .objects
        .keys()
        .next_back()
        .map_or(doc.max_id, |&(id, _)| id.max(doc.max_id));
    let max_idx = (max_id as usize).saturating_add(1);
    if max_idx > MAX_FAST_CLONE_OBJECT_ID {
        return doc.clone();
    }

    let mut is_deleted = vec![false; max_idx];
    for &(id_num, _) in deleted_page_ids {
        if (id_num as usize) < max_idx {
            is_deleted[id_num as usize] = true;
        }
    }

    let mut visited = vec![false; max_idx];
    let mut stack = Vec::with_capacity(256);
    for (_, val) in doc.trailer.iter() {
        collect_object_refs(val, &mut stack);
    }

    while let Some(id) = stack.pop() {
        let idx = id.0 as usize;
        if idx < max_idx {
            if visited[idx] {
                continue;
            }
            visited[idx] = true;
            if is_deleted[idx] && deleted_page_ids.contains(&id) {
                continue;
            }
        }
        if let Some(obj) = doc.objects.get(&id) {
            collect_object_refs(obj, &mut stack);
        }
    }

    let to_clone: Vec<(ObjectId, &Object, bool)> = doc
        .objects
        .iter()
        .filter_map(|(&id, obj)| {
            let idx = id.0 as usize;
            if idx < max_idx && visited[idx] {
                let deleted = is_deleted[idx] && deleted_page_ids.contains(&id);
                Some((id, obj, deleted))
            } else {
                None
            }
        })
        .collect();

    let cloned_entries: Vec<(ObjectId, Object)> = to_clone
        .into_par_iter()
        .filter_map(|(id, obj, deleted)| {
            if deleted {
                obj.as_dict().ok().map(|dict| {
                    let mut stub = Dictionary::new();
                    stub.set("Type", Object::Name(b"Page".to_vec()));
                    if let Ok(parent) = dict.get(b"Parent") {
                        stub.set("Parent", parent.clone());
                    }
                    (id, Object::Dictionary(stub))
                })
            } else {
                Some((id, obj.clone()))
            }
        })
        .collect();

    let objects: BTreeMap<ObjectId, Object> = cloned_entries.into_iter().collect();

    let mut cloned = Document::with_version(doc.version.clone());
    cloned.trailer = doc.trailer.clone();
    cloned.reference_table = doc.reference_table.clone();
    cloned.objects = objects;
    cloned.max_id = doc.max_id;
    cloned.encryption_state = doc.encryption_state.clone();
    cloned.binary_mark = doc.binary_mark.clone();
    cloned
}

fn build_extracted_pdf(
    doc: &Document,
    all_pages: &BTreeMap<u32, ObjectId>,
    selected: &[u32],
) -> Result<Document> {
    let total_pages = all_pages.len() as u32;
    if selected.is_empty() {
        return Err(YejianError::Toolkit("No pages selected".to_string()));
    }

    // Check if strictly ascending unique subset -> use fast delete_pages + prune_objects
    let is_strictly_ascending = selected.windows(2).all(|w| w[0] < w[1]);

    let keep: BTreeSet<u32> = selected.iter().copied().collect();
    let to_delete: Vec<u32> = (1..=total_pages).filter(|p| !keep.contains(p)).collect();
    let deleted_page_ids: BTreeSet<ObjectId> = to_delete
        .iter()
        .filter_map(|p| all_pages.get(p).copied())
        .collect();

    let out_doc = if is_strictly_ascending {
        let mut cloned = clone_doc_for_pages(doc, &deleted_page_ids);
        if !to_delete.is_empty() {
            cloned.delete_pages(&to_delete);
        }
        cloned.prune_objects();
        cloned.renumber_objects();
        cloned
    } else {
        // Arbitrary order or duplicated pages: build a fresh single-Pages-tree document
        let mut cloned = clone_doc_for_pages(doc, &deleted_page_ids);
        let mut kids_refs = Vec::with_capacity(selected.len());
        let catalog_id = cloned
            .trailer
            .get(b"Root")
            .and_then(Object::as_reference)
            .map_err(|e| YejianError::Toolkit(format!("Missing PDF catalog: {e}")))?;
        let pages_id = cloned
            .get_dictionary(catalog_id)
            .and_then(|d| d.get(b"Pages"))
            .and_then(Object::as_reference)
            .map_err(|e| YejianError::Toolkit(format!("Missing PDF Pages root: {e}")))?;

        let mut seen_ids = BTreeSet::new();
        for p in selected {
            let orig_id = *all_pages
                .get(p)
                .ok_or_else(|| YejianError::Toolkit(format!("Page {p} missing from page tree")))?;
            let target_id = if seen_ids.insert(orig_id) {
                orig_id
            } else {
                // Duplicate page dictionary so repeated pages have distinct ObjectIds
                let dup_obj = cloned
                    .get_object(orig_id)
                    .map_err(|e| YejianError::Toolkit(e.to_string()))?
                    .clone();
                cloned.add_object(dup_obj)
            };
            if let Ok(dict) = cloned.get_dictionary_mut(target_id) {
                dict.set("Parent", pages_id);
            }
            kids_refs.push(Object::Reference(target_id));
        }

        let mut pages_dict = Dictionary::new();
        pages_dict.set("Type", Object::Name(b"Pages".to_vec()));
        pages_dict.set("Count", kids_refs.len() as i64);
        pages_dict.set("Kids", Object::Array(kids_refs));
        cloned
            .objects
            .insert(pages_id, Object::Dictionary(pages_dict));
        if let Ok(cat) = cloned.get_dictionary_mut(catalog_id) {
            cat.remove(b"Outlines");
        }
        cloned.prune_objects();
        cloned.renumber_objects();
        cloned
    };

    Ok(out_doc)
}

/// Extract the selected 1-based pages from unencrypted PDF bytes into an in-memory PDF.
/// Returns an error if the PDF is encrypted or cannot be parsed cleanly by `lopdf`.
pub(crate) fn extract_pages_to_vec(bytes: &[u8], selected: &[u32]) -> Result<Vec<u8>> {
    let doc = Document::load_mem(bytes).map_err(|e| YejianError::Toolkit(e.to_string()))?;
    if doc.is_encrypted() {
        return Err(YejianError::Toolkit(
            "Encrypted PDF requires rasterized print path".to_string(),
        ));
    }
    let all_pages = doc.get_pages();
    let mut out_doc = build_extracted_pdf(&doc, &all_pages, selected)?;
    let mut buf = Vec::new();
    out_doc
        .save_to(&mut buf)
        .map_err(|e| YejianError::Toolkit(format!("Failed to serialize extracted PDF: {e}")))?;
    Ok(buf)
}

fn extract_pages_from_doc(
    doc: &Document,
    all_pages: &BTreeMap<u32, ObjectId>,
    output: &Path,
    page_spec: &str,
) -> Result<ToolkitOutputSummary> {
    let total_pages = all_pages.len() as u32;
    let selected = parse_page_ranges(page_spec, total_pages)?;
    let mut out_doc = build_extracted_pdf(doc, all_pages, &selected)?;

    let (size_bytes, sha256) = save_pdf_atomically(&mut out_doc, output, "extracted")?;

    Ok(ToolkitOutputSummary {
        output_path: output.to_path_buf(),
        page_count: selected.len() as u32,
        size_bytes,
        sha256,
    })
}

fn check_cancelled(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Relaxed) {
        Err(YejianError::Cancelled)
    } else {
        Ok(())
    }
}

fn map_lopdf_load_error(path: &Path, err: lopdf::Error) -> YejianError {
    match err {
        lopdf::Error::IO(io_err) => YejianError::Io(io_err),
        lopdf::Error::Decryption(_) => YejianError::PasswordRequired,
        other => YejianError::InvalidPdf(format!("Failed to load PDF {}: {other}", path.display())),
    }
}

/// Load a PDF, or set any other supported file as one first. This is also how a book or a
/// folder of pictures is saved as a PDF.
fn load_document(path: &Path) -> Result<Document> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if matches!(
        SourceFormat::from_name(&name),
        None | Some(SourceFormat::Pdf)
    ) {
        return Document::load(path).map_err(|e| map_lopdf_load_error(path, e));
    }
    let bytes = std::fs::read(path)?;
    match SourceFormat::detect(&name, &bytes) {
        None | Some(SourceFormat::Pdf) => {
            Document::load_mem(&bytes).map_err(|e| map_lopdf_load_error(path, e))
        }
        Some(format) => {
            let made = crate::import::to_pdf(&bytes, &name, format, path.parent())?;
            Document::load_mem(&made.pdf).map_err(|e| map_lopdf_load_error(path, e))
        }
    }
}

/// Extract the selected 1-based page list (e.g. `"1-3,5,8-10"`) from `input` into `output`.
pub fn extract_pages(input: &Path, output: &Path, page_spec: &str) -> Result<ToolkitOutputSummary> {
    let never_cancel = AtomicBool::new(false);
    extract_pages_with_progress(input, output, page_spec, &never_cancel, |_, _| {})
}

/// Extract the selected 1-based page list from `input` into `output`, reporting progress and
/// honoring cooperative cancellation via `cancel`.
pub fn extract_pages_with_progress(
    input: &Path,
    output: &Path,
    page_spec: &str,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(usize, usize),
) -> Result<ToolkitOutputSummary> {
    check_cancelled(cancel)?;
    let doc = load_document(input)?;
    check_cancelled(cancel)?;
    let all_pages = doc.get_pages();
    let total_pages = all_pages.len() as u32;
    let selected = parse_page_ranges(page_spec, total_pages)?;
    let total_steps = selected.len().max(1);
    on_progress(0, total_steps);
    check_cancelled(cancel)?;
    let mut out_doc = build_extracted_pdf(&doc, &all_pages, &selected)?;
    check_cancelled(cancel)?;
    let (size_bytes, sha256) = save_pdf_atomically(&mut out_doc, output, "extracted")?;
    on_progress(total_steps, total_steps);

    Ok(ToolkitOutputSummary {
        output_path: output.to_path_buf(),
        page_count: selected.len() as u32,
        size_bytes,
        sha256,
    })
}

/// Split `input` into multiple PDF files inside `output_dir` according to [`SplitMode`].
pub fn split_pdf(
    input: &Path,
    output_dir: &Path,
    mode: SplitMode,
) -> Result<Vec<ToolkitOutputSummary>> {
    let never_cancel = AtomicBool::new(false);
    split_pdf_with_progress(input, output_dir, mode, &never_cancel, |_, _| {})
}

/// Split `input` into multiple PDF files inside `output_dir`, reporting per-part progress and
/// stopping cleanly at part boundaries when `cancel` is set.
pub fn split_pdf_with_progress(
    input: &Path,
    output_dir: &Path,
    mode: SplitMode,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(usize, usize),
) -> Result<Vec<ToolkitOutputSummary>> {
    check_cancelled(cancel)?;
    let doc = load_document(input)?;
    check_cancelled(cancel)?;
    let all_pages = doc.get_pages();
    let total_pages = all_pages.len() as u32;
    if total_pages == 0 {
        return Err(YejianError::Toolkit(
            "Cannot split an empty PDF".to_string(),
        ));
    }

    fs::create_dir_all(output_dir)?;
    let stem = input
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "document".to_string());

    let range_specs: Vec<String> = match mode {
        SplitMode::SinglePages => (1..=total_pages).map(|p| p.to_string()).collect(),
        SplitMode::EveryNPages(n) => {
            let step = n.max(1);
            let mut specs = Vec::new();
            let mut start = 1u32;
            while start <= total_pages {
                let end = (start + step - 1).min(total_pages);
                if start == end {
                    specs.push(start.to_string());
                } else {
                    specs.push(format!("{start}-{end}"));
                }
                start = end + 1;
            }
            specs
        }
        SplitMode::Ranges(specs) => {
            if specs.is_empty() {
                return Err(YejianError::InvalidPageRange {
                    spec: String::new(),
                    reason: "SplitMode::Ranges requires at least one range".to_string(),
                });
            }
            if specs.len() > MAX_SPLIT_RANGES {
                return Err(YejianError::InvalidPageRange {
                    spec: format!("{} ranges", specs.len()),
                    reason: format!(
                        "SplitMode::Ranges exceeds maximum allowed {MAX_SPLIT_RANGES} range parts"
                    ),
                });
            }
            specs
        }
    };

    let canonical_output_dir = security::canonicalize_deepest(output_dir)?;
    let mut planned_outputs = Vec::with_capacity(range_specs.len());
    for (idx, spec) in range_specs.iter().enumerate() {
        let out_name = format!("{stem}_part{:03}.pdf", idx + 1);
        let out_path = output_dir.join(out_name);
        security::ensure_path_inside_canonical_dir(&out_path, &canonical_output_dir)?;
        planned_outputs.push((out_path, spec));
    }

    let total_parts = planned_outputs.len();
    on_progress(0, total_parts);

    let mut outputs = Vec::with_capacity(total_parts);
    for (idx, (out_path, spec)) in planned_outputs.into_iter().enumerate() {
        check_cancelled(cancel)?;
        let summary = extract_pages_from_doc(&doc, &all_pages, &out_path, spec)?;
        outputs.push(summary);
        on_progress(idx + 1, total_parts);
    }

    Ok(outputs)
}

/// Merge multiple PDF files in order into `output`, optionally creating a top-level outline
/// bookmark for the first page of each input file.
pub fn merge_pdfs(
    inputs: &[&Path],
    output: &Path,
    add_file_bookmarks: bool,
) -> Result<ToolkitOutputSummary> {
    let never_cancel = AtomicBool::new(false);
    merge_pdfs_with_progress(inputs, output, add_file_bookmarks, &never_cancel, |_, _| {})
}

/// Merge multiple PDF files in order into `output`, reporting per-file progress and honoring
/// cooperative cancellation via `cancel`.
pub fn merge_pdfs_with_progress(
    inputs: &[&Path],
    output: &Path,
    add_file_bookmarks: bool,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(usize, usize),
) -> Result<ToolkitOutputSummary> {
    if inputs.is_empty() {
        return Err(YejianError::Toolkit(
            "At least one input PDF is required for merge / 合并至少需要一个输入 PDF".to_string(),
        ));
    }
    check_cancelled(cancel)?;

    let total_inputs = inputs.len();
    on_progress(0, total_inputs);

    let mut max_id = 1u32;
    let mut ordered_pages: Vec<(ObjectId, Object)> = Vec::new();
    let mut documents_objects: BTreeMap<ObjectId, Object> = BTreeMap::new();
    let mut file_start_pages: Vec<(String, u32)> = Vec::new();

    for (idx, path) in inputs.iter().enumerate() {
        check_cancelled(cancel)?;
        let mut doc = load_document(path)?;
        doc.renumber_objects_with(max_id);
        max_id = doc.max_id + 1;

        let file_label = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Document".to_string());

        let mut first_page_recorded = false;
        for (_, object_id) in doc.get_pages() {
            if let Ok(obj) = doc.get_object(object_id) {
                if !first_page_recorded {
                    file_start_pages.push((file_label.clone(), (ordered_pages.len() as u32) + 1));
                    first_page_recorded = true;
                }
                ordered_pages.push((object_id, obj.to_owned()));
            }
        }
        documents_objects.extend(doc.objects);
        on_progress(idx + 1, total_inputs);
    }

    if ordered_pages.is_empty() {
        return Err(YejianError::Toolkit(
            "Input PDFs contain no pages to merge".to_string(),
        ));
    }
    check_cancelled(cancel)?;

    let mut merged = Document::with_version("1.5");
    let mut catalog_object: Option<(ObjectId, Object)> = None;
    let mut pages_object: Option<(ObjectId, Object)> = None;

    for (object_id, object) in &documents_objects {
        match object.type_name().unwrap_or(b"") {
            b"Catalog" => {
                if catalog_object.is_none() {
                    catalog_object = Some((*object_id, object.clone()));
                }
            }
            b"Pages" => {
                if let Ok(dictionary) = object.as_dict() {
                    let mut dict = dictionary.clone();
                    if let Some((_, ref existing)) = pages_object
                        && let Ok(old_dict) = existing.as_dict()
                    {
                        dict.extend(old_dict);
                    }
                    let id = pages_object.as_ref().map_or(*object_id, |(id, _)| *id);
                    pages_object = Some((id, Object::Dictionary(dict)));
                }
            }
            b"Page" | b"Outlines" | b"Outline" => {}
            _ => {
                merged.objects.insert(*object_id, object.clone());
            }
        }
    }

    let (pages_id, pages_obj) =
        pages_object.ok_or_else(|| YejianError::Toolkit("Missing Pages root".to_string()))?;
    let (catalog_id, catalog_obj) =
        catalog_object.ok_or_else(|| YejianError::Toolkit("Missing Catalog root".to_string()))?;

    for (object_id, object) in &ordered_pages {
        if let Ok(dictionary) = object.as_dict() {
            let mut dict = dictionary.clone();
            dict.set("Parent", pages_id);
            merged.objects.insert(*object_id, Object::Dictionary(dict));
        }
    }

    let mut pages_dict = pages_obj
        .as_dict()
        .map_err(|e| YejianError::Toolkit(e.to_string()))?
        .clone();
    pages_dict.set("Count", ordered_pages.len() as i64);
    pages_dict.set(
        "Kids",
        ordered_pages
            .iter()
            .map(|(id, _)| Object::Reference(*id))
            .collect::<Vec<_>>(),
    );
    merged
        .objects
        .insert(pages_id, Object::Dictionary(pages_dict));

    let mut catalog_dict = catalog_obj
        .as_dict()
        .map_err(|e| YejianError::Toolkit(e.to_string()))?
        .clone();
    catalog_dict.set("Pages", pages_id);
    catalog_dict.remove(b"Outlines");
    merged
        .objects
        .insert(catalog_id, Object::Dictionary(catalog_dict));
    merged.trailer.set("Root", catalog_id);
    merged.max_id = merged.objects.len() as u32;
    merged.renumber_objects();
    merged.adjust_zero_pages();

    if add_file_bookmarks && !file_start_pages.is_empty() {
        let final_pages = merged.get_pages();
        for (title, page_num) in file_start_pages {
            if let Some(&page_id) = final_pages.get(&page_num) {
                let bm = Bookmark::new(title, [0.0, 0.0, 0.0], 0, page_id);
                merged.add_bookmark(bm, None);
            }
        }
        if let Some(outline_id) = merged.build_outline()
            && let Ok(root_id) = merged.trailer.get(b"Root").and_then(Object::as_reference)
            && let Ok(cat) = merged.get_dictionary_mut(root_id)
        {
            cat.set("Outlines", Object::Reference(outline_id));
        }
    }

    check_cancelled(cancel)?;
    let (size_bytes, sha256) = save_pdf_atomically(&mut merged, output, "merged")?;

    Ok(ToolkitOutputSummary {
        output_path: output.to_path_buf(),
        page_count: ordered_pages.len() as u32,
        size_bytes,
        sha256,
    })
}

/// Rotate selected pages (or all pages when `page_spec` is `None`) by `delta_degrees`
/// (normalized to multiples of 90°) and save to `output`.
pub fn rotate_pages_and_save(
    input: &Path,
    output: &Path,
    page_spec: Option<&str>,
    delta_degrees: i32,
) -> Result<ToolkitOutputSummary> {
    let never_cancel = AtomicBool::new(false);
    rotate_pages_and_save_with_progress(
        input,
        output,
        page_spec,
        delta_degrees,
        &never_cancel,
        |_, _| {},
    )
}

/// Rotate selected pages (or all pages when `page_spec` is `None`) by `delta_degrees` and save
/// to `output`, reporting per-page progress and honoring cooperative cancellation via `cancel`.
pub fn rotate_pages_and_save_with_progress(
    input: &Path,
    output: &Path,
    page_spec: Option<&str>,
    delta_degrees: i32,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(usize, usize),
) -> Result<ToolkitOutputSummary> {
    check_cancelled(cancel)?;
    let mut doc = load_document(input)?;
    check_cancelled(cancel)?;
    let page_map = doc.get_pages();
    let total_pages = page_map.len() as u32;

    let target_pages: Vec<u32> = match page_spec.map(str::trim).filter(|s| !s.is_empty()) {
        Some(spec) => parse_page_ranges(spec, total_pages)?,
        None => (1..=total_pages).collect(),
    };

    let snapped_delta = ((delta_degrees as f32 / 90.0).round() as i32 * 90).rem_euclid(360);
    let total_targets = target_pages.len();
    on_progress(0, total_targets.max(1));

    for (idx, page_num) in target_pages.into_iter().enumerate() {
        check_cancelled(cancel)?;
        if let Some(&page_id) = page_map.get(&page_num) {
            let current = doc
                .get_dictionary(page_id)
                .ok()
                .and_then(|d| d.get(b"Rotate").ok())
                .and_then(|o| o.as_i64().ok())
                .unwrap_or(0) as i32;
            let next = (current + snapped_delta).rem_euclid(360);
            if let Ok(dict) = doc.get_dictionary_mut(page_id) {
                dict.set("Rotate", i64::from(next));
            }
        }
        on_progress(idx + 1, total_targets.max(1));
    }

    check_cancelled(cancel)?;
    let (size_bytes, sha256) = save_pdf_atomically(&mut doc, output, "rotated")?;

    Ok(ToolkitOutputSummary {
        output_path: output.to_path_buf(),
        page_count: total_pages,
        size_bytes,
        sha256,
    })
}

pub(crate) fn decode_pdf_bytes(bytes: &[u8]) -> Option<String> {
    if bytes.len() >= 2 && bytes[0] == 0xFE && bytes[1] == 0xFF {
        let u16s: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(u16::from_be_bytes)
            .collect();
        let s = String::from_utf16_lossy(&u16s).trim().to_string();
        (!s.is_empty()).then_some(s)
    } else {
        let s = String::from_utf8_lossy(bytes).trim().to_string();
        (!s.is_empty()).then_some(s)
    }
}

fn read_info_str(dict: &Dictionary, key: &[u8]) -> Option<String> {
    match dict.get(key).ok()? {
        Object::String(bytes, _) => decode_pdf_bytes(bytes),
        _ => None,
    }
}

fn font_descriptor_is_embedded(doc: &Document, font_dict: &Dictionary) -> bool {
    let check_desc = |desc_obj: &Object| -> bool {
        let desc = match desc_obj {
            Object::Reference(id) => doc.get_dictionary(*id).ok(),
            Object::Dictionary(d) => Some(d),
            _ => None,
        };
        desc.is_some_and(|d| d.has(b"FontFile") || d.has(b"FontFile2") || d.has(b"FontFile3"))
    };

    if let Ok(fd) = font_dict.get(b"FontDescriptor")
        && check_desc(fd)
    {
        return true;
    }

    // Type0 composite fonts place FontDescriptor inside DescendantFonts[0]
    if let Ok(descendants) = font_dict.get(b"DescendantFonts") {
        let arr = match descendants {
            Object::Reference(id) => doc.get_object(*id).ok().and_then(|o| o.as_array().ok()),
            Object::Array(a) => Some(a),
            _ => None,
        };
        if let Some(items) = arr {
            for item in items {
                let cid_dict = match item {
                    Object::Reference(id) => doc.get_dictionary(*id).ok(),
                    Object::Dictionary(d) => Some(d),
                    _ => None,
                };
                if let Some(cd) = cid_dict
                    && let Ok(fd) = cd.get(b"FontDescriptor")
                    && check_desc(fd)
                {
                    return true;
                }
            }
        }
    }

    false
}

/// Inspect detailed structural metadata, encryption state, SHA-256 checksum, and embedded fonts.
pub fn inspect_pdf_details(input: &Path) -> Result<DetailedPdfInfo> {
    let checksum = compute_file_sha256(input)?;
    let doc = load_document(input)?;

    let is_encrypted = doc.is_encrypted();
    let page_count = doc.get_pages().len() as u32;
    let pdf_version = doc.version.clone();

    let metadata = doc
        .trailer
        .get(b"Info")
        .ok()
        .and_then(|o| o.as_reference().ok())
        .and_then(|id| doc.get_dictionary(id).ok())
        .map(|dict| PdfMetadata {
            title: read_info_str(dict, b"Title"),
            author: read_info_str(dict, b"Author"),
            subject: read_info_str(dict, b"Subject"),
            keywords: read_info_str(dict, b"Keywords"),
            creator: read_info_str(dict, b"Creator"),
            producer: read_info_str(dict, b"Producer"),
            creation_date: read_info_str(dict, b"CreationDate"),
            modification_date: read_info_str(dict, b"ModDate"),
        })
        .unwrap_or_default();

    // Scan Font objects across the entire document
    let mut fonts_map: BTreeMap<String, EmbeddedFontInfo> = BTreeMap::new();
    for obj in doc.objects.values() {
        let Ok(dict) = obj.as_dict() else { continue };
        if dict.get(b"Type").ok().and_then(|o| o.as_name().ok()) != Some(b"Font") {
            continue;
        }
        let name = dict
            .get(b"BaseFont")
            .ok()
            .and_then(|o| o.as_name().ok())
            .map(|b| String::from_utf8_lossy(b).into_owned())
            .unwrap_or_else(|| "UnnamedFont".to_string());
        let subtype = dict
            .get(b"Subtype")
            .ok()
            .and_then(|o| o.as_name().ok())
            .map(|b| String::from_utf8_lossy(b).into_owned())
            .unwrap_or_else(|| "Unknown".to_string());
        let embedded = font_descriptor_is_embedded(&doc, dict);

        fonts_map
            .entry(name.clone())
            .and_modify(|e| {
                if embedded {
                    e.embedded = true;
                }
            })
            .or_insert(EmbeddedFontInfo {
                name,
                subtype,
                embedded,
            });
    }

    Ok(DetailedPdfInfo {
        file_path: checksum.file_path,
        file_name: checksum.file_name,
        file_size_bytes: checksum.size_bytes,
        sha256: checksum.sha256,
        pdf_version,
        page_count,
        is_encrypted,
        metadata,
        fonts: fonts_map.into_values().collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::dictionary;
    use tempfile::TempDir;

    fn make_in_memory_pdf(num_pages: u32) -> Document {
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let mut kids = Vec::with_capacity(num_pages as usize);

        for _ in 0..num_pages {
            let page_id = doc.add_object(dictionary! {
                "Type" => "Page",
                "Parent" => pages_id,
                "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
            });
            kids.push(Object::Reference(page_id));
        }

        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => kids,
                "Count" => i64::from(num_pages),
            }),
        );

        let catalog_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        let info_id = doc.add_object(dictionary! {
            "Title" => Object::string_literal("In-Memory Test Doc"),
            "Author" => Object::string_literal("Yejian"),
        });
        doc.trailer.set("Root", catalog_id);
        doc.trailer.set("Info", info_id);
        doc
    }

    #[test]
    fn hashing_writer_flushes_and_matches_compute_file_sha256() {
        use std::io::Write as _;

        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("payload.bin");
        let payload = b"yejian-pdf streaming sha256 check\n".repeat(128);

        let file = fs::File::create(&path).unwrap();
        let mut writer = HashingWriter::new(file);
        writer.write_all(&payload).unwrap();
        let (size_bytes, sha256) = writer.finish().unwrap();

        assert_eq!(size_bytes, payload.len() as u64);
        let expected = compute_file_sha256(&path).unwrap();
        assert_eq!(size_bytes, expected.size_bytes);
        assert_eq!(sha256, expected.sha256);
    }

    #[test]
    fn extract_pages_from_doc_uses_preloaded_document_and_validates_ranges() {
        let doc = make_in_memory_pdf(3);
        let all_pages = doc.get_pages();
        assert_eq!(all_pages.len(), 3);

        let tmp = TempDir::new().unwrap();

        // Strictly ascending subset
        let asc_out = tmp.path().join("asc.pdf");
        let asc = extract_pages_from_doc(&doc, &all_pages, &asc_out, "1,3").unwrap();
        assert_eq!(asc.page_count, 2);
        assert_eq!(asc.size_bytes, fs::metadata(&asc_out).unwrap().len());
        assert!(verify_file_sha256(&asc_out, &asc.sha256).unwrap());
        let asc_details = inspect_pdf_details(&asc_out).unwrap();
        assert_eq!(asc_details.page_count, 2);
        assert_eq!(asc_details.pdf_version, "1.5");
        assert_eq!(
            asc_details.metadata.title.as_deref(),
            Some("In-Memory Test Doc")
        );

        // Non-ascending and duplicated selection
        let dup_out = tmp.path().join("dup.pdf");
        let dup = extract_pages_from_doc(&doc, &all_pages, &dup_out, "3,1,3").unwrap();
        assert_eq!(dup.page_count, 3);
        assert_eq!(dup.size_bytes, fs::metadata(&dup_out).unwrap().len());
        assert!(verify_file_sha256(&dup_out, &dup.sha256).unwrap());
        let dup_details = inspect_pdf_details(&dup_out).unwrap();
        assert_eq!(dup_details.page_count, 3);
        assert_eq!(dup_details.pdf_version, "1.5");
        assert_eq!(
            dup_details.metadata.title.as_deref(),
            Some("In-Memory Test Doc")
        );

        // Invalid page range specs must fail with InvalidPageRange and not create files
        for bad_spec in ["", "   ", "0", "4", "1-4", "abc"] {
            let bad_out = tmp.path().join("should_not_exist.pdf");
            let err = extract_pages_from_doc(&doc, &all_pages, &bad_out, bad_spec).unwrap_err();
            assert!(
                matches!(err, YejianError::InvalidPageRange { .. }),
                "expected InvalidPageRange for {bad_spec:?}, got {err:?}"
            );
            assert!(!bad_out.exists());
        }
    }

    #[test]
    fn decode_pdf_bytes_handles_utf16be_bom_odd_bytes_utf8_and_trimming() {
        // UTF-16BE BOM with ASCII + CJK ("页间 PDF") and surrounding whitespace
        let mut utf16_bytes = vec![0xFE, 0xFF];
        for unit in "  页间 PDF \t\n".encode_utf16() {
            utf16_bytes.extend_from_slice(&unit.to_be_bytes());
        }
        assert_eq!(decode_pdf_bytes(&utf16_bytes).as_deref(), Some("页间 PDF"));

        // Odd trailing byte after UTF-16BE BOM is truncated via as_chunks::<2>().0
        let odd_utf16 = [0xFE, 0xFF, 0x00, b'H', 0x00, b'i', 0x7F];
        assert_eq!(decode_pdf_bytes(&odd_utf16).as_deref(), Some("Hi"));

        // BOM-only or whitespace-only UTF-16BE returns None
        assert_eq!(decode_pdf_bytes(&[0xFE, 0xFF]), None);
        assert_eq!(
            decode_pdf_bytes(&[0xFE, 0xFF, 0x00, b' ', 0x00, b'\t']),
            None
        );

        // UTF-8 fallback with trimming and lossy replacement
        assert_eq!(
            decode_pdf_bytes(b"  Yejian Reader \n").as_deref(),
            Some("Yejian Reader")
        );
        assert_eq!(
            decode_pdf_bytes(&[b'A', 0xFF, b'B']).as_deref(),
            Some("A\u{FFFD}B")
        );

        // Empty or whitespace-only UTF-8 returns None
        assert_eq!(decode_pdf_bytes(b""), None);
        assert_eq!(decode_pdf_bytes(b"   \r\n\t "), None);
    }

    #[test]
    fn progress_and_cooperative_cancellation_work_without_partial_files() {
        let tmp = TempDir::new().unwrap();
        let src_path = tmp.path().join("source.pdf");
        let mut src_doc = make_in_memory_pdf(4);
        src_doc.save(&src_path).unwrap();

        // 1. Pre-cancelled extract writes nothing and returns Cancelled
        let cancelled = AtomicBool::new(true);
        let extract_out = tmp.path().join("extract_cancelled.pdf");
        let err = extract_pages_with_progress(&src_path, &extract_out, "1-2", &cancelled, |_, _| {})
            .unwrap_err();
        assert!(matches!(err, YejianError::Cancelled));
        assert!(!extract_out.exists());

        // 2. Normal extract reports progress
        let active = AtomicBool::new(false);
        let mut extract_events = Vec::new();
        let extract_ok = tmp.path().join("extract_ok.pdf");
        let summary = extract_pages_with_progress(&src_path, &extract_ok, "1-2", &active, |c, t| {
            extract_events.push((c, t));
        })
        .unwrap();
        assert_eq!(summary.page_count, 2);
        assert_eq!(extract_events, vec![(0, 2), (2, 2)]);

        // 3. Mid-split cancellation stops cleanly after part 2 and leaves valid files only
        let split_dir = tmp.path().join("split_cancelled");
        let mid_cancel = AtomicBool::new(false);
        let mut split_events = Vec::new();
        let err = split_pdf_with_progress(
            &src_path,
            &split_dir,
            SplitMode::SinglePages,
            &mid_cancel,
            |c, t| {
                split_events.push((c, t));
                if c == 2 {
                    mid_cancel.store(true, Ordering::SeqCst);
                }
            },
        )
        .unwrap_err();
        assert!(matches!(err, YejianError::Cancelled));
        assert_eq!(split_events, vec![(0, 4), (1, 4), (2, 4)]);
        assert!(split_dir.join("source_part001.pdf").exists());
        assert!(split_dir.join("source_part002.pdf").exists());
        assert!(!split_dir.join("source_part003.pdf").exists());
        assert_eq!(
            inspect_pdf_details(&split_dir.join("source_part002.pdf"))
                .unwrap()
                .page_count,
            1
        );

        // 4. Merge and rotate report progress and honor cancellation
        let mut merge_events = Vec::new();
        let merged_out = tmp.path().join("merged.pdf");
        let merged = merge_pdfs_with_progress(
            &[src_path.as_path(), extract_ok.as_path()],
            &merged_out,
            true,
            &active,
            |c, t| merge_events.push((c, t)),
        )
        .unwrap();
        assert_eq!(merged.page_count, 6);
        assert_eq!(merge_events, vec![(0, 2), (1, 2), (2, 2)]);

        let mut rotate_events = Vec::new();
        let rotated_out = tmp.path().join("rotated.pdf");
        let rotated = rotate_pages_and_save_with_progress(
            &src_path,
            &rotated_out,
            Some("1,3"),
            90,
            &active,
            |c, t| rotate_events.push((c, t)),
        )
        .unwrap();
        assert_eq!(rotated.page_count, 4);
        assert_eq!(rotate_events, vec![(0, 2), (1, 2), (2, 2)]);
    }

    #[test]
    fn load_errors_are_not_double_wrapped_in_toolkit_error() {
        let tmp = TempDir::new().unwrap();
        let missing = tmp.path().join("missing.pdf");
        let out = tmp.path().join("out.pdf");

        let err = extract_pages(&missing, &out, "1").unwrap_err();
        assert!(
            matches!(err, YejianError::Io(ref io) if io.kind() == std::io::ErrorKind::NotFound),
            "expected Io(NotFound), got {err:?}"
        );
        assert!(!err.to_string().contains("PDF toolkit error: PDF toolkit error:"));

        let corrupt = tmp.path().join("corrupt.pdf");
        fs::write(&corrupt, b"not a valid pdf header").unwrap();
        let err = split_pdf(&corrupt, &tmp.path().join("split"), SplitMode::SinglePages)
            .unwrap_err();
        assert!(
            matches!(err, YejianError::InvalidPdf(_)),
            "expected InvalidPdf, got {err:?}"
        );
        assert!(!err.to_string().contains("PDF toolkit error: PDF toolkit error:"));
    }
}
