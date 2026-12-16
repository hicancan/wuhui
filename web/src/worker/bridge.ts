import type { Commands } from '../types';
import { model, rules } from './assets';

/** The main thread's handle on the worker that owns the kernel game. */
export class WorkerBridge {
  private worker = new Worker(new URL('./engine.worker.ts', import.meta.url), { type: 'module' });
  private closed = false;
  private prepared?: Promise<void>;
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
    return this.call('init', await rules());
  }

  prepare() {
    return (this.prepared ??= model()
      .then((file) => this.call('model', file))
      .catch((error) => {
        this.prepared = undefined;
        throw error;
      }));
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
        const value = payload[0];
        this.worker.postMessage({ reqId, cmd, payload: value }, value instanceof MessagePort ? [value] : []);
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
