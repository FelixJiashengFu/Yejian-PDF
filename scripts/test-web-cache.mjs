// Run with node scripts/test-web-cache.mjs target/web after scripts/build_web.sh.
// Verify the shipped service worker against an isolated, in-memory CacheStorage.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import vm from 'node:vm';

const site = process.argv[2] || 'target/web';
const scope = 'https://reader.example/Yejian-PDF/';
const url = file => new URL(file, scope).href;
const source = fs.readFileSync(path.join(site, 'sw.js'), 'utf8');
assert.doesNotMatch(source, /__(VERSION|ASSET_REVISION|BUNDLED_MODULES|LAZY_MODELS)__/);

const stored = new Map();
const handlers = new Map();
let online = true;
let reads = 0;
const caches = {
  keys: async () => [...stored.keys()],
  delete: async key => stored.delete(key),
  async open(key) {
    if (!stored.has(key)) stored.set(key, new Map());
    const entries = stored.get(key);
    return {
      async addAll(files) {
        for (const file of files) {
          assert.ok(fs.existsSync(path.join(site, file)), 'Missing shell file ' + file);
          assert.doesNotMatch(file, /\.(?:glb|pdf)$/, 'Optional assets must load on demand');
          entries.set(url(file), file);
        }
      },
      async match(key) { return entries.get(key); },
      async put(key, response) {
        // Deliberately resolve after the response. The worker must stay alive.
        await new Promise(resolve => setImmediate(resolve));
        entries.set(key, response);
      },
    };
  },
};
await caches.open('other-project');
await caches.open('yejian-web-older-build');
const self = {
  registration: {scope},
  addEventListener: (type, handler) => handlers.set(type, handler),
  skipWaiting: async () => {},
  clients: { claim: async () => {} },
};
vm.runInNewContext(source, {
  self, URL, caches, location: new URL(scope),
  async fetch(request) {
    if (!online) throw new Error('offline');
    reads++;
    return new Response(new URL(request.url).pathname);
  },
});

async function dispatch(type, request) {
  let lifetime, response;
  handlers.get(type)({
    request,
    waitUntil(promise) { lifetime = promise; },
    respondWith(promise) { response = promise; },
  });
  await lifetime;
  return response;
}

await dispatch('install');
await dispatch('activate');
assert.ok(stored.has('other-project'));
assert.ok(!stored.has('yejian-web-older-build'));
const get = name => dispatch('fetch', new Request(url(name)));
assert.equal(await get('yejian-web_bg.wasm'), 'yejian-web_bg.wasm');
assert.equal(await get('private.pdf'), undefined);
assert.equal(await get('../other/book.pdf'), undefined);
assert.equal(await get('pet/unknown.glb'), undefined);
assert.equal(reads, 0);

const models = fs.readdirSync(path.join(site, 'pet')).filter(name => name.endsWith('.glb'));
assert.equal(models.length, 5);
for (const file of ['nahan-luxun.pdf', ...models.map(name => 'pet/' + name)]) {
  const response = await get(file);
  assert.equal(await response.text(), new URL(url(file)).pathname);
}
assert.equal(reads, 6);
online = false;
for (const file of ['nahan-luxun.pdf', ...models.map(name => 'pet/' + name)]) {
  assert.equal((await get(file)).status, 200);
}
assert.equal(reads, 6);
console.log('PASS offline shell, scoped cleanup and first-use caching for the sample and five models');
