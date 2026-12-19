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
use std::io::Read as _;
use std::path::{Path, PathBuf};

use lopdf::{Bookmark, Dictionary, Document, Object, ObjectId};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::backend::PdfMetadata;
use crate::error::{Result, YejianError};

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

/// Extract the selected 1-based page list (e.g. `"1-3,5,8-10"`) from `input` into `output`.
pub fn extract_pages(input: &Path, output: &Path, page_spec: &str) -> Result<ToolkitOutputSummary> {
    let doc = Document::load(input).map_err(|e| {
        YejianError::Toolkit(format!("Failed to load PDF {}: {e}", input.display()))
    })?;
    let all_pages = doc.get_pages();
    let total_pages = all_pages.len() as u32;
    let selected = parse_page_ranges(page_spec, total_pages)?;

    // Check if strictly ascending unique subset -> use fast delete_pages + prune_objects
    let is_strictly_ascending = selected.windows(2).all(|w| w[0] < w[1]);

    let mut out_doc = if is_strictly_ascending {
        let keep: BTreeSet<u32> = selected.iter().copied().collect();
        let to_delete: Vec<u32> = (1..=total_pages).filter(|p| !keep.contains(p)).collect();
        let mut cloned = doc;
        if !to_delete.is_empty() {
            cloned.delete_pages(&to_delete);
        }
        cloned.prune_objects();
        cloned.renumber_objects();
        cloned
    } else {
        // Arbitrary order or duplicated pages: build a fresh single-Pages-tree document
        let mut cloned = doc;
        let page_map = cloned.get_pages();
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
        for p in &selected {
            let orig_id = *page_map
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

    ensure_parent_dir(output)?;
    out_doc
        .save(output)
        .map_err(|e| YejianError::Toolkit(format!("Failed to save extracted PDF: {e}")))?;

    let checksum = compute_file_sha256(output)?;
    Ok(ToolkitOutputSummary {
        output_path: output.to_path_buf(),
        page_count: selected.len() as u32,
        size_bytes: checksum.size_bytes,
        sha256: checksum.sha256,
    })
}

/// Split `input` into multiple PDF files inside `output_dir` according to [`SplitMode`].
pub fn split_pdf(
    input: &Path,
    output_dir: &Path,
    mode: SplitMode,
) -> Result<Vec<ToolkitOutputSummary>> {
    let doc = Document::load(input).map_err(|e| {
        YejianError::Toolkit(format!("Failed to load PDF {}: {e}", input.display()))
    })?;
    let total_pages = doc.get_pages().len() as u32;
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

    let mut outputs = Vec::with_capacity(range_specs.len());
    for (idx, spec) in range_specs.iter().enumerate() {
        let out_name = format!("{stem}_part{:03}.pdf", idx + 1);
        let out_path = output_dir.join(out_name);
        let summary = extract_pages(input, &out_path, spec)?;
        outputs.push(summary);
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
    if inputs.is_empty() {
        return Err(YejianError::Toolkit(
            "At least one input PDF is required for merge / 合并至少需要一个输入 PDF".to_string(),
        ));
    }

    let mut max_id = 1u32;
    let mut ordered_pages: Vec<(ObjectId, Object)> = Vec::new();
    let mut documents_objects: BTreeMap<ObjectId, Object> = BTreeMap::new();
    let mut file_start_pages: Vec<(String, u32)> = Vec::new();

    for path in inputs {
        let mut doc = Document::load(path).map_err(|e| {
            YejianError::Toolkit(format!("Failed to load input PDF {}: {e}", path.display()))
        })?;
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
    }

    if ordered_pages.is_empty() {
        return Err(YejianError::Toolkit(
            "Input PDFs contain no pages to merge".to_string(),
        ));
    }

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

    ensure_parent_dir(output)?;
    merged
        .save(output)
        .map_err(|e| YejianError::Toolkit(format!("Failed to save merged PDF: {e}")))?;

    let checksum = compute_file_sha256(output)?;
    Ok(ToolkitOutputSummary {
        output_path: output.to_path_buf(),
        page_count: ordered_pages.len() as u32,
        size_bytes: checksum.size_bytes,
        sha256: checksum.sha256,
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
    let mut doc = Document::load(input).map_err(|e| {
        YejianError::Toolkit(format!("Failed to load PDF {}: {e}", input.display()))
    })?;
    let page_map = doc.get_pages();
    let total_pages = page_map.len() as u32;

    let target_pages: Vec<u32> = match page_spec.map(str::trim).filter(|s| !s.is_empty()) {
        Some(spec) => parse_page_ranges(spec, total_pages)?,
        None => (1..=total_pages).collect(),
    };

    let snapped_delta = ((delta_degrees as f32 / 90.0).round() as i32 * 90).rem_euclid(360);

    for page_num in target_pages {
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
    }

    ensure_parent_dir(output)?;
    doc.save(output)
        .map_err(|e| YejianError::Toolkit(format!("Failed to save rotated PDF: {e}")))?;

    let checksum = compute_file_sha256(output)?;
    Ok(ToolkitOutputSummary {
        output_path: output.to_path_buf(),
        page_count: total_pages,
        size_bytes: checksum.size_bytes,
        sha256: checksum.sha256,
    })
}

fn read_info_str(dict: &Dictionary, key: &[u8]) -> Option<String> {
    match dict.get(key).ok()? {
        Object::String(bytes, _) => {
            if bytes.len() >= 2 && bytes[0] == 0xFE && bytes[1] == 0xFF {
                let u16s: Vec<u16> = bytes[2..]
                    .chunks_exact(2)
                    .map(|c| u16::from_be_bytes([c[0], c[1]]))
                    .collect();
                let s = String::from_utf16_lossy(&u16s).trim().to_string();
                (!s.is_empty()).then_some(s)
            } else {
                let s = String::from_utf8_lossy(bytes).trim().to_string();
                (!s.is_empty()).then_some(s)
            }
        }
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
    let doc = Document::load(input).map_err(|e| {
        YejianError::Toolkit(format!("Failed to load PDF {}: {e}", input.display()))
    })?;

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
