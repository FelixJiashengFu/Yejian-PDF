import {
  App,
  applyDocumentTheme,
  applyHostStyleVariables,
} from '@modelcontextprotocol/ext-apps';

interface BgMeta {
  id: string;
  nameZh: string;
  group: 'solid' | 'gradient' | 'texture' | 'atmosphere';
  groupZh: string;
  polarity: 'light' | 'dark';
  cssBackground: string;
}

interface InkMeta {
  id: string;
  nameZh: string;
  mode: 'original' | 'duotone' | 'night_color';
  polarity: 'light' | 'dark';
  paperColor: string;
  inkColor: string;
}

interface RecentDoc {
  docKey: string;
  fileName: string;
  fileSizeBytes: number;
  lastPage: number;
  totalPages?: number;
  background?: string;
  paperInk?: string;
  zoom?: number;
}

const BACKGROUNDS: BgMeta[] = [
  // Solid
  { id: 'rice_paper', nameZh: '宣纸', group: 'solid', groupZh: '素色', polarity: 'light', cssBackground: '#F3EFE6' },
  { id: 'snow_white', nameZh: '雪白', group: 'solid', groupZh: '素色', polarity: 'light', cssBackground: '#F6F7F9' },
  { id: 'cyan_mist', nameZh: '青雾', group: 'solid', groupZh: '素色', polarity: 'light', cssBackground: '#E5ECEA' },
  { id: 'sand_beige', nameZh: '米沙', group: 'solid', groupZh: '素色', polarity: 'light', cssBackground: '#EAE1D0' },
  { id: 'ink_night', nameZh: '墨夜', group: 'solid', groupZh: '素色', polarity: 'dark', cssBackground: '#12151B' },
  { id: 'pine_soot', nameZh: '松烟', group: 'solid', groupZh: '素色', polarity: 'dark', cssBackground: '#1E2126' },
  // Gradient
  { id: 'dawn', nameZh: '晨曦', group: 'gradient', groupZh: '渐变', polarity: 'light', cssBackground: 'linear-gradient(135deg,#FBF7F0,#F5E4D3,#E7D8DE)' },
  { id: 'dusk_cloud', nameZh: '暮云', group: 'gradient', groupZh: '渐变', polarity: 'dark', cssBackground: 'linear-gradient(135deg,#1A1D2C,#2E2A42,#473644)' },
  { id: 'distant_mountain', nameZh: '远山', group: 'gradient', groupZh: '渐变', polarity: 'light', cssBackground: 'linear-gradient(135deg,#EEF3F1,#D3DFDC,#B4C6C5)' },
  { id: 'sea_salt', nameZh: '海盐', group: 'gradient', groupZh: '渐变', polarity: 'light', cssBackground: 'linear-gradient(135deg,#F4FAFC,#DDECF2,#C9E0EA)' },
  { id: 'night_voyage', nameZh: '夜航', group: 'gradient', groupZh: '渐变', polarity: 'dark', cssBackground: 'linear-gradient(135deg,#08101C,#102238,#17304A)' },
  { id: 'aurora', nameZh: '极光', group: 'gradient', groupZh: '渐变', polarity: 'dark', cssBackground: 'linear-gradient(135deg,#0A121D,#12313A,#1B243A)' },
  // Texture
  { id: 'linen', nameZh: '亚麻', group: 'texture', groupZh: '纹理', polarity: 'light', cssBackground: 'repeating-linear-gradient(0deg,rgba(120,105,82,0.06) 0 1px,transparent 1px 6px),repeating-linear-gradient(90deg,rgba(120,105,82,0.06) 0 1px,transparent 1px 6px),#EAE4D7' },
  { id: 'paper_grain', nameZh: '纸纹', group: 'texture', groupZh: '纹理', polarity: 'light', cssBackground: 'radial-gradient(circle at 20% 25%,rgba(90,75,55,0.05) 0 1px,transparent 1px),radial-gradient(circle at 75% 65%,rgba(90,75,55,0.05) 0 1px,transparent 1px),#EFE9DC' },
  { id: 'marble', nameZh: '大理石', group: 'texture', groupZh: '纹理', polarity: 'light', cssBackground: 'linear-gradient(125deg,#E8EAEC 0%,#DFE3E7 45%,#CFD4D9 52%,#ECEEEF 100%)' },
  { id: 'wood_desk', nameZh: '木桌', group: 'texture', groupZh: '纹理', polarity: 'dark', cssBackground: 'repeating-linear-gradient(6deg,rgba(18,11,7,0.28) 0 2px,rgba(92,66,48,0.12) 2px 12px),#2B211A' },
  { id: 'terrazzo', nameZh: '水磨石', group: 'texture', groupZh: '纹理', polarity: 'light', cssBackground: 'radial-gradient(circle at 18% 22%,#B8A99A 2px,transparent 2.5px),radial-gradient(circle at 68% 72%,#8E9B97 2px,transparent 2.5px),#E7E4DF' },
  { id: 'charcoal', nameZh: '炭黑', group: 'texture', groupZh: '纹理', polarity: 'dark', cssBackground: 'radial-gradient(circle at 30% 30%,rgba(255,255,255,0.04) 0 1px,transparent 1px),#191A1D' },
  // Atmosphere
  { id: 'starry_sky', nameZh: '星空', group: 'atmosphere', groupZh: '氛围', polarity: 'dark', cssBackground: 'radial-gradient(circle at 28% 24%,rgba(74,122,196,0.28),transparent 52%),radial-gradient(circle at 75% 65%,rgba(130,90,180,0.16),transparent 48%),#0C1220' },
  { id: 'candlelight', nameZh: '烛光', group: 'atmosphere', groupZh: '氛围', polarity: 'dark', cssBackground: 'radial-gradient(circle at 50% 45%,rgba(232,152,72,0.34),rgba(130,72,34,0.16) 45%,#140E0B 100%)' },
  { id: 'rain_window', nameZh: '雨窗', group: 'atmosphere', groupZh: '氛围', polarity: 'dark', cssBackground: 'radial-gradient(circle at 35% 30%,rgba(150,195,225,0.15),transparent 40%),linear-gradient(180deg,#17212B,#223242)' },
  { id: 'tundra', nameZh: '苔原', group: 'atmosphere', groupZh: '氛围', polarity: 'dark', cssBackground: 'linear-gradient(180deg,#253632,#182220 55%,#0F1715)' },
  { id: 'sunset', nameZh: '落日', group: 'atmosphere', groupZh: '氛围', polarity: 'dark', cssBackground: 'radial-gradient(circle at 50% 82%,rgba(235,132,78,0.44),rgba(148,72,86,0.24) 48%,#1E1622 100%)' },
  { id: 'blank_space', nameZh: '留白', group: 'atmosphere', groupZh: '氛围', polarity: 'light', cssBackground: 'radial-gradient(circle at 50% 45%,rgba(255,255,255,0.5),rgba(215,210,202,0.35)),#F2F1EE' },
];

const PAPER_INKS: InkMeta[] = [
  { id: 'original', nameZh: '原色', mode: 'original', polarity: 'light', paperColor: '#FFFFFF', inkColor: '#111111' },
  { id: 'night', nameZh: '夜间', mode: 'duotone', polarity: 'dark', paperColor: '#1B1D22', inkColor: '#D8DCE3' },
  { id: 'pure_black', nameZh: '纯黑', mode: 'duotone', polarity: 'dark', paperColor: '#000000', inkColor: '#EAEAEA' },
  { id: 'ink_gray', nameZh: '墨灰', mode: 'duotone', polarity: 'dark', paperColor: '#2A2C30', inkColor: '#D2D4D8' },
  { id: 'night_color', nameZh: '夜间彩色', mode: 'night_color', polarity: 'dark', paperColor: '#16181D', inkColor: '#E4E7EC' },
  { id: 'eye_care', nameZh: '护眼', mode: 'duotone', polarity: 'light', paperColor: '#F3ECD8', inkColor: '#2E2921' },
  { id: 'parchment', nameZh: '羊皮纸', mode: 'duotone', polarity: 'light', paperColor: '#EFE3C6', inkColor: '#3A2B1B' },
  { id: 'grayscale', nameZh: '灰阶', mode: 'duotone', polarity: 'light', paperColor: '#ECECEC', inkColor: '#222222' },
  { id: 'forest', nameZh: '森林', mode: 'duotone', polarity: 'dark', paperColor: '#16241C', inkColor: '#C5DEC8' },
  { id: 'ocean_night', nameZh: '海夜', mode: 'duotone', polarity: 'dark', paperColor: '#111E2D', inkColor: '#C6DCF0' },
  { id: 'rose', nameZh: '玫瑰', mode: 'duotone', polarity: 'dark', paperColor: '#291920', inkColor: '#EBD0DA' },
  { id: 'black_gold', nameZh: '黑金', mode: 'duotone', polarity: 'dark', paperColor: '#151412', inkColor: '#DFC384' },
  { id: 'celadon', nameZh: '青瓷', mode: 'duotone', polarity: 'light', paperColor: '#E2ECE6', inkColor: '#1E3129' },
  { id: 'amber', nameZh: '琥珀', mode: 'duotone', polarity: 'light', paperColor: '#F5E7C4', inkColor: '#3B2810' },
  { id: 'night_purple', nameZh: '夜紫', mode: 'duotone', polarity: 'dark', paperColor: '#1E1829', inkColor: '#DDD2EE' },
];

interface AppState {
  docId: string | null;
  docKey: string | null;
  fileName: string;
  fileSizeBytes: number;
  totalPages: number;
  page: number;
  zoom: number;
  background: string;
  bgGroup: 'solid' | 'gradient' | 'texture' | 'atmosphere';
  paperInk: string;
  customPaperColor: string;
  customInkColor: string;
  dimPercent: number;
  blurPx: number;
  uiTone: 'auto' | 'dark' | 'light';
  password?: string;
  recentDocs: RecentDoc[];
  thumbsLoadedForDoc: string | null;
}

const state: AppState = {
  docId: null,
  docKey: null,
  fileName: 'sample-yejian.pdf',
  fileSizeBytes: 0,
  totalPages: 1,
  page: 1,
  zoom: 100,
  background: 'starry_sky',
  bgGroup: 'atmosphere',
  paperInk: 'night',
  customPaperColor: '#FAF3E0',
  customInkColor: '#2B2118',
  dimPercent: 0,
  blurPx: 0,
  uiTone: 'auto',
  recentDocs: [],
  thumbsLoadedForDoc: null,
};

let rawPageImage: HTMLImageElement | null = null;
let saveTimer: number | null = null;
let pendingOpenArgs: Record<string, unknown> | null = null;
let bootstrapped = false;

const el = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

const app = new App({ name: 'Yejian PDF', version: '1.1.0' }, {});

function syncHostContext(ctx: ReturnType<App['getHostContext']>): void {
  if (!ctx) return;
  if (ctx.theme) applyDocumentTheme(ctx.theme);
  if (ctx.styles?.variables) applyHostStyleVariables(ctx.styles.variables);
}

app.ontoolinput = ({ arguments: args }) => {
  if (args && typeof args === 'object') {
    pendingOpenArgs = args as Record<string, unknown>;
  }
  setStatus('正在打开文档…');
};

app.ontoolresult = (result) => {
  const sc = (result as { structuredContent?: Record<string, unknown> })?.structuredContent;
  if (sc && typeof sc === 'object') {
    pendingOpenArgs = sc;
    if (bootstrapped) {
      void applyToolPayload(sc);
    }
  }
};

app.onhostcontextchanged = (ctx) => {
  syncHostContext(ctx);
};

function setStatus(msg: string | null): void {
  const banner = el<HTMLDivElement>('statusBanner');
  if (!msg) {
    banner.classList.add('hidden');
    banner.textContent = '';
  } else {
    banner.classList.remove('hidden');
    banner.textContent = msg;
  }
}

function hexToRgb(hex: string): [number, number, number] {
  const clean = hex.replace('#', '');
  const n = Number.parseInt(clean.length === 3 ? clean.split('').map((c) => c + c).join('') : clean, 16);
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
}

function rgbToHsl(r: number, g: number, b: number): [number, number, number] {
  const rn = r / 255;
  const gn = g / 255;
  const bn = b / 255;
  const max = Math.max(rn, gn, bn);
  const min = Math.min(rn, gn, bn);
  const l = (max + min) / 2;
  if (max === min) return [0, 0, l];
  const d = max - min;
  const s = l > 0.5 ? d / (2 - max - min) : d / (max + min);
  let h = 0;
  if (max === rn) h = (gn - bn) / d + (gn < bn ? 6 : 0);
  else if (max === gn) h = (bn - rn) / d + 2;
  else h = (rn - gn) / d + 4;
  return [h / 6, s, l];
}

function hueToRgb(p: number, q: number, t: number): number {
  let tt = t;
  if (tt < 0) tt += 1;
  if (tt > 1) tt -= 1;
  if (tt < 1 / 6) return p + (q - p) * 6 * tt;
  if (tt < 1 / 2) return q;
  if (tt < 2 / 3) return p + (q - p) * (2 / 3 - tt) * 6;
  return p;
}

function hslToRgb(h: number, s: number, l: number): [number, number, number] {
  if (s === 0) {
    const v = Math.round(l * 255);
    return [v, v, v];
  }
  const q = l < 0.5 ? l * (1 + s) : l + s - l * s;
  const p = 2 * l - q;
  return [
    Math.round(hueToRgb(p, q, h + 1 / 3) * 255),
    Math.round(hueToRgb(p, q, h) * 255),
    Math.round(hueToRgb(p, q, h - 1 / 3) * 255),
  ];
}

function paintCanvasTheme(): void {
  if (!rawPageImage) return;
  const canvas = el<HTMLCanvasElement>('pageCanvas');
  canvas.width = rawPageImage.naturalWidth || rawPageImage.width;
  canvas.height = rawPageImage.naturalHeight || rawPageImage.height;
  const ctx = canvas.getContext('2d');
  if (!ctx) return;

  ctx.drawImage(rawPageImage, 0, 0, canvas.width, canvas.height);

  if (state.paperInk === 'original') {
    applyZoomWidth();
    return;
  }

  const imgData = ctx.getImageData(0, 0, canvas.width, canvas.height);
  const data = imgData.data;

  if (state.paperInk === 'night_color') {
    for (let i = 0; i < data.length; i += 4) {
      if (data[i + 3] === 0) continue;
      const [h, s, l] = rgbToHsl(data[i], data[i + 1], data[i + 2]);
      const [nr, ng, nb] = hslToRgb(h, Math.min(1, s * 0.88), 0.085 + (1 - l) * 0.82);
      data[i] = nr;
      data[i + 1] = ng;
      data[i + 2] = nb;
    }
  } else {
    const preset = PAPER_INKS.find((p) => p.id === state.paperInk);
    const paperHex = state.paperInk === 'custom' ? state.customPaperColor : preset?.paperColor || '#FFFFFF';
    const inkHex = state.paperInk === 'custom' ? state.customInkColor : preset?.inkColor || '#111111';
    const [pr, pg, pb] = hexToRgb(paperHex);
    const [ir, ig, ib] = hexToRgb(inkHex);

    for (let i = 0; i < data.length; i += 4) {
      if (data[i + 3] === 0) continue;
      const lum = (0.299 * data[i] + 0.587 * data[i + 1] + 0.114 * data[i + 2]) / 255;
      data[i] = Math.round(ir + (pr - ir) * lum);
      data[i + 1] = Math.round(ig + (pg - ig) * lum);
      data[i + 2] = Math.round(ib + (pb - ib) * lum);
    }
  }

  ctx.putImageData(imgData, 0, 0);
  applyZoomWidth();
}

function applyZoomWidth(): void {
  const canvas = el<HTMLCanvasElement>('pageCanvas');
  const stage = el<HTMLDivElement>('stageScroll');
  const baseWidth = Math.min(760, Math.max(260, stage.clientWidth - 44));
  canvas.style.width = `${Math.round((baseWidth * state.zoom) / 100)}px`;
  el<HTMLSpanElement>('zoomLabel').textContent = `${state.zoom}%`;
}

function applyBackdropStyles(): void {
  const bg = BACKGROUNDS.find((b) => b.id === state.background) || BACKGROUNDS[0];
  const root = document.documentElement;
  root.style.setProperty('--scene-bg', bg.cssBackground);
  root.style.setProperty('--scene-dim', (state.dimPercent / 100).toFixed(2));
  root.style.setProperty('--scene-blur', `${state.blurPx}px`);

  const effectiveDark =
    state.uiTone === 'dark' ? true : state.uiTone === 'light' ? false : bg.polarity === 'dark';

  root.style.setProperty('--ui-fg', effectiveDark ? '#eef1f7' : '#22262e');
  root.style.setProperty(
    '--ui-surface',
    effectiveDark ? 'rgba(20, 23, 30, 0.84)' : 'rgba(255, 255, 255, 0.86)'
  );
  root.style.setProperty(
    '--ui-border',
    effectiveDark ? 'rgba(255, 255, 255, 0.14)' : 'rgba(0, 0, 0, 0.12)'
  );

  el<HTMLSpanElement>('dimVal').textContent = `${state.dimPercent}%`;
  el<HTMLSpanElement>('blurVal').textContent = `${state.blurPx}px`;
  el<HTMLInputElement>('dimSlider').value = String(state.dimPercent);
  el<HTMLInputElement>('blurSlider').value = String(state.blurPx);
  renderAppearanceLists();
}

function renderAppearanceLists(): void {
  const bgContainer = el<HTMLDivElement>('bgGrid');
  const filteredBgs = BACKGROUNDS.filter((b) => b.group === state.bgGroup);
  bgContainer.innerHTML = filteredBgs
    .map(
      (b) =>
        `<button class="preset-chip ${b.id === state.background ? 'active' : ''}" data-bg="${b.id}">
          <span class="swatch" style="background:${b.cssBackground}"></span>
          <span>${b.nameZh}</span>
        </button>`
    )
    .join('');

  bgContainer.querySelectorAll<HTMLButtonElement>('[data-bg]').forEach((btn) => {
    btn.onclick = () => {
      state.background = btn.dataset.bg!;
      applyBackdropStyles();
      scheduleSaveState();
    };
  });

  document.querySelectorAll<HTMLButtonElement>('[data-bggroup]').forEach((tab) => {
    tab.classList.toggle('active', tab.dataset.bggroup === state.bgGroup);
  });

  const inkContainer = el<HTMLDivElement>('inkGrid');
  inkContainer.innerHTML = PAPER_INKS.map(
    (p) =>
      `<button class="preset-chip ${p.id === state.paperInk ? 'active' : ''}" data-ink="${p.id}">
        <span class="swatch" style="background:${p.paperColor}"></span>
        <span>${p.nameZh}</span>
      </button>`
  ).join('');

  inkContainer.querySelectorAll<HTMLButtonElement>('[data-ink]').forEach((btn) => {
    btn.onclick = () => {
      state.paperInk = btn.dataset.ink!;
      renderAppearanceLists();
      paintCanvasTheme();
      scheduleSaveState();
    };
  });
}

function updateNavigationUi(): void {
  el<HTMLSpanElement>('docTitle').textContent = state.fileName;
  el<HTMLInputElement>('pageInput').value = String(state.page);
  el<HTMLSpanElement>('totalPagesLabel').textContent = `/ ${state.totalPages}`;
  el<HTMLButtonElement>('prevBtn').disabled = state.page <= 1;
  el<HTMLButtonElement>('nextBtn').disabled = state.page >= state.totalPages;
  const pct = state.totalPages > 0 ? Math.round((state.page / state.totalPages) * 100) : 0;
  el<HTMLDivElement>('progressLine').style.width = `${pct}%`;

  document.querySelectorAll<HTMLElement>('.thumb-item').forEach((item) => {
    item.classList.toggle('active', Number(item.dataset.page) === state.page);
  });
}

function renderRecentDropdown(): void {
  const select = el<HTMLSelectElement>('recentSelect');
  const opts = ['<option value="">最近阅读…</option>'];
  for (const doc of state.recentDocs.slice(0, 12)) {
    opts.push(
      `<option value="${doc.docKey}">${doc.fileName} (P.${doc.lastPage}/${doc.totalPages || '?'})</option>`
    );
  }
  select.innerHTML = opts.join('');
}

async function callServerToolJson<T>(name: string, args: Record<string, unknown>): Promise<T> {
  const res = await app.callServerTool({ name, arguments: args });
  if (res.isError) {
    const errText =
      (res.content?.find((c) => c.type === 'text') as { text?: string } | undefined)?.text ||
      'Tool failed';
    throw new Error(errText);
  }
  const sc = (res as { structuredContent?: T }).structuredContent;
  if (sc) return sc;
  const text = (res.content?.find((c) => c.type === 'text') as { text?: string } | undefined)?.text;
  return text ? (JSON.parse(text) as T) : ({} as T);
}

function scheduleSaveState(): void {
  if (saveTimer !== null) {
    window.clearTimeout(saveTimer);
  }
  saveTimer = window.setTimeout(async () => {
    saveTimer = null;
    try {
      await callServerToolJson('yejian_app_save_state', {
        doc_key: state.docKey ?? undefined,
        file_name: state.fileName,
        file_size_bytes: state.fileSizeBytes || undefined,
        last_page: state.page,
        total_pages: state.totalPages,
        zoom: state.zoom,
        background: state.background,
        paper_ink: state.paperInk,
        custom_paper_color: state.customPaperColor,
        custom_ink_color: state.customInkColor,
        dim_percent: state.dimPercent,
        blur_px: state.blurPx,
      });
    } catch {
      // ignore transient save error
    }
  }, 300);
}

async function renderCurrentPage(): Promise<void> {
  if (!state.docId) return;
  setStatus(`正在渲染第 ${state.page} / ${state.totalPages} 页…`);
  updateNavigationUi();

  try {
    const scaleZoom = Math.min(200, Math.max(100, state.zoom));
    const data = await callServerToolJson<{
      page: number;
      totalPages: number;
      dataUrl: string;
    }>('yejian_app_render_page', {
      doc_id: state.docId,
      password: state.password,
      page: state.page,
      zoom: scaleZoom,
      format: 'png',
    });

    await new Promise<void>((resolve, reject) => {
      const img = new Image();
      img.onload = () => {
        rawPageImage = img;
        paintCanvasTheme();
        resolve();
      };
      img.onerror = () => reject(new Error('Failed to decode rendered page image'));
      img.src = data.dataUrl;
    });
    setStatus(null);
    scheduleSaveState();
  } catch (err) {
    setStatus(err instanceof Error ? err.message : String(err));
  }
}

async function openPdfSource(args: Record<string, unknown>): Promise<void> {
  setStatus('正在解析 PDF…');
  try {
    const info = await callServerToolJson<{
      docId: string;
      docKey: string;
      fileName: string;
      fileSizeBytes: number;
      pageCount: number;
      savedMemory?: RecentDoc | null;
    }>('yejian_app_open_pdf', args);

    state.docId = info.docId;
    state.docKey = info.docKey;
    state.fileName = info.fileName;
    state.fileSizeBytes = info.fileSizeBytes;
    state.totalPages = info.pageCount;
    state.thumbsLoadedForDoc = null;

    if (info.savedMemory) {
      state.page = Math.min(info.pageCount, Math.max(1, info.savedMemory.lastPage || 1));
      if (info.savedMemory.background) {
        const foundBg = BACKGROUNDS.find((b) => b.id === info.savedMemory!.background);
        if (foundBg) {
          state.background = foundBg.id;
          state.bgGroup = foundBg.group;
        }
      }
      if (info.savedMemory.paperInk) state.paperInk = info.savedMemory.paperInk;
      if (info.savedMemory.zoom) state.zoom = info.savedMemory.zoom;
      applyBackdropStyles();
    } else {
      state.page = 1;
    }

    if (typeof args.requestedPage === 'number') {
      state.page = Math.min(info.pageCount, Math.max(1, args.requestedPage));
    }

    await renderCurrentPage();

    // Refresh recent docs list
    const boot = await callServerToolJson<{ recentDocs: RecentDoc[] }>('yejian_app_bootstrap', {});
    if (Array.isArray(boot.recentDocs)) {
      state.recentDocs = boot.recentDocs;
      renderRecentDropdown();
    }
  } catch (err) {
    const msg = err instanceof Error ? err.message : String(err);
    if (/password/i.test(msg) || /密码/.test(msg)) {
      el<HTMLDivElement>('passwordModal').classList.add('open');
      el<HTMLParagraphElement>('passwordPromptHint').textContent = msg;
      (el<HTMLInputElement>('passwordInput') as HTMLInputElement).dataset.pendingArgs =
        JSON.stringify(args);
    }
    setStatus(msg);
  }
}

async function loadThumbnailsIfNeeded(): Promise<void> {
  if (!state.docId || state.thumbsLoadedForDoc === state.docId) return;
  const grid = el<HTMLDivElement>('thumbGrid');
  grid.innerHTML = '<div style="font-size:12px;opacity:0.7;">正在生成缩略图…</div>';

  try {
    const res = await callServerToolJson<{
      thumbnails: Array<{ page: number; dataUrl: string }>;
      totalPages: number;
    }>('yejian_app_thumbnails', {
      doc_id: state.docId,
      password: state.password,
      start_page: 1,
      end_page: Math.min(12, state.totalPages),
    });

    state.thumbsLoadedForDoc = state.docId;
    grid.innerHTML = res.thumbnails
      .map(
        (t) =>
          `<button class="thumb-item ${t.page === state.page ? 'active' : ''}" data-page="${t.page}">
            <img src="${t.dataUrl}" alt="Page ${t.page}" />
            <span>第 ${t.page} 页</span>
          </button>`
      )
      .join('');

    grid.querySelectorAll<HTMLButtonElement>('[data-page]').forEach((btn) => {
      btn.onclick = () => {
        const p = Number(btn.dataset.page);
        if (p !== state.page) {
          state.page = p;
          void renderCurrentPage();
        }
      };
    });
  } catch (err) {
    grid.innerHTML = `<div style="font-size:12px;">${err instanceof Error ? err.message : String(err)}</div>`;
  }
}

async function handleLocalFile(file: File): Promise<void> {
  if (!file.name.toLowerCase().endsWith('.pdf') && file.type !== 'application/pdf') {
    setStatus('请选择有效的 PDF 文件');
    return;
  }
  const reader = new FileReader();
  reader.onload = () => {
    const dataUrl = String(reader.result || '');
    const commaIdx = dataUrl.indexOf(',');
    const base64 = commaIdx !== -1 ? dataUrl.slice(commaIdx + 1) : dataUrl;
    void openPdfSource({ pdf_base64: base64, file_name: file.name });
  };
  reader.readAsDataURL(file);
}

async function applyToolPayload(sc: Record<string, unknown>): Promise<void> {
  if (typeof sc.initialBackground === 'string') {
    const found = BACKGROUNDS.find((b) => b.id === sc.initialBackground);
    if (found) {
      state.background = found.id;
      state.bgGroup = found.group;
    }
  }
  if (typeof sc.initialPaperInk === 'string') {
    state.paperInk = sc.initialPaperInk;
  }
  if (typeof sc.initialZoom === 'number') {
    state.zoom = sc.initialZoom;
  }
  applyBackdropStyles();

  const openArgs: Record<string, unknown> = {};
  if (typeof sc.initialFilePath === 'string' && sc.initialFilePath) {
    openArgs.file_path = sc.initialFilePath;
  } else {
    openArgs.use_sample = true;
  }
  if (typeof sc.initialPage === 'number') {
    openArgs.requestedPage = sc.initialPage;
  }
  await openPdfSource(openArgs);
}

function wireEvents(): void {
  el<HTMLButtonElement>('toggleAppearanceBtn').onclick = () => {
    const drawer = el<HTMLElement>('appearanceDrawer');
    drawer.classList.toggle('open');
    el<HTMLButtonElement>('toggleAppearanceBtn').classList.toggle('active', drawer.classList.contains('open'));
  };

  el<HTMLButtonElement>('closeAppearanceBtn').onclick = () => {
    el<HTMLElement>('appearanceDrawer').classList.remove('open');
    el<HTMLButtonElement>('toggleAppearanceBtn').classList.remove('active');
  };

  el<HTMLButtonElement>('toggleThumbsBtn').onclick = () => {
    const drawer = el<HTMLElement>('thumbsDrawer');
    drawer.classList.toggle('open');
    const isOpen = drawer.classList.contains('open');
    el<HTMLButtonElement>('toggleThumbsBtn').classList.toggle('active', isOpen);
    if (isOpen) void loadThumbnailsIfNeeded();
  };

  el<HTMLButtonElement>('closeThumbsBtn').onclick = () => {
    el<HTMLElement>('thumbsDrawer').classList.remove('open');
    el<HTMLButtonElement>('toggleThumbsBtn').classList.remove('active');
  };

  el<HTMLButtonElement>('toggleSearchBtn').onclick = () => {
    const pop = el<HTMLDivElement>('searchPopover');
    pop.classList.toggle('open');
    el<HTMLButtonElement>('toggleSearchBtn').classList.toggle('active', pop.classList.contains('open'));
    if (pop.classList.contains('open')) el<HTMLInputElement>('searchInput').focus();
  };

  el<HTMLButtonElement>('searchGoBtn').onclick = async () => {
    const query = el<HTMLInputElement>('searchInput').value.trim();
    if (!query || !state.docId) return;
    const out = el<HTMLDivElement>('searchResults');
    out.innerHTML = '<div style="font-size:12px;">搜索中…</div>';
    try {
      const res = await callServerToolJson<{
        totalMatches: number;
        matches: Array<{ page: number; count: number; snippets: string[] }>;
      }>('yejian_app_search', { doc_id: state.docId, password: state.password, query });
      if (res.matches.length === 0) {
        out.innerHTML = '<div style="font-size:12px;opacity:0.75;">未找到匹配内容</div>';
        return;
      }
      out.innerHTML = res.matches
        .map(
          (m) =>
            `<button class="search-hit" data-page="${m.page}">
              <strong>第 ${m.page} 页 (${m.count} 处)</strong>
              <div style="opacity:0.8;margin-top:2px;">${m.snippets[0] || ''}</div>
            </button>`
        )
        .join('');
      out.querySelectorAll<HTMLButtonElement>('[data-page]').forEach((b) => {
        b.onclick = () => {
          state.page = Number(b.dataset.page);
          el<HTMLDivElement>('searchPopover').classList.remove('open');
          void renderCurrentPage();
        };
      });
    } catch (err) {
      out.innerHTML = `<div style="font-size:12px;">${err instanceof Error ? err.message : String(err)}</div>`;
    }
  };

  el<HTMLButtonElement>('openFileBtn').onclick = () => el<HTMLInputElement>('fileInput').click();
  el<HTMLInputElement>('fileInput').onchange = (e) => {
    const f = (e.target as HTMLInputElement).files?.[0];
    if (f) void handleLocalFile(f);
  };

  el<HTMLButtonElement>('openSampleBtn').onclick = () => void openPdfSource({ use_sample: true });

  el<HTMLButtonElement>('openPathBtn').onclick = () => {
    const val = el<HTMLInputElement>('pathInput').value.trim();
    if (val) void openPdfSource({ file_path: val });
  };

  el<HTMLSelectElement>('recentSelect').onchange = (e) => {
    const key = (e.target as HTMLSelectElement).value;
    if (!key) return;
    const found = state.recentDocs.find((d) => d.docKey === key);
    if (found?.fileName === 'sample-yejian.pdf') {
      void openPdfSource({ use_sample: true });
    } else if (found) {
      setStatus(`记忆记录：${found.fileName}（第 ${found.lastPage} 页）。请通过“打开 PDF”或输入完整路径加载文件。`);
    }
  };

  document.querySelectorAll<HTMLButtonElement>('[data-bggroup]').forEach((tab) => {
    tab.onclick = () => {
      state.bgGroup = tab.dataset.bggroup as AppState['bgGroup'];
      renderAppearanceLists();
    };
  });

  el<HTMLInputElement>('dimSlider').oninput = (e) => {
    state.dimPercent = Number((e.target as HTMLInputElement).value);
    applyBackdropStyles();
    scheduleSaveState();
  };
  el<HTMLInputElement>('blurSlider').oninput = (e) => {
    state.blurPx = Number((e.target as HTMLInputElement).value);
    applyBackdropStyles();
    scheduleSaveState();
  };
  el<HTMLSelectElement>('uiToneSelect').onchange = (e) => {
    state.uiTone = (e.target as HTMLSelectElement).value as AppState['uiTone'];
    applyBackdropStyles();
  };

  const applyCustomColors = () => {
    state.customPaperColor = el<HTMLInputElement>('customPaperPicker').value.toUpperCase();
    state.customInkColor = el<HTMLInputElement>('customInkPicker').value.toUpperCase();
    state.paperInk = 'custom';
    renderAppearanceLists();
    paintCanvasTheme();
    scheduleSaveState();
  };
  el<HTMLInputElement>('customPaperPicker').oninput = applyCustomColors;
  el<HTMLInputElement>('customInkPicker').oninput = applyCustomColors;

  el<HTMLButtonElement>('resetAppearanceBtn').onclick = () => {
    state.background = 'rice_paper';
    state.bgGroup = 'solid';
    state.paperInk = 'original';
    state.dimPercent = 0;
    state.blurPx = 0;
    state.uiTone = 'auto';
    el<HTMLSelectElement>('uiToneSelect').value = 'auto';
    applyBackdropStyles();
    paintCanvasTheme();
    scheduleSaveState();
  };

  el<HTMLButtonElement>('prevBtn').onclick = () => {
    if (state.page > 1) {
      state.page--;
      void renderCurrentPage();
    }
  };
  el<HTMLButtonElement>('nextBtn').onclick = () => {
    if (state.page < state.totalPages) {
      state.page++;
      void renderCurrentPage();
    }
  };
  el<HTMLInputElement>('pageInput').onchange = (e) => {
    const val = Number.parseInt((e.target as HTMLInputElement).value, 10);
    if (Number.isFinite(val)) {
      state.page = Math.min(state.totalPages, Math.max(1, val));
      void renderCurrentPage();
    }
  };

  el<HTMLButtonElement>('zoomOutBtn').onclick = () => {
    state.zoom = Math.max(50, state.zoom - 10);
    applyZoomWidth();
    scheduleSaveState();
  };
  el<HTMLButtonElement>('zoomInBtn').onclick = () => {
    state.zoom = Math.min(250, state.zoom + 10);
    applyZoomWidth();
    scheduleSaveState();
  };
  el<HTMLButtonElement>('zoomResetBtn').onclick = () => {
    state.zoom = 100;
    applyZoomWidth();
    scheduleSaveState();
  };

  el<HTMLButtonElement>('askAiBtn').onclick = async () => {
    try {
      await app.sendMessage({
        role: 'user',
        content: [
          {
            type: 'text',
            text: `我正在页间 PDF 中阅读《${state.fileName}》第 ${state.page}/${state.totalPages} 页，请帮我提炼这一页的核心要点。`,
          },
        ],
      });
    } catch {
      // ignore if unsupported
    }
  };

  el<HTMLButtonElement>('passwordCancelBtn').onclick = () => {
    el<HTMLDivElement>('passwordModal').classList.remove('open');
  };
  el<HTMLButtonElement>('passwordSubmitBtn').onclick = () => {
    const input = el<HTMLInputElement>('passwordInput');
    state.password = input.value;
    el<HTMLDivElement>('passwordModal').classList.remove('open');
    const rawArgs = input.dataset.pendingArgs ? JSON.parse(input.dataset.pendingArgs) : { use_sample: true };
    rawArgs.password = state.password;
    void openPdfSource(rawArgs);
  };

  // Drag & drop PDF
  const root = el<HTMLDivElement>('yejianRoot');
  const dropOverlay = el<HTMLDivElement>('dropOverlay');
  root.addEventListener('dragover', (e) => {
    e.preventDefault();
    dropOverlay.classList.add('visible');
  });
  root.addEventListener('dragleave', () => {
    dropOverlay.classList.remove('visible');
  });
  root.addEventListener('drop', (e) => {
    e.preventDefault();
    dropOverlay.classList.remove('visible');
    const file = e.dataTransfer?.files?.[0];
    if (file) void handleLocalFile(file);
  });

  window.addEventListener('resize', applyZoomWidth);

  window.addEventListener('keydown', (e) => {
    const tag = (document.activeElement as HTMLElement | null)?.tagName;
    if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') return;

    if (e.key === 'b' || e.key === 'B') el<HTMLButtonElement>('toggleAppearanceBtn').click();
    else if (e.key === 't' || e.key === 'T') el<HTMLButtonElement>('toggleThumbsBtn').click();
    else if (e.key === 'ArrowLeft' && state.page > 1) {
      state.page--;
      void renderCurrentPage();
    } else if (e.key === 'ArrowRight' && state.page < state.totalPages) {
      state.page++;
      void renderCurrentPage();
    } else if (e.key === '+' || e.key === '=') {
      state.zoom = Math.min(250, state.zoom + 10);
      applyZoomWidth();
    } else if (e.key === '-') {
      state.zoom = Math.max(50, state.zoom - 10);
      applyZoomWidth();
    } else if (e.key === '0') {
      state.zoom = 100;
      applyZoomWidth();
    } else if (e.key === 'Escape') {
      el<HTMLElement>('appearanceDrawer').classList.remove('open');
      el<HTMLElement>('thumbsDrawer').classList.remove('open');
      el<HTMLDivElement>('searchPopover').classList.remove('open');
    }
  });
}

async function init(): Promise<void> {
  wireEvents();
  applyBackdropStyles();

  await app.connect();
  syncHostContext(app.getHostContext());

  const caps = app.getHostCapabilities();
  if (caps?.message) {
    el<HTMLButtonElement>('askAiBtn').classList.remove('hidden');
  }

  try {
    const boot = await callServerToolJson<{
      preferences?: {
        background?: string;
        paperInk?: string;
        zoom?: number;
        dimPercent?: number;
        blurPx?: number;
        customPaperColor?: string;
        customInkColor?: string;
      };
      recentDocs?: RecentDoc[];
    }>('yejian_app_bootstrap', {});

    if (boot.preferences) {
      const p = boot.preferences;
      if (p.background) {
        const found = BACKGROUNDS.find((b) => b.id === p.background);
        if (found) {
          state.background = found.id;
          state.bgGroup = found.group;
        }
      }
      if (p.paperInk) state.paperInk = p.paperInk;
      if (p.zoom) state.zoom = p.zoom;
      if (typeof p.dimPercent === 'number') state.dimPercent = p.dimPercent;
      if (typeof p.blurPx === 'number') state.blurPx = p.blurPx;
      if (p.customPaperColor) {
        state.customPaperColor = p.customPaperColor;
        el<HTMLInputElement>('customPaperPicker').value = p.customPaperColor;
      }
      if (p.customInkColor) {
        state.customInkColor = p.customInkColor;
        el<HTMLInputElement>('customInkPicker').value = p.customInkColor;
      }
    }
    if (Array.isArray(boot.recentDocs)) {
      state.recentDocs = boot.recentDocs;
      renderRecentDropdown();
    }
  } catch {
    // use defaults
  }

  bootstrapped = true;
  applyBackdropStyles();

  if (pendingOpenArgs) {
    await applyToolPayload(pendingOpenArgs);
  } else {
    await openPdfSource({ use_sample: true });
  }
}

init().catch((err) => {
  setStatus(err instanceof Error ? err.message : String(err));
});
