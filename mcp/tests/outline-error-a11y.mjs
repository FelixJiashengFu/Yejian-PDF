import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import http from 'node:http';
import path from 'node:path';
import { createRequire } from 'node:module';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const READER_HTML_PATH = path.resolve(__dirname, '..', 'ui', 'reader.html');

// Minimal valid 1x1 dark PNG for mocked page renders
const TINY_PNG_BASE64 =
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=';

async function loadPlaywrightAndAxe() {
  const require = createRequire(import.meta.url);
  let playwright = null;
  for (const pkg of ['playwright', 'playwright-core']) {
    try {
      playwright = require(pkg);
      break;
    } catch {
      // try next package name
    }
  }
  if (!playwright) {
    throw new Error(
      'Playwright is required to run this test. Install playwright or playwright-core and axe-core (or set NODE_PATH).',
    );
  }

  let axePath;
  try {
    axePath = require.resolve('axe-core');
  } catch {
    throw new Error('axe-core is required to run this test. Install axe-core (or set NODE_PATH).');
  }
  const axeSource = await fs.readFile(axePath, 'utf8');
  return { chromium: playwright.chromium, axeSource };
}

async function resolveChromeExecutable() {
  const candidates = [
    process.env.CHROME_PATH,
    process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH,
    '/usr/bin/google-chrome',
    '/usr/bin/chromium',
    '/usr/bin/chromium-browser',
  ].filter(Boolean);

  for (const candidate of candidates) {
    try {
      await fs.access(candidate);
      return candidate;
    } catch {
      // try next
    }
  }
  return undefined;
}

async function startMockReaderServer() {
  const readerHtml = await fs.readFile(READER_HTML_PATH, 'utf8');
  let outlineCalls = 0;

  const server = http.createServer(async (req, res) => {
    const url = new URL(req.url || '/', 'http://127.0.0.1');

    if (req.method === 'GET' && (url.pathname === '/' || url.pathname === '/reader')) {
      res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' });
      res.end(readerHtml);
      return;
    }

    if (req.method === 'GET' && url.pathname === '/health') {
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(
        JSON.stringify({
          status: 'ok',
          name: 'yejian-pdf-mcp',
          authRequired: false,
          endpoints: { mcp: '/mcp', reader: '/reader' },
        }),
      );
      return;
    }

    if (req.method === 'POST' && url.pathname === '/mcp') {
      const chunks = [];
      for await (const chunk of req) chunks.push(chunk);
      const body = JSON.parse(Buffer.concat(chunks).toString('utf8'));

      if (body.method === 'notifications/initialized') {
        res.writeHead(202);
        res.end();
        return;
      }

      const sendResult = (result) => {
        res.writeHead(200, {
          'Content-Type': 'application/json',
          'Mcp-Session-Id': 'test-session-1',
        });
        res.end(JSON.stringify({ jsonrpc: '2.0', id: body.id, result }));
      };

      if (body.method === 'initialize') {
        sendResult({
          protocolVersion: '2025-11-25',
          serverInfo: { name: 'yejian-pdf-mcp', version: '2.5.0' },
          capabilities: { tools: {} },
        });
        return;
      }

      if (body.method === 'tools/call') {
        const toolName = body.params?.name;
        if (toolName === 'yejian_app_bootstrap') {
          sendResult({
            structuredContent: {
              recent: [],
              preferences: { background: 'midnight', paperInk: 'obsidian' },
            },
          });
          return;
        }

        if (toolName === 'yejian_app_open_pdf') {
          sendResult({
            structuredContent: {
              docId: 'doc-outline-test',
              docKey: 'sample.pdf::1024',
              fileName: 'sample.pdf',
              fileSizeBytes: 1024,
              pageCount: 4,
              outline: [],
            },
          });
          return;
        }

        if (toolName === 'yejian_app_render_page') {
          sendResult({
            structuredContent: {
              page: body.params?.arguments?.page || 1,
              width: 595,
              height: 842,
              dataUrl: `data:image/png;base64,${TINY_PNG_BASE64}`,
            },
          });
          return;
        }

        if (toolName === 'yejian_app_annotations') {
          sendResult({
            structuredContent: {
              bookmarks: [],
              notes: [],
            },
          });
          return;
        }

        if (toolName === 'yejian_app_get_outline') {
          outlineCalls += 1;
          if (outlineCalls === 1) {
            sendResult({
              isError: true,
              content: [{ type: 'text', text: 'Simulated outline load failure' }],
            });
            return;
          }
          sendResult({
            structuredContent: {
              outline: [
                { title: 'Chapter 1: Introduction', page: 1, level: 0 },
                { title: '1.1 Overview', page: 2, level: 1 },
                { title: 'Chapter 2: Accessibility', page: 3, level: 0 },
              ],
            },
          });
          return;
        }

        sendResult({ structuredContent: {} });
        return;
      }
    }

    res.writeHead(404);
    res.end('Not found');
  });

  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  const address = server.address();
  return {
    baseUrl: `http://127.0.0.1:${address.port}`,
    getOutlineCalls: () => outlineCalls,
    close: () => new Promise((resolve) => server.close(resolve)),
  };
}

test('outline error alert renders outside #outlineTree with zero axe list violations and recovers on retry', async () => {
  const { chromium, axeSource } = await loadPlaywrightAndAxe();
  const executablePath = await resolveChromeExecutable();
  const server = await startMockReaderServer();
  const browser = await chromium.launch({
    headless: true,
    executablePath,
    args: ['--no-sandbox', '--disable-dev-shm-usage'],
  });

  try {
    const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
    await page.goto(`${server.baseUrl}/reader`, { waitUntil: 'domcontentloaded' });

    // Wait for initial reader bootstrap and open left drawer -> Outline tab
    await page.waitForSelector('#toggleDrawerBtn');
    await page.click('#toggleDrawerBtn');
    await page.waitForSelector('#tabLeftOutline', { state: 'visible' });
    await page.click('#tabLeftOutline');

    // Verify outline error state renders in sibling #outlineError with role="alert"
    await page.waitForSelector('#outlineError:not(.hidden)', { state: 'visible' });
    await page.waitForSelector('#retryOutlineBtn', { state: 'visible' });

    const errorState = await page.evaluate(() => {
      const errorEl = document.getElementById('outlineError');
      const listEl = document.getElementById('outlineTree');
      const panelEl = document.getElementById('panelOutline');
      return {
        errorRole: errorEl?.getAttribute('role'),
        errorHidden: errorEl?.classList.contains('hidden'),
        errorText: errorEl?.textContent || '',
        errorParentId: errorEl?.parentElement?.id,
        errorInsideList: Boolean(listEl?.contains(errorEl)),
        listHidden: listEl?.classList.contains('hidden'),
        listChildCount: listEl?.children.length ?? -1,
        listHasAlertChild: Boolean(listEl?.querySelector('[role="alert"]')),
        panelChildIds: Array.from(panelEl?.children || []).map((el) => el.id),
      };
    });

    assert.equal(errorState.errorRole, 'alert');
    assert.equal(errorState.errorHidden, false);
    assert.match(errorState.errorText, /Simulated outline load failure/);
    assert.equal(errorState.errorParentId, 'panelOutline');
    assert.equal(errorState.errorInsideList, false);
    assert.equal(errorState.listHidden, true);
    assert.equal(errorState.listChildCount, 0);
    assert.equal(errorState.listHasAlertChild, false);
    assert.deepEqual(errorState.panelChildIds, ['outlineError', 'outlineTree']);

    // Run axe-core on the error state
    await page.addScriptTag({ content: axeSource });
    const errorAxeResults = await page.evaluate(async () => {
      const fullListCheck = await window.axe.run(document, { runOnly: ['list', 'listitem'] });
      const panelCheck = await window.axe.run('#panelOutline');
      return {
        listViolations: fullListCheck.violations,
        panelViolations: panelCheck.violations,
      };
    });

    assert.deepEqual(
      errorAxeResults.listViolations,
      [],
      `Expected zero axe list/listitem violations in outline error state, got: ${JSON.stringify(errorAxeResults.listViolations)}`,
    );
    assert.deepEqual(
      errorAxeResults.panelViolations,
      [],
      `Expected zero axe violations in #panelOutline during error state, got: ${JSON.stringify(errorAxeResults.panelViolations)}`,
    );

    if (process.env.SCREENSHOT_DIR) {
      await page.screenshot({
        path: path.join(process.env.SCREENSHOT_DIR, 'outline-error-dark.png'),
      });
    }

    // Trigger retry and verify recovery
    await page.click('#retryOutlineBtn');
    await page.waitForSelector('#outlineTree:not(.hidden) > li > button.outline-btn', {
      state: 'visible',
    });

    const recoveredState = await page.evaluate(() => {
      const errorEl = document.getElementById('outlineError');
      const listEl = document.getElementById('outlineTree');
      const items = Array.from(listEl?.children || []);
      return {
        errorHidden: errorEl?.classList.contains('hidden'),
        errorHtml: errorEl?.innerHTML ?? null,
        listHidden: listEl?.classList.contains('hidden'),
        itemTags: items.map((el) => el.tagName),
        itemRoles: items.map((el) => el.getAttribute('role')),
        itemTitles: items.map((el) => el.textContent?.trim()),
      };
    });

    assert.equal(server.getOutlineCalls(), 2);
    assert.equal(recoveredState.errorHidden, true);
    assert.equal(recoveredState.errorHtml, '');
    assert.equal(recoveredState.listHidden, false);
    assert.deepEqual(recoveredState.itemTags, ['LI', 'LI', 'LI']);
    assert.deepEqual(recoveredState.itemRoles, [null, null, null]);
    assert.equal(recoveredState.itemTitles.length, 3);
    assert.match(recoveredState.itemTitles[0], /Chapter 1: Introduction/);

    // Run axe-core on the recovered outline state
    const recoveredAxeResults = await page.evaluate(async () => {
      const fullListCheck = await window.axe.run(document, { runOnly: ['list', 'listitem'] });
      const panelCheck = await window.axe.run('#panelOutline');
      return {
        listViolations: fullListCheck.violations,
        panelViolations: panelCheck.violations,
      };
    });

    assert.deepEqual(
      recoveredAxeResults.listViolations,
      [],
      `Expected zero axe list/listitem violations after outline recovery, got: ${JSON.stringify(recoveredAxeResults.listViolations)}`,
    );
    assert.deepEqual(
      recoveredAxeResults.panelViolations,
      [],
      `Expected zero axe violations in #panelOutline after recovery, got: ${JSON.stringify(recoveredAxeResults.panelViolations)}`,
    );

    if (process.env.SCREENSHOT_DIR) {
      await page.screenshot({
        path: path.join(process.env.SCREENSHOT_DIR, 'outline-recovered-dark.png'),
      });
    }
  } finally {
    await browser.close();
    await server.close();
  }
});
