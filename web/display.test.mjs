import assert from 'node:assert/strict';
import { test } from 'node:test';
import { discText, lossesBySide } from './src/display.ts';

test('whole-disc display preserves the estimate and sign, with no negative zero', () => {
  assert.deepEqual(
    [
      [17, true],
      [12, false],
      [-1.5, false],
      [1.5, false, true],
      [-0.2, true],
      [-17, true],
    ].map((a) => discText(...a)),
    ['≈17', '12', '−2', '+2', '≈0', '≈−17'],
  );
});

test('totals retain cents and use reported mover, including someone moving again after a pass', () => {
  const totals = lossesBySide([
    { ply: 7, side: 'black', regret: 49, exact: false },
    { ply: 9, side: 'black', regret: 49, exact: true },
    { ply: 10, side: 'white', regret: 150, exact: true },
    { ply: 11, side: 'black', regret: 0, exact: true },
  ]);
  assert.deepEqual(totals.black, { cents: 98, count: 2, estimated: true });
  assert.deepEqual(totals.white, { cents: 150, count: 1, estimated: false });
  assert.equal(discText(totals.black.cents / 100, totals.black.estimated), '≈1');
  assert.equal(discText(totals.white.cents / 100, totals.white.estimated), '2');
});

test('measured series means have no search uncertainty marker', () => {
  assert.deepEqual([2.5, -2.5].map(n => discText(n)), ['3', '−3']);
  assert.equal(discText(-2.5, true), '≈−3');
});
