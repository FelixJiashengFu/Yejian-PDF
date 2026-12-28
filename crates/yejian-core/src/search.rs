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

/// Take bounded context on either side of the match. Preserve its actual UTF-8
/// range while folding whitespace, even if the same word occurs in the prefix.
fn snippet_with_span(
    text: &str,
    start: usize,
    end: usize,
    compact: bool,
) -> (String, std::ops::Range<usize>) {
    let left = text[..start]
        .char_indices()
        .rev()
        .nth(44)
        .map_or(0, |(i, _)| i);
    let right = text[end..]
        .char_indices()
        .nth(55)
        .map_or(text.len(), |(i, _)| end + i);
    // A regex may span an entire chapter. Only truncate in the reader UI.
    let stop = if compact {
        text[start..end]
            .char_indices()
            .nth(160)
            .map_or(end, |(i, _)| start + i)
    } else {
        end
    };
    let mut snippet = String::with_capacity(right - left - (end - stop) + 9);
    if left > 0 {
        snippet.push('…');
    }
    let append = |out: &mut String, part: &str| {
        for ch in part.chars() {
            if !ch.is_whitespace() {
                out.push(ch);
            } else if !out.is_empty() && !out.ends_with(' ') {
                out.push(' ');
            }
        }
    };
    append(&mut snippet, &text[left..start]);
    let from = snippet.len();
    append(&mut snippet, &text[start..stop]);
    if stop != end {
        snippet.push('…');
    }
    let to = snippet.len();
    append(&mut snippet, &text[end..right]);
    if right < text.len() {
        snippet.push('…');
    }
    if snippet.ends_with(' ') {
        snippet.pop();
    }
    let span = from.min(snippet.len())..to.min(snippet.len());
    (snippet, span)
}

fn make_snippet(text: &str, start: usize, end: usize) -> String {
    snippet_with_span(text, start, end, false).0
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

/// One reader navigation stop. A match can have several lines or no geometry
/// (the browser backend). The public MCP page summary remains capped at three snippets.
#[derive(Debug, Clone, PartialEq)]
pub struct ReaderHit {
    pub page: u32,
    pub page_matches: usize,
    pub snippet: String,
    pub span: std::ops::Range<usize>,
    pub highlights: Vec<SearchHitRect>,
}

/// A compiled search shared by the native worker and the browser's frame loop.
/// Advance a page at a time, so either caller can stop between extractions.
#[derive(Clone, Debug)]
pub struct ReaderSearch {
    doc: YejianDocument,
    re: Regex,
    include_rects: bool,
    pages: std::ops::RangeInclusive<u32>,
    remaining: usize,
}

impl ReaderSearch {
    pub fn new(doc: &YejianDocument, options: &SearchOptions) -> Result<Self> {
        let total = doc.page_count();
        let start = options.start_page.unwrap_or(1).clamp(1, total.max(1));
        let end = options.end_page.unwrap_or(total).max(start).min(total);
        Ok(Self {
            doc: doc.clone(),
            re: compile_search_regex(options)?,
            include_rects: options.include_rects,
            pages: start..=end,
            remaining: options.max_matches.clamp(1, 500),
        })
    }

    pub fn finished(&self) -> bool {
        self.remaining == 0 || self.pages.is_empty()
    }

    /// Append every occurrence on the next page, not one item per highlight rectangle.
    pub fn advance(&mut self, hits: &mut Vec<ReaderHit>) -> Result<Option<u32>> {
        if self.finished() {
            return Ok(None);
        }
        let Some(page) = self.pages.next() else {
            return Ok(None);
        };
        let plain = self.doc.extract_plain_text(page)?;
        let geometry = if self.include_rects {
            if !self.re.find_iter(&plain).any(|m| !m.is_empty()) {
                return Ok(Some(page));
            }
            Some(self.doc.extract_page_text(page)?)
        } else {
            None
        };
        let before = hits.len();
        let text = geometry
            .as_ref()
            .map_or(plain.as_str(), |d| d.text.as_str());
        for m in self
            .re
            .find_iter(text)
            .filter(|m| !m.is_empty())
            .take(self.remaining)
        {
            let (snippet, span) = snippet_with_span(text, m.start(), m.end(), true);
            let highlights = geometry.as_ref().map_or_else(Vec::new, |data| {
                highlight_rects_for_span(data, m.start(), m.end())
            });
            hits.push(ReaderHit {
                page,
                page_matches: 0,
                snippet,
                span,
                highlights,
            });
            self.remaining -= 1;
        }
        let count = hits.len() - before;
        for hit in &mut hits[before..] {
            hit.page_matches = count;
        }
        Ok(Some(page))
    }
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

/// Search plain page text using a precompiled regex without character geometry.
fn search_plain_text_with_regex(
    page: u32,
    text: &str,
    re: &Regex,
    max_hits_for_page: usize,
) -> Option<PageSearchMatch> {
    let mut count = 0usize;
    let mut snippets = Vec::new();

    for m in re.find_iter(text) {
        if m.start() == m.end() {
            continue;
        }
        if count >= max_hits_for_page {
            break;
        }
        count += 1;
        if snippets.len() < 3 {
            snippets.push(make_snippet(text, m.start(), m.end()));
        }
    }

    if count == 0 {
        None
    } else {
        Some(PageSearchMatch {
            page,
            count,
            snippets,
            highlights: Vec::new(),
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

        // Phase 1: geometry-free plain text scan outside the PDFium lock
        let plain_text = doc.extract_plain_text(page_num)?;
        if !options.include_rects {
            if let Some(page_match) =
                search_plain_text_with_regex(page_num, &plain_text, &re, remaining)
            {
                total_matches += page_match.count;
                matches.push(page_match);
            }
            continue;
        }

        if !re.find_iter(&plain_text).any(|m| m.start() != m.end()) {
            continue;
        }

        // Phase 2: extract character geometry only for matching pages when highlight rects are requested
        let page_data = doc.extract_page_text(page_num)?;
        if let Some(page_match) = search_page_text_with_regex(&page_data, &re, true, remaining) {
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

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    use crate::backend::{
        BackendKind, CharBox, NormRect, OutlineNode, PageLink, PageRotation, PageSizePt,
        PageTextData, PdfBackendImpl, PdfMetadata, PdfRect, RenderPageRequest, RenderTileRequest,
        RenderedBitmap, YejianDocument,
    };
    use crate::error::{Result, YejianError};
    use crate::theme::PixelRect;

    use super::{
        ReaderSearch, SearchOptions, search_document, search_page_text, snippet_with_span,
    };

    struct CountingBackend {
        pages: Vec<String>,
        plain_text_calls: AtomicUsize,
        page_text_calls: AtomicUsize,
        page_text_pages: Mutex<Vec<u32>>,
    }

    impl CountingBackend {
        fn new(pages: Vec<&str>) -> Arc<Self> {
            Arc::new(Self {
                pages: pages.into_iter().map(ToOwned::to_owned).collect(),
                plain_text_calls: AtomicUsize::new(0),
                page_text_calls: AtomicUsize::new(0),
                page_text_pages: Mutex::new(Vec::new()),
            })
        }

        fn make_page_text_data(&self, page: u32) -> PageTextData {
            let text = self.pages[(page - 1) as usize].clone();
            let mut chars = Vec::new();
            for (char_index, (byte_offset, ch)) in text.char_indices().enumerate() {
                let x = (char_index as f32 * 0.01).min(0.95);
                chars.push(CharBox {
                    ch,
                    byte_offset,
                    char_index,
                    rect_norm: NormRect {
                        x,
                        y: 0.1,
                        width: 0.01,
                        height: 0.02,
                    },
                    rect_pt: PdfRect {
                        left: x * 600.0,
                        bottom: 700.0,
                        right: (x + 0.01) * 600.0,
                        top: 716.0,
                    },
                });
            }
            PageTextData {
                page,
                text,
                chars,
                words: Vec::new(),
            }
        }
    }

    impl PdfBackendImpl for CountingBackend {
        fn backend_kind(&self) -> BackendKind {
            BackendKind::Pdfium
        }

        fn page_count(&self) -> u32 {
            self.pages.len() as u32
        }

        fn page_size_pt(&self, _page: u32) -> Result<PageSizePt> {
            Ok(PageSizePt {
                width: 600.0,
                height: 800.0,
            })
        }

        fn metadata(&self) -> Result<PdfMetadata> {
            Ok(PdfMetadata::default())
        }

        fn outline(&self) -> Result<Vec<OutlineNode>> {
            Ok(Vec::new())
        }

        fn page_links(&self, _page: u32) -> Result<Vec<PageLink>> {
            Ok(Vec::new())
        }

        fn extract_page_text(&self, page: u32) -> Result<PageTextData> {
            self.page_text_calls.fetch_add(1, Ordering::SeqCst);
            self.page_text_pages.lock().unwrap().push(page);
            Ok(self.make_page_text_data(page))
        }

        fn extract_plain_text(&self, page: u32) -> Result<String> {
            self.plain_text_calls.fetch_add(1, Ordering::SeqCst);
            Ok(self.pages[(page - 1) as usize].clone())
        }

        fn image_object_boxes(
            &self,
            _page: u32,
            _rendered_w: u32,
            _rendered_h: u32,
            _rotation: PageRotation,
        ) -> Result<Vec<PixelRect>> {
            Ok(Vec::new())
        }

        fn render_page(&self, _req: &RenderPageRequest) -> Result<RenderedBitmap> {
            Err(YejianError::Backend("unused in test".to_string()))
        }

        fn render_tile(&self, _req: &RenderTileRequest) -> Result<RenderedBitmap> {
            Err(YejianError::Backend("unused in test".to_string()))
        }
    }

    #[test]
    fn two_phase_search_skips_extract_page_text_on_non_matching_pages() {
        let backend = CountingBackend::new(vec![
            "alpha beta gamma",
            "page two has needle once",
            "nothing to see here",
            "needle appears twice: needle",
            "trailing unmatched page",
        ]);
        let doc = YejianDocument::from_backend_for_test("mock.pdf", 1234, backend.clone());

        let opts = SearchOptions::literal("needle");
        let res = search_document(&doc, &opts).unwrap();

        assert_eq!(res.total_matches, 3);
        assert_eq!(res.matches.len(), 2);
        assert_eq!(res.matches[0].page, 2);
        assert_eq!(res.matches[1].page, 4);
        assert!(!res.matches[0].highlights.is_empty());
        assert!(!res.matches[1].highlights.is_empty());

        // Phase 1 scanned all 5 pages via extract_plain_text
        assert_eq!(backend.plain_text_calls.load(Ordering::SeqCst), 5);
        // Phase 2 only called extract_page_text on the 2 matching pages
        assert_eq!(backend.page_text_calls.load(Ordering::SeqCst), 2);
        assert_eq!(*backend.page_text_pages.lock().unwrap(), vec![2, 4]);

        // Verify exact parity with search_page_text
        let expected_p2 = search_page_text(&backend.make_page_text_data(2), &opts)
            .unwrap()
            .unwrap();
        let expected_p4 = search_page_text(&backend.make_page_text_data(4), &opts)
            .unwrap()
            .unwrap();
        assert_eq!(res.matches[0], expected_p2);
        assert_eq!(res.matches[1], expected_p4);
    }

    #[test]
    fn search_with_include_rects_false_never_calls_extract_page_text() {
        let backend = CountingBackend::new(vec![
            "first needle",
            "unmatched",
            "second needle and third needle",
        ]);
        let doc = YejianDocument::from_backend_for_test("mock.pdf", 999, backend.clone());

        let mut opts = SearchOptions::literal("needle");
        opts.include_rects = false;
        let res = search_document(&doc, &opts).unwrap();

        assert_eq!(res.total_matches, 3);
        assert_eq!(res.matches.len(), 2);
        assert!(res.matches.iter().all(|m| m.highlights.is_empty()));
        assert_eq!(backend.plain_text_calls.load(Ordering::SeqCst), 3);
        assert_eq!(backend.page_text_calls.load(Ordering::SeqCst), 0);

        let expected_p1 = search_page_text(&backend.make_page_text_data(1), &opts)
            .unwrap()
            .unwrap();
        let expected_p3 = search_page_text(&backend.make_page_text_data(3), &opts)
            .unwrap()
            .unwrap();
        assert_eq!(res.matches[0], expected_p1);
        assert_eq!(res.matches[1], expected_p3);
    }

    #[test]
    fn zero_length_regex_does_not_invoke_extract_page_text() {
        let backend = CountingBackend::new(vec!["hello world", "second page"]);
        let doc = YejianDocument::from_backend_for_test("mock.pdf", 100, backend.clone());

        let opts = SearchOptions::regex_query("^");
        let res = search_document(&doc, &opts).unwrap();

        assert_eq!(res.total_matches, 0);
        assert!(res.matches.is_empty());
        assert_eq!(backend.plain_text_calls.load(Ordering::SeqCst), 2);
        assert_eq!(backend.page_text_calls.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn max_matches_stops_scanning_remaining_pages() {
        let backend =
            CountingBackend::new(vec!["hit one hit two", "hit three hit four", "hit five"]);
        let doc = YejianDocument::from_backend_for_test("mock.pdf", 200, backend.clone());

        let mut opts = SearchOptions::literal("hit");
        opts.max_matches = 2;
        let res = search_document(&doc, &opts).unwrap();

        assert_eq!(res.total_matches, 2);
        assert_eq!(res.matches.len(), 1);
        assert_eq!(res.matches[0].page, 1);
        assert_eq!(backend.plain_text_calls.load(Ordering::SeqCst), 1);
        assert_eq!(backend.page_text_calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn reader_hits_preserve_all_occurrences_and_their_exact_ranges() {
        let backend = CountingBackend::new(vec!["前言", "一Å 二å 三Å 四å 五Å", "后记"]);
        let doc = YejianDocument::from_backend_for_test("mock.pdf", 1, backend.clone());
        let mut opts = SearchOptions::literal("å");
        opts.include_rects = false;
        let mut search = ReaderSearch::new(&doc, &opts).unwrap();
        let mut hits = Vec::new();
        assert_eq!(search.advance(&mut hits).unwrap(), Some(1));
        assert!(hits.is_empty());
        assert_eq!(search.advance(&mut hits).unwrap(), Some(2));
        assert_eq!(hits.len(), 5);
        for (i, hit) in hits.iter().enumerate() {
            assert_eq!(hit.page, 2);
            assert_eq!(
                &hit.snippet[hit.span.clone()],
                if i % 2 == 0 { "Å" } else { "å" }
            );
            assert_eq!(hit.span.start, 3 + 6 * i);
            assert!(hit.highlights.is_empty());
        }
        drop(search);
        assert_eq!(backend.plain_text_calls.load(Ordering::SeqCst), 2);
        assert_eq!(backend.page_text_calls.load(Ordering::SeqCst), 0);
        assert_eq!(
            search_document(&doc, &opts).unwrap().matches[0]
                .snippets
                .len(),
            3
        );
    }

    #[test]
    fn reader_regex_groups_wrapped_lines_and_stops_at_the_limit() {
        let backend = CountingBackend::new(vec!["none", "β  \n光 β 光", "β 光"]);
        let doc = YejianDocument::from_backend_for_test("mock.pdf", 1, backend.clone());
        let mut opts = SearchOptions::regex_query(r"β\s+光");
        opts.max_matches = 1;
        let mut search = ReaderSearch::new(&doc, &opts).unwrap();
        let mut hits = Vec::new();
        while search.advance(&mut hits).unwrap().is_some() {}
        assert_eq!(hits.len(), 1);
        assert_eq!(&hits[0].snippet[hits[0].span.clone()], "β 光");
        assert_eq!(backend.plain_text_calls.load(Ordering::SeqCst), 2);
        assert_eq!(*backend.page_text_pages.lock().unwrap(), vec![2]);
        let mut data = backend.make_page_text_data(2);
        data.chars[4].rect_norm.y += 0.2;
        assert_eq!(
            super::highlight_rects_for_span(&data, 0, "β  \n光".len()).len(),
            2
        );
    }

    #[test]
    fn snippet_boundaries_and_whitespace_match_the_original_format() {
        for n in [0, 1, 44, 45, 46, 54, 55, 56, 5000] {
            let prefix = "字".repeat(n);
            let suffix = "α".repeat(n);
            let text = format!("{prefix}a  \nb{suffix}");
            let (snippet, span) = snippet_with_span(&text, prefix.len(), prefix.len() + 5, false);
            let expected = format!(
                "{}{}a b{}{}",
                if n > 45 { "…" } else { "" },
                "字".repeat(n.min(45)),
                "α".repeat(n.min(55)),
                if n > 55 { "…" } else { "" }
            );
            assert_eq!(snippet, expected);
            assert_eq!(&snippet[span], "a b");
        }
        let text = "   \n   ";
        let (snippet, span) = snippet_with_span(text, 0, text.len(), true);
        assert!(snippet.is_empty() && span.is_empty());
        let text = "集".repeat(10000);
        let (snippet, span) = snippet_with_span(&text, 0, text.len(), true);
        assert_eq!(snippet.chars().count(), 161);
        assert_eq!(&snippet[span], snippet);
    }
}
