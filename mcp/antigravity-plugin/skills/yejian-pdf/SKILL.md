---
name: yejian-pdf
description: Open and read local PDFs inside Antigravity's interactive HiDPI Yejian PDF (页间 PDF) sidebar and side-pane reader powered by the native Rust `yejian-pdf-mcp` binary, with 24 backgrounds, 15 paper-ink themes, Smart Image Preservation, TOC outline, regex search, bookmarks/highlights/notes, PDF split/merge/extract/rotate toolkit, and reading stats.
---

# Yejian PDF · 页间 PDF (v2.0 Rust Edition)

Use the `yejian-pdf` MCP tools (served by the single-binary native Rust `yejian-pdf-mcp` server, zero Node.js required) whenever the user wants to read, inspect, search, annotate, style, or manipulate a PDF:

- **Open the interactive HiDPI reader panel** (`yejian_open_reader`): Opens the embedded 1:1 Retina MCP App (`ui://yejian-pdf/reader.html`) inline, in the side pane (`aux_pane`), or from the left sidebar (`页间 PDF`), featuring 24 backgrounds, 15 paper-ink themes, Smart Image Preservation, contrast/sharpen controls, dual-page spread (`D`), focus ruler (`R`), TOC outline, thumbnails (`T`), bookmarks & Markdown notes, regex search (`Ctrl/Cmd+F`), and persistent reading memory.
- **Core PDF reading & HiDPI rendering**: `yejian_pdf_info`, `yejian_read_pages`, `yejian_search_pdf` (literal + regex), `yejian_render_page` (lossless 2x HiDPI PNG + Smart Image Preservation + contrast/gamma/sharpen + rotation), `yejian_render_thumbnails`, `yejian_export_reader_html`, `yejian_reading_memory`, `yejian_list_themes`, `yejian_get_product_info`.
- **Power PDF tools (new in v2.0 Rust)**:
  - `yejian_get_outline` — extract hierarchical TOC bookmark tree with 1-based pages.
  - `yejian_bookmarks_notes` — manage local bookmarks, multi-color highlights, and page notes, and export clean Markdown.
  - `yejian_pdf_toolkit` — native `lopdf` inspect (version/encryption/fonts/SHA-256), extract, split, merge, and rotate.
  - `yejian_reading_stats` — track reading sessions, pace, and recent books.
