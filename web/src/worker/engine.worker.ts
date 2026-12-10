/// <reference lib="webworker" />
import init, { Verum } from '../wasm-pkg/verum_wasm';
import type { Commands } from '../types';

let verum: Verum;

type Handlers = {
  [K in keyof Commands]: (payload: Commands[K][0]) => Commands[K][1] | Promise<Commands[K][1]>;
};

const handlers: Handlers = {
  init: async () => {
    await init();
    verum = new Verum();
    return JSON.parse(verum.view());
  },
  new_game: ({ from }) => JSON.parse(verum.new_game(from)),
  play: ({ at, ply }) => JSON.parse(verum.play(at, JSON.stringify(ply))),
  think: ({ at, budget }) => JSON.parse(verum.think(at, JSON.stringify(budget))),
  think_request: ({ at, budget }) => verum.think_request(at, JSON.stringify(budget)),
  read_reply: ({ text }) => JSON.parse(Verum.read_reply(text)),
  audit_step: ({ budget }) => JSON.parse(verum.audit_step(JSON.stringify(budget))),
  export_games: () => verum.export_games(),
  import_games: ({ bytes, index }) => JSON.parse(verum.import_games(bytes, index)),
};

self.onmessage = async (ev: MessageEvent) => {
  const { reqId, cmd, payload } = ev.data as { reqId: number; cmd: keyof Commands; payload: never };
  try {
    const data = await handlers[cmd](payload);
    self.postMessage({ reqId, ok: true, data });
  } catch (err) {
    self.postMessage({ reqId, ok: false, error: err instanceof Error ? err.message : String(err) });
  }
};
