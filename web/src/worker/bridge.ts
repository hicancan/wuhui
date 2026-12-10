import type { Commands } from '../types';

/** The main thread's handle on the worker that owns the kernel game. */
export class WorkerBridge {
  private worker = new Worker(new URL('./engine.worker.ts', import.meta.url), { type: 'module' });
  private nextId = 1;
  private pending = new Map<number, { resolve: (v: unknown) => void; reject: (e: Error) => void }>();

  constructor() {
    this.worker.onerror = () => this.rejectPending();
    this.worker.onmessage = (ev: MessageEvent) => {
      const { reqId, ok, data, error } = ev.data;
      const p = this.pending.get(reqId);
      if (!p) return;
      this.pending.delete(reqId);
      if (ok) p.resolve(data);
      else p.reject(new Error(error));
    };
  }

  call<K extends keyof Commands>(
    cmd: K,
    ...payload: Commands[K][0] extends undefined ? [] : [Commands[K][0]]
  ): Promise<Commands[K][1]> {
    const reqId = this.nextId++;
    return new Promise((resolve, reject) => {
      this.pending.set(reqId, { resolve: resolve as (v: unknown) => void, reject });
      this.worker.postMessage({ reqId, cmd, payload: payload[0] });
    });
  }

  private rejectPending() {
    for (const request of this.pending.values()) request.reject(new Error('worker stopped'));
    this.pending.clear();
  }
  terminate() {
    this.rejectPending();
    this.worker.terminate();
  }
}
