#!/usr/bin/env node
/**
 * Automated headless Chromium i18n & WCAG 2.2 SC 3.1.2 regression test for mcp/ui/reader.html.
 *
 * Verifies:
 *   1. Loading reader.html in English mode (<html lang="en">) produces zero untagged CJK
 *      characters across visible and hidden text nodes, aria-label attributes, and title attributes.
 *   2. Opening #moreActionsPopover, #shortcutsControlCard, #openPopover, #searchBar,
 *      #stageErrorCard, and #annotationSyncBanner displays English strings with zero untagged CJK.
 *   3. Toggling language en -> zh-CN -> en updates #zoomBtn, toolbar tooltips (without duplicating
 *      shortcut suffixes), #saveNoteBtn, #pageSlotA/#pageSlotB, #pageCanvasA/#pageCanvasB,
 *      #pageTextLayerA/#pageTextLayerB, #outlineTree, #bookmarksList, and #notesList immediately
 *      while preserving keyboard focus inside #bookmarksList and #notesList.
 *
 * Usage:
 *   node mcp/scripts/test-reader-i18n.mjs [--html /path/to/reader.html]
 */

import http from 'node:http';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { spawn } from 'node:child_process';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const defaultHtmlPath = path.resolve(__dirname, '../ui/reader.html');

function parseArgs(argv) {
  let htmlPath = process.env.READER_HTML_PATH || defaultHtmlPath;
  for (let i = 2; i < argv.length; i++) {
    if (argv[i] === '--html' && argv[i + 1]) {
      htmlPath = path.resolve(argv[++i]);
    }
  }
  return { htmlPath };
}

function findChromeBinary() {
  const candidates = [
    process.env.CHROME_BIN,
    '/usr/bin/google-chrome',
    '/usr/bin/chromium',
    '/usr/bin/chromium-browser',
  ].filter(Boolean);
  for (const bin of candidates) {
    if (fs.existsSync(bin)) return bin;
  }
  throw new Error(`No headless Chromium binary found. Checked: ${candidates.join(', ')}`);
}

function sleep(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

async function fetchJson(url) {
  const res = await fetch(url);
  if (!res.ok) throw new Error(`HTTP ${res.status} fetching ${url}`);
  return res.json();
}

class CdpClient {
  constructor(wsUrl) {
    this.wsUrl = wsUrl;
    this.ws = null;
    this.nextId = 1;
    this.pending = new Map();
  }

  async connect() {
    await new Promise((resolve, reject) => {
      const ws = new WebSocket(this.wsUrl);
      this.ws = ws;
      ws.addEventListener('open', () => resolve(), { once: true });
      ws.addEventListener('error', (err) => reject(err), { once: true });
      ws.addEventListener('message', (event) => {
        const msg = JSON.parse(String(event.data));
        if (msg.id && this.pending.has(msg.id)) {
          const { resolve: res, reject: rej } = this.pending.get(msg.id);
          this.pending.delete(msg.id);
          if (msg.error) rej(new Error(`CDP error (${msg.error.code}): ${msg.error.message}`));
          else res(msg.result);
        }
      });
    });
  }

  send(method, params = {}) {
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      this.ws.send(JSON.stringify({ id, method, params }));
    });
  }

  async evaluate(expression) {
    const result = await this.send('Runtime.evaluate', {
      expression,
      awaitPromise: true,
      returnByValue: true,
    });
    if (result.exceptionDetails) {
      const text =
        result.exceptionDetails.exception?.description ||
        result.exceptionDetails.text ||
        'Unknown runtime exception';
      throw new Error(`Page evaluation failed: ${text}`);
    }
    return result.result?.value;
  }

  close() {
    if (this.ws) {
      try {
        this.ws.close();
      } catch {
        // Ignore close errors
      }
    }
  }
}

function assert(condition, message) {
  if (!condition) {
    throw new Error(`Assertion failed: ${message}`);
  }
}

async function main() {
  const { htmlPath } = parseArgs(process.argv);
  if (!fs.existsSync(htmlPath)) {
    throw new Error(`Reader HTML not found at ${htmlPath}`);
  }
  const htmlContent = fs.readFileSync(htmlPath, 'utf8');
  const chromeBin = findChromeBinary();

  const server = http.createServer((req, res) => {
    res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' });
    res.end(htmlContent);
  });

  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  const { port } = server.address();
  const pageUrl = `http://127.0.0.1:${port}/reader.html`;

  const userDataDir = fs.mkdtempSync('/tmp/yejian-i18n-chrome-');
  const chrome = spawn(
    chromeBin,
    [
      '--headless=new',
      '--no-sandbox',
      '--disable-gpu',
      '--disable-dev-shm-usage',
      '--lang=en-US',
      '--remote-debugging-port=0',
      `--user-data-dir=${userDataDir}`,
      pageUrl,
    ],
    { stdio: ['ignore', 'pipe', 'pipe'] }
  );

  let stderrBuf = '';
  let debugPort = null;
  chrome.stderr.on('data', (chunk) => {
    stderrBuf += chunk.toString('utf8');
    const match = stderrBuf.match(/DevTools listening on ws:\/\/127\.0\.0\.1:(\d+)\//);
    if (match) debugPort = Number(match[1]);
  });

  let cdp = null;
  try {
    const deadline = Date.now() + 20000;
    while (!debugPort && Date.now() < deadline) {
      if (chrome.exitCode !== null) {
        throw new Error(`Chrome exited prematurely (${chrome.exitCode}): ${stderrBuf}`);
      }
      await sleep(50);
    }
    if (!debugPort) {
      throw new Error(`Timed out waiting for Chrome DevTools port. stderr:\n${stderrBuf}`);
    }

    // Find the page target
    let target = null;
    while (!target && Date.now() < deadline) {
      try {
        const targets = await fetchJson(`http://127.0.0.1:${debugPort}/json/list`);
        target = targets.find((t) => t.type === 'page' && t.url && t.url.startsWith(`http://127.0.0.1:${port}`));
      } catch {
        // Retry until ready
      }
      if (!target) await sleep(100);
    }
    if (!target || !target.webSocketDebuggerUrl) {
      throw new Error('Could not locate page target in Chrome DevTools');
    }

    cdp = new CdpClient(target.webSocketDebuggerUrl);
    await cdp.connect();
    await cdp.send('Runtime.enable');

    // Wait for reader init & demo page render to complete
    const waitDeadline = Date.now() + 15000;
    let ready = false;
    while (!ready && Date.now() < waitDeadline) {
      ready = await cdp.evaluate(`(() => {
        const title = document.getElementById('docTitle');
        const slotA = document.getElementById('pageSlotA');
        const textLayerA = document.getElementById('pageTextLayerA');
        return Boolean(
          document.documentElement &&
          document.documentElement.lang === 'en' &&
          title && !title.classList.contains('doc-title-loading') &&
          slotA && !slotA.classList.contains('is-skeleton') &&
          textLayerA && textLayerA.textContent.trim().length > 0
        );
      })()`);
      if (!ready) await sleep(100);
    }
    assert(ready, 'Reader did not finish initializing in English mode within timeout');

    // Helper injected into page to audit for any untagged CJK across text nodes, aria-label, and title
    const auditFnSource = `(() => {
      const CJK_RE = /[\\u3400-\\u4dbf\\u4e00-\\u9fff\\uf900-\\ufaff]/;
      function hasZhLangAncestor(node) {
        let el = node.nodeType === Node.ELEMENT_NODE ? node : node.parentElement;
        while (el) {
          const lang = (el.getAttribute && el.getAttribute('lang')) || '';
          if (/^zh\\b/i.test(lang.trim())) return true;
          el = el.parentElement;
        }
        return false;
      }
      function describeEl(el) {
        if (!el) return '(null)';
        const id = el.id ? '#' + el.id : '';
        const cls = typeof el.className === 'string' && el.className.trim()
          ? '.' + el.className.trim().split(/\\s+/).slice(0, 2).join('.')
          : '';
        return (el.tagName || 'NODE').toLowerCase() + id + cls;
      }
      const findings = [];
      const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
      let node;
      while ((node = walker.nextNode())) {
        const parent = node.parentElement;
        if (!parent) continue;
        const tag = parent.tagName;
        if (tag === 'SCRIPT' || tag === 'STYLE' || tag === 'NOSCRIPT') continue;
        const text = node.nodeValue || '';
        if (CJK_RE.test(text) && !hasZhLangAncestor(node)) {
          findings.push({ kind: 'text', target: describeEl(parent), value: text.trim().slice(0, 120) });
        }
      }
      document.querySelectorAll('*').forEach((el) => {
        for (const attr of ['aria-label', 'title']) {
          const val = el.getAttribute(attr);
          if (val && CJK_RE.test(val) && !hasZhLangAncestor(el)) {
            findings.push({ kind: attr, target: describeEl(el), value: val.slice(0, 120) });
          }
        }
      });
      return {
        lang: document.documentElement.lang,
        title: document.title,
        findings,
      };
    })()`;

    // 1. Baseline English-mode DOM audit
    const initialAudit = await cdp.evaluate(auditFnSource);
    assert(initialAudit.lang === 'en', `Expected <html lang="en">, got "${initialAudit.lang}"`);
    assert(
      initialAudit.findings.length === 0,
      `Found ${initialAudit.findings.length} untagged CJK finding(s) on initial English load:\n` +
        initialAudit.findings.map((f) => `  [${f.kind}] ${f.target}: ${f.value}`).join('\n')
    );
    console.log('PASS [1/4]: Initial English load has 0 untagged CJK findings');

    // 2. Open interactive panels & enable dual-page spread, then audit again
    const panelsState = await cdp.evaluate(`(async () => {
      document.getElementById('openMenuBtn').click();
      document.getElementById('connectMcpBtn').click(); // triggers empty-URL inline error in English
      document.getElementById('moreActionsBtn').click();
      document.getElementById('toggleSearchBtn').click();
      document.getElementById('toggleAppearanceBtn').click();
      document.getElementById('toggleDrawerBtn').click();
      document.getElementById('tabLeftOutline').click();
      document.getElementById('tabLeftNotes').click();
      document.getElementById('toggleDualBtn').click();
      await new Promise((r) => setTimeout(r, 350));
      return {
        moreTitle: document.querySelector('#moreActionsPopover .panel-title')?.textContent?.trim(),
        shortcutsTitle: document.querySelector('#shortcutsControlCard .section-label')?.textContent?.trim(),
        demoNote: document.getElementById('demoModeNote')?.textContent?.trim(),
        mcpConnectError: document.getElementById('mcpConnectError')?.textContent?.trim(),
        searchCaseAria: document.getElementById('searchCaseBtn')?.getAttribute('aria-label'),
        searchRegexAria: document.getElementById('searchRegexBtn')?.getAttribute('aria-label'),
        stageErrorTitle: document.getElementById('stageErrorTitle')?.textContent?.trim(),
        zoomAria: document.getElementById('zoomBtn')?.getAttribute('aria-label'),
        slotALabel: document.getElementById('pageSlotA')?.getAttribute('aria-label'),
        slotBLabel: document.getElementById('pageSlotB')?.getAttribute('aria-label'),
        canvasALabel: document.getElementById('pageCanvasA')?.getAttribute('aria-label'),
        canvasBLabel: document.getElementById('pageCanvasB')?.getAttribute('aria-label'),
        textLayerA: document.getElementById('pageTextLayerA')?.textContent?.trim(),
        textLayerB: document.getElementById('pageTextLayerB')?.textContent?.trim(),
        outlineItems: Array.from(document.querySelectorAll('#outlineTree .outline-btn span:first-child')).map((s) => s.textContent.trim()),
      };
    })()`);

    const interactiveAudit = await cdp.evaluate(auditFnSource);
    assert(
      interactiveAudit.findings.length === 0,
      `Found ${interactiveAudit.findings.length} untagged CJK finding(s) with panels open:\n` +
        interactiveAudit.findings.map((f) => `  [${f.kind}] ${f.target}: ${f.value}`).join('\n')
    );
    assert(panelsState.moreTitle === 'More Actions', `Unexpected #moreActionsPopover title: ${panelsState.moreTitle}`);
    assert(panelsState.shortcutsTitle === 'Keyboard Shortcuts', `Unexpected #shortcutsControlCard title: ${panelsState.shortcutsTitle}`);
    assert(/Page 1 of 4/i.test(panelsState.slotALabel || ''), `Unexpected #pageSlotA aria-label: ${panelsState.slotALabel}`);
    assert(/Page 2 of 4/i.test(panelsState.slotBLabel || ''), `Unexpected #pageSlotB aria-label: ${panelsState.slotBLabel}`);
    assert(/Choose zoom level/i.test(panelsState.zoomAria || ''), `Unexpected #zoomBtn aria-label: ${panelsState.zoomAria}`);
    assert(panelsState.outlineItems.length >= 4, `Expected demo outline items, got ${panelsState.outlineItems.length}`);
    console.log('PASS [2/4]: Open popovers, drawers, error controls, and dual-page spread are localized in English');

    // 3. Live toggle en -> zh-CN -> en, verifying immediate updates & focus preservation
    const toggleResult = await cdp.evaluate(`(() => {
      const zhBtn = document.querySelector('#langSelector [data-lang="zh-CN"]');
      const enBtn = document.querySelector('#langSelector [data-lang="en"]');

      // Focus bookmark jump button before switching to zh-CN
      const bmBtn = document.querySelector('#bookmarksList [data-bm-jump]');
      if (bmBtn) bmBtn.focus();
      const bmFocusBefore = document.activeElement;

      zhBtn.click();

      const zhSnapshot = {
        lang: document.documentElement.lang,
        bmFocusPreserved: bmBtn ? document.activeElement === bmFocusBefore : false,
        zoomAria: document.getElementById('zoomBtn').getAttribute('aria-label'),
        drawerTitle: document.getElementById('toggleDrawerBtn').title,
        dualTitle: document.getElementById('toggleDualBtn').title,
        saveNoteText: document.getElementById('saveNoteBtn').textContent.trim(),
        slotALabel: document.getElementById('pageSlotA').getAttribute('aria-label'),
        slotBLabel: document.getElementById('pageSlotB').getAttribute('aria-label'),
        canvasALabel: document.getElementById('pageCanvasA').getAttribute('aria-label'),
        canvasBLabel: document.getElementById('pageCanvasB').getAttribute('aria-label'),
        textLayerA: document.getElementById('pageTextLayerA').textContent.trim(),
        textLayerB: document.getElementById('pageTextLayerB').textContent.trim(),
        outlineFirst: document.querySelector('#outlineTree .outline-btn span:first-child')?.textContent?.trim(),
        noteJumpText: document.querySelector('#notesList [data-note-jump]')?.textContent?.trim(),
      };

      // Focus note jump button before switching back to en
      const noteBtn = document.querySelector('#notesList [data-note-jump]');
      if (noteBtn) noteBtn.focus();
      const noteFocusBefore = document.activeElement;

      enBtn.click();
      // Toggle once more to verify idempotency (no duplicated shortcut suffixes)
      zhBtn.click();
      enBtn.click();

      const enSnapshot = {
        lang: document.documentElement.lang,
        noteFocusPreserved: noteBtn ? document.activeElement === noteFocusBefore : false,
        zoomAria: document.getElementById('zoomBtn').getAttribute('aria-label'),
        drawerTitle: document.getElementById('toggleDrawerBtn').title,
        dualTitle: document.getElementById('toggleDualBtn').title,
        saveNoteText: document.getElementById('saveNoteBtn').textContent.trim(),
        slotALabel: document.getElementById('pageSlotA').getAttribute('aria-label'),
        slotBLabel: document.getElementById('pageSlotB').getAttribute('aria-label'),
        canvasALabel: document.getElementById('pageCanvasA').getAttribute('aria-label'),
        canvasBLabel: document.getElementById('pageCanvasB').getAttribute('aria-label'),
        textLayerA: document.getElementById('pageTextLayerA').textContent.trim(),
        textLayerB: document.getElementById('pageTextLayerB').textContent.trim(),
        outlineFirst: document.querySelector('#outlineTree .outline-btn span:first-child')?.textContent?.trim(),
        noteJumpText: document.querySelector('#notesList [data-note-jump]')?.textContent?.trim(),
      };

      return { zhSnapshot, enSnapshot };
    })()`);

    const { zhSnapshot, enSnapshot } = toggleResult;
    assert(zhSnapshot.lang === 'zh-CN', `Expected zh-CN after toggle, got ${zhSnapshot.lang}`);
    assert(zhSnapshot.bmFocusPreserved, 'Keyboard focus in #bookmarksList was lost on language toggle');
    assert(zhSnapshot.zoomAria.includes('选择缩放比例'), `Expected Chinese #zoomBtn aria-label, got ${zhSnapshot.zoomAria}`);
    assert(zhSnapshot.drawerTitle === '目录 / 缩略图 / 笔记 (T)', `Unexpected zh drawer title: ${zhSnapshot.drawerTitle}`);
    assert(zhSnapshot.saveNoteText === '保存笔记', `Unexpected zh #saveNoteBtn text: ${zhSnapshot.saveNoteText}`);
    assert(zhSnapshot.slotALabel.includes('第 1 页'), `Unexpected zh #pageSlotA label: ${zhSnapshot.slotALabel}`);
    assert(zhSnapshot.slotBLabel.includes('第 2 页'), `Unexpected zh #pageSlotB label: ${zhSnapshot.slotBLabel}`);
    assert(zhSnapshot.textLayerA.includes('第 1 页'), `Unexpected zh #pageTextLayerA: ${zhSnapshot.textLayerA}`);
    assert(zhSnapshot.textLayerB.includes('第 2 页'), `Unexpected zh #pageTextLayerB: ${zhSnapshot.textLayerB}`);
    assert(zhSnapshot.outlineFirst === '封面 · 安静的力量', `Unexpected zh outline first item: ${zhSnapshot.outlineFirst}`);
    assert(zhSnapshot.noteJumpText === '第 2 页', `Unexpected zh note jump text: ${zhSnapshot.noteJumpText}`);

    assert(enSnapshot.lang === 'en', `Expected en after toggle back, got ${enSnapshot.lang}`);
    assert(enSnapshot.noteFocusPreserved, 'Keyboard focus in #notesList was lost on language toggle');
    assert(/Choose zoom level/i.test(enSnapshot.zoomAria), `Expected English #zoomBtn aria-label, got ${enSnapshot.zoomAria}`);
    assert(enSnapshot.drawerTitle === 'Outline / Thumbnails / Notes (T)', `Unexpected en drawer title: ${enSnapshot.drawerTitle}`);
    assert(enSnapshot.dualTitle === 'Single / Two-page spread (D)', `Unexpected en dual title: ${enSnapshot.dualTitle}`);
    assert(enSnapshot.saveNoteText === 'Save', `Unexpected en #saveNoteBtn text: ${enSnapshot.saveNoteText}`);
    assert(enSnapshot.slotALabel === 'Page 1 of 4', `Unexpected en #pageSlotA label: ${enSnapshot.slotALabel}`);
    assert(enSnapshot.slotBLabel === 'Page 2 of 4', `Unexpected en #pageSlotB label: ${enSnapshot.slotBLabel}`);
    assert(enSnapshot.textLayerA.includes('Page 1 of 4'), `Unexpected en #pageTextLayerA: ${enSnapshot.textLayerA}`);
    assert(enSnapshot.textLayerB.includes('Page 2 of 4'), `Unexpected en #pageTextLayerB: ${enSnapshot.textLayerB}`);
    assert(enSnapshot.outlineFirst === 'Cover · The Power of Quiet', `Unexpected en outline first item: ${enSnapshot.outlineFirst}`);
    assert(enSnapshot.noteJumpText === 'Page 2', `Unexpected en note jump text: ${enSnapshot.noteJumpText}`);
    console.log('PASS [3/4]: Live en <-> zh-CN toggling updates all dynamic surfaces idempotently and preserves focus');

    // 4. Final English-mode DOM audit after toggling back and forth
    const finalAudit = await cdp.evaluate(auditFnSource);
    assert(
      finalAudit.findings.length === 0,
      `Found ${finalAudit.findings.length} untagged CJK finding(s) after toggling back to English:\n` +
        finalAudit.findings.map((f) => `  [${f.kind}] ${f.target}: ${f.value}`).join('\n')
    );
    console.log('PASS [4/4]: Final English-mode DOM audit after locale round-trip has 0 untagged CJK findings');
  } finally {
    if (cdp) cdp.close();
    try {
      chrome.kill('SIGKILL');
    } catch {
      // Ignore
    }
    server.close();
    try {
      fs.rmSync(userDataDir, { recursive: true, force: true });
    } catch {
      // Ignore
    }
  }
}

main().catch((err) => {
  console.error('FAIL:', err.message || err);
  process.exit(1);
});
