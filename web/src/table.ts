import { WorkerBridge } from './worker/bridge';
import { exchange } from './ws/remoteSeat';
import {
  timeBudget,
  type Analysis,
  type Seat,
  type Side,
  type View,
  type Commands,
  type SeriesView,
} from './types';
import { tokens } from './ui';
export type State = {
  view: View | null;
  series: SeriesView | null;
  hint: Analysis | null;
  paused: boolean;
  busy: boolean;
  error: string;
  pass: Side | null;
  locked: boolean;
};
const initial: State = {
  view: null,
  series: null,
  hint: null,
  paused: false,
  busy: false,
  error: '',
  pass: null,
  locked: false,
};
const delay = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));
/** The match never shares a worker with an interruptible search. Cancelling the latter cannot lose a move. */
class Search {
  worker?: WorkerBridge;
  ready?: Promise<View>;
  busy = false;
  async run({ position, budget }: Commands['think'][0]) {
    if (!this.worker) {
      this.worker = new WorkerBridge();
      this.ready = this.worker.call('init');
    }
    const w = this.worker;
    this.busy = true;
    try {
      await this.ready;
      if (w !== this.worker) throw new Error();
      return await w.call('think', { position, budget });
    } finally {
      if (this.worker === w) this.busy = false;
    }
  }
  stop(always = false) {
    if (this.busy || always) {
      this.worker?.terminate();
      this.worker = undefined;
      this.ready = undefined;
      this.busy = false;
    }
  }
}
export class Table {
  private game = new WorkerBridge();
  private search = new Search();
  private version = 0;
  private transport = new AbortController();
  private passTimer = 0;
  private pendingAudit = 0;
  state: State = { ...initial };
  private listeners = new Set<() => void>();
  private ready: Promise<void>;
  constructor() {
    this.ready = this.game
      .call('init')
      .then(() => this.game.call('set_seat', { side: 'white', seat: { kind: 'verum', level: 'expert' } }))
      .then((v) => {
        this.set({ view: v });
      })
      .catch(() => {
        this.set({ error: 'app.unavailable' });
      });
  }
  subscribe = (f: () => void) => {
    this.listeners.add(f);
    return () => {
      this.listeners.delete(f);
    };
  };
  read = () => this.state;
  private set(p: Partial<State>) {
    this.state = { ...this.state, ...p };
    for (const f of this.listeners) f();
  }
  private cancel() {
    ++this.version;
    this.pendingAudit++;
    this.search.stop();
    this.transport.abort();
    this.transport = new AbortController();
    clearTimeout(this.passTimer);
    this.set({ busy: false, hint: null, pass: null, locked: false });
    return this.version;
  }
  halt() {
    this.cancel();
  }
  pause() {
    this.cancel();
    this.set({ paused: true });
  }
  resume() {
    this.cancel();
    this.set({ paused: false, error: '' });
    void this.drive();
  }
  private publish(v: View, from: number) {
    const i = v.game.plies.findIndex((p, n) => n >= from && p.mv === 64);
    this.set({ view: v });
    if (i !== -1) {
      clearTimeout(this.passTimer);
      this.set({ pass: v.game.positions[i].turn });
      this.passTimer = window.setTimeout(() => this.set({ pass: null }), tokens.motion.pass);
    }
  }
  private async edit(fn: () => Promise<View>, hold = false, series = false) {
    const id = this.cancel();
    this.set({ locked: true, error: '', paused: hold });
    try {
      await this.ready;
      if (this.version !== id) return;
      const v = await fn();
      const standing = series ? await this.game.call('series_view') : null;
      if (this.version !== id) return;
      this.set({ view: v, series: standing, locked: false });
      if (!hold) void this.drive();
    } catch {
      if (id === this.version) this.set({ error: 'app.unavailable', locked: false, paused: true });
    }
  }
  newGame() {
    this.search.stop(true);
    return this.edit(() => this.game.call('new_game', { start: { kind: 'initial' } }));
  }
  seats(side: Side, seat: Seat) {
    return this.edit(() => this.game.call('set_seat', { side, seat }));
  }
  branch(at: number) {
    return this.edit(() => this.game.call('branch', { at }));
  }
  series(a: Seat, b: Seat, pairs: number, ms: number) {
    this.search.stop(true);
    return this.edit(() => this.game.call('start_series', { a, b, pairs, ms }), false, true);
  }
  async import(bytes: Uint8Array) {
    let ok = false;
    await this.edit(async () => {
      const r = await this.game.call('import_games', { bytes, index: 0 });
      ok = true;
      return r.view;
    }, true);
    if (!ok) this.set({ error: 'review.file_failed' });
    return ok;
  }
  export() {
    return this.game.call('export_games');
  }
  async drive() {
    const id = this.version;
    await this.ready;
    if (id !== this.version || this.state.paused || this.state.locked) return;
    const start = this.state.view?.game.plies.length ?? 0;
    try {
      const { turn, view } = await this.game.call('next');
      if (id !== this.version) return;
      this.publish(view, start);
      if (turn.kind === 'over') {
        this.set({ busy: false });
        if (this.state.series?.current != null) {
          const next = await this.game.call('advance_series'),
            series = await this.game.call('series_view');
          if (id !== this.version) return;
          this.set({ view: next, series, hint: null });
          if (series?.current != null) void this.drive();
        }
        return;
      }
      if (turn.kind === 'human') {
        this.set({ busy: false });
        return;
      }
      this.set({ busy: true, hint: null });
      const both = view.game.black.kind !== 'human' && view.game.white.kind !== 'human';
      const [answer] = await Promise.all([
        turn.kind === 'engine'
          ? this.search.run(turn)
          : exchange(turn.url, turn.request, this.transport.signal).then((text) =>
              this.game.call('read_reply', { text }),
            ),
        both && !this.state.series ? delay(tokens.motion.standard) : Promise.resolve(),
      ]);
      if (id !== this.version) return;
      const v = await this.game.call('play', { position: turn.position, reply: answer.reply });
      if (id !== this.version) return;
      this.publish(v, view.game.plies.length);
      this.set({ busy: false, hint: null });
      void this.drive();
    } catch {
      if (id === this.version)
        this.set({
          error:
            this.state.view?.game[this.state.view.game.positions.at(-1)!.turn].kind === 'remote'
              ? 'seat.remote.failed'
              : 'app.unavailable',
          paused: true,
          busy: false,
        });
    }
  }
  async human(mv: number) {
    const v = this.state.view;
    if (!v || this.state.locked || this.state.paused) return;
    const p = v.game.positions.at(-1)!;
    if (v.game[p.turn].kind !== 'human' || !p.legal.includes(mv)) return;
    const id = this.cancel();
    this.set({ locked: true });
    try {
      const next = await this.game.call('play', {
        position: p.position,
        reply: { mv, best: null, value: null, exact: false },
      });
      if (id !== this.version) return;
      this.set({ locked: false });
      this.publish(next, v.game.plies.length);
      void this.drive();
    } catch {
      if (id === this.version) this.set({ locked: false, error: 'app.unavailable' });
    }
  }
  async lens(all: boolean) {
    const v = this.state.view,
      p = v?.game.positions.at(-1);
    if (!v || !p || p.terminal || !p.legal.length || v.game[p.turn].kind !== 'human' || this.state.locked)
      return;
    const id = this.version;
    const pos = p.position;
    try {
      const answer = await this.search.run({ position: pos, budget: timeBudget(all ? 260 : 95, all) });
      if (id === this.version && this.state.view?.game.positions.at(-1)?.position === pos)
        this.set({ hint: answer });
    } catch {
      /* A move or a seat change cancelled the lens. */
    }
  }
  async audit() {
    const id = ++this.pendingAudit;
    let v = this.state.view;
    try {
      while (v && id === this.pendingAudit && v.audited < v.game.plies.length) {
        v = await this.game.call('audit_step', { budget: timeBudget(90, false) });
        if (id === this.pendingAudit) this.set({ view: v });
      }
    } catch {
      if (id === this.pendingAudit) this.set({ error: 'app.unavailable' });
    }
  }
  endAudit() {
    this.pendingAudit++;
  }
  dispose() {
    this.cancel();
    this.search.stop(true);
    this.game.terminate();
  }
}
