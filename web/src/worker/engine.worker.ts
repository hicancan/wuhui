/// <reference lib="webworker" />
import { initSync, Wuhui } from '../wasm-pkg/wuhui_wasm';
import type { Commands, Turn, GameView, Reply } from '../types';
import { exchange } from '../remote';

let wuhui: Wuhui;
let peer: MessagePort;
let settled: Promise<GameView>;

// A timed engine speaks directly to its referee. Neither dispatch nor delivery
// of a move waits for the UI thread (rendering, timers or an inactive tab).
type Automatic = Extract<Turn, { kind: 'engine' | 'remote' }>;
function local(turn: Extract<Turn, { kind: 'engine' }>, ms: number) {
  return new Promise<Reply>((resolve, reject) => {
    const timer = setTimeout(reject, ms);
    peer.onmessage = ({ data }) => {
      if (data.ticket !== turn.ticket) return;
      clearTimeout(timer);
      if (data.reply) resolve(data.reply);
      else reject();
    };
    peer.postMessage(turn);
  });
}
async function adjudicate(turn: Automatic, ms: number): Promise<GameView> {
  const { ticket } = turn;
  let reply: Reply;
  try {
    if (turn.kind === 'engine') reply = await local(turn, ms);
    else {
      const text = await exchange(turn.url, turn.request, new AbortController().signal, ms);
      reply = JSON.parse(Wuhui.read_reply(text, ticket)).reply;
    }
  } catch {
    return JSON.parse(wuhui.fail(ticket));
  }
  return JSON.parse(wuhui.play(ticket, JSON.stringify(reply)));
}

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
  series_options: (seed) => JSON.parse(Wuhui.series_options(seed)),
  start_series: (plan) => JSON.parse(wuhui.start_series(JSON.stringify(plan))),
  advance_series: () => JSON.parse(wuhui.advance_series()),
  series_view: () => JSON.parse(wuhui.series_view()),
  finish_pair: () => JSON.parse(wuhui.finish_pair()),
  new_game: ({ start }) => JSON.parse(wuhui.new_game(JSON.stringify(start))),
  set_seat: ({ side, seat }) => JSON.parse(wuhui.set_seat(side, JSON.stringify(seat))),
  connect: (port) => {
    peer?.close();
    peer = port;
    port.onmessage = ({ data: { ticket, position, budget } }) => {
      try {
        const { reply } = JSON.parse(wuhui.think(position, JSON.stringify(budget)));
        port.postMessage({ ticket, reply });
      } catch {
        port.postMessage({ ticket });
      }
    };
  },
  turn: () => {
    const { turn, view }: { turn: Turn; view: GameView } = JSON.parse(wuhui.turn());
    const left = view.clocks?.limit_ms;
    const deadline = left == null ? null : performance.timeOrigin + performance.now() + left;
    if (left != null && (turn.kind === 'engine' || turn.kind === 'remote'))
      settled = adjudicate(turn, left + 2);
    return { turn, view, deadline };
  },
  settled: () => settled,
  play: ({ ticket, reply }) => JSON.parse(wuhui.play(ticket, JSON.stringify(reply))),
  cancel: () => wuhui.cancel(),
  undo: () => JSON.parse(wuhui.undo()),
  reset: ({ black, white }) => wuhui.reset(black, white),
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
