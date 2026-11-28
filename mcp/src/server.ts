import { randomUUID } from 'node:crypto';
import fs from 'node:fs/promises';
import path from 'node:path';
import {
  RESOURCE_MIME_TYPE,
  registerAppResource,
  registerAppTool,
} from '@modelcontextprotocol/ext-apps/server';
import { McpServer } from '@modelcontextprotocol/sdk/server/mcp.js';
import { z } from 'zod';
import type { ServerConfig } from './config.js';
import {
  BACKGROUNDS,
  PAPER_INKS,
  recommendThemes,
  resolveBackground,
  resolvePaperInk,
} from './data/presets.js';
import {
  KEYBOARD_SHORTCUTS,
  PRODUCT_SCOPE_LIMITATIONS,
  RELEASE_ASSETS,
  YEJIAN_RELEASE_TAG_URL,
  YEJIAN_REPO_URL,
  YEJIAN_VERSION,
  readProductDoc,
  verifyFileSha256,
} from './data/product-info.js';
import { extractPdfText, getPdfInfo, searchPdfText } from './pdf/engine.js';
import { loadPdfSource, type LoadedPdfSource, type PdfSourceInput } from './pdf/loader.js';
import {
  generateInteractiveReaderHtml,
  renderPdfPage,
  renderThumbnailGrid,
} from './pdf/renderer.js';
import { ReadingMemoryStore } from './storage/reading-memory.js';
import { formatBytes } from './utils/format.js';
import { resolveSafeLocalPath } from './utils/security.js';

const APP_UI_URI = 'ui://yejian-pdf/reader.html';

function textResult(text: string) {
  return {
    content: [{ type: 'text' as const, text }],
  };
}

function errorResult(err: unknown) {
  const message = err instanceof Error ? err.message : String(err);
  return {
    content: [{ type: 'text' as const, text: `Error: ${message}` }],
    isError: true,
  };
}

export function createYejianMcpServer(config: ServerConfig): McpServer {
  const memoryStore = new ReadingMemoryStore(config.dataDir);
  const openDocCache = new Map<string, LoadedPdfSource>();

  const cacheOpenSource = (source: LoadedPdfSource): string => {
    for (const [id, existing] of openDocCache.entries()) {
      if (existing.docKey === source.docKey && existing.resolvedLocation === source.resolvedLocation) {
        return id;
      }
    }
    if (openDocCache.size >= 6) {
      const oldestKey = openDocCache.keys().next().value;
      if (oldestKey) openDocCache.delete(oldestKey);
    }
    const docId = randomUUID();
    openDocCache.set(docId, source);
    return docId;
  };

  const resolveAppSource = async (
    args: PdfSourceInput & { doc_id?: string; file_name?: string }
  ): Promise<LoadedPdfSource> => {
    if (args.doc_id && openDocCache.has(args.doc_id)) {
      return openDocCache.get(args.doc_id)!;
    }
    const source = await loadPdfSource(args, config);
    if (args.file_name && source.sourceKind === 'base64') {
      const safeName = path.basename(args.file_name.trim()) || source.fileName;
      return {
        ...source,
        fileName: safeName,
        docKey: `${safeName}::${source.fileSize}`,
      };
    }
    return source;
  };

  const server = new McpServer({
    name: 'yejian-pdf-mcp',
    version: YEJIAN_VERSION,
  });

  // ---------------------------------------------------------------------------
  // MCP App UI Resource & Sidebar / Aux Pane Entrypoint
  // ---------------------------------------------------------------------------
  registerAppResource(
    server,
    'Yejian PDF Reader UI',
    APP_UI_URI,
    {
      description:
        'Interactive Yejian PDF reader UI with 24 backgrounds, 15 paper-ink themes, thumbnail drawer, local reading memory, and search.',
      _meta: {
        ui: {
          prefersBorder: false,
        },
      },
    },
    async () => {
      const html = await fs.readFile(config.appHtmlPath, 'utf8');
      return {
        contents: [
          {
            uri: APP_UI_URI,
            mimeType: RESOURCE_MIME_TYPE,
            text: html,
            _meta: {
              ui: {
                prefersBorder: false,
              },
            },
          },
        ],
      };
    }
  );

  registerAppTool(
    server,
    'yejian_open_reader',
    {
      title: 'Yejian PDF · 页间 PDF',
      description:
        'Open the interactive Yejian PDF reader panel in Antigravity sidebar, side pane, or inline view with 24 reading backgrounds, 15 paper-ink themes, thumbnails, and reading memory. 打开交互式「页间 PDF」阅读器面板（支持侧边栏常驻入口、内置示例或指定本地 PDF）。',
      inputSchema: {
        file_path: z
          .string()
          .optional()
          .describe('Optional local PDF file path to open / 可选要打开的本地 PDF 路径'),
        use_sample: z
          .boolean()
          .optional()
          .describe('Open built-in Yejian sample PDF when file_path is omitted / 是否打开内置示例 PDF'),
        page: z
          .number()
          .int()
          .min(1)
          .optional()
          .describe('Optional initial 1-based page number / 可选初始页码'),
        background: z
          .string()
          .optional()
          .describe('Optional initial background ID or Chinese name / 可选初始阅读背景'),
        paper_ink: z
          .string()
          .optional()
          .describe('Optional initial paper-ink ID or Chinese name / 可选初始页面纸墨'),
        zoom: z
          .number()
          .int()
          .min(50)
          .max(250)
          .optional()
          .describe('Optional initial zoom 50-250% / 可选初始缩放比例'),
      },
      _meta: {
        ui: {
          resourceUri: APP_UI_URI,
        },
        'com.google.antigravity/ui': {
          entrypoints: [
            { type: 'aux_pane', title: '页间 PDF' },
            { type: 'global', title: '页间 PDF' },
          ],
        },
      },
      annotations: {
        readOnlyHint: true,
        destructiveHint: false,
        idempotentHint: true,
        openWorldHint: false,
      },
    },
    async (args) => {
      try {
        const input = args ?? {};
        const prefs = await memoryStore.getPreferences();
        const recent = await memoryStore.listDocuments();
        const resolvedBg = input.background
          ? resolveBackground(input.background)?.id ?? prefs.background
          : prefs.background;
        const resolvedInk = input.paper_ink
          ? resolvePaperInk(input.paper_ink).id
          : prefs.paperInk;

        const targetLabel = input.file_path
          ? path.basename(input.file_path)
          : 'sample-yejian.pdf（内置阅读示例）';

        return {
          content: [
            {
              type: 'text' as const,
              text: `已打开「页间 PDF」交互阅读器：${targetLabel}（背景: ${resolvedBg}，纸墨: ${resolvedInk}，最近记忆文档: ${recent.length} 份）。`,
            },
          ],
          structuredContent: {
            initialFilePath: input.file_path || '',
            initialUseSample: input.use_sample ?? !input.file_path,
            initialPage: input.page ?? null,
            initialBackground: resolvedBg,
            initialPaperInk: resolvedInk,
            initialZoom: input.zoom ?? prefs.zoom,
            recentCount: recent.length,
          },
        };
      } catch (err) {
        return errorResult(err);
      }
    }
  );

  // ---------------------------------------------------------------------------
  // 1. yejian_list_themes
  // ---------------------------------------------------------------------------
  server.registerTool(
    'yejian_list_themes',
    {
      title: 'List Yejian Backgrounds & Paper-Ink Themes / 列出阅读背景与纸墨配色',
      description:
        'List all 24 reading backgrounds (solid/gradient/texture/atmosphere) and 15 paper-ink themes (360 preset combinations) with optional scenario recommendations. 列出页间 PDF 全部 24 种阅读背景与 15 种页面纸墨配色（360 种预设搭配）及场景推荐。',
      inputSchema: {
        group: z
          .enum(['all', 'solid', 'gradient', 'texture', 'atmosphere'])
          .optional()
          .describe('Filter backgrounds by group: all, solid, gradient, texture, atmosphere / 按背景分组筛选'),
        polarity: z
          .enum(['all', 'light', 'dark'])
          .optional()
          .describe('Filter presets by light or dark tone / 按浅色或深色筛选'),
        scenario: z
          .string()
          .optional()
          .describe('Optional reading scenario keyword e.g. night, chart, study, parchment / 可选阅读场景关键词'),
      },
      annotations: {
        readOnlyHint: true,
        destructiveHint: false,
        idempotentHint: true,
        openWorldHint: false,
      },
    },
    async (args) => {
      try {
        const group = args.group ?? 'all';
        const polarity = args.polarity ?? 'all';

        const bgs = BACKGROUNDS.filter(
          (b) =>
            (group === 'all' || b.group === group) &&
            (polarity === 'all' || b.polarity === polarity)
        );
        const inks = PAPER_INKS.filter(
          (p) => polarity === 'all' || p.polarity === polarity
        );
        const recs = recommendThemes(args.scenario);

        return textResult(
          JSON.stringify(
            {
              summary: {
                totalBackgrounds: BACKGROUNDS.length,
                totalPaperInks: PAPER_INKS.length,
                presetCombinations: BACKGROUNDS.length * PAPER_INKS.length,
                note: '360 represents 24 backgrounds x 15 paper-ink combinations; custom backgrounds (0-60% dim, 0-16px blur) and custom paper/ink hex colors are also supported.',
              },
              backgrounds: bgs.map((b) => ({
                id: b.id,
                nameZh: b.nameZh,
                nameEn: b.nameEn,
                group: b.group,
                groupZh: b.groupZh,
                polarity: b.polarity,
                baseColor: b.baseColor,
                descriptionZh: b.descriptionZh,
                descriptionEn: b.descriptionEn,
              })),
              paperInks: inks.map((p) => ({
                id: p.id,
                nameZh: p.nameZh,
                nameEn: p.nameEn,
                mode: p.mode,
                polarity: p.polarity,
                paperColor: p.paperColor,
                inkColor: p.inkColor,
                descriptionZh: p.descriptionZh,
                descriptionEn: p.descriptionEn,
                caveatZh: p.caveatZh,
              })),
              recommendations: recs,
            },
            null,
            2
          )
        );
      } catch (err) {
        return errorResult(err);
      }
    }
  );

  // ---------------------------------------------------------------------------
  // 2. yejian_get_product_info
  // ---------------------------------------------------------------------------
  server.registerTool(
    'yejian_get_product_info',
    {
      title: 'Get Yejian PDF Product Info & Verify Installer / 获取产品信息与校验安装包',
      description:
        'Get Yejian PDF v1.1.0 overview, Windows/Mac download URLs, exact file sizes, SHA-256 checksums, keyboard shortcuts, and scope boundaries; optionally verify a local installer file against official SHA-256 checksums. 获取页间 PDF 1.1.0 产品介绍、下载地址、SHA-256 校验值、快捷键与功能边界，或校验本地安装包。',
      inputSchema: {
        section: z
          .enum(['all', 'downloads', 'shortcuts', 'features', 'limitations'])
          .optional()
          .describe('Information section to return / 要返回的产品信息板块'),
        verify_file_path: z
          .string()
          .optional()
          .describe('Optional local installer/file path to compute and compare SHA-256 checksum / 可选本地安装包路径，计算并比对官方 SHA-256'),
      },
      annotations: {
        readOnlyHint: true,
        destructiveHint: false,
        idempotentHint: true,
        openWorldHint: false,
      },
    },
    async (args) => {
      try {
        const section = args.section ?? 'all';
        const payload: Record<string, unknown> = {
          product: 'Yejian PDF (页间 PDF)',
          version: YEJIAN_VERSION,
          repository: YEJIAN_REPO_URL,
          releaseUrl: YEJIAN_RELEASE_TAG_URL,
        };

        if (section === 'all' || section === 'downloads') {
          payload.downloads = RELEASE_ASSETS;
        }
        if (section === 'all' || section === 'shortcuts') {
          payload.shortcuts = KEYBOARD_SHORTCUTS;
        }
        if (section === 'all' || section === 'features') {
          payload.features = PRODUCT_SCOPE_LIMITATIONS.includedZh;
        }
        if (section === 'all' || section === 'limitations') {
          payload.limitations = PRODUCT_SCOPE_LIMITATIONS.notIncludedInDesktop110Zh;
        }

        if (args.verify_file_path) {
          const safePath = await resolveSafeLocalPath(
            args.verify_file_path,
            config.allowedDirs
          );
          payload.verification = await verifyFileSha256(safePath);
        }

        return textResult(JSON.stringify(payload, null, 2));
      } catch (err) {
        return errorResult(err);
      }
    }
  );

  // ---------------------------------------------------------------------------
  // 3. yejian_pdf_info
  // ---------------------------------------------------------------------------
  server.registerTool(
    'yejian_pdf_info',
    {
      title: 'Inspect PDF Metadata & Outline / 查看 PDF 元信息与目录',
      description:
        'Open a PDF locally via PDF.js and return page count, document metadata, page dimensions, bookmark outline, and saved reading memory if present. Pass exactly one of file_path, pdf_url, pdf_base64, or use_sample=true. 本地解析 PDF，返回页数、元信息、首页尺寸、书签目录及已保存的阅读记忆。',
      inputSchema: {
        file_path: z.string().optional().describe('Local PDF file path / 本地 PDF 文件路径'),
        pdf_url: z.string().optional().describe('Public http/https URL of a PDF / 公开 PDF 链接'),
        pdf_base64: z.string().optional().describe('Base64-encoded PDF bytes / Base64 编码的 PDF 内容'),
        use_sample: z.boolean().optional().describe('Set true to open built-in Yejian sample PDF / 设为 true 打开内置阅读示例'),
        password: z.string().optional().describe('Password for encrypted PDF (never bypassed) / 加密 PDF 的打开密码'),
        include_outline: z.boolean().optional().describe('Include bookmark outline tree (default true) / 是否返回书签目录'),
      },
      annotations: {
        readOnlyHint: true,
        destructiveHint: false,
        idempotentHint: true,
        openWorldHint: true,
      },
    },
    async (args) => {
      try {
        const source = await loadPdfSource(args, config);
        const info = await getPdfInfo(source, args.password, args.include_outline ?? true);
        const savedMemory = await memoryStore.getDocument(info.docKey);
        return textResult(
          JSON.stringify(
            {
              ...info,
              fileSizeFormatted: formatBytes(info.fileSizeBytes),
              savedMemory,
            },
            null,
            2
          )
        );
      } catch (err) {
        return errorResult(err);
      }
    }
  );

  // ---------------------------------------------------------------------------
  // 4. yejian_read_pages
  // ---------------------------------------------------------------------------
  server.registerTool(
    'yejian_read_pages',
    {
      title: 'Read PDF Page Text / 提取 PDF 页面文本',
      description:
        'Extract clean line-ordered text from a range of PDF pages using local PDF.js parsing, optionally updating local reading progress memory. 使用本地 PDF.js 提取指定页码范围的文本内容，可选自动保存阅读页码记忆。',
      inputSchema: {
        file_path: z.string().optional().describe('Local PDF file path / 本地 PDF 文件路径'),
        pdf_url: z.string().optional().describe('Public http/https URL of a PDF / 公开 PDF 链接'),
        pdf_base64: z.string().optional().describe('Base64-encoded PDF bytes / Base64 编码的 PDF 内容'),
        use_sample: z.boolean().optional().describe('Set true to open built-in Yejian sample PDF / 设为 true 打开内置示例'),
        password: z.string().optional().describe('Password for encrypted PDF / 加密 PDF 密码'),
        start_page: z.number().int().min(1).optional().describe('1-based start page (default 1) / 起始页码（从 1 开始）'),
        end_page: z.number().int().min(1).optional().describe('1-based end page (default start_page+4) / 结束页码'),
        max_chars: z.number().int().min(500).max(80000).optional().describe('Maximum extracted characters (default 16000) / 最大输出字符数'),
        save_progress: z.boolean().optional().describe('Save last read page into local reading memory (default false) / 是否将当前结束页写入本机阅读记忆'),
      },
      annotations: {
        readOnlyHint: false,
        destructiveHint: false,
        idempotentHint: true,
        openWorldHint: true,
      },
    },
    async (args) => {
      try {
        const source = await loadPdfSource(args, config);
        const result = await extractPdfText(source, {
          password: args.password,
          startPage: args.start_page,
          endPage: args.end_page,
          maxChars: args.max_chars,
        });

        if (args.save_progress && result.pages.length > 0) {
          const lastRead = result.pages[result.pages.length - 1].page;
          await memoryStore.saveDocument(result.docKey, {
            fileName: source.fileName,
            fileSizeBytes: source.fileSize,
            lastPage: lastRead,
            totalPages: result.totalPages,
          });
        }

        const header = [
          `File: ${result.fileName} (${result.docKey})`,
          `Pages: ${result.startPage}-${result.endPage} / ${result.totalPages}`,
          result.truncated ? 'Note: Output truncated due to max_chars budget.' : null,
        ]
          .filter(Boolean)
          .join(' | ');

        const body = result.pages
          .map((p) => `--- Page ${p.page} ---\n${p.text || '(No selectable text on this page)'}`)
          .join('\n\n');

        return textResult(`${header}\n\n${body}`);
      } catch (err) {
        return errorResult(err);
      }
    }
  );

  // ---------------------------------------------------------------------------
  // 5. yejian_search_pdf
  // ---------------------------------------------------------------------------
  server.registerTool(
    'yejian_search_pdf',
    {
      title: 'Search Text Inside PDF / 搜索 PDF 内文关键词',
      description:
        'Search for keywords across PDF pages locally and return matching page numbers and context snippets. 本地检索 PDF 全文或指定页码范围，返回命中页码与上下文片段。',
      inputSchema: {
        file_path: z.string().optional().describe('Local PDF file path / 本地 PDF 文件路径'),
        pdf_url: z.string().optional().describe('Public http/https URL of a PDF / 公开 PDF 链接'),
        pdf_base64: z.string().optional().describe('Base64-encoded PDF bytes / Base64 编码的 PDF 内容'),
        use_sample: z.boolean().optional().describe('Set true to open built-in Yejian sample PDF / 设为 true 打开内置示例'),
        password: z.string().optional().describe('Password for encrypted PDF / 加密 PDF 密码'),
        query: z.string().min(1).describe('Keyword or phrase to search / 要搜索的关键词或短语'),
        case_sensitive: z.boolean().optional().describe('Case-sensitive search (default false) / 是否区分大小写'),
        start_page: z.number().int().min(1).optional().describe('1-based start page / 起始页码'),
        end_page: z.number().int().min(1).optional().describe('1-based end page / 结束页码'),
        max_matches: z.number().int().min(1).max(100).optional().describe('Maximum matched pages to return (default 30) / 最大返回命中页数'),
      },
      annotations: {
        readOnlyHint: true,
        destructiveHint: false,
        idempotentHint: true,
        openWorldHint: true,
      },
    },
    async (args) => {
      try {
        const source = await loadPdfSource(args, config);
        const searchResult = await searchPdfText(source, {
          password: args.password,
          query: args.query,
          caseSensitive: args.case_sensitive,
          startPage: args.start_page,
          endPage: args.end_page,
          maxMatches: args.max_matches,
        });
        return textResult(JSON.stringify(searchResult, null, 2));
      } catch (err) {
        return errorResult(err);
      }
    }
  );

  // ---------------------------------------------------------------------------
  // 6. yejian_render_page
  // ---------------------------------------------------------------------------
  server.registerTool(
    'yejian_render_page',
    {
      title: 'Render PDF Page with Yejian Theme / 用页间背景与纸墨渲染单页',
      description:
        'Render a PDF page to an image (or save to output_path) with any of Yejian PDF 24 reading backgrounds, 15 paper-ink themes or custom hex colors, zoom 50-250%, and background dimming/blur. 按页间 24 种阅读背景、15 种纸墨配色（或自定义颜色）与 50%-250% 缩放渲染 PDF 单页为图片。',
      inputSchema: {
        file_path: z.string().optional().describe('Local PDF file path / 本地 PDF 文件路径'),
        pdf_url: z.string().optional().describe('Public http/https URL of a PDF / 公开 PDF 链接'),
        pdf_base64: z.string().optional().describe('Base64-encoded PDF bytes / Base64 编码的 PDF 内容'),
        use_sample: z.boolean().optional().describe('Set true to open built-in Yejian sample PDF / 设为 true 打开内置示例'),
        password: z.string().optional().describe('Password for encrypted PDF / 加密 PDF 密码'),
        page: z.number().int().min(1).optional().describe('1-based page number (default 1) / 要渲染的页码'),
        zoom: z.number().int().min(50).max(250).optional().describe('Zoom percentage 50-250 (default 100) / 缩放比例 50-250'),
        background: z.string().optional().describe('Background ID/Chinese name (24 presets e.g. rice_paper, starry_sky, 星空, or "none") / 阅读背景 ID 或中文名'),
        paper_ink: z.string().optional().describe('Paper-ink ID/Chinese name (15 presets e.g. original, night, parchment, 羊皮纸, or "custom") / 纸墨 ID 或中文名'),
        custom_paper_color: z.string().optional().describe('Custom paper hex color e.g. #FAF3E0 (when paper_ink=custom) / 自定义纸张十六进制颜色'),
        custom_ink_color: z.string().optional().describe('Custom ink hex color e.g. #2B2118 (when paper_ink=custom) / 自定义文字十六进制颜色'),
        dim_percent: z.number().min(0).max(60).optional().describe('Background dimming 0-60% (default 0) / 背景暗度 0-60%'),
        blur_px: z.number().min(0).max(16).optional().describe('Background blur 0-16 px (default 0) / 背景虚化 0-16 像素'),
        include_scene: z.boolean().optional().describe('Wrap page inside Yejian background scene (default true) / 是否渲染带背景氛围的阅读场景（默认 true）'),
        format: z.enum(['png', 'jpeg', 'webp']).optional().describe('Output image format (default png) / 输出图片格式'),
        output_path: z.string().optional().describe('Optional local file path to save the rendered image instead of returning inline base64 / 可选本地保存路径'),
        save_progress: z.boolean().optional().describe('Save page and appearance to local reading memory (default false) / 是否同步保存阅读位置与外观偏好'),
      },
      annotations: {
        readOnlyHint: false,
        destructiveHint: false,
        idempotentHint: true,
        openWorldHint: true,
      },
    },
    async (args) => {
      try {
        const source = await loadPdfSource(args, config);
        const rendered = await renderPdfPage(source, {
          password: args.password,
          page: args.page,
          zoom: args.zoom,
          background: args.background,
          paperInk: args.paper_ink,
          customPaperColor: args.custom_paper_color,
          customInkColor: args.custom_ink_color,
          dimPercent: args.dim_percent,
          blurPx: args.blur_px,
          includeScene: args.include_scene,
          format: args.format,
        });

        if (args.save_progress) {
          await memoryStore.saveDocument(source.docKey, {
            fileName: source.fileName,
            fileSizeBytes: source.fileSize,
            lastPage: rendered.page,
            totalPages: rendered.totalPages,
            zoom: rendered.zoom,
            background: rendered.backgroundUsed?.id ?? 'none',
            paperInk: rendered.paperInkUsed.id,
            customPaperColor: args.custom_paper_color,
            customInkColor: args.custom_ink_color,
          });
        }

        const summary = [
          `Rendered ${source.fileName} page ${rendered.page}/${rendered.totalPages}`,
          `size=${rendered.width}x${rendered.height}`,
          `zoom=${rendered.zoom}%`,
          `background=${rendered.backgroundUsed ? `${rendered.backgroundUsed.id}(${rendered.backgroundUsed.nameZh})` : 'none'}`,
          `paperInk=${rendered.paperInkUsed.id}(${rendered.paperInkUsed.nameZh})`,
          `bytes=${formatBytes(rendered.buffer.byteLength)}`,
        ].join(', ');

        if (args.output_path) {
          const safeOut = await resolveSafeLocalPath(args.output_path, config.allowedDirs);
          await fs.mkdir(path.dirname(safeOut), { recursive: true });
          await fs.writeFile(safeOut, rendered.buffer);
          return textResult(`${summary}\nSaved to: ${safeOut}`);
        }

        return {
          content: [
            { type: 'text' as const, text: summary },
            {
              type: 'image' as const,
              data: rendered.buffer.toString('base64'),
              mimeType: rendered.mimeType,
            },
          ],
        };
      } catch (err) {
        return errorResult(err);
      }
    }
  );

  // ---------------------------------------------------------------------------
  // 7. yejian_render_thumbnails
  // ---------------------------------------------------------------------------
  server.registerTool(
    'yejian_render_thumbnails',
    {
      title: 'Render PDF Page Thumbnail Grid / 渲染逐页缩略图目录',
      description:
        'Render a visual page thumbnail contact sheet (like Yejian PDF T shortcut) for up to 16 pages with background and paper-ink theme applied. 生成类似页间“T 页面目录”的逐页缩略图网格总览。',
      inputSchema: {
        file_path: z.string().optional().describe('Local PDF file path / 本地 PDF 文件路径'),
        pdf_url: z.string().optional().describe('Public http/https URL of a PDF / 公开 PDF 链接'),
        pdf_base64: z.string().optional().describe('Base64-encoded PDF bytes / Base64 编码的 PDF 内容'),
        use_sample: z.boolean().optional().describe('Set true to open built-in Yejian sample PDF / 设为 true 打开内置示例'),
        password: z.string().optional().describe('Password for encrypted PDF / 加密 PDF 密码'),
        start_page: z.number().int().min(1).optional().describe('1-based start page (default 1) / 起始页码'),
        end_page: z.number().int().min(1).optional().describe('1-based end page (max 16 pages per grid) / 结束页码（单次最多 16 页）'),
        columns: z.number().int().min(2).max(4).optional().describe('Grid columns 2-4 (default 3) / 缩略图列数 2-4'),
        background: z.string().optional().describe('Background ID or Chinese name / 阅读背景 ID 或中文名'),
        paper_ink: z.string().optional().describe('Paper-ink ID or Chinese name / 纸墨 ID 或中文名'),
        format: z.enum(['png', 'jpeg', 'webp']).optional().describe('Output image format (default png) / 输出图片格式'),
        output_path: z.string().optional().describe('Optional local file path to save thumbnail grid image / 可选本地保存路径'),
      },
      annotations: {
        readOnlyHint: true,
        destructiveHint: false,
        idempotentHint: true,
        openWorldHint: true,
      },
    },
    async (args) => {
      try {
        const source = await loadPdfSource(args, config);
        const grid = await renderThumbnailGrid(source, {
          password: args.password,
          startPage: args.start_page,
          endPage: args.end_page,
          columns: args.columns,
          background: args.background,
          paperInk: args.paper_ink,
          format: args.format,
        });

        const summary = `Thumbnail grid for ${source.fileName}: pages ${grid.startPage}-${grid.endPage} of ${grid.totalPages} (${grid.width}x${grid.height}, ${formatBytes(grid.buffer.byteLength)})`;

        if (args.output_path) {
          const safeOut = await resolveSafeLocalPath(args.output_path, config.allowedDirs);
          await fs.mkdir(path.dirname(safeOut), { recursive: true });
          await fs.writeFile(safeOut, grid.buffer);
          return textResult(`${summary}\nSaved to: ${safeOut}`);
        }

        return {
          content: [
            { type: 'text' as const, text: summary },
            {
              type: 'image' as const,
              data: grid.buffer.toString('base64'),
              mimeType: grid.mimeType,
            },
          ],
        };
      } catch (err) {
        return errorResult(err);
      }
    }
  );

  // ---------------------------------------------------------------------------
  // 8. yejian_reading_memory
  // ---------------------------------------------------------------------------
  server.registerTool(
    'yejian_reading_memory',
    {
      title: 'Manage Local Reading Memory & Preferences / 管理本机阅读记忆与外观偏好',
      description:
        'Get, save, list, or delete local reading progress (last page, zoom, background, paper-ink, note) keyed by fileName::fileSize, or update default appearance preferences. 管理本机阅读页码记忆与默认背景/纸墨/缩放偏好。',
      inputSchema: {
        action: z
          .enum(['get', 'save', 'list', 'delete', 'get_preferences', 'save_preferences'])
          .describe('Memory action to perform / 操作类型'),
        doc_key: z.string().optional().describe('Document key (fileName::fileSizeBytes), or pass file_name + file_size_bytes / 文档唯一键'),
        file_name: z.string().optional().describe('File name used with file_size_bytes when doc_key is omitted / 文件名'),
        file_size_bytes: z.number().int().min(0).optional().describe('File size in bytes / 文件精确字节数'),
        last_page: z.number().int().min(1).optional().describe('Last read 1-based page number / 上次阅读页码'),
        total_pages: z.number().int().min(1).optional().describe('Total document pages / 文档总页数'),
        scroll_ratio: z.number().min(0).max(1).optional().describe('Relative vertical offset inside page (0.0-1.0) / 页内相对位置 0.0-1.0'),
        zoom: z.number().int().min(50).max(250).optional().describe('Preferred zoom 50-250% / 缩放比例'),
        background: z.string().optional().describe('Background ID or Chinese name / 阅读背景'),
        paper_ink: z.string().optional().describe('Paper-ink ID or Chinese name / 页面纸墨'),
        custom_paper_color: z.string().optional().describe('Custom paper hex color / 自定义纸张颜色'),
        custom_ink_color: z.string().optional().describe('Custom ink hex color / 自定义文字颜色'),
        dim_percent: z.number().min(0).max(60).optional().describe('Background dimming 0-60% (for preferences) / 背景暗度'),
        blur_px: z.number().min(0).max(16).optional().describe('Background blur 0-16px (for preferences) / 背景虚化'),
        note: z.string().optional().describe('Optional short reading note / 可选阅读备注'),
      },
      annotations: {
        readOnlyHint: false,
        destructiveHint: false,
        idempotentHint: true,
        openWorldHint: false,
      },
    },
    async (args) => {
      try {
        const resolveDocKey = (): string => {
          if (args.doc_key?.trim()) return args.doc_key.trim();
          if (args.file_name?.trim() && args.file_size_bytes !== undefined) {
            return `${args.file_name.trim()}::${args.file_size_bytes}`;
          }
          throw new Error(
            'Provide doc_key or both file_name and file_size_bytes / 请提供 doc_key，或同时提供 file_name 与 file_size_bytes'
          );
        };

        const normalizedBg = args.background
          ? resolveBackground(args.background)?.id ?? 'none'
          : undefined;
        const normalizedInk = args.paper_ink
          ? resolvePaperInk(
              args.paper_ink,
              args.custom_paper_color,
              args.custom_ink_color
            ).id
          : undefined;

        switch (args.action) {
          case 'list': {
            const docs = await memoryStore.listDocuments();
            const prefs = await memoryStore.getPreferences();
            return textResult(
              JSON.stringify(
                { storagePath: memoryStore.storagePath, preferences: prefs, documents: docs },
                null,
                2
              )
            );
          }
          case 'get': {
            const key = resolveDocKey();
            const doc = await memoryStore.getDocument(key);
            return textResult(JSON.stringify({ docKey: key, found: doc !== null, document: doc }, null, 2));
          }
          case 'save': {
            const key = resolveDocKey();
            const saved = await memoryStore.saveDocument(key, {
              fileName: args.file_name,
              fileSizeBytes: args.file_size_bytes,
              lastPage: args.last_page,
              totalPages: args.total_pages,
              scrollRatio: args.scroll_ratio,
              zoom: args.zoom,
              background: normalizedBg,
              paperInk: normalizedInk,
              customPaperColor: args.custom_paper_color,
              customInkColor: args.custom_ink_color,
              note: args.note,
            });
            return textResult(JSON.stringify({ saved: true, document: saved }, null, 2));
          }
          case 'delete': {
            const key = resolveDocKey();
            const deleted = await memoryStore.deleteDocument(key);
            return textResult(JSON.stringify({ docKey: key, deleted }, null, 2));
          }
          case 'get_preferences': {
            const prefs = await memoryStore.getPreferences();
            return textResult(JSON.stringify({ storagePath: memoryStore.storagePath, preferences: prefs }, null, 2));
          }
          case 'save_preferences': {
            const prefs = await memoryStore.savePreferences({
              background: normalizedBg,
              paperInk: normalizedInk,
              zoom: args.zoom,
              dimPercent: args.dim_percent,
              blurPx: args.blur_px,
              customPaperColor: args.custom_paper_color,
              customInkColor: args.custom_ink_color,
            });
            return textResult(JSON.stringify({ saved: true, preferences: prefs }, null, 2));
          }
        }
      } catch (err) {
        return errorResult(err);
      }
    }
  );

  // ---------------------------------------------------------------------------
  // 9. yejian_export_reader_html
  // ---------------------------------------------------------------------------
  server.registerTool(
    'yejian_export_reader_html',
    {
      title: 'Export Offline Interactive Yejian HTML Reader / 导出离线交互式页间 HTML 阅读页',
      description:
        'Generate a self-contained, zero-network offline HTML reader preview for selected PDF pages featuring all 24 backgrounds, 15 paper-inks, B drawer, F fullscreen, and 50-250% zoom. 生成可离线打开的单文件 HTML 交互阅读预览，内置 24 种背景、15 种纸墨切换与快捷键。',
      inputSchema: {
        file_path: z.string().optional().describe('Local PDF file path / 本地 PDF 文件路径'),
        pdf_url: z.string().optional().describe('Public http/https URL of a PDF / 公开 PDF 链接'),
        pdf_base64: z.string().optional().describe('Base64-encoded PDF bytes / Base64 编码的 PDF 内容'),
        use_sample: z.boolean().optional().describe('Set true to open built-in Yejian sample PDF / 设为 true 打开内置示例'),
        password: z.string().optional().describe('Password for encrypted PDF / 加密 PDF 密码'),
        start_page: z.number().int().min(1).optional().describe('1-based start page (default 1) / 起始页码'),
        end_page: z.number().int().min(1).optional().describe('1-based end page (max 12 pages) / 结束页码（最多 12 页）'),
        background: z.string().optional().describe('Initial background ID or Chinese name / 初始背景'),
        paper_ink: z.string().optional().describe('Initial paper-ink ID or Chinese name / 初始纸墨'),
        zoom: z.number().int().min(50).max(250).optional().describe('Initial zoom 50-250 (default 100) / 初始缩放'),
        output_path: z.string().optional().describe('Optional local .html path to write file / 可选本地 .html 保存路径'),
      },
      annotations: {
        readOnlyHint: false,
        destructiveHint: false,
        idempotentHint: true,
        openWorldHint: true,
      },
    },
    async (args) => {
      try {
        const source = await loadPdfSource(args, config);
        const exported = await generateInteractiveReaderHtml(source, {
          password: args.password,
          startPage: args.start_page,
          endPage: args.end_page,
          background: args.background,
          paperInk: args.paper_ink,
          zoom: args.zoom,
        });

        if (args.output_path) {
          const safeOut = await resolveSafeLocalPath(args.output_path, config.allowedDirs);
          await fs.mkdir(path.dirname(safeOut), { recursive: true });
          await fs.writeFile(safeOut, exported.html, 'utf8');
          return textResult(
            `Exported interactive Yejian HTML reader for ${source.fileName} (pages ${exported.startPage}-${exported.endPage}/${exported.totalPages}, ${formatBytes(Buffer.byteLength(exported.html, 'utf8'))}) to: ${safeOut}`
          );
        }

        return textResult(exported.html);
      } catch (err) {
        return errorResult(err);
      }
    }
  );

  // ---------------------------------------------------------------------------
  // App-only Tools (hidden from model, callable by Yejian PDF UI via app.callServerTool)
  // ---------------------------------------------------------------------------
  registerAppTool(
    server,
    'yejian_app_bootstrap',
    {
      title: 'App Bootstrap',
      description: 'Load saved preferences and recent reading memory for the Yejian PDF UI.',
      inputSchema: {},
      _meta: {
        ui: {
          resourceUri: APP_UI_URI,
          visibility: ['app'],
        },
      },
    },
    async () => {
      try {
        const preferences = await memoryStore.getPreferences();
        const recentDocs = await memoryStore.listDocuments();
        return {
          content: [{ type: 'text' as const, text: 'ok' }],
          structuredContent: { preferences, recentDocs },
        };
      } catch (err) {
        return errorResult(err);
      }
    }
  );

  registerAppTool(
    server,
    'yejian_app_open_pdf',
    {
      title: 'App Open PDF',
      description: 'Open and cache a PDF source for interactive Yejian UI reading.',
      inputSchema: {
        file_path: z.string().optional().describe('Local PDF path'),
        pdf_base64: z.string().optional().describe('Base64 PDF bytes'),
        file_name: z.string().optional().describe('Original file name for uploaded PDF'),
        use_sample: z.boolean().optional().describe('Open built-in sample PDF'),
        password: z.string().optional().describe('Optional PDF password'),
      },
      _meta: {
        ui: {
          resourceUri: APP_UI_URI,
          visibility: ['app'],
        },
      },
    },
    async (args) => {
      try {
        const input = args ?? {};
        const source = await resolveAppSource(input);
        const info = await getPdfInfo(source, input.password, true);
        const docId = cacheOpenSource(source);
        const savedMemory = await memoryStore.getDocument(info.docKey);
        return {
          content: [{ type: 'text' as const, text: `Opened ${info.fileName}` }],
          structuredContent: {
            docId,
            docKey: info.docKey,
            fileName: info.fileName,
            fileSizeBytes: info.fileSizeBytes,
            pageCount: info.pageCount,
            metadata: info.metadata,
            outline: info.outline,
            savedMemory,
          },
        };
      } catch (err) {
        return errorResult(err);
      }
    }
  );

  registerAppTool(
    server,
    'yejian_app_render_page',
    {
      title: 'App Render Page',
      description: 'Render a single PDF page in original color for client-side instant paper-ink theming.',
      inputSchema: {
        doc_id: z.string().optional().describe('Cached open document ID'),
        file_path: z.string().optional().describe('Fallback local PDF path'),
        use_sample: z.boolean().optional().describe('Fallback sample PDF'),
        password: z.string().optional().describe('Optional PDF password'),
        page: z.number().int().min(1).describe('1-based page number'),
        zoom: z.number().int().min(50).max(250).optional().describe('Render zoom scale'),
        format: z.enum(['png', 'jpeg', 'webp']).optional().describe('Output image format'),
      },
      _meta: {
        ui: {
          resourceUri: APP_UI_URI,
          visibility: ['app'],
        },
      },
    },
    async (args) => {
      try {
        const source = await resolveAppSource(args);
        const rendered = await renderPdfPage(source, {
          password: args.password,
          page: args.page,
          zoom: args.zoom ?? 120,
          paperInk: 'original',
          includeScene: false,
          format: args.format ?? 'png',
        });
        const dataUrl = `data:${rendered.mimeType};base64,${rendered.buffer.toString('base64')}`;
        return {
          content: [{ type: 'text' as const, text: `Page ${rendered.page}/${rendered.totalPages}` }],
          structuredContent: {
            page: rendered.page,
            totalPages: rendered.totalPages,
            width: rendered.width,
            height: rendered.height,
            mimeType: rendered.mimeType,
            dataUrl,
          },
        };
      } catch (err) {
        return errorResult(err);
      }
    }
  );

  registerAppTool(
    server,
    'yejian_app_thumbnails',
    {
      title: 'App Thumbnails',
      description: 'Render individual page thumbnails for the Yejian thumbnail drawer.',
      inputSchema: {
        doc_id: z.string().optional().describe('Cached open document ID'),
        file_path: z.string().optional().describe('Fallback local PDF path'),
        use_sample: z.boolean().optional().describe('Fallback sample PDF'),
        password: z.string().optional().describe('Optional PDF password'),
        start_page: z.number().int().min(1).optional().describe('Start page'),
        end_page: z.number().int().min(1).optional().describe('End page'),
      },
      _meta: {
        ui: {
          resourceUri: APP_UI_URI,
          visibility: ['app'],
        },
      },
    },
    async (args) => {
      try {
        const input = args ?? {};
        const source = await resolveAppSource(input);
        const info = await getPdfInfo(source, input.password, false);
        const start = Math.max(1, Math.min(input.start_page ?? 1, info.pageCount));
        const end = Math.max(
          start,
          Math.min(input.end_page ?? Math.min(info.pageCount, start + 11), start + 11, info.pageCount)
        );

        const thumbnails: Array<{ page: number; dataUrl: string }> = [];
        for (let p = start; p <= end; p++) {
          const r = await renderPdfPage(source, {
            password: input.password,
            page: p,
            zoom: 50,
            paperInk: 'original',
            includeScene: false,
            format: 'jpeg',
          });
          thumbnails.push({
            page: p,
            dataUrl: `data:${r.mimeType};base64,${r.buffer.toString('base64')}`,
          });
        }

        return {
          content: [{ type: 'text' as const, text: `Thumbnails ${start}-${end}` }],
          structuredContent: {
            startPage: start,
            endPage: end,
            totalPages: info.pageCount,
            thumbnails,
          },
        };
      } catch (err) {
        return errorResult(err);
      }
    }
  );

  registerAppTool(
    server,
    'yejian_app_search',
    {
      title: 'App Search PDF',
      description: 'Search text inside the active PDF for the Yejian UI.',
      inputSchema: {
        doc_id: z.string().optional().describe('Cached open document ID'),
        file_path: z.string().optional().describe('Fallback local PDF path'),
        use_sample: z.boolean().optional().describe('Fallback sample PDF'),
        password: z.string().optional().describe('Optional PDF password'),
        query: z.string().min(1).describe('Search keyword'),
      },
      _meta: {
        ui: {
          resourceUri: APP_UI_URI,
          visibility: ['app'],
        },
      },
    },
    async (args) => {
      try {
        const source = await resolveAppSource(args);
        const res = await searchPdfText(source, {
          password: args.password,
          query: args.query,
          maxMatches: 25,
        });
        return {
          content: [{ type: 'text' as const, text: `${res.totalMatches} matches` }],
          structuredContent: res as unknown as Record<string, unknown>,
        };
      } catch (err) {
        return errorResult(err);
      }
    }
  );

  registerAppTool(
    server,
    'yejian_app_save_state',
    {
      title: 'App Save State',
      description: 'Persist reading position and appearance preferences from the Yejian UI.',
      inputSchema: {
        doc_key: z.string().optional().describe('Document key'),
        file_name: z.string().optional().describe('File name'),
        file_size_bytes: z.number().int().min(0).optional().describe('File size'),
        last_page: z.number().int().min(1).optional().describe('Last page'),
        total_pages: z.number().int().min(1).optional().describe('Total pages'),
        zoom: z.number().int().min(50).max(250).optional().describe('Zoom %'),
        background: z.string().optional().describe('Background ID'),
        paper_ink: z.string().optional().describe('Paper-ink ID'),
        custom_paper_color: z.string().optional().describe('Custom paper hex'),
        custom_ink_color: z.string().optional().describe('Custom ink hex'),
        dim_percent: z.number().min(0).max(60).optional().describe('Dim %'),
        blur_px: z.number().min(0).max(16).optional().describe('Blur px'),
      },
      _meta: {
        ui: {
          resourceUri: APP_UI_URI,
          visibility: ['app'],
        },
      },
    },
    async (args) => {
      try {
        const input = args ?? {};
        const preferences = await memoryStore.savePreferences({
          background: input.background,
          paperInk: input.paper_ink,
          zoom: input.zoom,
          dimPercent: input.dim_percent,
          blurPx: input.blur_px,
          customPaperColor: input.custom_paper_color,
          customInkColor: input.custom_ink_color,
        });

        let document = null;
        if (input.doc_key) {
          document = await memoryStore.saveDocument(input.doc_key, {
            fileName: input.file_name,
            fileSizeBytes: input.file_size_bytes,
            lastPage: input.last_page,
            totalPages: input.total_pages,
            zoom: input.zoom,
            background: input.background,
            paperInk: input.paper_ink,
            customPaperColor: input.custom_paper_color,
            customInkColor: input.custom_ink_color,
          });
        }

        return {
          content: [{ type: 'text' as const, text: 'saved' }],
          structuredContent: { saved: true, preferences, document },
        };
      } catch (err) {
        return errorResult(err);
      }
    }
  );

  // ---------------------------------------------------------------------------
  // MCP Resources (8 resources)
  // ---------------------------------------------------------------------------
  const docResources: Array<{ uri: string; key: 'readme' | 'features' | 'install' | 'video-script' | 'checksums'; name: string; mimeType: string; description: string }> = [
    {
      uri: 'yejian://docs/readme',
      key: 'readme',
      name: 'Yejian PDF README',
      mimeType: 'text/markdown',
      description: 'Yejian PDF 1.1.0 project introduction / 页间 PDF 产品主页说明',
    },
    {
      uri: 'yejian://docs/features',
      key: 'features',
      name: 'Yejian PDF Features (zh-CN)',
      mimeType: 'text/markdown',
      description: 'Complete Yejian PDF 1.1.0 feature guide / 完整功能与使用说明',
    },
    {
      uri: 'yejian://docs/install',
      key: 'install',
      name: 'Yejian PDF Install Guide (zh-CN)',
      mimeType: 'text/markdown',
      description: 'Windows & macOS installation and verification guide / 下载与安装说明',
    },
    {
      uri: 'yejian://docs/video-script',
      key: 'video-script',
      name: 'Yejian PDF Video Script',
      mimeType: 'text/markdown',
      description: 'Product introduction video script / 产品介绍视频文字稿',
    },
    {
      uri: 'yejian://releases/checksums',
      key: 'checksums',
      name: 'Yejian PDF 1.1.0 SHA-256 Checksums',
      mimeType: 'text/plain',
      description: 'Official SHA-256 checksums for v1.1.0 release assets / 1.1.0 发布校验值',
    },
  ];

  for (const res of docResources) {
    server.registerResource(
      res.name,
      res.uri,
      { mimeType: res.mimeType, description: res.description },
      async () => {
        const doc = await readProductDoc(res.key, config.repoRoot);
        return {
          contents: [{ uri: res.uri, mimeType: res.mimeType, text: doc.content }],
        };
      }
    );
  }

  server.registerResource(
    'Yejian 24 Reading Backgrounds',
    'yejian://presets/backgrounds',
    {
      mimeType: 'application/json',
      description: 'All 24 Yejian PDF reading background presets / 24 种阅读背景 JSON 清单',
    },
    async () => ({
      contents: [
        {
          uri: 'yejian://presets/backgrounds',
          mimeType: 'application/json',
          text: JSON.stringify(BACKGROUNDS, null, 2),
        },
      ],
    })
  );

  server.registerResource(
    'Yejian 15 Paper-Ink Themes',
    'yejian://presets/paper-inks',
    {
      mimeType: 'application/json',
      description: 'All 15 Yejian PDF paper-ink presets / 15 种页面纸墨 JSON 清单',
    },
    async () => ({
      contents: [
        {
          uri: 'yejian://presets/paper-inks',
          mimeType: 'application/json',
          text: JSON.stringify(PAPER_INKS, null, 2),
        },
      ],
    })
  );

  server.registerResource(
    'Yejian Local Reading Memory State',
    'yejian://memory/state',
    {
      mimeType: 'application/json',
      description: 'Current local reading progress & preferences store / 本机阅读位置与偏好存储状态',
    },
    async () => {
      const state = await memoryStore.loadState();
      return {
        contents: [
          {
            uri: 'yejian://memory/state',
            mimeType: 'application/json',
            text: JSON.stringify(state, null, 2),
          },
        ],
      };
    }
  );

  // ---------------------------------------------------------------------------
  // MCP Prompts (3 prompts)
  // ---------------------------------------------------------------------------
  server.registerPrompt(
    'yejian_start_reading',
    {
      title: 'Start Focused PDF Reading / 开始专注阅读 PDF',
      description: 'Inspect a PDF, check saved reading progress, and render the active page in Yejian style.',
      argsSchema: {
        file_path: z.string().optional().describe('Optional local PDF path; omit to use built-in sample'),
        goal: z.string().optional().describe('What you want to read or study'),
      },
    },
    async (args) => ({
      messages: [
        {
          role: 'user',
          content: {
            type: 'text',
            text: args.file_path
              ? `请用页间 PDF 工具打开本地文档 "${args.file_path}"：1) 调用 yejian_pdf_info 查看页数、目录与是否有已保存阅读记忆；2) 提取第 1 页或上次记忆页码的文本；3) 根据文档类型推荐合适的背景与纸墨组合。${args.goal ? `本次阅读目标：${args.goal}` : ''}`
              : `请调用 yejian_pdf_info (use_sample=true) 与 yejian_render_page (use_sample=true, background="starry_sky", paper_ink="night") 展示页间 PDF 的阅读示例与功能亮点。`,
          },
        },
      ],
    })
  );

  server.registerPrompt(
    'yejian_recommend_appearance',
    {
      title: 'Recommend Background & Paper-Ink / 推荐背景与纸墨搭配',
      description: 'Pick an optimal combination from Yejian 360 preset themes based on lighting and document type.',
      argsSchema: {
        environment: z.string().optional().describe('Lighting / mood e.g. 深夜、白天、雨天、护眼'),
        document_type: z.string().optional().describe('Document type e.g. 彩色论文图表、小说、代码讲义'),
      },
    },
    async (args) => ({
      messages: [
        {
          role: 'user',
          content: {
            type: 'text',
            text: `请调用 yejian_list_themes，根据阅读环境（${args.environment || '日常'}）和文档类型（${args.document_type || '通用文档'}），从 24 种阅读背景和 15 种页面纸墨中推荐 3 组最适合的搭配，并说明双色调重着色或原色的注意事项。`,
          },
        },
      ],
    })
  );

  server.registerPrompt(
    'yejian_verify_download',
    {
      title: 'Verify Yejian PDF Installer / 校验安装包完整性',
      description: 'Check Windows or macOS v1.1.0 release info and verify local SHA-256 checksum.',
      argsSchema: {
        file_path: z.string().optional().describe('Local downloaded .exe or .dmg path'),
      },
    },
    async (args) => ({
      messages: [
        {
          role: 'user',
          content: {
            type: 'text',
            text: args.file_path
              ? `请调用 yejian_get_product_info 并传入 verify_file_path="${args.file_path}"，核对本地安装包的 SHA-256 校验值与官方 v1.1.0 发布文件是否一致，并给出对应的安装注意事项。`
              : `请调用 yejian_get_product_info (section="downloads") 列出页间 PDF 1.1.0 Windows 与 Mac 安装包的官方下载地址、文件大小、SHA-256 校验值与平台说明。`,
          },
        },
      ],
    })
  );

  return server;
}
