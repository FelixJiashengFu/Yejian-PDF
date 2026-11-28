import fs from 'node:fs/promises';
import path from 'node:path';
import type { ServerConfig } from '../config.js';
import { resolveSafeLocalPath, validateRemotePdfUrl } from '../utils/security.js';

export interface PdfSourceInput {
  file_path?: string;
  pdf_url?: string;
  pdf_base64?: string;
  use_sample?: boolean;
}

export interface LoadedPdfSource {
  bytes: Uint8Array;
  fileName: string;
  fileSize: number;
  docKey: string;
  sourceKind: 'file' | 'url' | 'base64' | 'sample';
  resolvedLocation: string;
}

function assertPdfSignature(bytes: Uint8Array, label: string): void {
  if (bytes.byteLength < 8) {
    throw new Error(`Invalid PDF (${label}): file is too small (${bytes.byteLength} bytes)`);
  }
  const head = Buffer.from(bytes.subarray(0, 1024)).toString('latin1');
  if (!head.includes('%PDF-')) {
    throw new Error(
      `Invalid PDF (${label}): missing %PDF- header / 文件不是有效的 PDF 文档`
    );
  }
}

async function fetchPdfWithSafeRedirects(
  initialUrl: string,
  config: ServerConfig,
  maxRedirects = 5
): Promise<{ bytes: Uint8Array; finalUrl: string }> {
  let currentUrl = initialUrl;
  for (let hop = 0; hop <= maxRedirects; hop++) {
    const validated = await validateRemotePdfUrl(currentUrl, config.allowPrivateUrls);
    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort(), 20_000);
    try {
      const response = await fetch(validated.toString(), {
        method: 'GET',
        redirect: 'manual',
        signal: controller.signal,
        headers: {
          Accept: 'application/pdf,application/octet-stream,*/*;q=0.8',
          'User-Agent': 'yejian-pdf-mcp/1.1.0',
        },
      });

      if (response.status >= 300 && response.status < 400) {
        const loc = response.headers.get('location');
        if (!loc) {
          throw new Error(`HTTP ${response.status} redirect without Location header`);
        }
        currentUrl = new URL(loc, validated).toString();
        continue;
      }

      if (!response.ok) {
        throw new Error(`Failed to fetch PDF URL (HTTP ${response.status} ${response.statusText})`);
      }

      const contentLen = response.headers.get('content-length');
      if (contentLen) {
        const declared = Number.parseInt(contentLen, 10);
        if (Number.isFinite(declared) && declared > config.maxPdfBytes) {
          throw new Error(
            `Remote PDF exceeds maxPdfBytes limit (${declared} > ${config.maxPdfBytes})`
          );
        }
      }

      const reader = response.body?.getReader();
      if (!reader) {
        const arr = new Uint8Array(await response.arrayBuffer());
        if (arr.byteLength > config.maxPdfBytes) {
          throw new Error(`Remote PDF exceeds maxPdfBytes limit (${arr.byteLength} bytes)`);
        }
        return { bytes: arr, finalUrl: validated.toString() };
      }

      const chunks: Uint8Array[] = [];
      let total = 0;
      while (true) {
        const { done, value } = await reader.read();
        if (done) break;
        if (value) {
          total += value.byteLength;
          if (total > config.maxPdfBytes) {
            await reader.cancel();
            throw new Error(`Remote PDF exceeds maxPdfBytes limit (${config.maxPdfBytes} bytes)`);
          }
          chunks.push(value);
        }
      }

      const combined = new Uint8Array(total);
      let offset = 0;
      for (const chunk of chunks) {
        combined.set(chunk, offset);
        offset += chunk.byteLength;
      }
      return { bytes: combined, finalUrl: validated.toString() };
    } finally {
      clearTimeout(timer);
    }
  }
  throw new Error('Too many redirects while fetching PDF URL / 获取远程 PDF 时重定向次数过多');
}

export async function loadPdfSource(
  input: PdfSourceInput,
  config: ServerConfig
): Promise<LoadedPdfSource> {
  const providedCount =
    (input.use_sample ? 1 : 0) +
    (input.file_path ? 1 : 0) +
    (input.pdf_url ? 1 : 0) +
    (input.pdf_base64 ? 1 : 0);

  if (providedCount === 0) {
    throw new Error(
      'Provide exactly one PDF source: file_path, pdf_url, pdf_base64, or use_sample=true / 请提供 file_path、pdf_url、pdf_base64 或设置 use_sample=true 打开内置阅读示例'
    );
  }
  if (providedCount > 1) {
    throw new Error(
      'Provide only ONE PDF source among file_path, pdf_url, pdf_base64, and use_sample / 每次仅可指定一种 PDF 来源'
    );
  }

  if (input.use_sample) {
    const buf = await fs.readFile(config.samplePdfPath);
    const bytes = new Uint8Array(buf.buffer, buf.byteOffset, buf.byteLength);
    assertPdfSignature(bytes, 'sample-yejian.pdf');
    const fileName = 'sample-yejian.pdf';
    return {
      bytes,
      fileName,
      fileSize: bytes.byteLength,
      docKey: `${fileName}::${bytes.byteLength}`,
      sourceKind: 'sample',
      resolvedLocation: config.samplePdfPath,
    };
  }

  if (input.file_path) {
    const safePath = await resolveSafeLocalPath(input.file_path, config.allowedDirs);
    const stat = await fs.stat(safePath);
    if (!stat.isFile()) {
      throw new Error(`Target is not a file: ${safePath}`);
    }
    if (stat.size > config.maxPdfBytes) {
      throw new Error(
        `Local PDF exceeds maxPdfBytes limit (${stat.size} > ${config.maxPdfBytes})`
      );
    }
    const buf = await fs.readFile(safePath);
    const bytes = new Uint8Array(buf.buffer, buf.byteOffset, buf.byteLength);
    const fileName = path.basename(safePath);
    assertPdfSignature(bytes, fileName);
    return {
      bytes,
      fileName,
      fileSize: bytes.byteLength,
      docKey: `${fileName}::${bytes.byteLength}`,
      sourceKind: 'file',
      resolvedLocation: safePath,
    };
  }

  if (input.pdf_url) {
    if (!config.allowRemoteUrl) {
      throw new Error(
        'Remote PDF URL loading is disabled (YEJIAN_ALLOW_REMOTE_URL=false) / 已禁用远程 PDF URL 加载'
      );
    }
    const { bytes, finalUrl } = await fetchPdfWithSafeRedirects(input.pdf_url, config);
    const parsed = new URL(finalUrl);
    const rawBase = path.basename(parsed.pathname) || 'remote.pdf';
    const fileName = rawBase.toLowerCase().endsWith('.pdf') ? rawBase : `${rawBase}.pdf`;
    assertPdfSignature(bytes, fileName);
    return {
      bytes,
      fileName,
      fileSize: bytes.byteLength,
      docKey: `${fileName}::${bytes.byteLength}`,
      sourceKind: 'url',
      resolvedLocation: finalUrl,
    };
  }

  // pdf_base64
  const rawBase64 = (input.pdf_base64 || '')
    .trim()
    .replace(/^data:application\/pdf(?:;[^,]*)?;base64,/i, '')
    .replace(/\s+/g, '');
  if (!rawBase64) {
    throw new Error('pdf_base64 is empty / pdf_base64 内容为空');
  }
  const buf = Buffer.from(rawBase64, 'base64');
  if (buf.byteLength > config.maxPdfBytes) {
    throw new Error(`Decoded PDF exceeds maxPdfBytes limit (${buf.byteLength} bytes)`);
  }
  const bytes = new Uint8Array(buf.buffer, buf.byteOffset, buf.byteLength);
  assertPdfSignature(bytes, 'base64.pdf');
  const fileName = 'uploaded-document.pdf';
  return {
    bytes,
    fileName,
    fileSize: bytes.byteLength,
    docKey: `${fileName}::${bytes.byteLength}`,
    sourceKind: 'base64',
    resolvedLocation: 'inline:base64',
  };
}
