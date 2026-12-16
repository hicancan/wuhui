import type { Commands } from '../types';

// A cold page supplies its download to the offline installer. Offline setup
// may fail or wait for another tab to close without holding up the first move.
async function install(response?: Response) {
  if (response) {
    const staging = await caches.open('wuhui-install');
    await staging.put(response.url, response);
  }
  await navigator.serviceWorker.register('/sw.js', { updateViaCache: 'none' });
}

// Each worker instantiates the same compiled module with its own memory.
async function compile() {
  const url = new URL('../wasm-pkg/wuhui_wasm_bg.wasm', import.meta.url);
  const response = await fetch(url);
  const offline = import.meta.env.PROD && 'serviceWorker' in navigator;
  const first = offline && !navigator.serviceWorker.controller ? response.clone() : undefined;
  const module = await WebAssembly.compileStreaming(response);
  if (offline) void install(first).catch(console.warn);
  return module;
}

let kernel: Promise<WebAssembly.Module> | undefined;

/** The main thread's handle on the worker that owns the kernel game. */
export class WorkerBridge {
  private worker = new Worker(new URL('./engine.worker.ts', import.meta.url), { type: 'module' });
  private closed = false;
  private nextId = 1;
  private pending = new Map<number, { resolve: (v: unknown) => void; reject: (e: Error) => void }>();

  constructor(onFailure: () => void) {
    const fail = () => {
      if (this.closed) return;
      this.terminate();
      onFailure();
    };
    this.worker.addEventListener('error', fail);
    this.worker.addEventListener('messageerror', fail);
    this.worker.onmessage = (ev: MessageEvent) => {
      const { reqId, ok, data, error } = ev.data;
      const p = this.pending.get(reqId);
      if (!p) return;
      this.pending.delete(reqId);
      if (ok) p.resolve(data);
      else p.reject(new Error(error));
    };
  }

  get stopped() {
    return this.closed;
  }

  async init() {
    kernel ??= compile().catch((error) => {
      kernel = undefined;
      throw error;
    });
    return this.call('init', await kernel);
  }

  call<K extends keyof Commands>(
    cmd: K,
    ...payload: Commands[K][0] extends undefined ? [] : [Commands[K][0]]
  ): Promise<Commands[K][1]> {
    if (this.closed) return Promise.reject(new Error('worker stopped'));
    const reqId = this.nextId++;
    return new Promise((resolve, reject) => {
      this.pending.set(reqId, { resolve: resolve as (v: unknown) => void, reject });
      try {
        this.worker.postMessage({ reqId, cmd, payload: payload[0] });
      } catch (error) {
        this.pending.delete(reqId);
        reject(error);
      }
    });
  }

  terminate() {
    if (this.closed) return;
    this.closed = true;
    this.worker.terminate();
    for (const request of this.pending.values()) request.reject(new Error('worker stopped'));
    this.pending.clear();
  }
}
