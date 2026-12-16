import type { Interval, MoveEval } from './types';

export const percent = (fraction: number) => Number((fraction * 100).toFixed(1)) + '%';
export function margin(discs: number) {
  const n = Number(discs.toFixed(2));
  return n > 0 ? '+' + n : String(n);
}

/** Round the absolute magnitude so ties round away from zero on both sides. */
export function discText(discs: number, estimated = false, positiveSign = false): string {
  const whole = Math.round(Math.abs(discs));
  const sign = whole === 0 ? '' : discs < 0 ? '−' : positiveSign ? '+' : '';
  return (estimated ? '≈' : '') + sign + whole;
}

export const point = (span: Interval) => span.lower === span.upper;
export const measured = (score: number, span: Interval) => discText(score / 100, !point(span), true);

/** Search bounds lie on the two-disc lattice. Only point estimates need rounding. */
export function candidate({ score, interval }: MoveEval) {
  if (score != null) return measured(score, interval);
  const { lower, upper } = interval;
  if (lower === -6400) return '≤' + discText(upper / 100, false, true);
  if (upper === 6400) return '≥' + discText(lower / 100, false, true);
  return discText(lower / 100) + '…' + discText(upper / 100);
}
