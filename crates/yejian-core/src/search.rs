//! Fast full-text PDF search supporting literal, case-sensitive/insensitive, and
//! regex queries with exact on-page character/line highlight bounding boxes.

use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};

use crate::backend::{NormRect, PageTextData, PdfRect, YejianDocument};
use crate::error::{Result, YejianError};

/// Options configuring a PDF full-text search.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchOptions {
    pub query: String,
    #[serde(default)]
    pub case_sensitive: bool,
    #[serde(default)]
    pub regex: bool,
    #[serde(default)]
    pub start_page: Option<u32>,
    #[serde(default)]
    pub end_page: Option<u32>,
    #[serde(default = "default_max_matches")]
    pub max_matches: usize,
    #[serde(default = "default_true")]
    pub include_rects: bool,
}

const fn default_max_matches() -> usize {
    30
}

const fn default_true() -> bool {
    true
}

impl SearchOptions {
    pub fn literal(query: impl Into<String>) -> Self {
        Self {
            query: query.into(),
            case_sensitive: false,
            regex: false,
            start_page: None,
            end_page: None,
            max_matches: default_max_matches(),
            include_rects: true,
        }
    }

    pub fn regex_query(pattern: impl Into<String>) -> Self {
        Self {
            query: pattern.into(),
            case_sensitive: false,
            regex: true,
            start_page: None,
            end_page: None,
            max_matches: default_max_matches(),
            include_rects: true,
        }
    }
}

/// On-page bounding box highlighting one visual line segment of a search match.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchHitRect {
    pub rect_norm: NormRect,
    pub rect_pt: PdfRect,
}

/// All matches found on a single PDF page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageSearchMatch {
    pub page: u32,
    pub count: usize,
    pub snippets: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub highlights: Vec<SearchHitRect>,
}

/// Full-text search result across a document or page range.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchPdfResult {
    pub file_name: String,
    pub doc_key: String,
    pub query: String,
    pub is_regex: bool,
    pub case_sensitive: bool,
    pub total_pages: u32,
    pub searched_from: u32,
    pub searched_to: u32,
    pub total_matches: usize,
    pub matches: Vec<PageSearchMatch>,
}

/// Compile a [`SearchOptions`] query into a Unicode-aware [`Regex`].
pub fn compile_search_regex(options: &SearchOptions) -> Result<Regex> {
    if options.query.is_empty() {
        return Err(YejianError::InvalidRegex {
            pattern: String::new(),
            reason: "Search query must not be empty / 搜索关键词不能为空".to_string(),
        });
    }
    let pattern = if options.regex {
        options.query.clone()
    } else {
        regex::escape(&options.query)
    };
    RegexBuilder::new(&pattern)
        .case_insensitive(!options.case_sensitive)
        .multi_line(true)
        .build()
        .map_err(|e| YejianError::InvalidRegex {
            pattern: options.query.clone(),
            reason: e.to_string(),
        })
}

/// Extract a clean context snippet (`-45..+55` chars around `[byte_start..byte_end)`).
fn make_snippet(text: &str, byte_start: usize, byte_end: usize) -> String {
    let prefix = &text[..byte_start.min(text.len())];
    let matched = &text[byte_start.min(text.len())..byte_end.min(text.len())];
    let suffix = &text[byte_end.min(text.len())..];

    let before_chars: Vec<char> = prefix.chars().collect();
    let before_take = before_chars.len().min(45);
    let before_str: String = before_chars[before_chars.len() - before_take..]
        .iter()
        .collect();
    let after_str: String = suffix.chars().take(55).collect();

    let mut combined =
        String::with_capacity(before_str.len() + matched.len() + after_str.len() + 6);
    if before_chars.len() > 45 {
        combined.push('…');
    }
    combined.push_str(&before_str);
    combined.push_str(matched);
    combined.push_str(&after_str);
    if suffix.chars().count() > 55 {
        combined.push('…');
    }

    // Collapse newlines and repeated whitespace into single spaces for clean display
    let mut normalized = String::with_capacity(combined.len());
    let mut prev_space = false;
    for ch in combined.chars() {
        if ch.is_whitespace() {
            if !prev_space {
                normalized.push(' ');
                prev_space = true;
            }
        } else {
            normalized.push(ch);
            prev_space = false;
        }
    }
    normalized.trim().to_string()
}

/// Map a UTF-8 byte span `[byte_start..byte_end)` in `page_data.text` to merged per-line
/// highlight rectangles using `page_data.chars`.
fn highlight_rects_for_span(
    page_data: &PageTextData,
    byte_start: usize,
    byte_end: usize,
) -> Vec<SearchHitRect> {
    if page_data.chars.is_empty() || byte_end <= byte_start {
        return Vec::new();
    }
    let start_idx = page_data
        .chars
        .partition_point(|c| c.byte_offset < byte_start);

    let mut rects: Vec<SearchHitRect> = Vec::new();
    let mut cur: Option<SearchHitRect> = None;

    for c in &page_data.chars[start_idx..] {
        if c.byte_offset >= byte_end {
            break;
        }
        if c.ch.is_whitespace() || (c.rect_norm.width <= 1e-6 && c.rect_norm.height <= 1e-6) {
            continue;
        }

        let same_line = cur.as_ref().is_some_and(|prev| {
            let cy_prev = prev.rect_norm.y + prev.rect_norm.height * 0.5;
            let cy_curr = c.rect_norm.y + c.rect_norm.height * 0.5;
            let max_h = prev.rect_norm.height.max(c.rect_norm.height).max(0.008);
            (cy_prev - cy_curr).abs() <= max_h * 0.85
        });

        if same_line && let Some(ref mut r) = cur {
            r.rect_norm = r.rect_norm.union(c.rect_norm);
            r.rect_pt = r.rect_pt.union(c.rect_pt);
        } else {
            if let Some(finished) = cur.take() {
                rects.push(finished);
            }
            cur = Some(SearchHitRect {
                rect_norm: c.rect_norm,
                rect_pt: c.rect_pt,
            });
        }
    }
    if let Some(finished) = cur {
        rects.push(finished);
    }
    rects
}

/// Search an already-extracted [`PageTextData`] using a precompiled regex.
pub fn search_page_text_with_regex(
    page_data: &PageTextData,
    re: &Regex,
    include_rects: bool,
    max_hits_for_page: usize,
) -> Option<PageSearchMatch> {
    let mut count = 0usize;
    let mut snippets = Vec::new();
    let mut highlights = Vec::new();

    for m in re.find_iter(&page_data.text) {
        if m.start() == m.end() {
            continue;
        }
        if count >= max_hits_for_page {
            break;
        }
        count += 1;
        if snippets.len() < 3 {
            snippets.push(make_snippet(&page_data.text, m.start(), m.end()));
        }
        if include_rects {
            highlights.extend(highlight_rects_for_span(page_data, m.start(), m.end()));
        }
    }

    if count == 0 {
        None
    } else {
        Some(PageSearchMatch {
            page: page_data.page,
            count,
            snippets,
            highlights,
        })
    }
}

/// Search an already-extracted [`PageTextData`] with [`SearchOptions`].
pub fn search_page_text(
    page_data: &PageTextData,
    options: &SearchOptions,
) -> Result<Option<PageSearchMatch>> {
    let re = compile_search_regex(options)?;
    let limit = options.max_matches.clamp(1, 500);
    Ok(search_page_text_with_regex(
        page_data,
        &re,
        options.include_rects,
        limit,
    ))
}

/// Execute full-text literal or regex search across pages of a [`YejianDocument`], returning
/// matched pages, context snippets, and exact highlight rectangles.
pub fn search_document(doc: &YejianDocument, options: &SearchOptions) -> Result<SearchPdfResult> {
    let re = compile_search_regex(options)?;
    let total_pages = doc.page_count();
    let max_matches = options.max_matches.clamp(1, 500);

    if total_pages == 0 {
        return Ok(SearchPdfResult {
            file_name: doc.file_name().to_string(),
            doc_key: doc.doc_key().to_string(),
            query: options.query.clone(),
            is_regex: options.regex,
            case_sensitive: options.case_sensitive,
            total_pages: 0,
            searched_from: 0,
            searched_to: 0,
            total_matches: 0,
            matches: Vec::new(),
        });
    }

    let searched_from = options.start_page.unwrap_or(1).clamp(1, total_pages);
    let searched_to = options
        .end_page
        .unwrap_or(total_pages)
        .clamp(searched_from, total_pages);

    let mut total_matches = 0usize;
    let mut matches = Vec::new();

    for page_num in searched_from..=searched_to {
        if total_matches >= max_matches {
            break;
        }
        let remaining = max_matches - total_matches;
        let page_data = doc.extract_page_text(page_num)?;
        if let Some(page_match) =
            search_page_text_with_regex(&page_data, &re, options.include_rects, remaining)
        {
            total_matches += page_match.count;
            matches.push(page_match);
        }
    }

    Ok(SearchPdfResult {
        file_name: doc.file_name().to_string(),
        doc_key: doc.doc_key().to_string(),
        query: options.query.clone(),
        is_regex: options.regex,
        case_sensitive: options.case_sensitive,
        total_pages,
        searched_from,
        searched_to,
        total_matches,
        matches,
    })
}
