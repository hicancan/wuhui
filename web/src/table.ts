import { WorkerBridge } from './worker/bridge';
import { exchange } from './remote';
import {
  type Analysis,
  type Seat,
  type Side,
  type GameView,
  type Commands,
  type SeriesView,
  type SeriesOptions,
  type SeriesPlan,
  type PositionView,
} from './types';
import { tokens, t } from './ui';
import { library, newId, snapshot, type Book } from './library';
// The opening modes share seats and time. Only the random draw owns a sample size.
type Settings = Omit<SeriesPlan, 'opening'> & { mode: SeriesPlan['opening']['kind']; pairs: number };
type Setup = Settings &
  Pick<SeriesOptions, 'openings' | 'max_seconds'> & {
    standard: PositionView;
    xot: { seed: number; preview: PositionView };
  };
export type State = {
  canPlay: boolean;
  deadline: number | null;
  storageError: boolean;
  view: GameView | null;
  series: SeriesView | null;
  setup?: Setup;
  seedDraft?: string;
  hint: Analysis | null;
  paused: boolean;
  engine: 'idle' | 'loading' | 'ready' | 'failed';
  error: string;
  pass: Side | null;
  locked: boolean;
};
const initial: State = {
  view: null,
  canPlay: false,
  deadline: null,
  storageError: false,
  series: null,
  hint: null,
  paused: false,
  engine: 'idle',
  error: '',
  pass: null,
  locked: false,
};
const delay = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));
const randomSeed = () => crypto.getRandomValues(new Uint32Array(1))[0];
export const maxSeed = 0xffffffff;
export const validSeed = (text: string) => /^\d+$/.test(text) && Number(text) <= maxSeed;
export function seriesPlan(s: State): SeriesPlan | null {
  if (!s.setup) return null;
  const { a, b, seconds, mode, xot, pairs, openings } = s.setup;
  if (mode === 'standard') return { a, b, seconds, opening: { kind: mode } };
  if (s.seedDraft != null || !Number.isInteger(pairs) || pairs < 1 || pairs > openings) return null;
  return { a, b, seconds, opening: { kind: mode, seed: xot.seed, pairs } };
}
/** The match never shares a worker with an interruptible search. Cancelling the latter cannot lose a move. */
class Search {
  private worker?: WorkerBridge;
  private ready?: Promise<void>;
  private pending = 0;

  constructor(private status: (phase: State['engine']) => void) {}

  private async start() {
    if (!this.worker) {
      const worker = new WorkerBridge(() => this.stop(true));
      this.worker = worker;
      this.status('loading');
      this.ready = worker
        .init()
        .then(() => worker.prepare())
        .then(() => {
          if (worker === this.worker) this.status('ready');
        });
    }
    const worker = this.worker;
    try {
      await this.ready;
      if (worker !== this.worker) throw new Error('search cancelled');
      return worker;
    } catch (error) {
      if (worker === this.worker) this.stop(true);
      throw error;
    }
  }

  async run(input: Commands['think'][0] | Commands['hint'][0]) {
    const ready = this.start();
    const worker = this.worker;
    this.pending++;
    try {
      const engine = await ready;
      return 'budget' in input ? await engine.call('think', input) : await engine.call('hint', input);
    } finally {
      if (worker === this.worker) this.pending--;
    }
  }

  async reset(game: WorkerBridge, view?: GameView) {
    const black = view?.black.kind === 'wuhui';
    const white = view?.white.kind === 'wuhui';
    if (!black && !white && !this.worker) return;
    const worker = await this.start();
    await worker.call('reset', { black, white });
    if (black || white) {
      const { port1, port2 } = new MessageChannel();
      await Promise.all([game.call('connect', port1), worker.call('connect', port2)]);
    }
  }

  stop(failed = false) {
    if (this.pending || failed) {
      this.worker?.terminate();
      this.worker = undefined;
      this.ready = undefined;
      this.pending = 0;
      this.status(failed ? 'failed' : 'idle');
    }
  }
}
export class Table {
  private referee?: WorkerBridge;
  private starting?: Promise<void>;
  get game() {
    return (this.referee ??= new WorkerBridge(() => {
      // This worker owns the referee. No outstanding turn can survive its loss.
      this.stop(false);
      this.set({ error: 'app.unavailable', paused: true, locked: false });
    }));
  }
  get stopped() {
    return this.referee?.stopped;
  }
  get ready() {
    return (this.starting ??= this.init().catch(() => this.set({ error: 'app.unavailable' })));
  }

  async probe(url: string, signal: AbortSignal) {
    const address = new URL(url);
    if (!/^wss?:$/.test(address.protocol) || address.username || address.password || address.hash)
      throw new Error('invalid engine address');
    await this.ready;
    if (!this.state.view || signal.aborted) throw new Error('engine unavailable');
    const answer = await exchange(url, await this.game.call('ping'), signal, 3500);
    return this.game.call('accepts_pong', answer);
  }
  private search = new Search((engine) => this.set({ engine }));
  private visible = false;
  private version = 0;
  private transport = new AbortController();
  private passTimer = 0;
  private expiry = 0;
  private ticket?: number;
  private lensRequest = 0;
  private drawRequest = 0;
  private seriesId = newId();
  state: State = { ...initial };
  private listeners = new Set<() => void>();

  constructor(private competition = false) {}
  private async init() {
    let view = await this.game.init();
    if (this.competition) {
      const [standard, draw] = await Promise.all([this.game.call('series_options', undefined), this.draw()]);
      const { opening, ...settings } = standard.plan;
      this.set({
        view,
        setup: {
          ...settings,
          mode: opening.kind,
          max_seconds: standard.max_seconds,
          standard: standard.preview,
          ...draw,
        },
      });
      return;
    }
    try {
      const practice = await library.practice();
      if (practice) {
        view = await this.game.call('restore', practice);
        if ([view.black, view.white].some((s) => s.kind === 'remote')) this.set({ paused: true });
      }
    } catch {
      this.set({ storageError: true });
    }
    this.set({ view });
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
  private stop(revoke = true) {
    ++this.version;
    this.ticket = undefined;
    ++this.lensRequest;
    this.search.stop();
    this.transport.abort();
    this.transport = new AbortController();
    clearTimeout(this.passTimer);
    clearTimeout(this.expiry);
    this.set({ hint: null, pass: null, canPlay: false, deadline: null });
    if (revoke)
      void this.ready
        .then(() => this.game.call('cancel'))
        .catch(() => this.set({ error: 'app.unavailable' }));
    return this.version;
  }
  show(visible: boolean) {
    if (this.competition || this.visible === visible) return;
    this.visible = visible;
    if (!visible && !this.state.locked) this.stop();
    else if (visible && !this.state.locked) void this.drive();
  }
  pause() {
    if (this.competition || this.state.locked) return;
    this.stop();
    this.set({ paused: true });
  }
  resume() {
    if (this.state.locked) return;
    if (this.competition && !this.state.series) {
      void this.series();
      return;
    }
    this.stop();
    this.set({ paused: false, error: '' });
    void this.drive(this.competition);
  }
  private publish(view: GameView, from: number) {
    const i = view.plies.findIndex((p, n) => n >= from && p.mv === 64);
    const newlyFinished = view.result && !this.state.view?.result;
    this.set({ view });
    if (i !== -1) {
      clearTimeout(this.passTimer);
      this.set({ pass: view.positions[i].turn });
      this.passTimer = window.setTimeout(() => this.set({ pass: null }), tokens.motion.pass);
    }
    if (view.plies.length !== from || newlyFinished) this.save(view);
  }
  private save(view: GameView) {
    if (this.competition) return;
    const { black, white } = view;
    void this.game
      .call('export_games')
      .then((bytes) => library.play({ bytes, black, white }))
      .catch(() => this.set({ storageError: true }));
  }
  async current() {
    const title = t('review.record', { n: this.state.view?.plies.length ?? 0 });
    const bytes = await this.game.call('export_games');
    return { book: await snapshot(bytes, title), bytes };
  }
  /** Give an unfinished game a way back before replacing it with another opening. */
  private async archive() {
    if (this.competition || (!this.state.view?.plies.length && !this.state.view?.result)) return;
    try {
      const { book, bytes } = await this.current();
      if (!(await library.file(book.id))) await library.save(book, bytes);
    } catch {
      this.set({ storageError: true });
    }
  }
  private async edit(fn: () => Promise<GameView>, action: 'edit' | 'new' | 'series' = 'edit') {
    if (this.state.locked) return false;
    const id = this.stop();
    this.set({ locked: true, error: '', paused: false });
    try {
      await this.ready;
      if (action !== 'edit') await this.archive();
      const view = await fn();
      // Prepare the actual colours of this game before the first turn starts either clock.
      await this.search.reset(this.game, action === 'series' ? view : undefined);
      const standing = action === 'series' ? await this.game.call('series_view') : null;
      if (id !== this.version) return false;
      this.set({ view, series: standing, locked: false });
      this.save(view);
      if (!this.competition || standing) void this.drive();
      return true;
    } catch {
      if (id === this.version) this.set({ error: this.engineError(), locked: false, paused: true });
      return false;
    }
  }
  newGame() {
    return this.edit(async () => {
      const { setup } = this.state;
      if (setup?.mode === 'xot') this.set({ setup: { ...setup, xot: (await this.draw()).xot } });
      return this.game.call('new_game', { start: { kind: 'initial' } });
    }, 'new');
  }
  seats(side: Side, seat: Seat) {
    return this.edit(() => this.game.call('set_seat', { side, seat }));
  }
  undo() {
    return this.edit(() => this.game.call('undo'));
  }
  practice() {
    return this.edit(() => this.game.call('practice'), 'new');
  }
  configure(change: Partial<Settings>) {
    const { setup, series, locked } = this.state;
    if (!setup || series || locked) return;
    this.set({ setup: { ...setup, ...change } });
  }
  private async draw(seed?: number) {
    // A shuffle changes the visible board. An explicit number always wins.
    const previousBoard = this.state.setup?.xot.preview.position;
    let options: SeriesOptions;
    do {
      options = await this.game.call('series_options', seed ?? randomSeed());
    } while (seed == null && options.preview.position === previousBoard);
    const { opening } = options.plan;
    if (opening.kind !== 'xot') throw new Error('expected a numbered draw');
    return {
      openings: options.openings,
      pairs: opening.pairs,
      xot: { seed: opening.seed, preview: options.preview },
    };
  }
  async setSeed(text?: string) {
    const { setup, series, locked } = this.state;
    if (setup?.mode !== 'xot' || series || locked) return;
    const request = ++this.drawRequest;
    const draft = text ?? String(setup.xot.seed);
    this.set({ seedDraft: draft });
    if (!validSeed(draft)) return;
    try {
      const { xot } = await this.draw(text == null ? undefined : Number(text));
      if (request === this.drawRequest)
        this.set({ setup: { ...this.state.setup!, xot }, seedDraft: undefined });
    } catch {
      if (request === this.drawRequest) this.set({ error: 'app.unavailable' });
    }
  }
  series() {
    const plan = seriesPlan(this.state);
    if (!plan || this.state.series || this.state.locked) return;
    this.seriesId = newId();
    return this.edit(() => this.game.call('start_series', plan), 'series');
  }
  async finishPair() {
    const id = this.seriesId;
    const series = await this.game.call('finish_pair');
    if (id === this.seriesId && this.state.series) this.set({ series });
  }
  seriesBook(): Book {
    const { seed } = this.state.series!;
    const title =
      t('series.results') + ' · ' + (seed == null ? t('series.standard') : t('series.seed') + ' ' + seed);
    return { id: this.seriesId, title, updated: Date.now() };
  }
  private async advance(id: number) {
    const view = await this.game.call('advance_series');
    if (id !== this.version) return;
    const book = this.seriesBook();
    await this.game
      .call('export_series')
      .then((bytes) => library.save(book, bytes))
      .catch(() => this.set({ storageError: true }));
    const series = await this.game.call('series_view');
    if (id !== this.version) return;
    this.set({ view, series, hint: null });
    if (series?.current != null) void this.drive(true);
  }
  private engineError() {
    return this.state.engine === 'failed' ? 'engine.failed' : 'app.unavailable';
  }
  private async drive(prepare = false) {
    const id = this.version;
    await this.ready;
    if (
      id !== this.version ||
      (!this.competition && !this.visible) ||
      this.state.paused ||
      this.state.locked ||
      !this.state.view
    )
      return;
    try {
      if (prepare) await this.search.reset(this.game, this.state.view);
      if (id !== this.version) return;
      const { turn, view, deadline } = await this.game.call('turn');
      if (id !== this.version) return;
      this.publish(view, this.state.view.plies.length);
      if (turn.kind === 'over') {
        this.set({ deadline: null, canPlay: false });
        if (this.state.series?.current != null) await this.advance(id);
        return;
      }
      this.ticket = turn.ticket;
      if (deadline != null) {
        this.set({ deadline: deadline - performance.timeOrigin });
        if (turn.kind !== 'human') {
          const next = await this.game.call('settled');
          if (id !== this.version) return;
          this.ticket = undefined;
          this.set({ deadline: null });
          this.publish(next, view.plies.length);
          void this.drive();
          return;
        }
        const left = Math.max(0, deadline - performance.timeOrigin - performance.now());
        // Only the referee can declare a time forfeit. Ask again when the clock is due.
        this.expiry = window.setTimeout(() => {
          if (id !== this.version || this.ticket !== turn.ticket) return;
          this.stop(false);
          void this.drive();
        }, left + 2);
      }
      if (turn.kind === 'human') {
        this.set({ canPlay: true });
        return;
      }
      this.set({ hint: null, canPlay: false });
      const both = view.black.kind !== 'human' && view.white.kind !== 'human';
      const [answer] = await Promise.all([
        turn.kind === 'engine'
          ? this.search.run(turn)
          : exchange(turn.url, turn.request, this.transport.signal).then((text) =>
              this.game.call('read_reply', { text, ticket: turn.ticket }),
            ),
        both && !this.competition ? delay(tokens.motion.standard) : Promise.resolve(),
      ]);
      if (id !== this.version) return;
      await this.commit(turn.ticket, answer.reply);
    } catch {
      if (id !== this.version) return;
      this.set({
        error:
          this.state.view[this.state.view.positions.at(-1)!.turn].kind === 'remote'
            ? 'seat.remote.failed'
            : this.engineError(),
        paused: true,
        locked: false,
        canPlay: false,
      });
    }
  }
  private async commit(ticket: number, reply: Commands['play'][0]['reply']) {
    clearTimeout(this.expiry);
    this.ticket = undefined;
    const id = this.version;
    this.set({ locked: true, canPlay: false, deadline: null });
    try {
      const next = await this.game.call('play', { ticket, reply });
      if (id !== this.version) return;
      this.publish(next, this.state.view!.plies.length);
      this.set({ locked: false, hint: null });
      void this.drive();
    } finally {
      if (id === this.version && this.state.locked) this.set({ locked: false });
    }
  }
  async human(mv: number) {
    const { view, canPlay } = this.state;
    const ticket = this.ticket;
    if (!view || !canPlay || ticket == null || !view.positions.at(-1)!.legal.some((p) => p.mv === mv)) return;
    this.stop(false);
    try {
      await this.commit(ticket, { mv, best: null, value: null, exact: false });
    } catch {
      this.set({ error: 'app.unavailable', paused: true });
    }
  }
  async lens(all: boolean) {
    const p = this.state.view?.positions.at(-1);
    if (!p || !this.state.canPlay || this.competition) return;
    const id = ++this.lensRequest;
    try {
      const hint = await this.search.run({ position: p.position, alternatives: all });
      if (id === this.lensRequest) this.set({ hint });
    } catch {
      /* A move or a seat change cancelled the lens. */
    }
  }
}
