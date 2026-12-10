import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { initSync, Verum } from './src/wasm-pkg/verum_wasm.js';

initSync({ module: readFileSync(new URL('./src/wasm-pkg/verum_wasm_bg.wasm', import.meta.url)) });
const human = JSON.stringify({ kind: 'human' });
test('two real paired games, early advancement refused, completed standings preserved', () => {
  const board = new Verum();
  try {
    assert.equal(JSON.parse(board.series_view()), null);
    board.start_series(human, human, 1, 10000);
    assert.throws(() => board.advance_series());
    for (let game = 0; game < 2; game++) {
      assert.equal(JSON.parse(board.series_view()).current, game);
      let turns = 0;
      for (;;) {
        const { turn, view } = JSON.parse(board.next());
        if (turn.kind === 'over') {
          assert.equal(view.game.result.end.kind, 'finished');
          break;
        }
        assert.equal(turn.kind, 'human');
        assert.ok(++turns <= 64);
        board.play(
          turn.position,
          JSON.stringify({ mv: turn.legal[0], best: null, value: null, exact: false }),
        );
      }
      board.advance_series();
    }
    const s = JSON.parse(board.series_view());
    assert.equal(s.current, null);
    assert.equal(s.wins + s.losses + s.draws, 2);
    assert.equal(s.games[0].opening, s.games[1].opening);
    assert.notEqual(s.games[0].a_black, s.games[1].a_black);
    const finished = JSON.parse(board.view()).game;
    const bytes = board.export_games();
    board.new_game(JSON.stringify({ kind: 'initial' }));
    assert.equal(JSON.parse(board.series_view()), null);
    assert.equal(JSON.parse(board.view()).game.plies.length, 0);
    const replay = JSON.parse(board.import_games(bytes, 0));
    assert.deepEqual(replay.view.game.plies, finished.plies);
    assert.deepEqual(replay.view.game.result, finished.result);
  } finally {
    board.free();
  }
});
