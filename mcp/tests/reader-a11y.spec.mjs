import fs from 'node:fs';
import http from 'node:http';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { expect, test } from '@playwright/test';
import AxeBuilder from '@axe-core/playwright';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const READER_HTML_PATH = path.resolve(__dirname, '..', 'ui', 'reader.html');

let server;
let baseUrl;

test.beforeAll(async () => {
  const html = fs.readFileSync(READER_HTML_PATH, 'utf8');
  server = http.createServer((req, res) => {
    const pathname = new URL(req.url || '/', 'http://127.0.0.1').pathname;
    if (pathname === '/' || pathname === '/reader.html') {
      res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' });
      res.end(html);
      return;
    }
    res.writeHead(404);
    res.end('Not found');
  });

  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  const { port } = server.address();
  baseUrl = `http://127.0.0.1:${port}/reader.html`;
});

test.afterAll(async () => {
  if (server) {
    await new Promise((resolve) => server.close(resolve));
  }
});

test.describe('Appearance button accessibility (WCAG 2.5.3 Label in Name)', () => {
  test('English desktop (1280x800): #toggleAppearanceBtn passes axe label-content-name-mismatch', async ({
    browser,
  }) => {
    const context = await browser.newContext({
      locale: 'en-US',
      viewport: { width: 1280, height: 800 },
    });
    const page = await context.newPage();

    await page.goto(baseUrl, { waitUntil: 'domcontentloaded' });
    await expect(page.locator('html')).toHaveAttribute('lang', 'en');

    const btn = page.locator('#toggleAppearanceBtn');
    const label = btn.locator('.btn-label');

    await expect(btn).toBeVisible();
    await expect(label).toBeVisible();
    await expect(label).toHaveText('Style');
    await expect(btn).toHaveAttribute('aria-label', 'Style and appearance');

    const axeResults = await new AxeBuilder({ page })
      .include('#toggleAppearanceBtn')
      .withRules(['label-content-name-mismatch'])
      .analyze();

    expect(axeResults.violations).toEqual([]);

    await context.close();
  });

  test('English mobile (375x812): #toggleAppearanceBtn keeps non-empty aria-label when .btn-label is hidden', async ({
    browser,
  }) => {
    const context = await browser.newContext({
      locale: 'en-US',
      viewport: { width: 375, height: 812 },
    });
    const page = await context.newPage();

    await page.goto(baseUrl, { waitUntil: 'domcontentloaded' });
    await expect(page.locator('html')).toHaveAttribute('lang', 'en');

    const btn = page.locator('#toggleAppearanceBtn');
    const label = btn.locator('.btn-label');

    await expect(btn).toBeVisible();
    await expect(label).toBeHidden();

    const ariaLabel = await btn.getAttribute('aria-label');
    expect(ariaLabel).toBeTruthy();
    expect(ariaLabel.trim()).toBe('Style and appearance');

    const axeResults = await new AxeBuilder({ page })
      .include('#toggleAppearanceBtn')
      .withRules(['label-content-name-mismatch', 'button-name'])
      .analyze();

    expect(axeResults.violations).toEqual([]);

    await context.close();
  });

  test('Chinese desktop (1280x800): #toggleAppearanceBtn remains localized and passes axe label-content-name-mismatch', async ({
    browser,
  }) => {
    const context = await browser.newContext({
      locale: 'zh-CN',
      viewport: { width: 1280, height: 800 },
    });
    const page = await context.newPage();

    await page.goto(baseUrl, { waitUntil: 'domcontentloaded' });
    await expect(page.locator('html')).toHaveAttribute('lang', 'zh-CN');

    const btn = page.locator('#toggleAppearanceBtn');
    const label = btn.locator('.btn-label');

    await expect(label).toHaveText('外观');
    await expect(btn).toHaveAttribute('aria-label', '阅读外观');

    const axeResults = await new AxeBuilder({ page })
      .include('#toggleAppearanceBtn')
      .withRules(['label-content-name-mismatch'])
      .analyze();

    expect(axeResults.violations).toEqual([]);

    await context.close();
  });
});
