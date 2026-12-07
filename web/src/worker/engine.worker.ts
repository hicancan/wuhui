/// <reference lib="webworker" />
import init, { WasmEngine } from '../wasm-pkg/alpha_othello_wasm';

let engine: WasmEngine | null = null;

async function tryLoadWeight(url: string): Promise<number> {
  try {
    const resp = await fetch(url);
    if (!resp.ok) return 0;
    const buf = new Uint8Array(await resp.arrayBuffer());
    if (buf.byteLength < 16) return 0;
    engine!.load_weights(buf);
    return buf.byteLength;
  } catch {
    return 0;
  }
}

self.onmessage = async (ev: MessageEvent) => {
  const { reqId, cmd, payload } = ev.data;
  try {
    if (cmd === 'init') {
      await init();
      engine = new WasmEngine();
      const [patternBytes, resnetBytes] = await Promise.all([
        tryLoadWeight('/weights/pattern.bin'),
        tryLoadWeight('/weights/resnet.bin'),
      ]);
      const initial = JSON.parse(engine.initial_state_json());
      self.postMessage({
        reqId,
        ok: true,
        data: {
          initial,
          models: {
            pattern: patternBytes > 0,
            resnet: resnetBytes > 0,
            patternBytes,
            resnetBytes,
          },
        },
      });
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
