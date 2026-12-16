// The Vite build prefixes this worker with its immutable asset list and content hash.
self.addEventListener('install', (event) => {
  event.waitUntil(
    caches
      .open(version)
      .then((cache) => cache.addAll(paths.map((path) => new Request(path, { cache: 'reload' })))),
  );
});
self.addEventListener('activate', (event) => {
  event.waitUntil(
    (async () => {
      for (const key of await caches.keys()) {
        if (key.startsWith('wuhui-') && key !== version) await caches.delete(key);
      }
      await self.clients.claim();
    })(),
  );
});
self.addEventListener('fetch', (event) => {
  const url = new URL(event.request.url);
  if (event.request.method !== 'GET' || url.origin !== self.location.origin) return;
  const key = url.pathname.replace(/\/index\.html$/, '/');
  if (!paths.includes(key)) return;
  event.respondWith(
    (async () => {
      const cache = await caches.open(version);
      return (await cache.match(key)) ?? fetch(event.request);
    })(),
  );
});
