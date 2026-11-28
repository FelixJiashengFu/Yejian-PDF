import { createCanvas, type Canvas } from '@napi-rs/canvas';
import {
  BACKGROUNDS,
  PAPER_INKS,
  resolveBackground,
  resolvePaperInk,
  type BackgroundPreset,
  type ResolvedPaperInk,
} from '../data/presets.js';
import { withPdfDocument } from './engine.js';
import type { LoadedPdfSource } from './loader.js';
import { applyPaperInkToPixels, paintYejianBackground } from './theme-processor.js';

export type ImageOutputFormat = 'png' | 'jpeg' | 'webp';

export interface RenderPageOptions {
  password?: string;
  page?: number;
  zoom?: number;
  background?: string;
  paperInk?: string;
  customPaperColor?: string;
  customInkColor?: string;
  dimPercent?: number;
  blurPx?: number;
  includeScene?: boolean;
  format?: ImageOutputFormat;
}

export interface RenderedPageResult {
  buffer: Buffer;
  mimeType: string;
  format: ImageOutputFormat;
  page: number;
  totalPages: number;
  zoom: number;
  width: number;
  height: number;
  backgroundUsed: BackgroundPreset | null;
  paperInkUsed: ResolvedPaperInk;
}

async function encodeCanvas(canvas: Canvas, format: ImageOutputFormat): Promise<{
  buffer: Buffer;
  mimeType: string;
  format: ImageOutputFormat;
}> {
  if (format === 'jpeg') {
    return {
      buffer: await canvas.encode('jpeg', 88),
      mimeType: 'image/jpeg',
      format: 'jpeg',
    };
  }
  if (format === 'webp') {
    return {
      buffer: await canvas.encode('webp', 88),
      mimeType: 'image/webp',
      format: 'webp',
    };
  }
  return {
    buffer: await canvas.encode('png'),
    mimeType: 'image/png',
    format: 'png',
  };
}

async function renderSinglePageCanvas(
  doc: any,
  pageNumber: number,
  targetScale: number,
  paperInk: ResolvedPaperInk
): Promise<Canvas> {
  const page = await doc.getPage(pageNumber);
  try {
    const rawViewport = page.getViewport({ scale: 1 });
    const maxDim = 2000;
    const clampedScale = Math.min(
      targetScale,
      maxDim / Math.max(1, Math.max(rawViewport.width, rawViewport.height))
    );
    const viewport = page.getViewport({ scale: Math.max(0.25, clampedScale) });
    const w = Math.max(1, Math.ceil(viewport.width));
    const h = Math.max(1, Math.ceil(viewport.height));

    const canvas = createCanvas(w, h);
    const ctx = canvas.getContext('2d');
    ctx.fillStyle = '#FFFFFF';
    ctx.fillRect(0, 0, w, h);

    await page.render({
      canvasContext: ctx as any,
      canvas: canvas as any,
      viewport,
    }).promise;

    if (paperInk.mode !== 'original') {
      const imageData = ctx.getImageData(0, 0, w, h);
      applyPaperInkToPixels(imageData.data, paperInk);
      ctx.putImageData(imageData, 0, 0);
    }

    return canvas;
  } finally {
    page.cleanup();
  }
}

export async function renderPdfPage(
  source: LoadedPdfSource,
  options: RenderPageOptions
): Promise<RenderedPageResult> {
  const zoom = Math.max(50, Math.min(250, options.zoom ?? 100));
  const bgPreset = resolveBackground(options.background ?? 'rice_paper');
  const paperInk = resolvePaperInk(
    options.paperInk ?? 'original',
    options.customPaperColor,
    options.customInkColor
  );
  const includeScene = (options.includeScene ?? true) && bgPreset !== null;
  let format: ImageOutputFormat = options.format ?? 'png';

  return withPdfDocument(source.bytes, options.password, async (doc) => {
    const totalPages = doc.numPages;
    const pageNum = Math.max(1, Math.min(options.page ?? 1, totalPages));
    // 100% zoom maps to 1.35x PDF pt scale for crisp readable output
    const scale = (zoom / 100) * 1.35;
    const pageCanvas = await renderSinglePageCanvas(doc, pageNum, scale, paperInk);

    let outCanvas: Canvas = pageCanvas;
    if (includeScene && bgPreset) {
      const padX = Math.max(44, Math.round(pageCanvas.width * 0.085));
      const padY = Math.max(44, Math.round(pageCanvas.height * 0.06));
      const sceneW = pageCanvas.width + padX * 2;
      const sceneH = pageCanvas.height + padY * 2;
      const sceneCanvas = createCanvas(sceneW, sceneH);
      const sctx = sceneCanvas.getContext('2d');

      paintYejianBackground(sctx, sceneW, sceneH, bgPreset, {
        dimPercent: options.dimPercent ?? 0,
        blurPx: options.blurPx ?? 0,
      });

      // Soft paper shadow
      sctx.save();
      sctx.shadowColor = 'rgba(0, 0, 0, 0.34)';
      sctx.shadowBlur = 24;
      sctx.shadowOffsetX = 0;
      sctx.shadowOffsetY = 8;
      sctx.fillStyle = paperInk.paper.hex;
      sctx.fillRect(padX, padY, pageCanvas.width, pageCanvas.height);
      sctx.restore();

      sctx.drawImage(pageCanvas, padX, padY);
      outCanvas = sceneCanvas;
    }

    let encoded = await encodeCanvas(outCanvas, format);
    // Keep inline MCP image payload well under 1 MiB for broad client compatibility
    if (encoded.buffer.byteLength > 900_000 && format === 'png') {
      format = 'jpeg';
      encoded = await encodeCanvas(outCanvas, 'jpeg');
    }

    return {
      buffer: encoded.buffer,
      mimeType: encoded.mimeType,
      format: encoded.format,
      page: pageNum,
      totalPages,
      zoom,
      width: outCanvas.width,
      height: outCanvas.height,
      backgroundUsed: includeScene ? bgPreset : null,
      paperInkUsed: paperInk,
    };
  });
}

export interface RenderThumbnailsOptions {
  password?: string;
  startPage?: number;
  endPage?: number;
  columns?: number;
  background?: string;
  paperInk?: string;
  customPaperColor?: string;
  customInkColor?: string;
  format?: ImageOutputFormat;
}

export async function renderThumbnailGrid(
  source: LoadedPdfSource,
  options: RenderThumbnailsOptions
): Promise<{
  buffer: Buffer;
  mimeType: string;
  format: ImageOutputFormat;
  startPage: number;
  endPage: number;
  totalPages: number;
  width: number;
  height: number;
}> {
  const bgPreset = resolveBackground(options.background ?? 'rice_paper') ?? BACKGROUNDS[0];
  const paperInk = resolvePaperInk(
    options.paperInk ?? 'original',
    options.customPaperColor,
    options.customInkColor
  );
  const columns = Math.max(2, Math.min(4, options.columns ?? 3));
  const format: ImageOutputFormat = options.format ?? 'png';

  return withPdfDocument(source.bytes, options.password, async (doc) => {
    const totalPages = doc.numPages;
    const startPage = Math.max(1, Math.min(options.startPage ?? 1, totalPages));
    const endPage = Math.max(
      startPage,
      Math.min(options.endPage ?? Math.min(totalPages, startPage + 8), startPage + 15, totalPages)
    );

    const thumbCanvases: Array<{ pageNum: number; canvas: Canvas }> = [];
    for (let p = startPage; p <= endPage; p++) {
      const c = await renderSinglePageCanvas(doc, p, 0.45, paperInk);
      thumbCanvases.push({ pageNum: p, canvas: c });
    }

    const cellW = Math.max(...thumbCanvases.map((t) => t.canvas.width));
    const cellH = Math.max(...thumbCanvases.map((t) => t.canvas.height));
    const gap = 24;
    const pad = 32;
    const labelH = 24;
    const rows = Math.ceil(thumbCanvases.length / columns);
    const totalW = pad * 2 + columns * cellW + (columns - 1) * gap;
    const totalH = pad * 2 + rows * (cellH + labelH) + (rows - 1) * gap;

    const gridCanvas = createCanvas(totalW, totalH);
    const ctx = gridCanvas.getContext('2d');
    paintYejianBackground(ctx, totalW, totalH, bgPreset);

    const labelColor = bgPreset.polarity === 'dark' ? '#E2E5EC' : '#2C3038';
    ctx.font = 'bold 13px sans-serif';
    ctx.textAlign = 'center';

    thumbCanvases.forEach((item, index) => {
      const col = index % columns;
      const row = Math.floor(index / columns);
      const x = pad + col * (cellW + gap) + Math.round((cellW - item.canvas.width) / 2);
      const y = pad + row * (cellH + labelH + gap);

      ctx.save();
      ctx.shadowColor = 'rgba(0,0,0,0.28)';
      ctx.shadowBlur = 10;
      ctx.shadowOffsetY = 4;
      ctx.fillStyle = paperInk.paper.hex;
      ctx.fillRect(x, y, item.canvas.width, item.canvas.height);
      ctx.restore();

      ctx.drawImage(item.canvas, x, y);

      ctx.fillStyle = labelColor;
      ctx.fillText(`P.${item.pageNum}`, x + item.canvas.width / 2, y + item.canvas.height + 17);
    });

    const encoded = await encodeCanvas(gridCanvas, format);
    return {
      buffer: encoded.buffer,
      mimeType: encoded.mimeType,
      format: encoded.format,
      startPage,
      endPage,
      totalPages,
      width: gridCanvas.width,
      height: gridCanvas.height,
    };
  });
}

function escapeHtml(text: string): string {
  return text
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;');
}

export interface ExportHtmlOptions {
  password?: string;
  startPage?: number;
  endPage?: number;
  background?: string;
  paperInk?: string;
  zoom?: number;
}

export async function generateInteractiveReaderHtml(
  source: LoadedPdfSource,
  options: ExportHtmlOptions
): Promise<{
  html: string;
  startPage: number;
  endPage: number;
  totalPages: number;
}> {
  const initialBg = resolveBackground(options.background ?? 'rice_paper') ?? BACKGROUNDS[0];
  const initialInk = resolvePaperInk(options.paperInk ?? 'original');
  const initialZoom = Math.max(50, Math.min(250, options.zoom ?? 100));

  return withPdfDocument(source.bytes, options.password, async (doc) => {
    const totalPages = doc.numPages;
    const startPage = Math.max(1, Math.min(options.startPage ?? 1, totalPages));
    const endPage = Math.max(
      startPage,
      Math.min(options.endPage ?? Math.min(totalPages, startPage + 4), startPage + 11, totalPages)
    );

    const renderedPages: Array<{ page: number; dataUrl: string; width: number; height: number }> = [];
    for (let p = startPage; p <= endPage; p++) {
      const c = await renderSinglePageCanvas(doc, p, 1.25, resolvePaperInk('original'));
      const png = await c.encode('jpeg', 86);
      renderedPages.push({
        page: p,
        dataUrl: `data:image/jpeg;base64,${png.toString('base64')}`,
        width: c.width,
        height: c.height,
      });
    }

    const bgJson = JSON.stringify(
      BACKGROUNDS.map((b) => ({
        id: b.id,
        nameZh: b.nameZh,
        nameEn: b.nameEn,
        groupZh: b.groupZh,
        polarity: b.polarity,
        baseColor: b.baseColor,
        gradientStops: b.gradientStops,
      }))
    );
    const inkJson = JSON.stringify(
      PAPER_INKS.map((p) => ({
        id: p.id,
        nameZh: p.nameZh,
        nameEn: p.nameEn,
        mode: p.mode,
        polarity: p.polarity,
        paperColor: p.paperColor,
        inkColor: p.inkColor,
      }))
    );

    const pagesHtml = renderedPages
      .map(
        (pg) => `
      <figure class="page-card" data-page="${pg.page}">
        <canvas class="page-canvas" width="${pg.width}" height="${pg.height}" data-src="${pg.dataUrl}"></canvas>
        <figcaption class="page-caption">第 ${pg.page} 页 / Page ${pg.page}</figcaption>
      </figure>`
      )
      .join('\n');

    const html = `<!DOCTYPE html>
<html lang="zh-CN">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1.0" />
  <title>${escapeHtml(source.fileName)} · 页间 PDF 阅读预览</title>
  <style>
    :root {
      --bg-fill: ${initialBg.baseColor};
      --ui-fg: ${initialBg.polarity === 'dark' ? '#e7eaef' : '#24272d'};
      --ui-surface: ${initialBg.polarity === 'dark' ? 'rgba(20,23,29,0.84)' : 'rgba(255,255,255,0.86)'};
      --ui-border: ${initialBg.polarity === 'dark' ? 'rgba(255,255,255,0.14)' : 'rgba(0,0,0,0.1)'};
      --zoom: ${initialZoom / 100};
    }
    * { box-sizing: border-box; }
    html, body {
      margin: 0; padding: 0; min-height: 100vh;
      font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", "PingFang SC", "Microsoft YaHei", sans-serif;
      background: var(--bg-fill); color: var(--ui-fg);
      transition: background 0.25s ease, color 0.25s ease;
    }
    .progress-bar {
      position: fixed; top: 0; left: 0; height: 3px; width: 0%;
      background: linear-gradient(90deg, #7aa2f7, #bb9af7); z-index: 50;
    }
    .topbar, .bottombar {
      position: fixed; left: 50%; transform: translateX(-50%);
      display: flex; align-items: center; gap: 10px; padding: 8px 14px;
      border-radius: 999px; background: var(--ui-surface);
      border: 1px solid var(--ui-border); backdrop-filter: blur(12px);
      z-index: 30; font-size: 13px; box-shadow: 0 8px 24px rgba(0,0,0,0.14);
    }
    .topbar { top: 14px; max-width: 92vw; }
    .bottombar { bottom: 16px; }
    button {
      border: 1px solid var(--ui-border); background: transparent; color: inherit;
      padding: 4px 10px; border-radius: 999px; cursor: pointer; font-size: 12px;
    }
    button:hover { opacity: 0.85; background: rgba(128,128,128,0.14); }
    .reader-stage {
      padding: 76px 20px 84px; display: flex; flex-direction: column; align-items: center; gap: 28px;
    }
    .page-card { margin: 0; display: flex; flex-direction: column; align-items: center; gap: 8px; }
    .page-canvas {
      width: calc(min(820px, 90vw) * var(--zoom));
      height: auto; border-radius: 4px;
      box-shadow: 0 14px 36px rgba(0,0,0,0.28);
    }
    .page-caption { font-size: 12px; opacity: 0.72; }
    .drawer {
      position: fixed; top: 64px; right: 16px; bottom: 72px; width: 320px; max-width: 88vw;
      background: var(--ui-surface); border: 1px solid var(--ui-border);
      backdrop-filter: blur(14px); border-radius: 14px; padding: 14px;
      overflow-y: auto; z-index: 40; display: none; box-shadow: 0 16px 40px rgba(0,0,0,0.24);
    }
    .drawer.open { display: block; }
    .chip-grid { display: grid; grid-template-columns: repeat(3, 1fr); gap: 6px; margin: 8px 0 14px; }
    .chip {
      padding: 6px 4px; border-radius: 8px; border: 1px solid var(--ui-border);
      text-align: center; font-size: 12px; cursor: pointer;
    }
    .chip.active { outline: 2px solid #7aa2f7; font-weight: 600; }
  </style>
</head>
<body>
  <div class="progress-bar" id="progress"></div>
  <header class="topbar">
    <strong>页间 PDF · ${escapeHtml(source.fileName)}</strong>
    <span>(${startPage}-${endPage} / ${totalPages})</span>
    <button id="toggleDrawer">外观 (B)</button>
    <button id="toggleFullscreen">全屏 (F)</button>
  </header>

  <aside class="drawer" id="drawer">
    <div style="font-weight:600;margin-bottom:6px;">阅读背景 (24 种)</div>
    <div class="chip-grid" id="bgList"></div>
    <div style="font-weight:600;margin-bottom:6px;">页面纸墨 (15 种)</div>
    <div class="chip-grid" id="inkList"></div>
  </aside>

  <main class="reader-stage" id="stage">
    ${pagesHtml}
  </main>

  <footer class="bottombar">
    <button id="zoomOut">-</button>
    <span id="zoomLabel">${initialZoom}%</span>
    <button id="zoomIn">+</button>
    <button id="zoomReset">适宽 (0)</button>
  </footer>

  <script>
    const BACKGROUNDS = ${bgJson};
    const PAPER_INKS = ${inkJson};
    let activeBg = ${JSON.stringify(initialBg.id)};
    let activeInk = ${JSON.stringify(initialInk.id)};
    let zoom = ${initialZoom};

    function hexToRgb(hex) {
      const n = parseInt(hex.slice(1), 16);
      return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
    }

    const rawImages = new Map();
    document.querySelectorAll('.page-canvas').forEach((canvas) => {
      const img = new Image();
      img.onload = () => {
        rawImages.set(canvas, img);
        paintPage(canvas);
      };
      img.src = canvas.dataset.src;
    });

    function paintPage(canvas) {
      const img = rawImages.get(canvas);
      if (!img) return;
      const ctx = canvas.getContext('2d');
      ctx.drawImage(img, 0, 0, canvas.width, canvas.height);
      const theme = PAPER_INKS.find((p) => p.id === activeInk) || PAPER_INKS[0];
      if (theme.mode === 'original') return;
      const imgData = ctx.getImageData(0, 0, canvas.width, canvas.height);
      const d = imgData.data;
      if (theme.mode === 'duotone') {
        const [pr, pg, pb] = hexToRgb(theme.paperColor);
        const [ir, ig, ib] = hexToRgb(theme.inkColor);
        for (let i = 0; i < d.length; i += 4) {
          const lum = (0.299 * d[i] + 0.587 * d[i+1] + 0.114 * d[i+2]) / 255;
          d[i] = ir + (pr - ir) * lum;
          d[i+1] = ig + (pg - ig) * lum;
          d[i+2] = ib + (pb - ib) * lum;
        }
      } else {
        for (let i = 0; i < d.length; i += 4) {
          d[i] = 255 - d[i];
          d[i+1] = 255 - d[i+1];
          d[i+2] = 255 - d[i+2];
        }
      }
      ctx.putImageData(imgData, 0, 0);
    }

    function applyTheme() {
      const bg = BACKGROUNDS.find((b) => b.id === activeBg) || BACKGROUNDS[0];
      const fill = bg.gradientStops
        ? 'linear-gradient(135deg, ' + bg.gradientStops.join(', ') + ')'
        : bg.baseColor;
      document.documentElement.style.setProperty('--bg-fill', fill);
      document.documentElement.style.setProperty('--ui-fg', bg.polarity === 'dark' ? '#e7eaef' : '#24272d');
      document.documentElement.style.setProperty('--ui-surface', bg.polarity === 'dark' ? 'rgba(20,23,29,0.84)' : 'rgba(255,255,255,0.86)');
      document.querySelectorAll('.page-canvas').forEach(paintPage);
      renderChips();
    }

    function renderChips() {
      const bgEl = document.getElementById('bgList');
      bgEl.innerHTML = BACKGROUNDS.map((b) =>
        '<div class="chip ' + (b.id === activeBg ? 'active' : '') + '" data-bg="' + b.id + '">' + b.nameZh + '</div>'
      ).join('');
      bgEl.querySelectorAll('[data-bg]').forEach((el) => {
        el.onclick = () => { activeBg = el.dataset.bg; applyTheme(); };
      });
      const inkEl = document.getElementById('inkList');
      inkEl.innerHTML = PAPER_INKS.map((p) =>
        '<div class="chip ' + (p.id === activeInk ? 'active' : '') + '" data-ink="' + p.id + '">' + p.nameZh + '</div>'
      ).join('');
      inkEl.querySelectorAll('[data-ink]').forEach((el) => {
        el.onclick = () => { activeInk = el.dataset.ink; applyTheme(); };
      });
    }

    function setZoom(next) {
      zoom = Math.max(50, Math.min(250, next));
      document.documentElement.style.setProperty('--zoom', String(zoom / 100));
      document.getElementById('zoomLabel').textContent = zoom + '%';
    }

    document.getElementById('toggleDrawer').onclick = () => document.getElementById('drawer').classList.toggle('open');
    document.getElementById('toggleFullscreen').onclick = () => {
      if (!document.fullscreenElement) document.documentElement.requestFullscreen?.();
      else document.exitFullscreen?.();
    };
    document.getElementById('zoomIn').onclick = () => setZoom(zoom + 10);
    document.getElementById('zoomOut').onclick = () => setZoom(zoom - 10);
    document.getElementById('zoomReset').onclick = () => setZoom(100);
    window.addEventListener('scroll', () => {
      const max = Math.max(1, document.documentElement.scrollHeight - window.innerHeight);
      document.getElementById('progress').style.width = ((window.scrollY / max) * 100).toFixed(1) + '%';
    });
    window.addEventListener('keydown', (e) => {
      if (e.key === 'b' || e.key === 'B') document.getElementById('drawer').classList.toggle('open');
      else if (e.key === 'f' || e.key === 'F') document.getElementById('toggleFullscreen').click();
      else if (e.key === '+' || e.key === '=') setZoom(zoom + 10);
      else if (e.key === '-') setZoom(zoom - 10);
      else if (e.key === '0') setZoom(100);
      else if (e.key === 'Escape') document.getElementById('drawer').classList.remove('open');
    });

    applyTheme();
  </script>
</body>
</html>`;

    return {
      html,
      startPage,
      endPage,
      totalPages,
    };
  });
}
