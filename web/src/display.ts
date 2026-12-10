import type { AuditView, Side } from './types';

/** Round the absolute magnitude so ties round away from zero on both sides. */
export function discText(discs: number, estimated = false, positiveSign = false): string {
  const whole = Math.round(Math.abs(discs));
  const sign = whole === 0 ? '' : discs < 0 ? '−' : positiveSign ? '+' : '';
  return (estimated ? '≈' : '') + sign + whole;
}

/** Each audited ply identifies its mover. Its colour cannot be inferred from its index. */
export function lossesBySide(errors: readonly AuditView[]) {
  const totals: Record<Side, { cents: number; count: number; estimated: boolean }> = {
    black: { cents: 0, count: 0, estimated: false },
    white: { cents: 0, count: 0, estimated: false },
  };
  for (const error of errors) {
    if (error.regret <= 0) continue;
    const side: Side = error.side;
    totals[side].cents += error.regret;
    totals[side].count++;
    if (!error.exact) totals[side].estimated = true;
  }
  return totals;
}
