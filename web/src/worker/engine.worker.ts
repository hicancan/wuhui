/// <reference lib="webworker" />
import init, { WasmEngine } from '../wasm-pkg/verum_wasm';

let engine: WasmEngine | null = null;

self.onmessage = async (ev: MessageEvent) => {
  const { reqId, cmd, payload } = ev.data;
  try {
    if (cmd === 'init') {
      await init();
      engine = new WasmEngine();
      const initial = JSON.parse(engine.initial_state_json());
      self.postMessage({ reqId, ok: true, data: { initial } });
      return;
    }

    if (!engine) {
      throw new Error('WASM engine not initialized');
    }

    if (cmd === 'initial') {
      self.postMessage({ reqId, ok: true, data: JSON.parse(engine.initial_state_json()) });
      return;
    }

    if (cmd === 'apply') {
      const { board, turn, move } = payload;
      const snap = JSON.parse(engine.apply_move_json(JSON.stringify(board), turn, move));
      self.postMessage({ reqId, ok: true, data: snap });
      return;
    }

    if (cmd === 'think') {
      const replyStr = engine.handle_message(JSON.stringify(payload));
      self.postMessage({ reqId, ok: true, data: JSON.parse(replyStr) });
      return;
    }

    throw new Error(`unknown worker cmd: ${cmd}`);
  } catch (err) {
    self.postMessage({
      reqId,
      ok: false,
      error: err instanceof Error ? err.message : String(err),
    });
  }
};
