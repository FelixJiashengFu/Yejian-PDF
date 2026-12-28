#!/usr/bin/env node
/**
 * Automated Playwright CSS geometry regression test for web modal dialog :focus-visible rules
 * in crates/yejian-web/web/index.html.
 *
 * Verifies at 1280x800:
 *   1. A baseline .a11y-sr <button> in #yejian_a11y_header (outside dialogs) anchors at the
 *      bottom offset (top: auto, bottom: 76px) with compact pill height (<= 64px).
 *   2. Inside an open <dialog> in #yejian_a11y_dialogs, keyboard-tabbed .a11y-sr <button>,
 *      <input>, and [tabindex] controls match :focus-visible, reset computed bottom to 'auto',
 *      anchor at top: 16px, render with compact pill height (<= 64px), and sit at z-index: 15.
 *   3. Dark mode (prefers-color-scheme: dark) preserves dark palette colors and compact height.
 *
 * Usage:
 *   node scripts/test-web-dialog-focus.mjs [--html /path/to/index.html] [--screenshot /path/to/out.png]
 */

import assert from 'node:assert/strict';
import fs from 'node:fs';
import http from 'node:http';
import path from 'node:path';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const DEFAULT_HTML_PATH = path.resolve(__dirname, '../crates/yejian-web/web/index.html');

function parseArgs(argv) {
  let htmlPath = process.env.WEB_INDEX_HTML_PATH || DEFAULT_HTML_PATH;
  let screenshotPath = null;
  for (let i = 2; i < argv.length; i++) {
    if (argv[i] === '--html' && argv[i + 1]) {
      htmlPath = path.resolve(argv[++i]);
    } else if (argv[i] === '--screenshot' && argv[i + 1]) {
      screenshotPath = path.resolve(argv[++i]);
    }
  }
  return { htmlPath, screenshotPath };
}

function loadPlaywright() {
  const require = createRequire(import.meta.url);
  const candidates = [
    'playwright',
    'playwright-core',
    '@playwright/test',
    path.resolve(__dirname, '../mcp/node_modules/@playwright/test'),
    path.resolve(__dirname, '../mcp/node_modules/playwright-core'),
  ];
  for (const candidate of candidates) {
    try {
      const mod = require(candidate);
      if (mod?.chromium) {
        return mod.chromium;
      }
    } catch {
      // Try next resolution candidate.
    }
  }
  throw new Error(
    'Playwright is required to run this test. Install playwright / @playwright/test (e.g. `npm ci --prefix mcp`) or set NODE_PATH.',
  );
}

function resolveChromiumExecutable(chromium) {
  const envCandidates = [
    process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH,
    process.env.CHROME_BIN,
  ].filter(Boolean);
  for (const candidate of envCandidates) {
    if (fs.existsSync(candidate)) return candidate;
  }
  try {
    const bundled = chromium.executablePath();
    if (bundled && fs.existsSync(bundled)) {
      return undefined;
    }
  } catch {
    // Fall back to system Chrome below.
  }
  const systemCandidates = [
    '/usr/bin/google-chrome',
    '/usr/bin/chromium',
    '/usr/bin/chromium-browser',
  ];
  return systemCandidates.find((candidate) => fs.existsSync(candidate));
}

function startStaticServer(htmlPath) {
  const html = fs.readFileSync(htmlPath, 'utf8');
  const server = http.createServer((req, res) => {
    const pathname = new URL(req.url || '/', 'http://127.0.0.1').pathname;
    if (pathname === '/' || pathname === '/index.html') {
      res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' });
      res.end(html);
      return;
    }
    if (pathname === '/yejian-web.js') {
      res.writeHead(200, { 'Content-Type': 'application/javascript; charset=utf-8' });
      res.end('export default async function init() {};\n');
      return;
    }
    res.writeHead(204);
    res.end();
  });

  return new Promise((resolve) => {
    server.listen(0, '127.0.0.1', () => {
      const { port } = server.address();
      resolve({ server, url: `http://127.0.0.1:${port}/index.html` });
    });
  });
}

async function tabUntilFocused(page, targetId, maxTabs = 10) {
  for (let i = 0; i < maxTabs; i++) {
    await page.keyboard.press('Tab');
    const activeId = await page.evaluate(() => document.activeElement?.id ?? null);
    if (activeId === targetId) {
      return;
    }
  }
  const activeId = await page.evaluate(() => document.activeElement?.id ?? null);
  throw new Error(`Failed to focus #${targetId} via Tab within ${maxTabs} presses (activeElement=#${activeId})`);
}

async function measureFocusedElement(page, id) {
  return page.evaluate((targetId) => {
    const el = document.getElementById(targetId);
    if (!el) throw new Error(`Missing element #${targetId}`);
    const cs = getComputedStyle(el);
    const styleMap = typeof el.computedStyleMap === 'function' ? el.computedStyleMap() : null;
    const computedTop = styleMap?.get('top')?.toString() ?? cs.top;
    const computedBottom = styleMap?.get('bottom')?.toString() ?? cs.bottom;
    const rect = el.getBoundingClientRect();
    return {
      id: targetId,
      tagName: el.tagName.toLowerCase(),
      isActive: document.activeElement === el,
      focusVisible: el.matches(':focus-visible'),
      position: cs.position,
      top: cs.top,
      bottom: cs.bottom,
      computedTop,
      computedBottom,
      zIndex: cs.zIndex,
      borderColor: cs.borderColor,
      rect: {
        top: Math.round(rect.top * 100) / 100,
        bottom: Math.round(rect.bottom * 100) / 100,
        width: Math.round(rect.width * 100) / 100,
        height: Math.round(rect.height * 100) / 100,
      },
    };
  }, id);
}

async function main() {
  const { htmlPath, screenshotPath } = parseArgs(process.argv);
  const chromium = loadPlaywright();
  const executablePath = resolveChromiumExecutable(chromium);
  const { server, url } = await startStaticServer(htmlPath);

  const browser = await chromium.launch({
    headless: true,
    ...(executablePath ? { executablePath } : {}),
    args: ['--no-sandbox'],
  });

  try {
    const context = await browser.newContext({
      viewport: { width: 1280, height: 800 },
      colorScheme: 'light',
    });
    const page = await context.newPage();
    await page.goto(url, { waitUntil: 'domcontentloaded' });

    // Remove the loading splash screen (matching the initialized web reader state)
    // and populate a baseline header control plus a modal dialog inside #yejian_a11y_dialogs.
    await page.evaluate(() => {
      document.getElementById('yejian_loading')?.remove();

      const header = document.getElementById('yejian_a11y_header');
      const headerBtn = document.createElement('button');
      headerBtn.id = 'test_header_btn';
      headerBtn.type = 'button';
      headerBtn.className = 'a11y-sr';
      headerBtn.textContent = 'Open document';
      header.appendChild(headerBtn);
    });

    // 1. Baseline: non-dialog header control must anchor at the bottom offset.
    await tabUntilFocused(page, 'test_header_btn');
    const headerMetrics = await measureFocusedElement(page, 'test_header_btn');
    assert.equal(headerMetrics.isActive, true, 'header button should be activeElement');
    assert.equal(headerMetrics.focusVisible, true, 'header button should match :focus-visible');
    assert.equal(headerMetrics.position, 'fixed', 'header button should be position: fixed');
    assert.equal(headerMetrics.computedTop, 'auto', 'header button should keep computed top: auto');
    assert.equal(headerMetrics.bottom, '76px', 'header button should anchor at bottom: 76px');
    assert.ok(
      headerMetrics.rect.height > 0 && headerMetrics.rect.height <= 64,
      `header button height should be compact (<= 64px), got ${headerMetrics.rect.height}px`,
    );
    assert.equal(
      Math.round(800 - headerMetrics.rect.bottom),
      76,
      `header button should sit 76px above viewport bottom, got rect.bottom=${headerMetrics.rect.bottom}`,
    );
    console.log(
      `PASS [1/3]: Header control anchors at bottom (bottom=${headerMetrics.bottom}, height=${headerMetrics.rect.height}px)`,
    );

    // 2. Open a modal <dialog> inside #yejian_a11y_dialogs with <button>, <input>, and [tabindex].
    await page.evaluate(() => {
      const dialogs = document.getElementById('yejian_a11y_dialogs');
      const dlg = document.createElement('dialog');
      dlg.id = 'test_modal_dialog';
      dlg.setAttribute('aria-modal', 'true');

      const input = document.createElement('input');
      input.id = 'test_dialog_input';
      input.type = 'password';
      input.className = 'a11y-sr';
      input.setAttribute('aria-label', 'Document password');
      input.placeholder = 'Enter password';

      const button = document.createElement('button');
      button.id = 'test_dialog_button';
      button.type = 'button';
      button.className = 'a11y-sr';
      button.textContent = 'Unlock PDF';

      const tabItem = document.createElement('div');
      tabItem.id = 'test_dialog_tabindex';
      tabItem.tabIndex = 0;
      tabItem.className = 'a11y-sr';
      tabItem.textContent = 'Dialog keyboard item';

      dlg.append(input, button, tabItem);
      dialogs.appendChild(dlg);
      dlg.showModal();
    });

    // Tab through button -> [tabindex] -> input so every control receives keyboard :focus-visible.
    const dialogTargets = ['test_dialog_button', 'test_dialog_tabindex', 'test_dialog_input'];
    const dialogResults = [];
    for (const targetId of dialogTargets) {
      await tabUntilFocused(page, targetId);
      const metrics = await measureFocusedElement(page, targetId);
      dialogResults.push(metrics);

      if (screenshotPath && targetId === 'test_dialog_button') {
        await page.screenshot({ path: screenshotPath });
      }
    }

    for (const m of dialogResults) {
      assert.equal(m.isActive, true, `#${m.id} should be activeElement`);
      assert.equal(m.focusVisible, true, `#${m.id} (${m.tagName}) should match :focus-visible`);
      assert.equal(m.position, 'fixed', `#${m.id} should be position: fixed`);
      assert.equal(
        m.computedBottom,
        'auto',
        `#${m.id} (${m.tagName}) computed bottom should be 'auto', got '${m.computedBottom}' (height=${m.rect.height}px)`,
      );
      assert.equal(m.top, '16px', `#${m.id} (${m.tagName}) computed top should be '16px', got '${m.top}'`);
      assert.ok(
        m.rect.height > 0 && m.rect.height <= 64,
        `#${m.id} (${m.tagName}) height should be <= 64px, got ${m.rect.height}px`,
      );
      assert.equal(
        Math.round(m.rect.top),
        16,
        `#${m.id} (${m.tagName}) rect.top should be 16px, got ${m.rect.top}px`,
      );
      assert.equal(m.zIndex, '15', `#${m.id} (${m.tagName}) z-index should be 15, got ${m.zIndex}`);
    }
    console.log(
      `PASS [2/3]: Dialog controls render as compact top pills (${dialogResults
        .map((m) => `${m.tagName}:${m.rect.height}px`)
        .join(', ')})`,
    );

    // 3. Dark mode keeps compact pill geometry and dark theme border color.
    await page.emulateMedia({ colorScheme: 'dark' });
    await tabUntilFocused(page, 'test_dialog_button');
    const darkMetrics = await measureFocusedElement(page, 'test_dialog_button');
    assert.equal(darkMetrics.focusVisible, true, 'dark mode dialog button should match :focus-visible');
    assert.equal(darkMetrics.computedBottom, 'auto', 'dark mode dialog button computed bottom should be auto');
    assert.ok(
      darkMetrics.rect.height > 0 && darkMetrics.rect.height <= 64,
      `dark mode dialog button height should be <= 64px, got ${darkMetrics.rect.height}px`,
    );
    assert.equal(
      darkMetrics.borderColor,
      'rgb(110, 218, 199)',
      `dark mode dialog button should keep #6edac7 border color, got ${darkMetrics.borderColor}`,
    );
    console.log(
      `PASS [3/3]: Dark mode preserves compact pill geometry (height=${darkMetrics.rect.height}px, border=${darkMetrics.borderColor})`,
    );

    await context.close();
  } finally {
    await browser.close();
    await new Promise((resolve) => server.close(resolve));
  }
}

main().catch((err) => {
  console.error('FAIL:', err.message || err);
  process.exit(1);
});
