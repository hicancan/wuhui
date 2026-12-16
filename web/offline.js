// The build supplies a content fingerprint and a digest for each file, including HTML.
self.addEventListener('install', (event) => {
  event.waitUntil(
    (async () => {
      const missing = [];
      const copies = [];
      for (const [path, digest] of Object.entries(integrity)) {
        // Only fingerprinted URLs can be shared across editions.
        const immutable = path.startsWith('/assets/');
        const hit = immutable && (await caches.match(path));
        if (hit) copies.push([path, hit]);
        else missing.push(new Request(path, { integrity: digest, cache: immutable ? 'default' : 'reload' }));
      }
      // A retry or a rollback may already have readers of this edition.
      const existing = await caches.has(version);
      const cache = await caches.open(version);
      try {
        await cache.addAll(missing);
        for (const [path, hit] of copies) await cache.put(path, hit);
      } catch (error) {
        if (!existing) await caches.delete(version);
        throw error;
      }
      // Switch future navigations only after the complete edition is available offline.
      await self.skipWaiting();
    })(),
  );
});

self.addEventListener('activate', (event) => {
  event.waitUntil(self.clients.claim());
});

// An old tab can still create a search worker long after the new edition activates.
// Never infer that a silent client has finished with its files.
const editions = new Map();
async function collect() {
  const keys = await caches.keys();
  if (self.registration.installing || self.registration.waiting) return;
  const keep = new Set([version]);
  const windows = await self.clients.matchAll({ type: 'window', includeUncontrolled: true });
  for (const id of editions.keys()) if (!windows.some((client) => client.id === id)) editions.delete(id);
  for (const client of windows) {
    const path = new URL(client.url).pathname;
    if (path !== '/' && path !== '/index.html') continue;
    const edition = editions.get(client.id);
    if (!edition) return;
    keep.add(edition);
  }
  for (const key of keys) {
    if (key.startsWith('wuhui-') && !keep.has(key)) await caches.delete(key);
  }
}

self.addEventListener('message', (event) => {
  if (!event.source || typeof event.data?.edition !== 'string') return;
  editions.set(event.source.id, event.data.edition);
  event.source.postMessage({ edition: version });
  event.waitUntil(collect());
});

self.addEventListener('fetch', (event) => {
  const url = new URL(event.request.url);
  if (event.request.method !== 'GET' || url.origin !== self.location.origin) return;
  const key = url.pathname.replace(/\/index\.html$/, '/');
  const current = Object.hasOwn(integrity, key);
  if (!current && !key.startsWith('/assets/')) return;
  event.respondWith(
    (async () => {
      const hit = current ? await caches.match(key, { cacheName: version }) : await caches.match(key);
      return hit ?? fetch(event.request);
    })(),
  );
});
