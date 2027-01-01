// Only cache files shipped with this reader. A user-selected book never enters Cache Storage.
const CACHE = "yejian-web-2.9.0-1798768309";
const ASSETS = "yejian-assets-e738098c28c7fbd1";
const SHELL = [
  "./",
  "snippets/yejian-web-ddbe5f20b2c9fdf2/inline0.js",
  "snippets/yejian-web-ddbe5f20b2c9fdf2/inline1.js",
  "snippets/yejian-web-ddbe5f20b2c9fdf2/inline2.js",
  "index.html",
  "manifest.webmanifest",
  "yejian-web.js",
  "yejian-web_bg.wasm",
  "icons/icon-192.png",
  "icons/icon-512.png",
  "icons/apple-touch-icon.png",
];
const LAZY = [
  "nahan-luxun.pdf",
  "pet/astra.glb",
  "pet/budi-midnight.glb",
  "pet/budi-plain.glb",
  "pet/budi-rose.glb",
  "pet/budi.glb",
];
const resource = (path) => new URL(path, self.registration.scope).href;
const shellUrls = new Set(SHELL.map(resource));
const lazyUrls = new Set(LAZY.map(resource));

self.addEventListener("install", (event) => {
  event.waitUntil(caches.open(CACHE).then((c) => c.addAll(SHELL)).then(() => self.skipWaiting()));
});

self.addEventListener("activate", (event) => {
  // Project sites share a GitHub Pages origin. Leave other applications' caches alone.
  event.waitUntil(
    caches.keys()
      .then((keys) => Promise.all(keys
        .filter((key) => /^yejian-(web|assets)-/.test(key) && key !== CACHE && key !== ASSETS)
        .map((key) => caches.delete(key))))
      .then(() => self.clients.claim())
  );
});

self.addEventListener("fetch", (event) => {
  const req = event.request;
  if (req.method !== "GET" || req.headers.has("range")) return;
  const url = new URL(req.url);
  url.search = "";
  const lazy = lazyUrls.has(url.href);
  if (!lazy && !shellUrls.has(url.href)) return;
  // Register the lifetime promise synchronously. Cache writes may outlive the response.
  let write;
  const response = (async () => {
    const cache = await caches.open(lazy ? ASSETS : CACHE).catch(() => null);
    const cached = await cache?.match(url.href).catch(() => null);
    if (cached) return cached;
    const fresh = await fetch(req);
    if (cache && lazy && fresh.ok && fresh.status === 200) {
      write = cache.put(url.href, fresh.clone()).catch(() => {});
    }
    return fresh;
  })();
  event.respondWith(response);
  event.waitUntil(response.then(() => write, () => {}));
});
