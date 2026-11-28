import './polyfill.js';
import { createCanvas } from '@napi-rs/canvas';
import { createRequire } from 'node:module';
import path from 'node:path';
import { pathToFileURL } from 'node:url';
import * as pdfjsLib from 'pdfjs-dist/legacy/build/pdf.mjs';
import type { PDFDocumentProxy } from 'pdfjs-dist/types/src/display/api.js';
import { cleanMetadataValue } from '../utils/format.js';
import type { LoadedPdfSource } from './loader.js';

const require = createRequire(import.meta.url);
const pdfjsPackageDir = path.dirname(require.resolve('pdfjs-dist/package.json'));
const cMapUrl = pathToFileURL(path.join(pdfjsPackageDir, 'cmaps') + path.sep).href;
const standardFontDataUrl = pathToFileURL(
  path.join(pdfjsPackageDir, 'standard_fonts') + path.sep
).href;
const workerSrcUrl = pathToFileURL(
  path.join(pdfjsPackageDir, 'legacy', 'build', 'pdf.worker.mjs')
).href;

let pdfjsBootstrapped = false;

export function ensurePdfJsNodeEnvironment(): void {
  if (pdfjsBootstrapped) return;
  if (!pdfjsLib.GlobalWorkerOptions.workerSrc) {
    pdfjsLib.GlobalWorkerOptions.workerSrc = workerSrcUrl;
  }
  pdfjsBootstrapped = true;
}

export class NodeCanvasFactory {
  create(width: number, height: number) {
    const safeW = Math.max(1, Math.ceil(width));
    const safeH = Math.max(1, Math.ceil(height));
    const canvas = createCanvas(safeW, safeH);
    const context = canvas.getContext('2d');
    return { canvas, context };
  }

  reset(canvasAndContext: { canvas: any; context: any }, width: number, height: number) {
    if (!canvasAndContext.canvas) return;
    canvasAndContext.canvas.width = Math.max(1, Math.ceil(width));
    canvasAndContext.canvas.height = Math.max(1, Math.ceil(height));
  }

  destroy(canvasAndContext: { canvas: any; context: any }) {
    if (canvasAndContext.canvas) {
      canvasAndContext.canvas.width = 0;
      canvasAndContext.canvas.height = 0;
    }
    canvasAndContext.canvas = null;
    canvasAndContext.context = null;
  }
}

export const sharedCanvasFactory = new NodeCanvasFactory();

function mapPdfJsError(err: unknown): Error {
  const anyErr = err as { name?: string; code?: number; message?: string };
  const msg = anyErr?.message || String(err);
  if (anyErr?.name === 'PasswordException' || /password/i.test(msg)) {
    if (anyErr?.code === 2 || /incorrect/i.test(msg)) {
      return new Error(
        'Incorrect PDF password. Please pass the correct password parameter (Yejian PDF does not bypass passwords) / PDF 密码不正确，请输入正确密码'
      );
    }
    return new Error(
      'This PDF is password-protected. Please provide the "password" parameter to open it (Yejian PDF does not bypass protection) / 该 PDF 受密码保护，请提供 password 参数后重试'
    );
  }
  return err instanceof Error ? err : new Error(msg);
}

export async function withPdfDocument<T>(
  bytes: Uint8Array,
  password: string | undefined,
  fn: (doc: PDFDocumentProxy) => Promise<T>
): Promise<T> {
  ensurePdfJsNodeEnvironment();
  const loadingTask = pdfjsLib.getDocument({
    data: new Uint8Array(bytes),
    password,
    cMapUrl,
    cMapPacked: true,
    standardFontDataUrl,
    isEvalSupported: false,
    verbosity: 0,
    useWorkerFetch: false,
    CanvasFactory: NodeCanvasFactory as any,
  });

  let doc: PDFDocumentProxy | null = null;
  try {
    doc = await loadingTask.promise;
    return await fn(doc);
  } catch (err) {
    throw mapPdfJsError(err);
  } finally {
    if (doc) {
      await doc.destroy().catch(() => undefined);
    } else {
      await loadingTask.destroy().catch(() => undefined);
    }
  }
}

export interface OutlineEntry {
  title: string;
  page?: number;
  level: number;
}

async function resolveOutlinePageNumber(
  doc: PDFDocumentProxy,
  dest: unknown
): Promise<number | undefined> {
  try {
    let resolvedDest: unknown = dest;
    if (typeof resolvedDest === 'string') {
      resolvedDest = await doc.getDestination(resolvedDest);
    }
    if (Array.isArray(resolvedDest) && resolvedDest.length > 0) {
      const ref = resolvedDest[0];
      if (typeof ref === 'number') {
        return ref + 1;
      }
      if (ref && typeof ref === 'object') {
        const idx = await doc.getPageIndex(ref as any);
        return idx + 1;
      }
    }
  } catch {
    return undefined;
  }
  return undefined;
}

async function flattenOutline(
  doc: PDFDocumentProxy,
  items: any[] | null,
  level = 0,
  out: OutlineEntry[] = [],
  limit = 120
): Promise<OutlineEntry[]> {
  if (!items || items.length === 0) return out;
  for (const item of items) {
    if (out.length >= limit) break;
    const title = typeof item.title === 'string' ? item.title.trim() : '';
    if (title) {
      const page = await resolveOutlinePageNumber(doc, item.dest);
      out.push({ title, page, level });
    }
    if (Array.isArray(item.items) && item.items.length > 0 && out.length < limit) {
      await flattenOutline(doc, item.items, level + 1, out, limit);
    }
  }
  return out;
}

export interface PdfInfoResult {
  fileName: string;
  fileSizeBytes: number;
  docKey: string;
  sourceKind: LoadedPdfSource['sourceKind'];
  pageCount: number;
  page1SizePt?: { width: number; height: number };
  metadata: {
    title?: string;
    author?: string;
    subject?: string;
    keywords?: string;
    creator?: string;
    producer?: string;
    creationDate?: string;
  };
  outline: OutlineEntry[];
}

export async function getPdfInfo(
  source: LoadedPdfSource,
  password?: string,
  includeOutline = true
): Promise<PdfInfoResult> {
  return withPdfDocument(source.bytes, password, async (doc) => {
    const metaResult = await doc.getMetadata().catch(() => null);
    const info = (metaResult?.info ?? {}) as Record<string, unknown>;

    let page1SizePt: { width: number; height: number } | undefined;
    if (doc.numPages > 0) {
      const p1 = await doc.getPage(1);
      try {
        const vp = p1.getViewport({ scale: 1 });
        page1SizePt = {
          width: Math.round(vp.width * 100) / 100,
          height: Math.round(vp.height * 100) / 100,
        };
      } finally {
        p1.cleanup();
      }
    }

    let outline: OutlineEntry[] = [];
    if (includeOutline) {
      const rawOutline = await doc.getOutline().catch(() => null);
      outline = await flattenOutline(doc, rawOutline);
    }

    return {
      fileName: source.fileName,
      fileSizeBytes: source.fileSize,
      docKey: source.docKey,
      sourceKind: source.sourceKind,
      pageCount: doc.numPages,
      page1SizePt,
      metadata: {
        title: cleanMetadataValue(info.Title),
        author: cleanMetadataValue(info.Author),
        subject: cleanMetadataValue(info.Subject),
        keywords: cleanMetadataValue(info.Keywords),
        creator: cleanMetadataValue(info.Creator),
        producer: cleanMetadataValue(info.Producer),
        creationDate: cleanMetadataValue(info.CreationDate),
      },
      outline,
    };
  });
}

function itemsToLines(items: Array<any>): string {
  const lines: string[] = [];
  let currentLine = '';
  let lastY: number | null = null;
  let lastXEnd: number | null = null;

  for (const item of items) {
    if (!item || typeof item.str !== 'string') continue;
    const str: string = item.str;
    const transform = Array.isArray(item.transform) ? item.transform : null;
    const x = transform ? Number(transform[4]) : null;
    const y = transform ? Number(transform[5]) : null;
    const width = typeof item.width === 'number' ? item.width : 0;

    if (y !== null && lastY !== null && Math.abs(y - lastY) > 3.5) {
      if (currentLine.trim().length > 0) {
        lines.push(currentLine.trimEnd());
      }
      currentLine = str;
    } else {
      if (
        currentLine.length > 0 &&
        x !== null &&
        lastXEnd !== null &&
        x - lastXEnd > 2.5 &&
        !currentLine.endsWith(' ') &&
        !str.startsWith(' ')
      ) {
        currentLine += ' ';
      }
      currentLine += str;
    }

    if (item.hasEOL) {
      if (currentLine.trim().length > 0) {
        lines.push(currentLine.trimEnd());
      }
      currentLine = '';
      lastY = null;
      lastXEnd = null;
    } else {
      if (y !== null) lastY = y;
      if (x !== null) lastXEnd = x + width;
    }
  }

  if (currentLine.trim().length > 0) {
    lines.push(currentLine.trimEnd());
  }

  return lines.join('\n').replace(/\n{3,}/g, '\n\n').trim();
}

export interface PageTextContent {
  page: number;
  text: string;
}

export interface ExtractPdfTextResult {
  fileName: string;
  docKey: string;
  totalPages: number;
  startPage: number;
  endPage: number;
  truncated: boolean;
  pages: PageTextContent[];
}

export async function extractPdfText(
  source: LoadedPdfSource,
  options: {
    password?: string;
    startPage?: number;
    endPage?: number;
    maxChars?: number;
  }
): Promise<ExtractPdfTextResult> {
  return withPdfDocument(source.bytes, options.password, async (doc) => {
    const totalPages = doc.numPages;
    const startPage = Math.max(1, Math.min(options.startPage ?? 1, totalPages));
    const requestedEnd = options.endPage ?? Math.min(totalPages, startPage + 4);
    const endPage = Math.max(startPage, Math.min(requestedEnd, totalPages));
    const maxChars = Math.max(500, Math.min(options.maxChars ?? 16000, 80000));

    const pages: PageTextContent[] = [];
    let usedChars = 0;
    let truncated = false;

    for (let pageNum = startPage; pageNum <= endPage; pageNum++) {
      const page = await doc.getPage(pageNum);
      let text = '';
      try {
        const content = await page.getTextContent();
        text = itemsToLines(content.items as Array<any>);
      } finally {
        page.cleanup();
      }

      if (usedChars + text.length > maxChars) {
        const remaining = maxChars - usedChars;
        if (remaining > 60) {
          pages.push({ page: pageNum, text: text.slice(0, remaining) });
        }
        truncated = true;
        break;
      }

      pages.push({ page: pageNum, text });
      usedChars += text.length;
    }

    return {
      fileName: source.fileName,
      docKey: source.docKey,
      totalPages,
      startPage,
      endPage,
      truncated,
      pages,
    };
  });
}

export interface SearchPageMatch {
  page: number;
  count: number;
  snippets: string[];
}

export interface SearchPdfResult {
  fileName: string;
  docKey: string;
  query: string;
  totalPages: number;
  searchedFrom: number;
  searchedTo: number;
  totalMatches: number;
  matches: SearchPageMatch[];
}

export async function searchPdfText(
  source: LoadedPdfSource,
  options: {
    password?: string;
    query: string;
    caseSensitive?: boolean;
    startPage?: number;
    endPage?: number;
    maxMatches?: number;
  }
): Promise<SearchPdfResult> {
  const query = options.query.trim();
  if (!query) {
    throw new Error('Search query must not be empty / 搜索关键词不能为空');
  }

  return withPdfDocument(source.bytes, options.password, async (doc) => {
    const totalPages = doc.numPages;
    const searchedFrom = Math.max(1, Math.min(options.startPage ?? 1, totalPages));
    const searchedTo = Math.max(
      searchedFrom,
      Math.min(options.endPage ?? totalPages, totalPages)
    );
    const maxMatches = Math.max(1, Math.min(options.maxMatches ?? 30, 100));
    const caseSensitive = options.caseSensitive ?? false;
    const needle = caseSensitive ? query : query.toLowerCase();

    const matches: SearchPageMatch[] = [];
    let totalMatches = 0;

    for (let pageNum = searchedFrom; pageNum <= searchedTo; pageNum++) {
      const page = await doc.getPage(pageNum);
      let text = '';
      try {
        const content = await page.getTextContent();
        text = itemsToLines(content.items as Array<any>).replace(/\s+/g, ' ').trim();
      } finally {
        page.cleanup();
      }

      if (!text) continue;
      const haystack = caseSensitive ? text : text.toLowerCase();
      let idx = haystack.indexOf(needle);
      if (idx === -1) continue;

      let countOnPage = 0;
      const snippets: string[] = [];
      while (idx !== -1) {
        countOnPage++;
        if (snippets.length < 3) {
          const left = Math.max(0, idx - 45);
          const right = Math.min(text.length, idx + query.length + 55);
          const prefix = left > 0 ? '...' : '';
          const suffix = right < text.length ? '...' : '';
          snippets.push(`${prefix}${text.slice(left, right)}${suffix}`);
        }
        idx = haystack.indexOf(needle, idx + Math.max(1, needle.length));
      }

      matches.push({ page: pageNum, count: countOnPage, snippets });
      totalMatches += countOnPage;

      if (matches.length >= maxMatches) {
        break;
      }
    }

    return {
      fileName: source.fileName,
      docKey: source.docKey,
      query,
      totalPages,
      searchedFrom,
      searchedTo,
      totalMatches,
      matches,
    };
  });
}
