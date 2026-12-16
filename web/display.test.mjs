import assert from 'node:assert/strict';
import { test } from 'node:test';
import { discText, candidate, margin, percent } from './src/display.ts';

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

test('missing predictions retain both sides of a proof without entering the heat scale', () => {
  assert.deepEqual(
    [
      [null, -6400, 400],
      [null, -200, 6400],
      [null, -600, 400],
      [0, 0, 0],
      [25, -6400, 6400],
      [400, 200, 600],
    ].map(([score, lower, upper]) => candidate({ score, interval: { lower, upper } })),
    ['≤+4', '≥−2', '−6…4', '0', '≈0', '≈+4'],
  );
});

test('series scores and paired margins keep fractions, with no negative zero', () => {
  assert.deepEqual([0, 1 / 3, 0.5, 1].map(percent), ['0%', '33.3%', '50%', '100%']);
  assert.deepEqual([2.5, -2.5, 0, -0.001, 1 / 3].map(margin), ['+2.5', '-2.5', '0', '0', '+0.33']);
});
