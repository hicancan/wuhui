import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { readFile, readdir } from 'node:fs/promises';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { gunzipSync } from 'node:zlib';
import { runInNewContext } from 'node:vm';
import { preview } from 'vite';

const file = (name) => new URL(name, import.meta.url);

test('the board has one compressed kernel and the offline edition pins every model part', async () => {
  const assets = await readdir(file('./dist/assets/'));
  const config = JSON.parse(await readFile(file('./dist/edgeone.json'), 'utf8'));
  const read = (name) => readFile(file('./dist/assets/' + name));
  const kernels = assets.filter((name) => name.startsWith('rules-'));
  assert.equal(kernels.length, 1);
  assert(!assets.some((name) => name.endsWith('.wasm')));
  assert.deepEqual(
    gunzipSync(await read(kernels[0])),
    await readFile(file('./src/wasm-pkg/wuhui_wasm_bg.wasm')),
  );
  const manifest = JSON.parse(await readFile(file('./src/wasm-pkg/model.json'), 'utf8'));
  const parts = assets.filter((name) => name.startsWith('model-')).sort();
  assert.equal(parts.length, manifest.parts.length);
  for (const name of assets) {
    const path = '/assets/' + name;
    const integrity =
      'sha256-' +
      createHash('sha256')
        .update(await read(name))
        .digest('base64');
    const rule = config.headers.find((entry) => entry.source === path);
    assert(rule?.headers.some((h) => h.key === 'Cache-Control' && h.value.includes('immutable')));
    if (parts.includes(name)) assert.equal(integrity, manifest.parts[parts.indexOf(name)].integrity);
    if (name === kernels[0]) assert.equal(integrity, manifest.rulesHash);
  }
});

test('only a complete edition can take control, including when only the web page changes', async () => {
  const source = await readFile(file('./dist/sw.js'), 'utf8');
  const handlers = {};
  const installed = new Set(['wuhui-prior']);
  const requests = [];
  let active = false;
  const self = {
    addEventListener(type, handler) {
      handlers[type] = handler;
    },
    skipWaiting() {
      active = true;
    },
  };
  const caches = {
    match: async () => undefined,
    has: async (key) => installed.has(key),
    delete: async (key) => installed.delete(key),
    open: async (key) => {
      installed.add(key);
      return {
        async addAll(files) {
          requests.push(...files);
          throw new Error('incomplete');
        },
      };
    },
  };
  const { version } = runInNewContext(source + '\n({ version })', {
    self,
    caches,
    Request: class extends Request {
      constructor(path, init) {
        super(new URL(path, 'https://example.org'), init);
      }
    },
  });
  const install = () => new Promise((resolve) => handlers.install({ waitUntil: resolve }));
  await assert.rejects(install(), /incomplete/);
  assert.equal(active, false);
  assert.deepEqual([...installed], ['wuhui-prior']);

  const paths = requests.map((request) => new URL(request.url).pathname);
  assert(paths.includes('/'));
  for (const name of await readdir(file('./dist/assets/'))) assert(paths.includes('/assets/' + name));
  for (const request of requests) {
    const path = new URL(request.url).pathname;
    const bytes = await readFile(file('./dist' + path + (path.endsWith('/') ? 'index.html' : '')));
    assert.equal(request.integrity, 'sha256-' + createHash('sha256').update(bytes).digest('base64'), path);
    if (path === '/') assert(bytes.includes(`data-edition="${version}"`));
  }
  caches.open = async () => ({ addAll: async () => {} });
  await install();
  assert.equal(active, true);
});

test('the uploaded directory is self-contained and misses never return the board', async (t) => {
  const identity = JSON.parse(await readFile(file('../product.json'), 'utf8'));
  const config = JSON.parse(await readFile(file('./dist/edgeone.json'), 'utf8'));
  for (const path of ['/download', '/protocol']) {
    assert.deepEqual(
      config.redirects.find((r) => r.source === path),
      {
        source: path,
        destination: path + '/',
        statusCode: 301,
      },
    );
  }
  assert.deepEqual(await readFile(file('./dist/license.txt')), await readFile(file('../LICENSE')));
  const release = JSON.parse(await readFile(file('./dist/product.json'), 'utf8'));
  const download = await readFile(file('./dist/download/index.html'), 'utf8');
  const { downloads, ...published } = release;
  assert.deepEqual(published, identity);
  assert.equal(downloads.android, `${identity.downloadOrigin}/android/wuhui-${identity.version}.apk`);
  assert.equal(downloads.windows, `${identity.downloadOrigin}/windows/${identity.id}-win-Setup.exe`);
  assert.equal(downloads.portable, `${identity.downloadOrigin}/windows/${identity.id}-win-Portable.zip`);
  const revision = process.env.WUHUI_RELEASE_DIR
    ? '-' + execFileSync('git', ['rev-parse', '--short=12', 'HEAD'], { encoding: 'utf8' }).trim()
    : '';
  assert.equal(
    downloads.source,
    `${identity.downloadOrigin}/source/wuhui-${identity.version}${revision}-source.zip`,
  );
  for (const url of Object.values(downloads)) assert(download.includes(`href="${url}"`));
  const board = await readFile(file('./dist/index.html'), 'utf8');
  const notFound = await readFile(file('./dist/404.html'), 'utf8');
  assert.notEqual(notFound, board);
  assert.match(notFound, /<h1>404<\/h1>/);

  const server = await preview({
    root: fileURLToPath(file('./')),
    preview: { host: '127.0.0.1', port: 0, strictPort: true },
    logLevel: 'error',
  });
  t.after(() => server.close());
  const origin = 'http://127.0.0.1:' + server.httpServer.address().port;
  for (const path of ['/', '/download/', '/protocol/']) {
    const response = await fetch(origin + path);
    assert.equal(response.status, 200, path);
    assert.match(response.headers.get('content-type'), /^text\/html/);
    await response.arrayBuffer();
  }

  const assets = await readdir(file('./dist/assets/'));
  for (const [ext, mime] of [
    ['.js', /javascript/],
    ['.css', /text\/css/],
  ]) {
    const name = assets.find((n) => n.endsWith(ext));
    assert(name, ext);
    const response = await fetch(origin + '/assets/' + name, { method: 'HEAD' });
    assert.equal(response.status, 200, name);
    assert.match(response.headers.get('content-type'), mime);
  }
  for (const name of assets.filter((name) => name.endsWith('.bin'))) {
    const response = await fetch(origin + '/assets/' + name);
    assert.equal(response.status, 200, name);
    const bytes = await readFile(file('./dist/assets/' + name));
    assert(bytes.equals(Buffer.from(await response.arrayBuffer())), name);
  }
  for (const [path, accept] of [
    ['/assets/missing-entry.js', '*/*'],
    ['/assets/missing-entry.js', 'text/html'],
    ['/missing-page/', 'text/html'],
  ]) {
    const r = await fetch(origin + path, { headers: { accept } });
    const body = await r.text();
    assert.equal(r.status, 404, path);
    assert.notEqual(body, board, path);
    assert(!r.headers.get('cache-control')?.includes('immutable'));
    t.diagnostic(
      `${path} Accept:${accept} → ${r.status}; body ${Buffer.byteLength(body)} B; cache-control: ${r.headers.get('cache-control') ?? '(none)'}`,
    );
  }
});
