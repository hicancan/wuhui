import React from 'react';
import type { GameView } from '../types';

interface ScoreGraphProps {
  game: GameView;
  cursor: number;
  onJump: (idx: number) => void;
}

/** Plots the value the record holds for every position: each ply's reported value, then the result. */
export const ScoreGraph: React.FC<ScoreGraphProps> = ({ game, cursor, onJump }) => {
  const width = 300;
  const height = 96;
  const padX = 8;
  const padY = 10;
  const innerW = width - padX * 2;
  const innerH = height - padY * 2;
  const midY = padY + innerH / 2;

  const n = game.plies.length;
  const maxIdx = Math.max(n, 1);
  const xAt = (i: number) => padX + (i / maxIdx) * innerW;

  const values = [
    ...game.plies.map((p, i) =>
      p.value === null
        ? null
        : { black: game.positions[i].turn === 'black' ? p.value : -p.value, exact: p.exact },
    ),
    game.result?.black_discs == null ? null : { black: game.result.black_discs * 100, exact: true },
  ];
  const points = values.flatMap((v, i) => {
    if (v === null) return [];
    // Clamp display range to [-32, +32] discs for crisp midgame readability
    const discs = Math.max(-32, Math.min(32, v.black / 100));
    return [{ x: xAt(i), y: midY - (discs / 32) * (innerH / 2), i, discs, exact: v.exact }];
  });

  const polyline = points.map((p) => `${p.x.toFixed(1)},${p.y.toFixed(1)}`).join(' ');
  const area =
    points.length > 0
      ? `${points[0].x.toFixed(1)},${midY} ${polyline} ${points[points.length - 1].x.toFixed(1)},${midY}`
      : '';
  const curX = xAt(cursor);

  return (
    <div style={{ width: '100%' }}>
      <svg
        viewBox={`0 0 ${width} ${height}`}
        style={{
          width: '100%',
          height: '96px',
          background: 'var(--surface-elev)',
          borderRadius: '8px',
          border: '1px solid var(--border)',
          display: 'block',
        }}
      >
        <line
          x1={padX}
          y1={midY}
          x2={width - padX}
          y2={midY}
          stroke="rgba(148,163,184,0.28)"
          strokeDasharray="3 3"
          strokeWidth="1"
        />
        {points.length > 1 && (
          <>
            <polygon points={area} fill="rgba(52,211,153,0.12)" />
            <polyline
              points={polyline}
              fill="none"
              stroke="var(--accent)"
              strokeWidth="1.8"
              strokeLinejoin="round"
            />
          </>
        )}
        {points.map((p) => (
          <circle
            key={p.i}
            cx={p.x}
            cy={p.y}
            r={p.i === cursor ? 4.2 : 2.3}
            fill={p.i === cursor ? 'var(--gold)' : p.exact ? '#f59e0b' : 'var(--accent)'}
            style={{ cursor: 'pointer' }}
            onClick={() => onJump(p.i)}
          >
            <title>{`第 ${p.i} 手 · 黑方预计 ${p.discs >= 0 ? '+' : ''}${p.discs.toFixed(1)} 子`}</title>
          </circle>
        ))}
        <line
          x1={curX}
          y1={padY}
          x2={curX}
          y2={height - padY}
          stroke="rgba(229,184,105,0.45)"
          strokeWidth="1"
        />
      </svg>
      <div
        style={{
          display: 'flex',
          justifyContent: 'space-between',
          fontSize: '10.5px',
          color: 'var(--text-dim)',
          marginTop: '4px',
          fontFamily: 'var(--mono)',
        }}
      >
        <span>黑优 (+)</span>
        <span>点击节点回到该局面</span>
        <span>白优 (-)</span>
      </div>
    </div>
  );
};
