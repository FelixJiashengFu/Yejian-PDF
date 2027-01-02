//! `yejian-core` — Shared PDF rendering, perceptual theme processing, search,
//! PDF toolkit, local storage, offline HTML export, and security library for
//! **Yejian PDF (页间 PDF) v2.0 Rust Edition**.

pub mod backend;
pub mod error;
pub mod focus_flight;
pub mod html_export;
pub mod import;
pub mod ink_history;
pub mod pet;
pub mod presets;
pub mod print;
pub mod product;
pub mod search;
pub mod security;
pub mod storage;
pub mod theme;
pub mod toolkit;

// Convenient top-level re-exports for downstream crates (`yejian-desktop` & `yejian-mcp`).
pub use backend::{
    BackendKind, CharBox, DEFAULT_MAX_RENDER_DIMENSION, FlatOutlineItem, LinkTarget, NormRect,
    OutlineNode, PageLink, PageRotation, PageSizePt, PageTextData, PdfEngine, PdfMetadata, PdfRect,
    RenderPageRequest, RenderTileRequest, RenderedBitmap, TextRect, YejianDocument,
    flatten_outline,
};
pub use error::{ImportErrorKind, Result, YejianError};
pub use focus_flight::{
    AIRPORTS, Airport, CABIN_SEATS, CabinClass, CabinSeat, FlightLogState, FlightLogStore,
    FlightLogSummary, FlightRecord, FlightStage, FlightTelemetry, FlyerTier, FocusTag,
    NewFlightRecord, PassportStamp, cabin_for_seat, compute_flight_telemetry,
    current_flight_timestamp, current_unix_secs_f64, default_arrival_airport,
    default_departure_airport, derive_gate_code, export_flight_log_markdown, find_airport,
    find_seat, generate_flight_number, great_circle_distance_km, interpolate_great_circle,
    recommended_focus_minutes, sample_great_circle_segments, suggest_destination_for_duration,
};
pub use html_export::{HtmlExportOptions, HtmlExportResult, export_interactive_reader_html};
pub use import::{OPEN_GROUPS, SourceFormat, is_supported_path};
pub use ink_history::{
    DEFAULT_MAX_INK_HISTORY, InkBackupBundle, InkCommand, InkHistory, InkHistoryDelta,
    clear_strokes_on_page, deserialize_ink_strokes, remove_strokes_by_ids, serialize_ink_strokes,
};
pub use presets::{
    AtmosphereKind, BACKGROUNDS, BackgroundGroup, BackgroundPreset, CustomBackgroundConfig,
    PAPER_INKS, PRESET_COMBINATIONS_COUNT, PaperInkMode, PaperInkPreset, Polarity,
    ResolvedPaperInk, TextureKind, ThemeRecommendation, UiTone, filter_backgrounds,
    filter_paper_inks, recommend_themes, resolve_background, resolve_paper_ink,
};
pub use print::{
    DESKTOP_MAX_PRINT_DIM, PREVIEW_MAX_PRINT_DIM, PRINT_CANCELLED_MARKER, PrintColorMode,
    PrintDestRect, PrintOptions, PrintPageRange, PrintScaleMode, RenderedPrintPage,
    WEB_MAX_PRINT_DIM, apply_grayscale_inplace, build_print_pdf, build_print_pdf_from_pages,
    can_use_vector_passthrough, composite_annotations, compute_print_dest_rect,
    is_print_cancelled, pages_have_annotations, render_print_page, resolve_print_pages,
};
pub use product::{
    DocKey, KEYBOARD_SHORTCUTS, KeyboardShortcutInfo, LoadedProductDoc, PRODUCT_SCOPE,
    PlatformInfo, ProductScopeInfo, RELEASE_ASSETS, ReleaseAssetInfo, ReleaseAssetMatch,
    ReleaseVerificationResult, YEJIAN_LEGACY_RELEASE_VERSION, YEJIAN_RELEASE_TAG_URL,
    YEJIAN_REPO_URL, YEJIAN_RUST_VERSION, read_product_doc, verify_release_asset,
};
pub use search::{
    PageSearchMatch, SearchHitRect, SearchOptions, SearchPdfResult, search_document,
    search_page_text,
};
pub use security::{
    DEFAULT_MAX_PDF_BYTES, MAX_REMOTE_REDIRECTS, NormalizedColor, RgbColor, ValidatedRemoteUrl,
    atomic_write_file, constant_time_eq, is_private_or_reserved_ip, is_private_or_reserved_ip_str,
    normalize_hex_color, parse_allowed_dirs, resolve_safe_local_path, sanitize_pdf_link_uri,
    timing_safe_equal_strings, validate_pdf_magic_header, validate_redirect_hop,
    validate_remote_pdf_url,
};
pub use storage::{
    AnnotationMutation, AnnotationStore, BookReadingStats, BookmarkEntry, DocumentAnnotations, DocumentMemory, DocumentMemoryPatch, DocumentNavState, GlobalPreferences, GlobalPreferencesPatch, HighlightColor, HighlightEntry, InkStroke, InkTool, MAX_TRACKED_VISITED_PAGES, NewReadingSession, PageNoteEntry, ReadingMemoryState, ReadingMemoryStore, ReadingSession, ReadingStatsStore, ReadingStatsSummary, default_data_dir, deserialize_doc_nav, export_annotations_to_markdown, make_doc_key, new_annotation_id, now_iso8601, serialize_doc_nav,
};
pub use theme::{
    EncodedImage, FROST_BACKDROP_WIDTH, ImageOutputFormat, PixelRect, ThemeRenderOptions,
    apply_dim_overlay, apply_gaussian_blur, apply_theme_to_image, apply_unsharp_mask,
    compose_page_on_scene, compose_thumbnail_grid, encode_image, make_frost_backdrop,
    render_background, render_custom_background,
    suggest_ui_polarity_for_image,
};
pub use toolkit::{
    DetailedPdfInfo, EmbeddedFontInfo, FileChecksumInfo, MAX_EXPANDED_PAGES,
    MAX_PAGE_RANGE_SEGMENTS, MAX_SPLIT_RANGES, SplitMode, ToolkitOutputSummary,
    compute_file_sha256, extract_pages, extract_pages_with_progress, inspect_pdf_details,
    merge_pdfs, merge_pdfs_with_progress, parse_page_ranges, parse_page_ranges_with_limit,
    rotate_pages_and_save, rotate_pages_and_save_with_progress, split_pdf, split_pdf_with_progress,
    verify_file_sha256,
};
