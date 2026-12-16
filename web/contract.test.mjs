import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { initSync, Wuhui } from './src/wasm-pkg/wuhui_wasm.js';

const module = new WebAssembly.Module(
  readFileSync(new URL('./src/wasm-pkg/wuhui_wasm_bg.wasm', import.meta.url)),
);
const model = readFileSync(new URL('../weights/model.bin', import.meta.url));
initSync({ module });
Wuhui.load_model(model);
const human = JSON.stringify({ kind: 'human' });
const setup = JSON.parse(Wuhui.series_options(42));
const plan = (a, b, seconds, opening = setup.plan.opening) =>
  JSON.stringify({ a: JSON.parse(a), b: JSON.parse(b), seconds, opening });
function finishGame(board) {
  for (let i = 0; i <= 64; i++) {
    const { turn, view } = JSON.parse(board.turn());
    if (turn.kind === 'over') {
      assert.equal(view.result.forfeit, null);
      board.advance_series();
      return JSON.parse(board.series_view());
    }
    assert.equal(turn.kind, 'human');
    board.play(turn.ticket, reply(turn.legal[0]));
  }
  assert.fail('game did not terminate');
}
test('only a versioned pong can confirm an engine', () => {
  assert.deepEqual(JSON.parse(Wuhui.ping()), { type: 'ping' });
  assert.equal(Wuhui.accepts_pong('{"type":"pong","protocol":"open-othello-ws/2"}'), true);
  for (const text of ['{}', Wuhui.ping(), '{"type":"pong"}', '{"type":"pong","protocol":"other"}']) {
    assert.equal(Wuhui.accepts_pong(text), false);
  }
});
test('standard is a single return match from four discs, independent of numbered draws', () => {
  const board = new Wuhui();
  try {
    const { plan: defaults, preview } = JSON.parse(Wuhui.series_options());
    assert.deepEqual(defaults.opening, { kind: 'standard' });
    assert.deepEqual([preview.black_count, preview.white_count], [2, 2]);
    assert.throws(() => board.start_series(plan(human, human, 10, { kind: 'standard', pairs: 2 })));
    assert.throws(() => board.start_series(plan(human, human, 10, { kind: 'standard', seed: 0 })));
    const game = JSON.parse(board.start_series(plan(human, human, 10, defaults.opening)));
    assert.equal(game.plies.length, 0);
    assert.deepEqual(game.positions.at(-1), preview);
    const s = JSON.parse(board.series_view());
    assert.deepEqual([s.seed, s.total, s.rate, s.assessment], [null, 2, null, 'playing']);
    assert.deepEqual(
      s.games.map((g) => [g.opening, g.a_black]),
      [
        ['', true],
        ['', false],
      ],
    );
    const half = finishGame(board);
    assert.equal(half.rate, half.games[0].score.points);
    assert.equal(half.paired, null);
    assert.deepEqual(JSON.parse(board.view()).positions.at(-1), preview);
    const end = finishGame(board);
    assert.deepEqual([end.rate, end.paired.count, end.paired.margin, end.forfeits], [0.5, 1, 0, 0]);
    assert.deepEqual([end.assessment, end.score95], ['one_pair', null]);
    const bytes = board.export_series();
    assert.ok(Buffer.from(bytes).includes(' --standard'));
    assert.equal(JSON.parse(board.study_open(bytes)).opening_len, 0);
  } finally {
    board.free();
  }
});

test('only complete numbered pairs can report a sample interval', () => {
  const board = new Wuhui();
  try {
    board.start_series(plan(human, human, 10, { kind: 'xot', seed: 0, pairs: 2 }));
    for (let i = 1; i <= 4; i++) {
      const s = finishGame(board);
      assert.equal(s.seed, 0);
      assert.equal(s.paired?.count ?? 0, Math.floor(i / 2));
      assert.equal(s.assessment, i === 4 ? 'uncertain' : 'playing');
      assert.deepEqual(s.score95, i === 4 ? { low: 0, high: 1 } : null);
    }
    assert.ok(Buffer.from(board.export_series()).includes(' --pairs 2 --schedule 0'));
  } finally {
    board.free();
  }
});

test('two real paired games, early advancement refused, completed standings preserved', () => {
  const board = new Wuhui();
  try {
    assert.equal(JSON.parse(board.series_view()), null);
    const numbered = (pairs) => plan(human, human, 10, { ...setup.plan.opening, pairs });
    assert.throws(() => board.start_series(numbered(setup.openings + 1)));
    assert.throws(() => board.start_series(numbered(0)));
    assert.throws(() => board.start_series(plan(human, human, 0)));
    assert.equal(JSON.parse(board.series_view()), null);
    board.start_series(numbered(setup.openings));
    const schedule = JSON.parse(board.series_view());
    assert.equal(schedule.seed, 42);
    assert.equal(schedule.total, 2 * setup.openings);
    assert.equal(schedule.games.length, 2);
    const pending = JSON.parse(board.turn()).turn;
    const shortened = JSON.parse(board.finish_pair());
    assert.equal(shortened.total, 2);
    assert.deepEqual(shortened.games, schedule.games);
    assert.deepEqual(JSON.parse(board.turn()).turn, pending);
    assert.throws(() => board.advance_series());
    for (let game = 0; game < 2; game++) {
      assert.equal(JSON.parse(board.series_view()).current, game);
      assert.deepEqual(JSON.parse(board.view()).positions.at(-1), setup.preview);
      assert.equal(schedule.games[game].a_black, game === 0);
      finishGame(board);
    }
    const s = JSON.parse(board.series_view());
    assert.deepEqual([s.assessment, s.score95], ['stopped', null]);
    assert.equal(s.current, null);
    assert.equal(s.wins + s.losses + s.draws, 2);
    assert.equal(s.games[0].opening, s.games[1].opening);
    assert.notEqual(s.games[0].a_black, s.games[1].a_black);
    const finished = JSON.parse(board.view());
    const net = s.games[0].score.discs + s.games[1].score.discs;
    assert.deepEqual(s.paired, {
      count: 1,
      margin: net / 2,
      a_min: Math.max(0, -net),
      b_min: Math.max(0, net),
    });
    const bytes = board.export_series();
    assert.ok(Buffer.from(bytes).includes(' --schedule 42'));
    board.new_game(JSON.stringify({ kind: 'initial' }));
    assert.equal(JSON.parse(board.series_view()), null);
    assert.equal(JSON.parse(board.view()).plies.length, 0);
    assert.equal(JSON.parse(board.study_open(bytes)).count, 2);
    const replay = act(board, { kind: 'select', index: 1 });
    assert.equal(replay.opening_len, s.games[1].opening.length / 2);
    assert.equal(
      replay.decisions,
      replay.original.positions.slice(replay.opening_len, -1).filter((p) => p.legal.length > 1).length,
    );
    assert.deepEqual(replay.original.plies, finished.plies);
    assert.deepEqual(replay.original.result, finished.result);
    assert.equal(JSON.parse(board.view()).plies.length, 0);
  } finally {
    board.free();
  }
});

test('the unsigned schedule number owns the preview, prefix and colour swaps', () => {
  const w = new Wuhui();
  try {
    for (const seed of [undefined, -1, 1.5, 2 ** 32]) {
      assert.throws(() => w.start_series(plan(human, human, 10, { ...setup.plan.opening, seed })));
    }
    for (const seed of [0, 2 ** 32 - 1, 42]) {
      const { plan: defaults, preview } = JSON.parse(Wuhui.series_options(seed));
      assert.deepEqual(defaults.opening, { kind: 'xot', seed, pairs: 1 });
      const v = JSON.parse(w.start_series(plan(human, human, 10, { ...defaults.opening, pairs: 2 })));
      assert.equal(JSON.parse(w.series_view()).seed, seed);
      assert.deepEqual(v.positions.at(-1), preview);
    }
    assert.deepEqual(JSON.parse(w.view()).positions.at(-1), setup.preview);
    for (const opening of ['f5f6e6d6c5g4g5e3', 'f5f4g3g6f3f6g5d6']) {
      for (const black of [true, false]) {
        const { current, games } = JSON.parse(w.series_view());
        assert.equal(games[current].opening, opening);
        assert.equal(games[current].a_black, black);
        w.fail(JSON.parse(w.turn()).turn.ticket);
        w.advance_series();
      }
    }
  } finally {
    w.free();
  }
});

test('only dispatched turns spend time, and a renewed ticket keeps its original deadline', (t) => {
  let time = 0;
  t.mock.method(performance, 'now', () => time);
  const w = new Wuhui();
  const idle = { running: null, limit_ms: null, black_ms: 1000, white_ms: 1000 };
  try {
    assert.deepEqual(JSON.parse(w.start_series(plan(human, human, 1))).clocks, idle);
    time += 6000;
    const first = JSON.parse(w.turn());
    assert.equal(first.view.clocks.limit_ms, 1000);
    time += 500;
    assert.equal(JSON.parse(w.turn()).turn.ticket, first.turn.ticket);
    w.cancel();
    const { turn, view } = JSON.parse(w.turn());
    assert.notEqual(turn.ticket, first.turn.ticket);
    assert.equal(view.clocks.limit_ms, 500);
    assert.throws(() => w.play(first.turn.ticket, reply(turn.legal[0])));
    time += 500;
    const next = JSON.parse(w.play(turn.ticket, reply(turn.legal[0])));
    assert.equal(next.plies.at(-1).time_ms, 1000);
    assert.deepEqual(next.clocks, idle);
    time += 3000;
    assert.equal(JSON.parse(w.turn()).view.clocks.limit_ms, 1000);
    time += 1001;
    const { result } = JSON.parse(w.turn()).turn;
    assert.deepEqual(result.forfeit, { side: 'white', cause: { kind: 'timeout' }, time_ms: 1001 });
    assert.equal(result.black_discs, null);
    assert.deepEqual(JSON.parse(w.advance_series()).clocks, idle);
    w.export_series();
    time += 5000;
    assert.equal(JSON.parse(w.turn()).view.clocks.limit_ms, 1000);
  } finally {
    w.free();
  }
});

test('a failed first turn preserves the prescribed moves without attributing any loss', () => {
  const board = new Wuhui();
  try {
    const remote = JSON.stringify({ kind: 'remote', url: 'ws://127.0.0.1:9001' });
    board.start_series(plan(remote, remote, 10));
    for (let i = 0; i < 2; i++) {
      const { turn } = JSON.parse(board.turn());
      assert.equal(turn.kind, 'remote');
      board.fail(turn.ticket);
      board.advance_series();
    }
    const s = JSON.parse(board.series_view());
    assert.deepEqual([s.wins, s.losses, s.paired], [1, 1, null]);
    assert.deepEqual([s.rate, s.forfeits, s.assessment, s.score95], [0.5, 2, 'forfeits', null]);
    const v = JSON.parse(board.study_open(board.export_series()));
    assert.ok(v.opening_len > 0);
    assert.equal(v.opening_len, v.original.plies.length);
    assert.equal(v.decisions, 0);
    assert.deepEqual(v.rows, []);
    assert.ok(v.original.result.forfeit);
  } finally {
    board.free();
  }
});

const act = (board, action) => JSON.parse(board.study_act(JSON.stringify(action)));
const reply = (mv) => JSON.stringify({ mv, value: null, best: null, exact: false });
const chance = readFileSync(new URL('../bench/chance.games', import.meta.url));
function position58(w) {
  return JSON.parse(w.study_open(chance)).original.positions[57].position;
}
const budget = JSON.stringify({
  limit: { kind: 'depth', placements: 6, clock_ms: null },
  pruning: { kind: 'full' },
  analyze_all_moves: false,
});

test('a cold worker plays and navigates before its single model arrives', async () => {
  const cold = await import('./src/wasm-pkg/wuhui_wasm.js?cold');
  cold.initSync({ module });
  const w = new cold.Wuhui();
  try {
    const { turn } = JSON.parse(w.turn());
    w.play(turn.ticket, reply(turn.legal[0]));
    const live = w.view();
    const position = position58(w);
    const search = () => w.think(position, budget);
    w.reset(false, false);
    assert.throws(() => w.reset(true, false), /model not loaded/);
    assert.throws(search, /model not loaded/);
    assert.throws(() => w.hint(position, false), /model not loaded/);
    assert.throws(() => w.audit_step(), /model not loaded/);
    assert.throws(() => cold.Wuhui.load_model(model.subarray(0, 16)), /model file length/);
    assert.throws(search, /model not loaded/);
    cold.Wuhui.load_model(model);
    w.reset(true, true);
    assert.throws(() => cold.Wuhui.load_model(model), /already loaded/);
    assert.equal(JSON.parse(search()).reply.best, 31);
    assert.equal(w.view(), live);
  } finally {
    w.free();
  }
});

test('a series gives every level its own horizon under the same clock', () => {
  for (const [level, depth] of [
    ['novice', 1],
    ['casual', 4],
    ['club', 8],
    ['expert', 14],
    ['master', 21],
  ]) {
    const w = new Wuhui();
    try {
      w.start_series(plan(JSON.stringify({ kind: 'wuhui', level }), human, 2));
      const { turn } = JSON.parse(w.turn());
      const { limit } = turn.budget;
      assert.equal(limit.kind, 'depth');
      assert.equal(limit.placements, depth);
      assert.ok(limit.clock_ms > 0 && limit.clock_ms <= 1800);
      if (depth <= 8)
        assert.equal(JSON.parse(w.think(turn.position, JSON.stringify(turn.budget))).depth, depth);
    } finally {
      w.free();
    }
  }
});

test('a browser search names one limit and one pruning policy', () => {
  const w = new Wuhui();
  try {
    const position = position58(w);
    const run = (spec) => w.think(position, JSON.stringify(spec));
    const request = JSON.parse(budget);
    for (const limit of [
      {},
      { kind: 'depth', placements: 65 },
      { kind: 'nodes', count: 0 },
      { kind: 'depth', placements: 4, clock_ms: 0 },
      { kind: 'nodes', count: 15, clock_ms: 0 },
      { kind: 'time', ms: 2, count: 300 },
    ]) {
      assert.throws(() => run({ ...request, limit }));
    }
    assert.throws(() => run({ ...request, pruning: { kind: 'capped', sigma: -1 } }));
    assert.throws(() => run({ ...request, unexpected: 1 }));
    const shown = JSON.parse(w.hint(position, true));
    assert.equal(shown.reply.best, 31);
    assert.equal(shown.move_evals.find((x) => x.action === 39).score, -600);
    w.reset(false, false);
    assert.ok(JSON.parse(run({ ...request, limit: { kind: 'nodes', count: 1 } })).nodes <= 1);
  } finally {
    w.free();
  }
});

test('a certificate for one move cannot silently prove a tied score for another', () => {
  const w = new Wuhui();
  try {
    const position = position58(w);
    const root = JSON.parse(w.think(position, budget));
    assert.equal(root.reply.value, 400);
    assert.equal(root.reply.best, 31);
    const h5 = root.move_evals.find((x) => x.action === 39);
    assert.deepEqual(h5, { action: 39, score: null, depth: null, interval: { lower: -6400, upper: 400 } });
    const all = JSON.parse(
      w.think(position, JSON.stringify({ ...JSON.parse(budget), analyze_all_moves: true })),
    );
    assert.deepEqual(
      all.move_evals.find((x) => x.action === 39),
      { action: 39, score: -600, depth: null, interval: { lower: -600, upper: -600 } },
    );
  } finally {
    w.free();
  }
});

test('the only legal reply belongs to the engine, without another human turn', () => {
  const w = new Wuhui();
  try {
    w.study_diagram(position58(w));
    w.practice();
    const white = JSON.parse(w.turn()).turn;
    assert.equal(white.kind, 'engine');
    w.play(white.ticket, reply(39));
    const black = JSON.parse(w.turn()).turn;
    assert.equal(black.kind, 'human');
    w.play(black.ticket, reply(59));
    const final = JSON.parse(w.turn());
    assert.equal(final.turn.kind, 'over');
    assert.deepEqual(
      final.view.plies.map((p) => p.mv),
      [39, 59, 31],
    );
    assert.throws(() => w.play(black.ticket, reply(31)));
  } finally {
    w.free();
  }
});

test('a fresh game, a saved variation and imported play all keep separate turns', () => {
  const w = new Wuhui(),
    back = new Wuhui();
  try {
    const pending = JSON.parse(w.turn()).turn;
    w.cancel();
    assert.throws(() => w.play(pending.ticket, reply(19)));
    w.study_diagram(position58(w));
    w.practice();
    const white = JSON.parse(w.turn()).turn;
    w.set_seat('white', human);
    assert.throws(() => w.play(white.ticket, reply(39)));
    for (const mv of [39, 59, 31]) {
      const turn = JSON.parse(w.turn()).turn;
      assert.equal(turn.kind, 'human');
      w.play(turn.ticket, reply(mv));
    }
    const game = w.export_games();
    w.new_game('{"kind":"initial"}');
    w.play(JSON.parse(w.turn()).turn.ticket, reply(19));
    const live = JSON.parse(w.view());
    w.study_open(game);
    const v = JSON.parse(w.audit_step());
    assert.equal(v.at, 1);
    assert.equal(v.last_chance, 1);
    assert.deepEqual(v.rows[0].loss, { lower: 1200, upper: 1200 });
    assert.equal(v.comparison.forces_pass, true);
    assert.equal(v.comparison.next_only, 59);
    const line = act(w, { kind: 'place', mv: 31 });
    assert.deepEqual(
      line.draft.plies.map((p) => p.mv),
      [31, 64],
    );
    assert.throws(() => w.study_open(new Uint8Array(8)));
    assert.deepEqual(JSON.parse(w.view()), live);
    back.study_open(w.study_export());
    const end = act(back, { kind: 'place', mv: 59 });
    assert.equal(end.original.result.black_discs, -6);
    assert.equal(end.draft.result.black_discs, 6);
    w.study_open(chance);
    const second = act(w, { kind: 'select', index: 1 }).original;
    assert.equal(second.result.black_discs, end.draft.result.black_discs);
    assert.deepEqual(
      second.plies.slice(58).map((p) => p.mv),
      end.draft.plies.map((p) => p.mv),
    );
    const saved = act(back, { kind: 'keep' });
    assert.deepEqual(saved.saved, [{ at: 1, moves: [31, 59] }]);
    assert.equal(saved.at, 1);
    assert.equal(saved.draft, null);
    assert.equal(JSON.parse(w.study_open(back.study_export())).saved.length, 1);
    assert.deepEqual(JSON.parse(w.view()), live);
    assert.equal(JSON.parse(back.restore(w.export_games(), human, human)).plies.length, 1);
  } finally {
    w.free();
    back.free();
  }
});

test('a wall clock adjustment cannot expire a live turn', () => {
  const w = new Wuhui();
  const now = Date.now;
  try {
    w.start_series(plan(human, human, 12));
    const before = JSON.parse(w.turn()).turn;
    assert.equal(before.kind, 'human');
    Date.now = () => now() + 86400000;
    const after = JSON.parse(w.turn()).turn;
    assert.equal(after.ticket, before.ticket);
    assert.equal(after.kind, 'human');
  } finally {
    Date.now = now;
    w.free();
  }
});
