// SheetForge offline support. The app runs entirely on the device; this keeps a copy of its
// files so it opens with no signal (in the shop, at the table). Online, it always asks the
// server first, so a new version shows up on the next visit; the browser's own cache avoids
// downloading unchanged files again.
const CACHE = "sheetforge-v1";
const FILES = ["./", "index.html", "manifest.json", "icon.svg", "icon-512.png", "pkg/sheetforge.js", "pkg/sheetforge_bg.wasm"];

self.addEventListener("install", (e) => {
  e.waitUntil(caches.open(CACHE).then((c) => c.addAll(FILES)).then(() => self.skipWaiting()));
});

self.addEventListener("activate", (e) => {
  e.waitUntil(
    caches.keys()
      .then((keys) => Promise.all(keys.filter((k) => k !== CACHE).map((k) => caches.delete(k))))
      .then(() => self.clients.claim())
  );
});

self.addEventListener("fetch", (e) => {
  const req = e.request;
  if (req.method !== "GET" || new URL(req.url).origin !== self.location.origin) return;
  e.respondWith(
    fetch(req)
      .then((res) => {
        if (res.ok) {
          const copy = res.clone();
          caches.open(CACHE).then((c) => c.put(req, copy));
        }
        return res;
      })
      .catch(() => caches.match(req, { ignoreSearch: true }).then((hit) => hit || caches.match("index.html")))
  );
});
