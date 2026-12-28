// Exercise the actual wasm UI and service worker, with a temporary loopback TLS certificate.
// Run: npm ci --prefix mcp && CHROME_BIN=/path/to/chrome node scripts/test-web-reader.mjs target/web
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { createHash, X509Certificate } from 'node:crypto';
import { createReadStream, existsSync, mkdtempSync, readFileSync, rmSync, statSync } from 'node:fs';
import { createServer } from 'node:https';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import { extname, join, resolve, sep } from 'node:path';

const { chromium } = createRequire(new URL('../mcp/package.json', import.meta.url))('@playwright/test');
const root = resolve(process.argv[2] || 'target/web');
const scratch = mkdtempSync(join(tmpdir(), 'yejian-web-test-'));
const prefix = '/Yejian-PDF/';
const types = {
  '.html': 'text/html; charset=utf-8', '.js': 'text/javascript', '.wasm': 'application/wasm',
  '.pdf': 'application/pdf', '.png': 'image/png', '.glb': 'model/gltf-binary',
  '.webmanifest': 'application/manifest+json',
};
const requests = [];
let browser, server;

try {
  execFileSync('openssl', [
    'req', '-x509', '-newkey', 'rsa:2048', '-nodes', '-days', '1', '-subj', '/CN=localhost',
    '-keyout', 'localhost.key', '-out', 'localhost.crt',
  ], { cwd: scratch, stdio: 'ignore' });
  const cert = readFileSync(join(scratch, 'localhost.crt'));
  const spki = new X509Certificate(cert).publicKey.export({ format: 'der', type: 'spki' });
  const fingerprint = createHash('sha256').update(spki).digest('base64');
  server = createServer({ cert, key: readFileSync(join(scratch, 'localhost.key')) }, (req, res) => {
    const pathname = new URL(req.url, 'https://localhost').pathname;
    const file = resolve(root, pathname.slice(prefix.length) || 'index.html');
    if (!pathname.startsWith(prefix) || !file.startsWith(root + sep)
        || !existsSync(file) || !statSync(file).isFile()) {
      res.writeHead(404).end();
      return;
    }
    requests.push(pathname);
    res.writeHead(200, {
      'Content-Type': types[extname(file)] || 'application/octet-stream',
      'Content-Length': statSync(file).size,
      'Cache-Control': 'no-store',
    });
    createReadStream(file).pipe(res);
  });
  await new Promise((done, fail) => server.once('error', fail).listen(0, '127.0.0.1', done));
  const url = 'https://127.0.0.1:' + server.address().port + prefix;
  browser = await chromium.launch({
    headless: true,
    executablePath: process.env.CHROME_BIN || undefined,
    args: ['--use-angle=swiftshader', '--enable-unsafe-swiftshader',
      '--ignore-certificate-errors-spki-list=' + fingerprint],
  });
  const context = await browser.newContext({
    viewport: { width: 1200, height: 800 }, locale: 'zh-CN', acceptDownloads: true,
  });
  const page = await context.newPage();
  const errors = [];
  page.setDefaultTimeout(30000);
  page.on('pageerror', error => errors.push(error.message));
  const element = id => page.locator('#' + id);
  const ready = id => element(id).waitFor({ state: 'visible' });
  const press = async (id, key = 'Enter') => {
    await ready(id);
    await element(id).press(key);
  };
  const focused = id => page.waitForFunction(id => document.activeElement?.id === id, id);
  const aria = (id, attr, value) => page.waitForFunction(
    ([id, attr, value]) => document.getElementById(id)?.getAttribute(attr) === value, [id, attr, value],
  );
  const resize = async (width, height) => {
    await page.setViewportSize({ width, height });
    await page.waitForFunction(width => document.getElementById('yejian_canvas').width === width, width);
    // Wait for the resize observer and the next painted frame.
    await page.evaluate(() => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done))));
  };
  const openSample = async () => {
    await press('yejian_a11y_welcome_sample');
    await ready('yejian_a11y_page_info');
    await page.waitForFunction(() => document.querySelector('#yejian_a11y_page_info')?.textContent.includes('153'));
  };
  const model = async () => {
    const [download] = await Promise.all([page.waitForEvent('download'), press('yejian_pet_export_glb')]);
    const bytes = readFileSync(await download.path());
    assert.equal(bytes.toString('ascii', 0, 4), 'glTF');
    assert.equal(bytes.readUInt32LE(8), bytes.length);
    return bytes;
  };

  await page.goto(url, { waitUntil: 'load' });
  await ready('yejian_a11y_welcome_sample');
  await page.waitForFunction(() => Boolean(navigator.serviceWorker.controller));
  assert.ok(!requests.some(name => name.endsWith('.pdf') || name.endsWith('.glb')));
  // Use Chromium pointer input so both the canvas and the page listeners run.
  const pen = await context.newCDPSession(page);
  for (const [type, buttons] of [['mousePressed', 1], ['mouseReleased', 0]]) {
    await pen.send('Input.dispatchMouseEvent', {
      type, pointerType: 'pen', button: 'left', x: 34, y: 100, buttons, clickCount: 1,
    });
    assert.equal(await page.evaluate(() => window.__yejianPen), Boolean(buttons));
  }
  await pen.detach();
  await openSample();
  console.log('Opened the cached application and its 153-page sample');

  await press('yejian_a11y_search_btn');
  await ready('yejian_a11y_search_input');
  await element('yejian_a11y_search_input').fill('我');
  await press('yejian_a11y_search_input');
  await ready('yejian_a11y_search_hit_4');
  await press('yejian_a11y_search_next');
  await press('yejian_a11y_search_close');
  await press('yejian_a11y_bookmark_btn');
  await aria('yejian_a11y_bookmark_btn', 'aria-pressed', 'true');
  const pageAtMatch = await element('yejian_a11y_page_info').textContent();
  await press('yejian_a11y_rotate_cw');
  await aria('yejian_a11y_rotate_cw', 'aria-pressed', 'true');
  await resize(1024, 768);
  assert.equal(await element('yejian_a11y_page_info').textContent(), pageAtMatch);
  await press('yejian_a11y_drawer_btn');
  await press('yejian_a11y_tab_clarity');
  await press('yejian_contrast', 'ArrowRight');
  await aria('yejian_contrast', 'aria-valuetext', '1.01');
  await press('yejian_reset_clarity');
  await aria('yejian_contrast', 'aria-valuetext', '1.00');
  await press('yejian_a11y_drawer_close');
  console.log('Verified keyboard search, bookmark and clarity controls');

  // Generate one record in this throwaway profile. During a second flight,
  // leave keyboard focus on the record while the clock ticks.
  await press('yejian_a11y_flight_btn');
  await press('yejian_a11y_flight_tab_flight');
  const hide = element('yejian_a11y_flight_auto_hide');
  if (await hide.isChecked()) await hide.press('Space');
  await aria('yejian_a11y_flight_auto_hide', 'aria-checked', 'false');
  await press('yejian_a11y_flight_takeoff');
  await press('yejian_a11y_flight_end');
  await focused('yejian_a11y_flight_abort_cancel');
  await press('yejian_a11y_flight_abort_divert');
  await press('yejian_a11y_flight_takeoff');
  await ready('yejian_a11y_flight_pause');
  await press('yejian_a11y_flight_tab_log');
  // The semantic tree already contains a hidden Log panel. Wait for the wasm
  // frame that activates it before attempting to focus a button inside it.
  await aria('yejian_a11y_flight_tab_log', 'aria-selected', 'true');
  const record = page.locator('#yejian_a11y_flight_log_list button').first();
  await record.waitFor({ state: 'visible' });
  await record.focus();
  const original = await record.elementHandle();
  assert.ok(await original.evaluate(el => document.activeElement === el),
    'The visible flight record did not receive keyboard focus');
  const timer = await element('yejian_a11y_flight_summary').textContent();
  await page.waitForFunction(previous =>
    document.getElementById('yejian_a11y_flight_summary').textContent !== previous, timer);
  assert.ok(await original.evaluate(el => el.isConnected && document.activeElement === el),
    'Countdown refresh lost the focused flight record');
  await original.dispose();
  await press('yejian_a11y_flight_tab_flight');
  await press('yejian_a11y_flight_end');
  await press('yejian_a11y_flight_abort_discard');
  await press('yejian_a11y_flight_close');
  console.log('Verified keyboard focus across an actual countdown update');

  await resize(390, 844);
  assert.equal(await element('yejian_a11y_page_info').textContent(), pageAtMatch);
  console.log('Kept the same reading page through rotation and two resizes', pageAtMatch);
  await press('yejian_pet_toggle');
  await ready('yejian_pet_adopt_name');
  await element('yejian_pet_adopt_name').fill('小粒');
  await press('yejian_pet_adopt_submit');
  await press('yejian_pet_tab_garden');
  await press('yejian_pet_decor_7');
  await focused('yejian_pet_cancel');
  await press('yejian_pet_cancel');
  await press('yejian_pet_tab_games');
  await press('yejian_pet_start_catch');
  await focused('yejian_pet_catch_left');
  await press('yejian_pet_game_back');
  await press('yejian_pet_start_memory');
  await focused('yejian_pet_memory_card_0');
  await aria('yejian_pet_memory_card_0', 'aria-pressed', 'false');
  const card = element('yejian_pet_memory_card_0');
  const other = element('yejian_pet_memory_card_1');
  assert.equal(await card.textContent(), '第 1 张牌');
  await press('yejian_pet_memory_card_0');
  await aria('yejian_pet_memory_card_0', 'aria-pressed', 'true');
  assert.ok((await card.textContent()).length > 0);
  assert.notEqual(await card.textContent(), '第 1 张牌');
  assert.equal(await other.textContent(), '第 2 张牌');
  await aria('yejian_pet_memory_card_1', 'aria-pressed', 'false');
  await press('yejian_pet_game_back');
  await focused('yejian_pet_start_memory');
  await press('yejian_pet_tab_settings');
  await press('yejian_pet_nw');
  assert.ok(!requests.some(name => name.endsWith('.glb')));
  const first = await model();
  assert.equal(requests.filter(name => name.endsWith('.glb')).length, 1);
  console.log('Verified garden preview, game focus and on-demand model export');

  await context.setOffline(true);
  await page.reload({ waitUntil: 'load' });
  await openSample();
  await press('yejian_pet_toggle');
  await press('yejian_pet_tab_settings');
  assert.ok(first.equals(await model()), 'Offline model bytes differ from the first download');
  assert.deepEqual(errors, []);
  console.log('Verified offline reload, sample book and model bytes');
} finally {
  await browser?.close();
  server?.close();
  rmSync(scratch, { recursive: true, force: true });
}
