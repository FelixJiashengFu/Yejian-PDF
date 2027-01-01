<div align="center">

<img src="crates/yejian-desktop/assets/icon.png" width="80" alt="Yejian PDF icon">

# Yejian PDF

[简体中文](README.md) · **English**

<p align="center"><a href="https://github.com/FelixJiashengFu/Yejian-PDF#start-of-content" title="Open the repository and select Star at the top right"><img src=".github/star.svg" width="192" height="36" alt="Star on GitHub · Yejian-PDF"></a></p>

**Time for the written word.**

Read books, search papers and mark up pages on a computer or iPad. Open PDFs, EPUBs, Word documents and Markdown locally.

[**Windows x64**](https://github.com/FelixJiashengFu/Yejian-PDF/releases/download/v2.9.0/Yejian-PDF-2.9.0-win-x64.zip) &nbsp; · &nbsp; [**macOS Apple Silicon**](https://github.com/FelixJiashengFu/Yejian-PDF/releases/download/v2.9.0/Yejian-PDF-2.9.0-mac-arm64.zip) &nbsp; · &nbsp; [**Open in the browser**](https://felixjiashengfu.github.io/Yejian-PDF/)

[Install & build](docs/INSTALL.zh-CN.md) · [Reading features & shortcuts](docs/FEATURES.zh-CN.md) · [MCP setup](mcp/README.md) · [Release notes & checksums](https://github.com/FelixJiashengFu/Yejian-PDF/releases/tag/v2.9.0)

</div>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="media/v2.8/night.webp">
  <img src="media/v2.8/search.webp" width="100%" alt="Yejian PDF finding a passage in Call to Arms, with each occurrence highlighted separately">
</picture>

## 2.9.0 · Cross-platform document printing

Print directly from desktop (native Windows print dialog, macOS `PDFKit` print panel, Linux CUPS), the browser / iPad reader (AirPrint), and the MCP reader UI. Press `Ctrl+P` / `⌘P` or click the toolbar print icon for a live preview with page ranges, Original / Grayscale / Current theme modes, fit-to-page with auto-rotate or actual size, optional highlight & ink compositing, and Save as Print PDF (preserving unmodified vector PDF pages losslessly).

### Find a passage in a long book

| Task | How it works |
| --- | --- |
| Return to a passage | Press `⌘F` or `Ctrl+F`, type a phrase and press Enter. Each occurrence gets its own excerpt. A match spanning several lines is one stop. The desktop reader pans to the matching line. |
| Read small type or inspect a chart | Adjust interface size, contrast, gamma and sharpness independently. Choose Original and reset clarity to check the original colors. |
| Read a long document | Desktop caches now account for image sizes. The browser indexes page geometry once and keeps the text under your fingers during pinch zoom. |
| Dress up a companion | Preview an outfit or decoration in 3D before spending dew. Scroll to read, or hold `⌘` or `Ctrl` while scrolling over your buddy to resize it. |

<p>
  <img src="media/v2.8/appearance.webp" width="49%" alt="Reading interface scale and appearance controls">
  <img src="media/v2.8/preview.webp" width="49%" alt="Try on a scarf and check the remaining dew before confirming">
</p>

<details>
<summary>Earlier releases and Finder integration</summary>

**[2.8.1](https://github.com/FelixJiashengFu/Yejian-PDF/releases/tag/v2.8.1)** · Desktop Smart Image Preservation respects image clipping paths and transparency so text next to photos keeps normal contrast in dark themes, and filled PDF form text stays visible during tiled zoom.

**[2.7.1](https://github.com/FelixJiashengFu/Yejian-PDF/releases/tag/v2.7.1)** · Fixes flickering books and jittery leaves in the adoption preview. Your pet now holds still while you drag to turn it, and the leaf catches dew correctly at both edges of the garden.

**[2.7.0](https://github.com/FelixJiashengFu/Yejian-PDF/releases/tag/v2.7.0)** · Open EPUB, Word, Markdown, pictures, comics and source code as well as PDF, with text set as vectors. A redrawn seal and brand capsule. The pet garden gains seasons, day and night, decorations, two games, daily wishes and 16 badges. The web reader gains a table of contents, full-text search, bookmarks and rotation.

**2.6.0** · Adopt one of five offline 3D companions. Drag your buddy anywhere in the reading area, use Ctrl/⌘ + wheel or pinch to resize it, and pick up where you left off when you reopen the reader.

**2.5.0** · Three-capsule Liquid Glass top bar with an Interface tab, per-tab appearance isolation and debounced persistence; page-scoped ink undo/redo, clear confirmation guards, render retry cards, Web password modal, and IndexedDB handwriting storage with JSON backup; HTTP `/reader` route, instant CSS preview, bilingual zh-CN/en UI, structured MCP error codes, and stronger security/accessibility/performance across the stack.

**macOS 2.4.1+** · In Finder, select one or more PDFs and choose **Open With → 页间 PDF**. Reopening a document selects its existing tab. To make it the default, select a PDF and choose **Get Info → Open with → 页间 PDF → Change All**.

</details>

## Supported formats

Drop a file on the window or press `⌘O` / `Ctrl+O`. Yejian sets it as pages on your device and shows them with the same engine, so contents, search, two-page view, inks, handwriting and bookmarks all work. The original file is never changed.

| Kind | Formats |
| --- | --- |
| Books | EPUB, FB2, TXT |
| Documents | Word (`.docx`), Markdown, HTML, CSV, TSV |
| Pictures and comics | PNG, JPEG, WebP, GIF, BMP, TIFF, SVG, CBZ |
| Source code | Rust, Python, JavaScript, C/C++, Java, Go, JSON, YAML and more, set in a monospaced font |

Text, formulas, tables and SVG are vectors and stay sharp at 500%. JPEG files are embedded unchanged; other pictures are stored losslessly.

![An EPUB edition of Call to Arms as a two-page spread, with the new seal and brand capsule at the top left](media/v2.7/epub.webp)

![Markdown notes at 230% with crisp text and formulas](media/v2.7/sharp.webp)

Not supported: PowerPoint, Excel, old `.doc`, CBR, HEIC, right-to-left text and books with DRM. In the browser, Markdown and HTML files can't load pictures that sit beside them.

## Pet garden

Open **Pet garden** from the bookshelf or the desktop **…** menu. While reading on the web, use **Look → Interface**. Choose one of four Budi designs or Astra.

- **A lively buddy.** It breathes, looks around, naps, reads its own book and turns towards your pointer. Drag it anywhere in the reading area. Pinch or use Ctrl/⌘ + wheel to resize it.
- **Dew for reading.** Pages, finished documents, Pomodoros and Focus Flights bring dew. Spend it on a scarf, headphones and other outfits, or on a stone lantern, a pond, a windmill or a rainbow for the garden.
- **Seasons, day and night.** The garden follows the date and time. In winter it snows and the pond freezes. After dark the lantern and campfire glow.
- **Two games.** *Dew catch* lasts thirty seconds. *Element pairs* asks you to match eight element symbols with their names.
- **Wishes and badges.** Three small wishes a day, and 16 badges for reading, focus and company.

The desktop app and browser keep separate local saves. The garden runs offline. [Original MolAstria project](https://github.com/FelixJiashengFu/chem-research-molastria/tree/48ffd60fc936205a5b9149eb16a9a0036085fb49/public/pet) · [Asset terms](crates/yejian-desktop/assets/pet/TRADEMARKS.md)

<p>
  <img src="media/v2.7/garden.webp" width="49%" alt="Budi in a scarf in the winter garden, beside the care page and today's wishes">
  <img src="media/v2.7/night.webp" width="49%" alt="The garden at night with Astra wearing headphones, beside the decoration shop">
</p>
<p>
  <img src="media/v2.7/catch.webp" width="49%" alt="The Dew catch game">
  <img src="media/v2.7/memory.webp" width="49%" alt="The Element pairs game">
</p>

## Focus Flight

Open a book and press **G**. Choose a route and a reading time, then tap the boarding pass to pick a seat. Choose **Mystery** to reveal your destination on arrival.

![A 25-minute reading session from Shanghai to Tokyo, seat 3A](media/v2.4/boarding.webp)

Once airborne, tap **Map** on the countdown card to follow your flight on the offline chart. Switch to **Window view** for sunrise over the clouds or northern lights in dark mode. Drag the card away from the text or press the minus sign to keep just the countdown. Each completed flight earns a passport stamp.

![A night flight over the East China Sea with live reading progress](media/v2.4/flight.webp)

Sound is off by default. In **Focus Flight → Sound**, preview the chimes, adjust the volume and choose whether to hear cabin ambience or page turns. The desktop reader also plays bookmark and timer cues. All audio is synthesized locally. [Listen to the 17-second mix](https://raw.githubusercontent.com/FelixJiashengFu/Yejian-PDF/main/media/v2.4/sounds.m4a)

<img src="media/novel/daynight.png" width="100%" alt="The same spread read at night and by day: left half uses the Night Voyage background with Black Gold ink, right half uses Sea Salt with Original ink">

<p align="center"><sub>Lu Xun's <i>My Old Home</i>, real screenshots from Yejian PDF. Left half is night reading, right half is day reading — two captures of the same spread.</sub></p>

## Night reading · Deep

Once the lights are off, the screen shouldn't be a glowing whiteboard. The Night Voyage background darkens everything around the page, and Black Gold ink sinks the page into the dark so only the text glows warmly. Starry Sky, Ink Night, Pine Soot and Night Violet are dark pairings made for long reads after dark.

![Night Voyage background with Black Gold ink, two-page spread at the opening of My Old Home](media/novel/dark.png)

## Day reading · Bright

Daytime reading should feel clear and open. Sea Salt is a faint sky-blue background, and Original ink keeps a pure white page with ink-black text, like a freshly printed book opened by a window. Rice Paper, Snow White, Dawn and Celadon suit different kinds of light.

![Sea Salt background with Original ink, two-page spread at the end of Village Opera](media/novel/light.png)

## 360 combinations

The background controls everything around the page; the ink controls the page itself. You pick them independently: 24 backgrounds × 15 inks gives 360 combinations to tune for your screen, your lighting and your mood.

<table>
<tr>
<td width="50%"><img src="media/novel/appearance.png" alt="Appearance panel: 15 inks plus custom ink"></td>
<td width="50%"><img src="media/novel/toc.png" alt="Real PDF table of contents with Parchment ink"></td>
</tr>
<tr>
<td><sub><b>Appearance panel</b>: background, ink and sharpness are adjusted separately. Shown: Starry Sky background with Night ink.</sub></td>
<td><sub><b>Table of contents</b>: reads the PDF's own bookmarks so long books jump by chapter. Shown: Rice Paper background with Parchment ink.</sub></td>
</tr>
</table>

## Liquid glass

The toolbar, sidebar, appearance panel and page-number pill are all glass floating over the background. At night it is dark glass that lets only the background's cool blue through; by day it turns into white glass that brightens along with the page. The interface follows whether the background is dark or light, or you can set it by hand in the appearance panel.

![Close-up of the toolbar and page pill in dark and light glass](media/glass/detail.png)

The optics follow [Liquid Glass UI](https://github.com/bilalgursen/liquid-glass) (MIT), re-implemented with meshes in egui:

- **Frost and refraction**: beneath the glass is a blurred, saturated copy of the background; near the edges, sampling is pulled toward the centre, giving a slight ring of refraction.
- **Light**: a Fresnel highlight band around the edge and a top reflection; the outline is lit from the upper left, and the shaded side keeps 0.6 of its brightness.
- **Feel**: buttons wobble gently like a water droplet on hover, shrink when pressed and light up from the point of the press; the selected lens in segmented controls springs over to the new option. Spring parameters are taken from the original library.
- **No hard edges**: pages scrolling beneath the toolbar melt into the background, and the glass can cast its shadow onto the page.

The MCP interactive reader, `mcp/ui/reader.html`, draws the same glass with CSS `backdrop-filter`. In Chromium-based hosts each pane also generates a displacement map at its own size to bend what's behind it; other browsers fall back to plain frosted glass.

![Liquid-glass interface of the MCP interactive reader](media/glass/mcp-reader.jpg)

## Reading and organizing

- **High-DPI rendering.** The desktop app renders PDFs for the viewport and the screen's pixel density; a single page larger than 3,072 physical pixels switches to 1,024-pixel tiles. Zoom from 25% to 500%, fit width and fit page.
- **24 backgrounds and 15 inks.** Use a local image as the background and adjust its dimming and blur. Smart image preservation keeps the tonal range of images when the ink changes colour; switch back to "Original" for charts that need accurate colour.
- **Find and organize.** Document tabs, real PDF tables of contents, thumbnails, full-text and regex search, box text selection, bookmarks, highlights, in-page notes and Markdown export.
- **Handwriting.** Press `P` or the pen button to write with a mouse, pen tablet or touchscreen: pen and marker brushes, three sizes, an eraser and undo. Strokes are saved per page and stay on the words at any zoom or rotation. On iPad, the Apple Pencil writes as soon as it touches the page while fingers keep scrolling.
- **Reading and PDF tools.** A reading ruler, a draggable/resizable Pomodoro timer, Focus Flight (boarding pass, offline great-circle route map, cabin seat picker, mystery destinations, passport stamps and flight log — press `G`) and local reading statistics; the toolbox can extract, split, merge, rotate and export pages as high-resolution images.

![Full-text search for “希望” (hope), with hits highlighted in the preface to Call to Arms](media/novel/search.png)

<details>
<summary>About these screenshots</summary>

The book in the screenshots is Lu Xun's short-story collection <i>Call to Arms</i> (《呐喊》), all 15 stories plus the preface. Lu Xun died in 1936 and his works are in the public domain. The text comes from the edition compiled at [Ac-heron/luxun](https://github.com/Ac-heron/luxun) with editorial notes removed, typeset in Source Han Serif (Noto Serif CJK SC, SIL OFL) as a 148 × 210 mm, 153-page PDF with chapter bookmarks: [`media/demo/nahan-luxun.pdf`](media/demo/nahan-luxun.pdf).

Every image was produced by the desktop app's built-in screenshot mode at 2× pixel density, with no retouching. The day/night comparison at the top joins one half each of two screenshots of the same spread. You can reproduce them yourself:

```bash
./target/release/yejian-pdf media/demo/nahan-luxun.pdf --page 64 --dual --zoom 118 \
  --bg night_voyage --ink black_gold --window 1600x1000 --qa-screenshot dark.png
./target/release/yejian-pdf media/demo/nahan-luxun.pdf --page 150 --dual --zoom 118 \
  --bg sea_salt --ink original --window 1600x1000 --qa-screenshot light.png
./target/release/yejian-pdf media/demo/nahan-luxun.pdf --page 74 --zoom 118 \
  --bg starry_sky --ink night --panel appearance --window 1600x1000 --qa-screenshot appearance.png
./target/release/yejian-pdf media/demo/nahan-luxun.pdf --page 79 --dual --zoom 105 \
  --bg rice_paper --ink parchment --panel toc --window 1600x1000 --qa-screenshot toc.png
./target/release/yejian-pdf media/demo/nahan-luxun.pdf --page 8 --zoom 130 \
  --bg none --ink ink_gray --search 希望 --window 1600x1000 --qa-screenshot search.png
```

</details>

## iPad and the web

Allow the browser to cache the app before going offline. The sample book and downloadable 3D models are fetched on first use. If your browser clears its cache, reconnect to download them again. Your own books stay out of the offline asset cache.

Open [https://felixjiashengfu.github.io/Yejian-PDF/](https://felixjiashengfu.github.io/Yejian-PDF/) in Safari on iPad and choose Share → Add to Home Screen: Yejian then starts from the Home Screen like an app and works offline. The web reader is the same Rust code as the desktop app — the same liquid-glass interface, Kaishu brand capsule, 24 backdrops and 15 inks — compiled to WebAssembly and running on your device.

- **Opening files**: pick a PDF, EPUB, Word document, Markdown file or picture from the Files app, iCloud Drive or another app's storage, or drag one in from Split View. Files open on the device and are never uploaded.
- **Contents, search and bookmarks**: new in 2.7. Open contents and bookmarks from the top bar, search with `Ctrl` / `⌘` + `F`, bookmark a page with `Ctrl` / `⌘` + `D` and rotate with `Shift` + `R`.
- **Zoom**: pinch with two fingers; the page stays anchored under your fingers. With a keyboard or trackpad, ⌘ + wheel and trackpad pinch work too.
- **Apple Pencil**: the pencil writes as soon as it touches the page while fingers keep scrolling; handwriting is kept in the browser.
- **Reading position**: the last page of each book, bookmarks, rotation and your Focus Flight passport log are kept in the browser and restored next time.
- **Engine**: browsers have no PDFium, so the web reader renders with the pure-Rust Hayro engine.

The source lives in [`crates/yejian-web`](crates/yejian-web); build it locally with `scripts/build_web.sh`. GitHub Actions publishes it whenever main changes.

## Run from source

Run these from the repository root. The PDFium fetch script for Windows and platform notes are in [Install & build](docs/INSTALL.zh-CN.md) (Chinese).

```bash
./scripts/fetch-pdfium.sh
cargo build --workspace --release --locked
./target/release/yejian-pdf --sample
./target/release/yejian-pdf-mcp doctor
```

Desktop reading and local MCP calls process files on your device. PDFium provides full support for text, tables of contents and encrypted documents; the pure-Rust Hayro engine can draw compatible documents when PDFium is missing. [Engines & features](docs/FEATURES.zh-CN.md) (Chinese)

## Read PDFs over MCP

`yejian-pdf-mcp` supports local stdio, Streamable HTTP and legacy SSE. The server offers 23 tools, 9 resources and 3 prompts, including an embedded HiDPI interactive reader. `print-config` provides 17 configuration templates, including Antigravity, Codex, Claude Code, Cursor, VS Code, Gemini CLI and Cherry Studio. See the client configuration notes for which interface and connection method each host supports. [MCP guide](mcp/README.md) (Chinese) · [Platform setup guide](mcp/configs/PLATFORMS.en.md)

## Source and earlier releases

| Path | Contents |
| --- | --- |
| [`crates/yejian-core`](crates/yejian-core) | PDF engines, inks and rendering, search, toolbox, storage |
| [`crates/yejian-desktop`](crates/yejian-desktop) | Native desktop app `yejian-pdf`; liquid glass lives in `glass.rs` (optics and springs) and `glass_ui.rs` (controls) |
| [`crates/yejian-web`](crates/yejian-web) | iPad / browser reader (WebAssembly), sharing the desktop interface code |
| [`crates/yejian-mcp`](crates/yejian-mcp) | MCP server and the `yejian-pdf-mcp` command line |
| [`mcp`](mcp) | Interactive reader, client templates, Docker setup and bundled samples |

The Rust workspace source is MIT-licensed. The earlier v1.1.0 desktop installers and promotional materials keep their original release and rights notices. [Source licence](LICENSE)

The v1.1.0 Windows x64 and macOS Universal installers, the intro video and the original screenshots are still on the old release page. [Earlier release](https://github.com/FelixJiashengFu/Yejian-PDF/releases/tag/v1.1.0) · [Old checksums](SHA256SUMS.txt) · [Old video script](docs/VIDEO-SCRIPT.zh-CN.md) (Chinese)
