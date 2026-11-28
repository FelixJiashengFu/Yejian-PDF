import fs from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import esbuild from 'esbuild';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const mcpRoot = path.resolve(__dirname, '..');

async function buildUi() {
  const result = await esbuild.build({
    entryPoints: [path.join(mcpRoot, 'ui', 'app.ts')],
    bundle: true,
    format: 'iife',
    platform: 'browser',
    target: ['es2022'],
    minify: true,
    write: false,
  });

  const bundledJs = result.outputFiles[0].text;
  const css = await fs.readFile(path.join(mcpRoot, 'ui', 'styles.css'), 'utf8');

  const html = `<!DOCTYPE html>
<html lang="zh-CN">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1.0" />
  <title>页间 PDF · Yejian Reader</title>
  <style>${css}</style>
</head>
<body>
  <div class="yejian-root" id="yejianRoot">
    <div class="scene-backdrop" id="sceneBackdrop"></div>
    <div class="scene-dim" id="sceneDim"></div>
    <div class="progress-line" id="progressLine"></div>
    <div class="drop-overlay" id="dropOverlay">松手以在页间 PDF 中打开文档</div>

    <header class="topbar">
      <div class="brand-cluster">
        <span class="brand-badge"><span class="brand-dot"></span>页间 PDF</span>
        <span class="doc-title" id="docTitle">sample-yejian.pdf</span>
      </div>
      <div class="action-cluster">
        <input type="file" id="fileInput" accept=".pdf,application/pdf" class="hidden" />
        <button class="btn btn-accent" id="openFileBtn">打开 PDF</button>
        <button class="btn" id="openSampleBtn">示例</button>
        <input type="text" id="pathInput" class="input-compact" placeholder="输入本地 PDF 路径…" style="width:140px;" />
        <button class="btn" id="openPathBtn">载入</button>
        <select id="recentSelect" class="select-compact" aria-label="最近阅读"></select>
        <button class="btn" id="toggleSearchBtn">搜索</button>
        <button class="btn" id="toggleThumbsBtn">目录 (T)</button>
        <button class="btn" id="toggleAppearanceBtn">外观 (B)</button>
        <button class="btn hidden" id="askAiBtn">AI 总结本页</button>
      </div>
    </header>

    <div class="popover" id="searchPopover">
      <div style="display:flex;gap:6px;">
        <input type="text" id="searchInput" class="input-compact" placeholder="搜索 PDF 关键词…" style="flex:1;" />
        <button class="btn btn-accent" id="searchGoBtn">查找</button>
      </div>
      <div class="search-results" id="searchResults"></div>
    </div>

    <div class="workspace-area">
      <aside class="side-drawer" id="thumbsDrawer">
        <div class="drawer-header">
          <span>页面目录 (T)</span>
          <button class="btn" id="closeThumbsBtn">关闭</button>
        </div>
        <div class="thumb-grid" id="thumbGrid"></div>
      </aside>

      <main class="stage-scroll" id="stageScroll">
        <div class="status-banner hidden" id="statusBanner"></div>
        <div class="page-frame">
          <canvas id="pageCanvas"></canvas>
        </div>
      </main>

      <aside class="side-drawer right" id="appearanceDrawer">
        <div class="drawer-header">
          <span>外观与纸墨 (B)</span>
          <button class="btn" id="closeAppearanceBtn">关闭</button>
        </div>

        <div>
          <div class="section-label">24 种阅读背景</div>
          <div class="group-tabs">
            <button class="tab-btn active" data-bggroup="solid">素色</button>
            <button class="tab-btn" data-bggroup="gradient">渐变</button>
            <button class="tab-btn" data-bggroup="texture">纹理</button>
            <button class="tab-btn" data-bggroup="atmosphere">氛围</button>
          </div>
          <div class="preset-grid" id="bgGrid"></div>
        </div>

        <div style="display:flex;flex-direction:column;gap:8px;">
          <div class="slider-row">
            <span>背景暗度</span>
            <input type="range" id="dimSlider" min="0" max="60" value="0" />
            <span id="dimVal">0%</span>
          </div>
          <div class="slider-row">
            <span>背景虚化</span>
            <input type="range" id="blurSlider" min="0" max="16" value="0" />
            <span id="blurVal">0px</span>
          </div>
          <div class="slider-row">
            <span>界面文字</span>
            <select id="uiToneSelect" class="select-compact">
              <option value="auto">自动</option>
              <option value="dark">浅色文字（配深背景）</option>
              <option value="light">深色文字（配浅背景）</option>
            </select>
          </div>
        </div>

        <div>
          <div class="section-label">15 种页面纸墨</div>
          <div class="preset-grid" id="inkGrid"></div>
        </div>

        <div style="display:flex;flex-direction:column;gap:8px;">
          <div class="section-label">自定义纸墨</div>
          <div class="color-row">
            <label>纸张</label>
            <input type="color" id="customPaperPicker" value="#FAF3E0" />
            <label>文字</label>
            <input type="color" id="customInkPicker" value="#2B2118" />
            <button class="btn" id="resetAppearanceBtn" style="margin-left:auto;">恢复默认</button>
          </div>
        </div>
      </aside>
    </div>

    <footer class="bottombar">
      <button class="btn" id="prevBtn">← 上一页</button>
      <input type="number" id="pageInput" class="page-input" min="1" value="1" />
      <span id="totalPagesLabel">/ 1</span>
      <button class="btn" id="nextBtn">下一页 →</button>
      <span style="opacity:0.35;">|</span>
      <button class="btn" id="zoomOutBtn">-</button>
      <span id="zoomLabel">100%</span>
      <button class="btn" id="zoomInBtn">+</button>
      <button class="btn" id="zoomResetBtn">适宽 (0)</button>
    </footer>

    <div class="modal-backdrop" id="passwordModal">
      <div class="modal-card">
        <strong>输入 PDF 密码</strong>
        <p id="passwordPromptHint" style="margin:0;font-size:12px;opacity:0.8;"></p>
        <input type="password" id="passwordInput" class="input-compact" placeholder="请输入打开密码" />
        <div style="display:flex;justify-content:flex-end;gap:8px;">
          <button class="btn" id="passwordCancelBtn">取消</button>
          <button class="btn btn-accent" id="passwordSubmitBtn">打开</button>
        </div>
      </div>
    </div>
  </div>
  <script>${bundledJs}</script>
</body>
</html>`;

  const outPath = path.join(mcpRoot, 'dist', 'app.html');
  await fs.mkdir(path.dirname(outPath), { recursive: true });
  await fs.writeFile(outPath, html, 'utf8');
  console.log(`Built ${outPath} (${Buffer.byteLength(html, 'utf8')} bytes)`);
}

buildUi().catch((err) => {
  console.error(err);
  process.exit(1);
});
