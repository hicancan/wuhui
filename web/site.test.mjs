import assert from 'node:assert/strict';
import { readFile, readdir } from 'node:fs/promises';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { preview } from 'vite';

const file = (name) => new URL(name, import.meta.url);

test('the uploaded directory is self-contained and misses never return the board', async (t) => {
  const canonical = await readFile(file('../edgeone.json'));
  assert.deepEqual(await readFile(file('./dist/edgeone.json')), canonical);
  const config = JSON.parse(canonical);
  assert.equal(config.outputDirectory, undefined);
  assert(!config.rewrites?.some((r) => r.source === '/*' && r.destination === '/index.html'));
  for (const path of ['/download', '/protocol']) {
    assert(
      config.redirects.some((r) => r.source === path && r.destination === path + '/' && r.statusCode === 301),
    );
  }
  assert.deepEqual(await readFile(file('./dist/license.txt')), await readFile(file('../LICENSE')));
  const identity = JSON.parse(await readFile(file('../product.json'), 'utf8'));
  const release = JSON.parse(await readFile(file('./dist/product.json'), 'utf8'));
  const download = await readFile(file('./dist/download/index.html'), 'utf8');
  const { downloads, ...published } = release;
  assert.deepEqual(published, identity);
  assert.equal(downloads.android, `${identity.downloadOrigin}/android/wuhui-${identity.version}.apk`);
  assert.equal(downloads.windows, `${identity.downloadOrigin}/windows/${identity.id}-win-Setup.exe`);
  assert.equal(downloads.source, `${identity.downloadOrigin}/source/wuhui-${identity.version}-source.zip`);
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
    ['.wasm', /application\/wasm/],
  ]) {
    const name = assets.find((n) => n.endsWith(ext));
    assert(name, ext);
    const response = await fetch(origin + '/assets/' + name, { method: 'HEAD' });
    assert.equal(response.status, 200, name);
    assert.match(response.headers.get('content-type'), mime);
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
