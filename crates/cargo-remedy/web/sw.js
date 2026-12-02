// The app's service worker: the build's files are cached when it installs, served from the
// cache first (the app starts offline), and caches of older builds are removed when it
// activates. The files the app fetches only when it needs them (fallback fonts) are cached
// as they are first fetched, and warmed after activation. `cargo remedy package --target web` fills in
// the build's version and file lists.
// Cache Storage is shared by every app on this origin. Scope and app ID identify this app.
const PREFIX = 'remedy-2:' + JSON.stringify([self.registration.scope, @APP@]) + ':';
const CACHE = PREFIX + @BUILD@;
const FILES = @FILES@;
const LATER = @LATER@;

self.addEventListener('install', (event) => {
  // Let the active worker finish serving its open pages before switching builds.
  const requests = FILES.map((file) => new Request(url(file), { cache: 'reload' }));
  event.waitUntil(caches.open(CACHE).then((cache) => cache.addAll(requests)));
});

self.addEventListener('activate', (event) => {
  event.waitUntil(
    caches.keys()
      .then((keys) => Promise.all(keys.filter((k) => k.startsWith(PREFIX) && k !== CACHE).map((k) => caches.delete(k))))
      .then(() => self.clients.claim()),
  );
  caches.open(CACHE).then(async (cache) => {
    for (const file of LATER) {
      if (!(await cache.match(url(file)))) await cache.add(url(file)).catch(() => {});
    }
  }).catch(() => {});
});

const url = (file) => new URL(file, self.registration.scope).href;
const LATER_URLS = new Set(LATER.map(url));
const ASSETS = new Set([...FILES.map(url), ...LATER_URLS]);

self.addEventListener('fetch', (event) => {
  const request = event.request;
  if (request.method !== 'GET' || request.headers.has('range') || !ASSETS.has(request.url)) return;

  const cached = caches.open(CACHE).catch(() => null);
  const result = cached.then(async (cache) => {
    const hit = await cache?.match(request).catch(() => undefined);
    if (hit) return { response: hit };
    const response = await fetch(request);
    const store = cache && response.ok && response.status !== 206 && LATER_URLS.has(request.url)
      ? cache.put(request, response.clone()).catch(() => {})
      : undefined;
    return { response, store };
  });
  event.respondWith(result.then(({ response }) => response));
  event.waitUntil(result.then(({ store }) => store).catch(() => {}));
});
