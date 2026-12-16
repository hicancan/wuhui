import { parts, rulesHash } from '../wasm-pkg/model.json';
import Decoder from './model.worker?worker&inline';

const offline = import.meta.env.PROD && 'serviceWorker' in navigator;
const first = offline && !navigator.serviceWorker.controller;

// Hand the verified cold downloads to the offline installer. Storage failure
// must never block the board or a search.
async function stage(responses: Response[]) {
  if (!responses.length) return;
  const cache = await caches.open('wuhui-install');
  await Promise.all(responses.map((response) => cache.put(response.url, response)));
}

let staged: Promise<void>;
let kernel: Promise<WebAssembly.Module> | undefined;
let weights: Promise<Blob> | undefined;

async function compile() {
  // A failed first load retries via document reload. Once a service worker
  // owns the page, forcing a network reload breaks offline play in Firefox.
  const [navigation] = performance.getEntriesByType('navigation') as PerformanceNavigationTiming[];
  const response = await fetch(new URL('../wasm-pkg/rules.bin', import.meta.url), {
    integrity: rulesHash,
    cache: first && navigation?.type === 'reload' ? 'reload' : 'default',
  });
  if (!response.ok || !response.body) throw new Error('Rules unavailable');
  const copy = first ? [response.clone()] : [];
  const stream = response.body.pipeThrough(new DecompressionStream('gzip'));
  const module = await WebAssembly.compileStreaming(
    new Response(stream, { headers: { 'Content-Type': 'application/wasm' } }),
  );
  staged = stage(copy).catch(console.warn);
  // Give the board the entire connection first. Do not wait for the model.
  void model().catch(() => {});
  return module;
}

export function rules() {
  return (kernel ??= compile().catch((error) => {
    kernel = undefined;
    throw error;
  }));
}

// A damaged immutable response can survive a normal retry in the HTTP cache.
const failed = new Set<string>();
async function part({ name, integrity }: (typeof parts)[number]) {
  const url = new URL(`../wasm-pkg/${name}.bin`, import.meta.url);
  try {
    const response = await fetch(url, { integrity, cache: failed.has(name) ? 'reload' : 'default' });
    if (!response.ok) throw new Error(`Model download failed (${response.status})`);
    failed.delete(name);
    return response;
  } catch (error) {
    failed.add(name);
    throw error;
  }
}

async function download() {
  const responses = await Promise.all(parts.map(part));
  const copies = first ? responses.map((response) => response.clone()) : [];
  const packed = new Blob(await Promise.all(responses.map((response) => response.blob())));
  const decoder = new Decoder();
  const file = await new Promise<Blob>((resolve, reject) => {
    const fail = () => reject(new Error('Invalid model'));
    decoder.onerror = decoder.onmessageerror = fail;
    decoder.onmessage = ({ data }) => (data instanceof Blob ? resolve(data) : fail());
    decoder.postMessage(packed);
  }).finally(() => decoder.terminate());
  if (offline) {
    void Promise.all([staged, stage(copies)])
      .then(() => navigator.serviceWorker.register('/sw.js', { updateViaCache: 'none' }))
      .catch(console.warn);
  }
  return file;
}

export function model() {
  return (weights ??= download().catch((error) => {
    weights = undefined;
    throw error;
  }));
}
