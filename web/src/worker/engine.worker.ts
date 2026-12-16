/// <reference lib="webworker" />
import { initSync, Wuhui } from '../wasm-pkg/wuhui_wasm';
import type { Commands } from '../types';

let wuhui: Wuhui;

type Handlers = {
  [K in keyof Commands]: (payload: Commands[K][0]) => Commands[K][1] | Promise<Commands[K][1]>;
};

const handlers: Handlers = {
  init: (module) => {
    initSync({ module });
    wuhui = new Wuhui();
    return JSON.parse(wuhui.view());
  },
  model: async (file) => Wuhui.load_model(new Uint8Array(await file.arrayBuffer())),
  series_options: () => JSON.parse(Wuhui.series_options()),
  start_series: (plan) => JSON.parse(wuhui.start_series(JSON.stringify(plan))),
  advance_series: () => JSON.parse(wuhui.advance_series()),
  series_view: () => JSON.parse(wuhui.series_view()),
  finish_pair: () => JSON.parse(wuhui.finish_pair()),
  new_game: ({ start }) => JSON.parse(wuhui.new_game(JSON.stringify(start))),
  set_seat: ({ side, seat }) => JSON.parse(wuhui.set_seat(side, JSON.stringify(seat))),
  turn: () => JSON.parse(wuhui.turn()),
  play: ({ ticket, reply }) => JSON.parse(wuhui.play(ticket, JSON.stringify(reply))),
  cancel: () => wuhui.cancel(),
  fail: ({ ticket }) => JSON.parse(wuhui.fail(ticket)),
  undo: () => JSON.parse(wuhui.undo()),
  clear: () => wuhui.clear(),
  hint: ({ position, alternatives }) => JSON.parse(wuhui.hint(position, alternatives)),
  think: ({ position, budget }) => JSON.parse(wuhui.think(position, JSON.stringify(budget))),
  ping: () => Wuhui.ping(),
  accepts_pong: (text) => Wuhui.accepts_pong(text),
  read_reply: ({ text, ticket }) => JSON.parse(Wuhui.read_reply(text, ticket)),
  audit_step: () => JSON.parse(wuhui.audit_step()),
  export_games: () => wuhui.export_games(),
  export_series: () => wuhui.export_series(),
  restore: ({ bytes, black, white }) =>
    JSON.parse(wuhui.restore(bytes, JSON.stringify(black), JSON.stringify(white))),
  study_open: ({ bytes }) => JSON.parse(wuhui.study_open(bytes)),
  study_diagram: ({ position }) => JSON.parse(wuhui.study_diagram(position)),
  study_act: (action) => JSON.parse(wuhui.study_act(JSON.stringify(action))),
  study_export: () => wuhui.study_export(),
  practice: () => JSON.parse(wuhui.practice()),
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
