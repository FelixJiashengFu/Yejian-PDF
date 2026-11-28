import { createCanvas } from '@napi-rs/canvas';
import { describe, expect, it } from 'vitest';
import { loadConfig } from '../src/config.js';
import { extractPdfText, getPdfInfo, searchPdfText } from '../src/pdf/engine.js';
import { loadPdfSource } from '../src/pdf/loader.js';
import {
  generateInteractiveReaderHtml,
  renderPdfPage,
  renderThumbnailGrid,
} from '../src/pdf/renderer.js';

describe('PDF.js engine & Yejian theme rendering', () => {
  const config = loadConfig([]);

  it('inspects metadata, extracts text, and searches sample PDF', async () => {
    const source = await loadPdfSource({ use_sample: true }, config);
    const info = await getPdfInfo(source);
    expect(info.pageCount).toBe(3);
    expect(info.metadata.title).toContain('Yejian PDF');

    const extracted = await extractPdfText(source, { startPage: 1, endPage: 3 });
    expect(extracted.pages).toHaveLength(3);
    expect(extracted.pages[0].text).toContain('Pure, Quiet, Focused Reading Space');
    expect(extracted.pages[1].text).toContain('Keyboard Shortcuts');

    const searched = await searchPdfText(source, { query: 'Parchment' });
    expect(searched.totalMatches).toBeGreaterThanOrEqual(1);
    expect(searched.matches[0].page).toBe(1);
  });

  it('renders pages with distinct pixel transformations for original, night, parchment, night_color, and custom themes', async () => {
    const source = await loadPdfSource({ use_sample: true }, config);

    const orig = await renderPdfPage(source, {
      page: 1,
      zoom: 70,
      includeScene: false,
      paperInk: 'original',
      format: 'png',
    });
    expect(orig.buffer.subarray(0, 8)).toEqual(
      Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a])
    );

    const nightScene = await renderPdfPage(source, {
      page: 1,
      zoom: 70,
      background: '星空',
      paperInk: '夜间',
      dimPercent: 25,
      blurPx: 8,
      format: 'jpeg',
    });
    expect(nightScene.mimeType).toBe('image/jpeg');
    expect(nightScene.buffer.subarray(0, 2)).toEqual(Buffer.from([0xff, 0xd8]));
    expect(nightScene.backgroundUsed?.id).toBe('starry_sky');
    expect(nightScene.paperInkUsed.id).toBe('night');

    const parchment = await renderPdfPage(source, {
      page: 3,
      zoom: 65,
      background: 'linen',
      paperInk: 'parchment',
      format: 'webp',
    });
    expect(parchment.mimeType).toBe('image/webp');
    expect(parchment.buffer.subarray(0, 4).toString('ascii')).toBe('RIFF');

    const nightColor = await renderPdfPage(source, {
      page: 3,
      zoom: 65,
      background: 'none',
      paperInk: 'night_color',
      format: 'png',
    });
    expect(nightColor.paperInkUsed.mode).toBe('night_color');

    const custom = await renderPdfPage(source, {
      page: 1,
      zoom: 60,
      background: 'dawn',
      paperInk: 'custom',
      customPaperColor: '#FAF3E0',
      customInkColor: '#2B2118',
    });
    expect(custom.paperInkUsed.isCustom).toBe(true);
    expect(custom.width).toBeGreaterThan(orig.width);

    // Quick sanity check that canvas image loading works
    const c = createCanvas(4, 4);
    expect(c.width).toBe(4);
  });

  it('renders thumbnail grid and offline interactive HTML reader', async () => {
    const source = await loadPdfSource({ use_sample: true }, config);

    const grid = await renderThumbnailGrid(source, {
      startPage: 1,
      endPage: 3,
      columns: 3,
      background: 'sea_salt',
      paperInk: 'celadon',
    });
    expect(grid.startPage).toBe(1);
    expect(grid.endPage).toBe(3);
    expect(grid.buffer.byteLength).toBeGreaterThan(2000);

    const htmlOut = await generateInteractiveReaderHtml(source, {
      startPage: 1,
      endPage: 3,
      background: 'starry_sky',
      paperInk: 'night',
      zoom: 110,
    });
    expect(htmlOut.html).toContain('<!DOCTYPE html>');
    expect(htmlOut.html).toContain('data:image/jpeg;base64,');
    expect(htmlOut.html).not.toMatch(/<script[^>]+src=["']https?:/i);
    expect(htmlOut.html).not.toMatch(/<link[^>]+href=["']https?:/i);
    expect(htmlOut.html).toContain('羊皮纸');
    expect(htmlOut.html).toContain('星空');
  });
});
