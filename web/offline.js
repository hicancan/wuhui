// The Vite build prefixes this worker with its immutable asset list and content hash.
self.addEventListener('install', (event) => {
  event.waitUntil(
    (async () => {
      const cache = await caches.open(version);
      // Reuse content-addressed resources from this page or a previous edition.
      // A background upgrade may run before any tab has loaded the new model.
      const missing = [];
      for (const path of paths) {
        if (!integrity[path]) {
          missing.push(new Request(path, { cache: 'reload' }));
          continue;
        }
        const hit = await caches.match(path);
        if (hit) await cache.put(path, hit);
        else missing.push(new Request(path, { integrity: integrity[path] }));
      }
      await cache.addAll(missing);
    })(),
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
