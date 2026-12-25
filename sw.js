// SheetForge offline support. The app runs entirely on the device; this keeps a copy of its
// files so it opens with no signal (in the shop, at the table). Online, it always asks the
// server first, so a new version shows up on the next visit; the browser's own cache avoids
// downloading unchanged files again.
const CACHE = "sheetforge-20261224234615";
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
  // Range requests (media seeking) get partial answers: leave those to the browser.
  if (req.headers.has("range")) return;
  e.respondWith(
    fetch(req)
      .then((res) => {
        // Only whole, successful answers are kept (not 206 partial or error pages).
        if (res.status === 200 && res.type === "basic") {
          const copy = res.clone();
          e.waitUntil(caches.open(CACHE).then((c) => c.put(req, copy)));
        }
        return res;
      })
      .catch(async () => {
        const hit = await caches.match(req, { ignoreSearch: true });
        if (hit) return hit;
        // Offline and not cached: a page visit gets the app; a script or the .wasm must fail
        // as itself, not come back as an HTML page.
        if (req.mode === "navigate") {
          const page = await caches.match("index.html");
          if (page) return page;
        }
        return Response.error();
      })
  );
});
