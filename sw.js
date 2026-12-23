// Offline cache for 页间 PDF on the web. The build replaces 2.7.1-1798068438 so each release
// installs fresh files; PDFs the reader opens never pass through here.
const CACHE = "yejian-web-2.7.1-1798068438";
const SHELL = [
  "./",
  "snippets/yejian-web-9363d4aeba00c9b1/inline0.js",
  "snippets/yejian-web-9363d4aeba00c9b1/inline1.js",
  "index.html",
  "manifest.webmanifest",
  "yejian-web.js",
  "yejian-web_bg.wasm",
  "icons/icon-192.png",
  "icons/icon-512.png",
  "icons/apple-touch-icon.png",
];

self.addEventListener("install", (event) => {
  event.waitUntil(caches.open(CACHE).then((c) => c.addAll(SHELL)).then(() => self.skipWaiting()));
});

self.addEventListener("activate", (event) => {
  event.waitUntil(
    caches.keys()
      .then((keys) => Promise.all(keys.filter((k) => k !== CACHE).map((k) => caches.delete(k))))
      .then(() => self.clients.claim())
  );
});

self.addEventListener("fetch", (event) => {
  const req = event.request;
  if (req.method !== "GET" || new URL(req.url).origin !== location.origin) return;
  event.respondWith(
    caches.match(req, { ignoreSearch: true }).then((hit) =>
      hit ||
      fetch(req).then((resp) => {
        // The sample book is cached the first time it is opened.
        if (resp.ok && req.url.endsWith(".pdf")) {
          const copy = resp.clone();
          caches.open(CACHE).then((c) => c.put(req, copy));
        }
        return resp;
      })
    )
  );
});
