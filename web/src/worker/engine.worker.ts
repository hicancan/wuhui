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
  start_series: ({ a, b, pairs, ms }) =>
    JSON.parse(verum.start_series(JSON.stringify(a), JSON.stringify(b), pairs, ms)),
  advance_series: () => JSON.parse(verum.advance_series()),
  series_view: () => JSON.parse(verum.series_view()),
  new_game: ({ start }) => JSON.parse(verum.new_game(JSON.stringify(start))),
  set_seat: ({ side, seat }) => JSON.parse(verum.set_seat(side, JSON.stringify(seat))),
  next: () => JSON.parse(verum.next()),
  play: ({ position, reply }) => JSON.parse(verum.play(position, JSON.stringify(reply))),
  branch: ({ at }) => JSON.parse(verum.branch(at)),
  think: ({ position, budget }) => JSON.parse(verum.think(position, JSON.stringify(budget))),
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
