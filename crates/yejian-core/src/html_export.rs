//! Zero-external-dependency offline interactive HTML5 reader export.
//!
//! Fixes every clarity weakness from v1.1.0:
//! - Crisp HiDPI 2x Retina lossless PNG pages (zero JPEG-86 ringing artifacts!)
//! - NO `max-width: 100%` CSS zoom clamp — supports smooth 25%–400% zoom & Fit-Width (`0`)
//! - Unified true HSL `night_color` + linear-light duotone + Smart Image-Preserving toggle
//! - All 24 reading backgrounds (real CSS gradients/textures/atmospheres + real `filter: blur()`)
//!   & all 15 paper-ink themes + custom paper/ink pickers
//! - Interactive TOC outline, client-side bookmarks & notes (with Markdown export), and full-text search

use base64::Engine as _;
use serde::Serialize;

use crate::backend::{PageRotation, RenderPageRequest, YejianDocument, flatten_outline};
use crate::error::Result;
use crate::presets::{BACKGROUNDS, PAPER_INKS, resolve_background, resolve_paper_ink};
use crate::theme::{ImageOutputFormat, encode_image};

/// Configuration for [`export_interactive_reader_html`].
#[derive(Debug, Clone)]
pub struct HtmlExportOptions {
    pub start_page: u32,
    pub end_page: Option<u32>,
    /// Maximum pages per export slice (`Some(12)` matches MCP parity; `None` allows full export).
    pub max_pages: Option<u32>,
    pub background: Option<String>,
    pub paper_ink: Option<String>,
    pub custom_paper_color: Option<String>,
    pub custom_ink_color: Option<String>,
    pub zoom: u32,
    /// HiDPI raster scale multiplier (default `2.0` for Retina sharpness).
    pub dpr: f32,
    pub dim_percent: f32,
    pub blur_px: f32,
    pub preserve_images: bool,
    pub rotation: PageRotation,
}

impl Default for HtmlExportOptions {
    fn default() -> Self {
        Self {
            start_page: 1,
            end_page: None,
            max_pages: Some(12),
            background: Some("rice_paper".to_string()),
            paper_ink: Some("original".to_string()),
            custom_paper_color: None,
            custom_ink_color: None,
            zoom: 100,
            dpr: 2.0,
            dim_percent: 0.0,
            blur_px: 0.0,
            preserve_images: true,
            rotation: PageRotation::Deg0,
        }
    }
}

/// Output of [`export_interactive_reader_html`].
#[derive(Debug, Clone)]
pub struct HtmlExportResult {
    pub html: String,
    pub start_page: u32,
    pub end_page: u32,
    pub total_pages: u32,
    pub pages_exported: u32,
    pub byte_len: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ExportedPagePayload {
    page: u32,
    logical_width: f32,
    logical_height: f32,
    pixel_width: u32,
    pixel_height: u32,
    png_data_url: String,
    /// Normalized `[x0, y0, x1, y1]` image-object rectangles for client-side Smart Image Preservation.
    image_boxes: Vec<[f32; 4]>,
    text: String,
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// Escape `</script` and `<!--` inside embedded JSON `<script>` payloads.
fn safe_json_for_script<T: Serialize>(value: &T) -> Result<String> {
    let raw = serde_json::to_string(value)?;
    Ok(raw.replace("</", "<\\/").replace("<!--", "<\\!--"))
}

/// Generate a completely self-contained, zero-external-dependency offline interactive HTML5 reader.
pub fn export_interactive_reader_html(
    doc: &YejianDocument,
    options: &HtmlExportOptions,
) -> Result<HtmlExportResult> {
    let total_pages = doc.page_count().max(1);
    let start_page = options.start_page.clamp(1, total_pages);
    let default_end = (start_page + 4).min(total_pages);
    let mut end_page = options
        .end_page
        .unwrap_or(default_end)
        .clamp(start_page, total_pages);
    if let Some(cap) = options.max_pages {
        end_page = end_page.min(start_page.saturating_add(cap.saturating_sub(1)));
    }

    let bg = resolve_background(options.background.as_deref())?.unwrap_or(&BACKGROUNDS[0]);
    let paper_ink = resolve_paper_ink(
        options.paper_ink.as_deref(),
        options.custom_paper_color.as_deref(),
        options.custom_ink_color.as_deref(),
    )?;

    let zoom = options.zoom.clamp(50, 400);
    let dpr = options.dpr.clamp(1.0, 3.0);
    let render_scale = ((zoom as f32 / 100.0) * 1.25 * dpr).clamp(1.5, 4.0);

    let mut exported_pages = Vec::with_capacity((end_page - start_page + 1) as usize);
    for page_num in start_page..=end_page {
        let req = RenderPageRequest::at_scale(page_num, render_scale)
            .with_rotation(options.rotation)
            .with_max_dimension(4096)
            .with_image_boxes(true);
        let bmp = doc.render_page(&req)?;
        let encoded = encode_image(&bmp.image, ImageOutputFormat::Png)?;
        let b64 = base64::engine::general_purpose::STANDARD.encode(&encoded.bytes);
        let pw = bmp.width.max(1) as f32;
        let ph = bmp.height.max(1) as f32;

        let image_boxes: Vec<[f32; 4]> = bmp
            .image_rects
            .iter()
            .map(|r| {
                [
                    r.x0 as f32 / pw,
                    r.y0 as f32 / ph,
                    r.x1 as f32 / pw,
                    r.y1 as f32 / ph,
                ]
            })
            .collect();

        let text = doc.extract_plain_text(page_num).unwrap_or_default();
        exported_pages.push(ExportedPagePayload {
            page: page_num,
            logical_width: (pw / dpr).round(),
            logical_height: (ph / dpr).round(),
            pixel_width: bmp.width,
            pixel_height: bmp.height,
            png_data_url: format!("data:image/png;base64,{b64}"),
            image_boxes,
            text,
        });
    }

    let outline_tree = doc.outline().unwrap_or_default();
    let outline_flat = flatten_outline(&outline_tree, 120);

    let pages_json = safe_json_for_script(&exported_pages)?;
    let bgs_json = safe_json_for_script(&BACKGROUNDS)?;
    let inks_json = safe_json_for_script(&PAPER_INKS)?;
    let outline_json = safe_json_for_script(&outline_flat)?;

    let init_state = serde_json::json!({
        "docKey": doc.doc_key(),
        "fileName": doc.file_name(),
        "startPage": start_page,
        "endPage": end_page,
        "totalPages": total_pages,
        "background": bg.id,
        "paperInk": paper_ink.id,
        "customPaperColor": paper_ink.paper.hex,
        "customInkColor": paper_ink.ink.hex,
        "zoom": zoom,
        "dpr": dpr,
        "dimPercent": options.dim_percent.clamp(0.0, 60.0),
        "blurPx": options.blur_px.clamp(0.0, 16.0),
        "preserveImages": options.preserve_images,
    });
    let init_json = safe_json_for_script(&init_state)?;
    let safe_title = escape_html(doc.file_name());

    let html = format!(
        r##"<!DOCTYPE html>
<html lang="zh-CN">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>{safe_title} · 页间 PDF (Yejian Offline HiDPI Reader)</title>
<style>
:root {{
  --ui-bg: rgba(255,255,255,0.88);
  --ui-fg: #1D222B;
  --ui-muted: #5A6270;
  --ui-border: rgba(20,25,35,0.12);
  --accent: #C84B31;
}}
body.dark-ui {{
  --ui-bg: rgba(22,25,33,0.88);
  --ui-fg: #ECEFF5;
  --ui-muted: #9FA8BA;
  --ui-border: rgba(255,255,255,0.14);
}}
* {{ box-sizing: border-box; }}
html, body {{ margin: 0; padding: 0; width: 100%; height: 100%; overflow: hidden;
  font-family: "PingFang SC","Hiragino Sans GB","Microsoft YaHei","Noto Sans SC",system-ui,sans-serif;
  color: var(--ui-fg); }}
#bgLayer {{
  position: fixed; inset: -24px; z-index: 0;
  transition: filter 0.18s ease;
}}
#dimLayer {{
  position: fixed; inset: 0; z-index: 1; pointer-events: none; background: #000; opacity: 0;
}}
.topbar {{
  position: fixed; top: 12px; left: 16px; right: 16px; height: 48px; z-index: 20;
  display: flex; align-items: center; justify-content: space-between; gap: 10px;
  padding: 0 14px; border-radius: 14px; background: var(--ui-bg);
  border: 1px solid var(--ui-border); backdrop-filter: blur(14px);
}}
.brand {{ display: flex; align-items: center; gap: 8px; min-width: 0; }}
.seal {{ width: 24px; height: 24px; border-radius: 6px; background: var(--accent); color: #fff;
  display: grid; place-items: center; font-weight: 700; font-size: 13px; flex-shrink: 0; }}
.doc-title {{ font-size: 13px; font-weight: 600; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; max-width: 34vw; }}
.toolbar {{ display: flex; align-items: center; gap: 6px; }}
button, input, select {{
  font-family: inherit; color: inherit;
}}
.btn {{
  border: 1px solid var(--ui-border); background: transparent; border-radius: 8px;
  padding: 5px 10px; font-size: 12.5px; cursor: pointer; display: inline-flex; align-items: center; gap: 5px;
}}
.btn:hover {{ background: rgba(128,128,128,0.12); }}
.btn.active {{ border-color: var(--accent); color: var(--accent); }}
#stage {{
  position: fixed; inset: 0; z-index: 5; overflow: auto;
  padding: 76px 28px 92px; text-align: center;
}}
.page-wrap {{
  display: block; width: fit-content; margin: 0 auto 24px; position: relative;
  box-shadow: 0 12px 34px rgba(0,0,0,0.28); border-radius: 2px; line-height: 0;
}}
.page-canvas {{
  display: block; /* Unclamped native HiDPI canvas sizing */
}}
.page-badge {{
  position: absolute; right: 10px; bottom: 8px; padding: 2px 7px; border-radius: 99px;
  font-size: 11px; background: rgba(0,0,0,0.52); color: #fff; line-height: 1.4;
}}
.bottom-pill {{
  position: fixed; bottom: 16px; left: 50%; transform: translateX(-50%); z-index: 20;
  display: flex; align-items: center; gap: 8px; padding: 6px 14px; border-radius: 999px;
  background: var(--ui-bg); border: 1px solid var(--ui-border); backdrop-filter: blur(14px);
  font-size: 13px;
}}
.drawer {{
  position: fixed; top: 70px; bottom: 16px; width: 320px; z-index: 25;
  background: var(--ui-bg); border: 1px solid var(--ui-border); border-radius: 14px;
  backdrop-filter: blur(18px); display: none; flex-direction: column; overflow: hidden;
}}
.drawer.open {{ display: flex; }}
#leftDrawer {{ left: 16px; }}
#rightDrawer {{ right: 16px; width: 340px; }}
.drawer-head {{ padding: 12px 14px; border-bottom: 1px solid var(--ui-border);
  display: flex; align-items: center; justify-content: space-between; font-weight: 600; font-size: 13.5px; }}
.drawer-tabs {{ display: flex; border-bottom: 1px solid var(--ui-border); }}
.tab-btn {{ flex: 1; padding: 8px 6px; border: 0; background: transparent; cursor: pointer;
  font-size: 12.5px; color: var(--ui-muted); border-bottom: 2px solid transparent; }}
.tab-btn.active {{ color: var(--accent); border-bottom-color: var(--accent); font-weight: 600; }}
.drawer-body {{ flex: 1; overflow-y: auto; padding: 12px; font-size: 12.5px; }}
.grid-swatches {{ display: grid; grid-template-columns: repeat(3, 1fr); gap: 8px; margin-bottom: 12px; }}
.swatch {{
  border: 1px solid var(--ui-border); border-radius: 9px; padding: 8px 6px; cursor: pointer;
  text-align: center; font-size: 12px; background: transparent;
}}
.swatch.active {{ outline: 2px solid var(--accent); }}
.swatch-preview {{ height: 34px; border-radius: 6px; margin-bottom: 5px; display: grid; place-items: center;
  font-weight: 600; font-size: 14px; border: 1px solid rgba(128,128,128,0.2); }}
.ctrl-row {{ display: flex; align-items: center; justify-content: space-between; gap: 8px; margin: 10px 0; }}
.search-bar {{
  position: fixed; top: 68px; left: 50%; transform: translateX(-50%); z-index: 26;
  background: var(--ui-bg); border: 1px solid var(--ui-border); border-radius: 12px;
  padding: 8px 12px; display: none; align-items: center; gap: 8px; backdrop-filter: blur(16px);
  min-width: 340px; max-width: 90vw;
}}
.search-bar.open {{ display: flex; }}
.search-input {{ flex: 1; padding: 5px 8px; border-radius: 7px; border: 1px solid var(--ui-border);
  background: rgba(128,128,128,0.08); font-size: 13px; }}
.list-item {{ padding: 7px 9px; border-radius: 8px; cursor: pointer; border: 1px solid transparent; margin-bottom: 6px; }}
.list-item:hover {{ background: rgba(128,128,128,0.12); }}
.note-box {{ width: 100%; min-height: 68px; border-radius: 8px; border: 1px solid var(--ui-border);
  background: rgba(128,128,128,0.08); padding: 7px; resize: vertical; font-size: 12.5px; }}
@media print {{
  @page {{ margin: 0; }}
  html, body {{
    width: auto !important; height: auto !important; overflow: visible !important;
    background: #fff !important;
  }}
  #bgLayer, #dimLayer, .topbar, .bottom-pill, .drawer, .search-bar, .page-badge {{
    display: none !important;
  }}
  #stage {{
    position: static !important; inset: auto !important; overflow: visible !important;
    padding: 0 !important; margin: 0 !important; text-align: center !important;
  }}
  .page-wrap {{
    box-shadow: none !important; border-radius: 0 !important; margin: 0 auto !important;
    padding: 0 !important; break-after: page; page-break-after: always;
  }}
  .page-wrap:last-child {{
    break-after: auto; page-break-after: auto;
  }}
  .page-canvas {{
    width: 100% !important; height: auto !important;
  }}
}}
</style>
</head>
<body>
<div id="bgLayer"></div>
<div id="dimLayer"></div>

<header class="topbar">
  <div class="brand">
    <div class="seal">页</div>
    <span class="doc-title" title="{safe_title}">{safe_title}</span>
  </div>
  <div class="toolbar">
    <button class="btn" id="btnSearch" title="搜索 (Ctrl/Cmd+F)">搜索</button>
    <button class="btn" id="btnLeft" title="目录与笔记 (T)">目录</button>
    <button class="btn" id="btnRight" title="外观与保图 (B)">外观</button>
    <button class="btn" id="btnPrint" title="打印 (Ctrl/Cmd+P)">打印</button>
    <button class="btn" id="btnFs" title="全屏 (F)">全屏</button>
  </div>
</header>

<div class="search-bar" id="searchBar">
  <input class="search-input" id="searchInput" placeholder="搜索本导出范围内的文字...">
  <span id="searchCount" style="font-size:12px;color:var(--ui-muted)">0</span>
  <button class="btn" id="searchPrev">↑</button>
  <button class="btn" id="searchNext">↓</button>
  <button class="btn" id="searchClose">✕</button>
</div>

<aside class="drawer" id="leftDrawer">
  <div class="drawer-head"><span>导航与笔记</span><button class="btn" id="closeLeft">✕</button></div>
  <div class="drawer-tabs">
    <button class="tab-btn active" data-ltab="pages">页码</button>
    <button class="tab-btn" data-ltab="toc">目录</button>
    <button class="tab-btn" data-ltab="notes">书签/笔记</button>
  </div>
  <div class="drawer-body" id="leftBody"></div>
</aside>

<aside class="drawer" id="rightDrawer">
  <div class="drawer-head"><span>阅读外观 (24 × 15)</span><button class="btn" id="closeRight">✕</button></div>
  <div class="drawer-tabs">
    <button class="tab-btn active" data-rtab="bg">背景 24</button>
    <button class="tab-btn" data-rtab="ink">纸墨 15</button>
  </div>
  <div class="drawer-body" id="rightBody"></div>
</aside>

<main id="stage"></main>

<footer class="bottom-pill">
  <button class="btn" id="prevPage">←</button>
  <span id="pageIndicator">1 / 1</span>
  <button class="btn" id="nextPage">→</button>
  <span style="opacity:0.35">|</span>
  <button class="btn" id="zoomOut">−</button>
  <span id="zoomLabel">100%</span>
  <button class="btn" id="zoomIn">+</button>
  <button class="btn" id="zoomFit" title="适应宽度 (0)">适宽</button>
</footer>

<script>
const INIT = {init_json};
const PAGES = {pages_json};
const BACKGROUNDS = {bgs_json};
const PAPER_INKS = {inks_json};
const OUTLINE = {outline_json};

const state = {{
  background: INIT.background,
  paperInk: INIT.paperInk,
  customPaperColor: INIT.customPaperColor || '#FAF3E0',
  customInkColor: INIT.customInkColor || '#2B2118',
  zoom: INIT.zoom || 100,
  dimPercent: INIT.dimPercent || 0,
  blurPx: INIT.blurPx || 0,
  preserveImages: INIT.preserveImages !== false,
  currentPageIdx: 0,
  leftTab: 'pages',
  rightTab: 'bg',
  searchHits: [],
  searchPos: 0,
}};

const storeKey = 'yejian_offline_notes_' + INIT.docKey;
function loadNotes() {{
  try {{ return JSON.parse(localStorage.getItem(storeKey) || '{{"bookmarks":[],"notes":[]}}'); }}
  catch {{ return {{ bookmarks: [], notes: [] }}; }}
}}
function saveNotes(data) {{
  try {{ localStorage.setItem(storeKey, JSON.stringify(data)); }} catch {{}}
}}

// Linear-light 4096-entry LUT for razor-sharp stems (exact IEC 61966-2-1 sRGB)
const S2L = new Float32Array(256);
for (let i = 0; i < 256; i++) {{
  const v = i / 255;
  S2L[i] = v <= 0.04045 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4);
}}
const L2S = new Uint8Array(4096);
for (let i = 0; i < 4096; i++) {{
  const v = i / 4095;
  const s = v <= 0.0031308 ? v * 12.92 : 1.055 * Math.pow(v, 1 / 2.4) - 0.055;
  L2S[i] = Math.max(0, Math.min(255, Math.round(s * 255)));
}}

function escHtml(s) {{
  return String(s ?? '')
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;');
}}

function hexToRgb(hex) {{
  const h = hex.replace('#', '');
  return [parseInt(h.slice(0,2),16), parseInt(h.slice(2,4),16), parseInt(h.slice(4,6),16)];
}}
function rgbToHsl(r, g, b) {{
  r /= 255; g /= 255; b /= 255;
  const max = Math.max(r,g,b), min = Math.min(r,g,b), l = (max+min)/2, d = max-min;
  if (d < 1e-6) return [0, 0, l];
  const s = l > 0.5 ? d/(2-max-min) : d/(max+min);
  let h = max === r ? (g-b)/d + (g<b?6:0) : max === g ? (b-r)/d + 2 : (r-g)/d + 4;
  return [h/6, s, l];
}}
function hue2rgb(p, q, t) {{
  if (t < 0) t += 1; if (t > 1) t -= 1;
  if (t < 1/6) return p + (q-p)*6*t;
  if (t < 1/2) return q;
  if (t < 2/3) return p + (q-p)*(2/3-t)*6;
  return p;
}}
function hslToRgb(h, s, l) {{
  if (s < 1e-6) {{ const v = Math.round(l*255); return [v,v,v]; }}
  const q = l < 0.5 ? l*(1+s) : l+s-l*s, p = 2*l - q;
  return [
    Math.round(hue2rgb(p,q,h+1/3)*255),
    Math.round(hue2rgb(p,q,h)*255),
    Math.round(hue2rgb(p,q,h-1/3)*255),
  ];
}}

function activeTheme() {{
  if (state.paperInk === 'custom') {{
    const p = hexToRgb(state.customPaperColor);
    const lum = (0.299*p[0] + 0.587*p[1] + 0.114*p[2]) / 255;
    return {{ id:'custom', mode:'duotone', polarity: lum>=0.5?'light':'dark', paperColor: state.customPaperColor, inkColor: state.customInkColor }};
  }}
  return PAPER_INKS.find(p => p.id === state.paperInk) || PAPER_INKS[0];
}}

const rawImages = [];
const pageCanvases = [];

function recolorCanvas(idx) {{
  const img = rawImages[idx];
  const canvas = pageCanvases[idx];
  const meta = PAGES[idx];
  if (!img || !canvas) return;
  const w = canvas.width, h = canvas.height;
  const ctx = canvas.getContext('2d', {{ willReadFrequently: true }});
  ctx.drawImage(img, 0, 0, w, h);
  const theme = activeTheme();
  if (theme.mode === 'original') return;

  const imgData = ctx.getImageData(0, 0, w, h);
  const d = imgData.data;
  const paper = hexToRgb(theme.paperColor);
  const ink = hexToRgb(theme.inkColor);
  const pLin = [S2L[paper[0]], S2L[paper[1]], S2L[paper[2]]];
  const iLin = [S2L[ink[0]], S2L[ink[1]], S2L[ink[2]]];
  const isDark = theme.polarity === 'dark';

  let mask = null;
  if (state.preserveImages && meta.imageBoxes && meta.imageBoxes.length > 0) {{
    mask = new Uint8Array(w * h);
    for (const [nx0, ny0, nx1, ny1] of meta.imageBoxes) {{
      const x0 = Math.max(0, Math.floor(nx0 * w)), x1 = Math.min(w, Math.ceil(nx1 * w));
      const y0 = Math.max(0, Math.floor(ny0 * h)), y1 = Math.min(h, Math.ceil(ny1 * h));
      for (let y = y0; y < y1; y++) mask.fill(1, y * w + x0, y * w + x1);
    }}
  }}

  for (let p = 0; p < w * h; p++) {{
    const i = p * 4;
    if (d[i+3] === 0) continue;
    const r = d[i], g = d[i+1], b = d[i+2];
    if (mask && mask[p]) {{
      if (isDark) {{
        d[i] = (r * 230) >> 8; d[i+1] = (g * 230) >> 8; d[i+2] = (b * 230) >> 8;
      }} else {{
        d[i] = Math.min(255, (r * (192 + (paper[0] >> 2))) >> 8);
        d[i+1] = Math.min(255, (g * (192 + (paper[1] >> 2))) >> 8);
        d[i+2] = Math.min(255, (b * (192 + (paper[2] >> 2))) >> 8);
      }}
      continue;
    }}
    if (theme.mode === 'night_color') {{
      const [hh, ss, ll] = rgbToHsl(r, g, b);
      const [nr, ng, nb] = hslToRgb(hh, Math.min(1, ss * 0.88), 0.085 + (1 - ll) * 0.82);
      d[i] = nr; d[i+1] = ng; d[i+2] = nb;
    }} else {{
      let t;
      if (isDark) {{
        const lumS = (0.2126 * r + 0.7152 * g + 0.0722 * b) / 255;
        const invIdx = Math.max(0, Math.min(255, Math.round((1 - lumS) * 255)));
        t = S2L[invIdx];
      }} else {{
        const lumLin = 0.2126 * S2L[r] + 0.7152 * S2L[g] + 0.0722 * S2L[b];
        t = Math.max(0, Math.min(1, 1 - lumLin));
      }}
      let br = L2S[Math.min(4095, Math.round((pLin[0] + (iLin[0]-pLin[0])*t) * 4095))];
      let bg = L2S[Math.min(4095, Math.round((pLin[1] + (iLin[1]-pLin[1])*t) * 4095))];
      let bb = L2S[Math.min(4095, Math.round((pLin[2] + (iLin[2]-pLin[2])*t) * 4095))];
      if (state.preserveImages) {{
        const chroma = Math.max(r,g,b) - Math.min(r,g,b);
        if (chroma >= 16) {{
          const sw = Math.min(1, (chroma - 16) / 46);
          const lumS = (0.2126*r + 0.7152*g + 0.0722*b) / 255;
          const tl = isDark ? Math.max(0.22, Math.min(0.92, 0.20 + (1 - lumS)*0.72)) : lumS;
          const dl = (tl - lumS) * 255;
          br = Math.round(br*(1-sw) + Math.max(0,Math.min(255,r+dl))*sw);
          bg = Math.round(bg*(1-sw) + Math.max(0,Math.min(255,g+dl))*sw);
          bb = Math.round(bb*(1-sw) + Math.max(0,Math.min(255,b+dl))*sw);
        }}
      }}
      d[i] = br; d[i+1] = bg; d[i+2] = bb;
    }}
  }}
  ctx.putImageData(imgData, 0, 0);
}}

function applyBackground() {{
  const bg = BACKGROUNDS.find(b => b.id === state.background) || BACKGROUNDS[0];
  const bgEl = document.getElementById('bgLayer');
  bgEl.style.background = bg.cssBackground;
  bgEl.style.filter = state.blurPx > 0 ? `blur(${{state.blurPx}}px)` : 'none';
  document.getElementById('dimLayer').style.opacity = (state.dimPercent / 100).toFixed(3);
  document.body.classList.toggle('dark-ui', bg.polarity === 'dark');
}}

function applyZoom() {{
  const factor = state.zoom / 100;
  document.getElementById('zoomLabel').textContent = state.zoom + '%';
  PAGES.forEach((meta, idx) => {{
    const c = pageCanvases[idx];
    if (!c) return;
    c.style.width = Math.round(meta.logicalWidth * factor) + 'px';
    c.style.height = Math.round(meta.logicalHeight * factor) + 'px';
  }});
}}

function scrollToPageIdx(idx) {{
  const clamped = Math.max(0, Math.min(PAGES.length - 1, idx));
  state.currentPageIdx = clamped;
  const el = document.getElementById('page-wrap-' + clamped);
  if (el) el.scrollIntoView({{ behavior: 'smooth', block: 'start' }});
  updatePageIndicator();
}}

function updatePageIndicator() {{
  const cur = PAGES[state.currentPageIdx]?.page ?? INIT.startPage;
  document.getElementById('pageIndicator').textContent = `${{cur}} / ${{INIT.totalPages}}`;
}}

function renderLeftPanel() {{
  const body = document.getElementById('leftBody');
  document.querySelectorAll('[data-ltab]').forEach(b => b.classList.toggle('active', b.dataset.ltab === state.leftTab));
  if (state.leftTab === 'pages') {{
    body.innerHTML = PAGES.map((p, i) => `<div class="list-item" onclick="scrollToPageIdx(${{i}})">第 ${{p.page}} 页 (${{p.pixelWidth}}×${{p.pixelHeight}}px)</div>`).join('');
  }} else if (state.leftTab === 'toc') {{
    if (!OUTLINE.length) {{ body.innerHTML = '<div style="color:var(--ui-muted)">此文档无目录大纲</div>'; return; }}
    body.innerHTML = OUTLINE.map(o => `<div class="list-item" style="padding-left:${{8 + o.level*14}}px" onclick="jumpToPdfPage(${{Number(o.page) || 1}})">${{escHtml(o.title)}} <span style="opacity:0.55;float:right">${{o.page ? Number(o.page) : ''}}</span></div>`).join('');
  }} else {{
    const data = loadNotes();
    const curPage = PAGES[state.currentPageIdx]?.page ?? INIT.startPage;
    body.innerHTML = `
      <div class="ctrl-row"><button class="btn" id="addBmBtn">+ 收藏第 ${{curPage}} 页</button><button class="btn" id="exportMdBtn">导出 Markdown</button></div>
      <textarea class="note-box" id="newNoteInput" placeholder="为第 ${{curPage}} 页添加笔记..."></textarea>
      <div class="ctrl-row"><button class="btn" id="addNoteBtn">保存笔记</button></div>
      <hr style="border:0;border-top:1px solid var(--ui-border)">
      <div><b>书签 (${{data.bookmarks.length}})</b></div>
      ${{data.bookmarks.map((b,i) => `<div class="list-item">第 ${{Number(b.page)}} 页 · ${{escHtml(b.title)}} <button class="btn" style="float:right;padding:1px 6px" onclick="delBm(${{i}})">删</button></div>`).join('')}}
      <div style="margin-top:10px"><b>笔记 (${{data.notes.length}})</b></div>
      ${{data.notes.map((n,i) => `<div class="list-item"><b>P.${{Number(n.page)}}</b> ${{escHtml(n.text)}} <button class="btn" style="float:right;padding:1px 6px" onclick="delNote(${{i}})">删</button></div>`).join('')}}
    `;
    document.getElementById('addBmBtn').onclick = () => {{
      const d = loadNotes(); d.bookmarks.push({{ page: curPage, title: '第 ' + curPage + ' 页书签' }}); saveNotes(d); renderLeftPanel();
    }};
    document.getElementById('addNoteBtn').onclick = () => {{
      const txt = document.getElementById('newNoteInput').value.trim(); if (!txt) return;
      const d = loadNotes(); d.notes.push({{ page: curPage, text: txt }}); saveNotes(d); renderLeftPanel();
    }};
    document.getElementById('exportMdBtn').onclick = () => {{
      const d = loadNotes();
      let md = `# ${{INIT.fileName}} — 阅读笔记\n\n`;
      if (d.bookmarks.length) md += '## 书签\n' + d.bookmarks.map(b => `- 第 ${{b.page}} 页：${{b.title}}`).join('\n') + '\n\n';
      if (d.notes.length) md += '## 笔记\n' + d.notes.map(n => `- **第 ${{n.page}} 页**：${{n.text}}`).join('\n') + '\n';
      const blob = new Blob([md], {{ type: 'text/markdown;charset=utf-8' }});
      const a = document.createElement('a'); a.href = URL.createObjectURL(blob); a.download = INIT.fileName + '.notes.md'; a.click();
    }};
  }}
}}
window.jumpToPdfPage = (p) => {{
  const idx = PAGES.findIndex(x => x.page === p);
  if (idx >= 0) scrollToPageIdx(idx);
}};
window.delBm = (i) => {{ const d = loadNotes(); d.bookmarks.splice(i,1); saveNotes(d); renderLeftPanel(); }};
window.delNote = (i) => {{ const d = loadNotes(); d.notes.splice(i,1); saveNotes(d); renderLeftPanel(); }};

function renderRightPanel() {{
  const body = document.getElementById('rightBody');
  document.querySelectorAll('[data-rtab]').forEach(b => b.classList.toggle('active', b.dataset.rtab === state.rightTab));
  if (state.rightTab === 'bg') {{
    const groups = [['solid','素色'],['gradient','渐变'],['texture','纹理'],['atmosphere','氛围']];
    body.innerHTML = groups.map(([g, label]) => `
      <div style="font-weight:600;margin:8px 0 6px">${{label}}</div>
      <div class="grid-swatches">
        ${{BACKGROUNDS.filter(b => b.group === g).map(b => `
          <button class="swatch ${{state.background === b.id ? 'active' : ''}}" onclick="setBg('${{b.id}}')">
            <div class="swatch-preview" style="background:${{b.cssBackground}}"></div>${{b.nameZh}}
          </button>`).join('')}}
      </div>`).join('') + `
      <div class="ctrl-row"><span>暗度 (${{state.dimPercent}}%)</span><input type="range" min="0" max="60" value="${{state.dimPercent}}" oninput="setDim(this.value)"></div>
      <div class="ctrl-row"><span>高斯虚化 (${{state.blurPx}}px)</span><input type="range" min="0" max="16" value="${{state.blurPx}}" oninput="setBlur(this.value)"></div>`;
  }} else {{
    body.innerHTML = `
      <div class="ctrl-row">
        <label><input type="checkbox" id="preserveChk" ${{state.preserveImages ? 'checked' : ''}}> 智能保图（保留照片/图表原色）</label>
      </div>
      <div class="grid-swatches">
        ${{PAPER_INKS.map(p => `
          <button class="swatch ${{state.paperInk === p.id ? 'active' : ''}}" onclick="setInk('${{p.id}}')">
            <div class="swatch-preview" style="background:${{p.paperColor}};color:${{p.inkColor}}">Aa</div>${{p.nameZh}}
          </button>`).join('')}}
      </div>
      <div class="ctrl-row"><span>自定义纸张</span><input type="color" value="${{state.customPaperColor}}" onchange="setCustomColor(this.value, null)"></div>
      <div class="ctrl-row"><span>自定义文字</span><input type="color" value="${{state.customInkColor}}" onchange="setCustomColor(null, this.value)"></div>`;
    document.getElementById('preserveChk').onchange = (e) => {{
      state.preserveImages = e.target.checked;
      PAGES.forEach((_, idx) => recolorCanvas(idx));
    }};
  }}
}}
window.setBg = (id) => {{ state.background = id; applyBackground(); renderRightPanel(); }};
window.setDim = (v) => {{ state.dimPercent = Number(v); applyBackground(); renderRightPanel(); }};
window.setBlur = (v) => {{ state.blurPx = Number(v); applyBackground(); renderRightPanel(); }};
window.setInk = (id) => {{ state.paperInk = id; PAGES.forEach((_, idx) => recolorCanvas(idx)); renderRightPanel(); }};
window.setCustomColor = (p, i) => {{
  if (p) state.customPaperColor = p; if (i) state.customInkColor = i;
  state.paperInk = 'custom'; PAGES.forEach((_, idx) => recolorCanvas(idx)); renderRightPanel();
}};

function runSearch() {{
  const q = document.getElementById('searchInput').value.trim().toLowerCase();
  state.searchHits = [];
  if (q) {{
    PAGES.forEach((p, idx) => {{ if ((p.text || '').toLowerCase().includes(q)) state.searchHits.push(idx); }});
  }}
  state.searchPos = 0;
  document.getElementById('searchCount').textContent = state.searchHits.length ? `1/${{state.searchHits.length}}` : '0';
  if (state.searchHits.length) scrollToPageIdx(state.searchHits[0]);
}}

// Build HiDPI canvases
const stage = document.getElementById('stage');
PAGES.forEach((meta, idx) => {{
  const wrap = document.createElement('div');
  wrap.className = 'page-wrap';
  wrap.id = 'page-wrap-' + idx;
  const canvas = document.createElement('canvas');
  canvas.className = 'page-canvas';
  canvas.width = meta.pixelWidth;
  canvas.height = meta.pixelHeight;
  const badge = document.createElement('div');
  badge.className = 'page-badge';
  badge.textContent = 'P.' + meta.page;
  wrap.appendChild(canvas);
  wrap.appendChild(badge);
  stage.appendChild(wrap);
  pageCanvases.push(canvas);

  const img = new Image();
  img.onload = () => {{ rawImages[idx] = img; recolorCanvas(idx); }};
  img.src = meta.pngDataUrl;
}});

applyBackground();
applyZoom();
updatePageIndicator();
renderLeftPanel();
renderRightPanel();

document.getElementById('btnLeft').onclick = () => document.getElementById('leftDrawer').classList.toggle('open');
document.getElementById('closeLeft').onclick = () => document.getElementById('leftDrawer').classList.remove('open');
document.getElementById('btnRight').onclick = () => document.getElementById('rightDrawer').classList.toggle('open');
document.getElementById('closeRight').onclick = () => document.getElementById('rightDrawer').classList.remove('open');
document.getElementById('btnSearch').onclick = () => {{ document.getElementById('searchBar').classList.toggle('open'); document.getElementById('searchInput').focus(); }};
document.getElementById('searchClose').onclick = () => document.getElementById('searchBar').classList.remove('open');
document.getElementById('searchInput').oninput = runSearch;
document.getElementById('searchNext').onclick = () => {{ if (!state.searchHits.length) return; state.searchPos = (state.searchPos+1)%state.searchHits.length; document.getElementById('searchCount').textContent = `${{state.searchPos+1}}/${{state.searchHits.length}}`; scrollToPageIdx(state.searchHits[state.searchPos]); }};
document.getElementById('searchPrev').onclick = () => {{ if (!state.searchHits.length) return; state.searchPos = (state.searchPos-1+state.searchHits.length)%state.searchHits.length; document.getElementById('searchCount').textContent = `${{state.searchPos+1}}/${{state.searchHits.length}}`; scrollToPageIdx(state.searchHits[state.searchPos]); }};
document.getElementById('btnPrint').onclick = () => window.print();
document.getElementById('btnFs').onclick = () => {{ document.fullscreenElement ? document.exitFullscreen() : document.documentElement.requestFullscreen?.(); }};
document.getElementById('prevPage').onclick = () => scrollToPageIdx(state.currentPageIdx - 1);
document.getElementById('nextPage').onclick = () => scrollToPageIdx(state.currentPageIdx + 1);
document.getElementById('zoomIn').onclick = () => {{ state.zoom = Math.min(400, state.zoom + 15); applyZoom(); }};
document.getElementById('zoomOut').onclick = () => {{ state.zoom = Math.max(25, state.zoom - 15); applyZoom(); }};
document.getElementById('zoomFit').onclick = () => {{
  const meta = PAGES[state.currentPageIdx] || PAGES[0];
  if (meta) {{ state.zoom = Math.max(25, Math.min(400, Math.round(((stage.clientWidth - 72) / meta.logicalWidth) * 100))); applyZoom(); }}
}};
document.querySelectorAll('[data-ltab]').forEach(b => b.onclick = () => {{ state.leftTab = b.dataset.ltab; renderLeftPanel(); }});
document.querySelectorAll('[data-rtab]').forEach(b => b.onclick = () => {{ state.rightTab = b.dataset.rtab; renderRightPanel(); }});

window.addEventListener('keydown', (e) => {{
  const tag = (e.target && e.target.tagName) || '';
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'f') {{
    e.preventDefault(); document.getElementById('searchBar').classList.add('open'); document.getElementById('searchInput').focus(); return;
  }}
  if ((e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey && e.key.toLowerCase() === 'p') {{
    e.preventDefault(); window.print(); return;
  }}
  if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') {{
    if (e.key === 'Escape') document.getElementById('searchBar').classList.remove('open');
    return;
  }}
  if (e.key === 'ArrowLeft') scrollToPageIdx(state.currentPageIdx - 1);
  else if (e.key === 'ArrowRight') scrollToPageIdx(state.currentPageIdx + 1);
  else if (e.key === '+' || e.key === '=') {{ state.zoom = Math.min(400, state.zoom + 15); applyZoom(); }}
  else if (e.key === '-') {{ state.zoom = Math.max(25, state.zoom - 15); applyZoom(); }}
  else if (e.key === '0') document.getElementById('zoomFit').click();
  else if (e.key.toLowerCase() === 'b') document.getElementById('rightDrawer').classList.toggle('open');
  else if (e.key.toLowerCase() === 't') document.getElementById('leftDrawer').classList.toggle('open');
  else if (e.key.toLowerCase() === 'f') document.getElementById('btnFs').click();
  else if (e.key === 'Escape') {{
    document.getElementById('searchBar').classList.remove('open');
    document.getElementById('leftDrawer').classList.remove('open');
    document.getElementById('rightDrawer').classList.remove('open');
  }}
}});
</script>
</body>
</html>
"##
    );

    let byte_len = html.len();
    Ok(HtmlExportResult {
        html,
        start_page,
        end_page,
        total_pages,
        pages_exported: end_page - start_page + 1,
        byte_len,
    })
}
