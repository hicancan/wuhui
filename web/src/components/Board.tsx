import React from 'react';
import type { MoveEval, StateSnapshot } from '../types';

interface BoardProps {
  snapshot: StateSnapshot;
  lastMove: string | null;
  canHumanPlay: boolean;
  showHeatmap: boolean;
  moveEvals: MoveEval[];
  bestMove: string | null;
  onPlay: (move: string) => void;
}

const COLS = ['A', 'B', 'C', 'D', 'E', 'F', 'G', 'H'];
const ROWS = ['1', '2', '3', '4', '5', '6', '7', '8'];

function formatScore(score: number, exact: boolean): string {
  const discs = score / 100;
  const sign = discs > 0.05 ? '+' : '';
  if (exact) {
    return `${discs > 0 ? '+' : ''}${Math.round(discs)}`;
  }
  return `${sign}${discs.toFixed(1)}`;
}

export const Board: React.FC<BoardProps> = ({
  snapshot,
  lastMove,
  canHumanPlay,
  showHeatmap,
  moveEvals,
  bestMove,
  onPlay,
}) => {
  const legalSet = new Set(snapshot.legal_moves);
  const evalMap = new Map<string, MoveEval>();
  for (const e of moveEvals) {
    evalMap.set(e.move, e);
  }
  const topScore = moveEvals.length > 0 ? moveEvals[0].score : 0;

  return (
    <div className="board-frame">
      <div className="board-grid-wrap">
        <div className="coords-col">
          {COLS.map((c) => (
            <span key={c}>{c}</span>
          ))}
        </div>
        <div className="coords-row">
          {ROWS.map((r) => (
            <span key={r}>{r}</span>
          ))}
        </div>
        <div className="board-grid" role="grid" aria-label="Othello board">
          {Array.from({ length: 64 }, (_, idx) => {
            const r = idx >> 3;
            const c = idx & 7;
            const coord = `${String.fromCharCode(97 + c)}${r + 1}`;
            const val = snapshot.board[r][c];
            const isLegal = legalSet.has(coord);
            const isLast = lastMove === coord;
            const isBest = showHeatmap && isLegal && bestMove === coord;
            const ev = evalMap.get(coord);
            const alt = ((r + c) & 1) === 1;

            let chipClass = 'neutral';
            if (ev) {
              if (coord === bestMove) {
                chipClass = 'best';
              } else if (ev.score >= topScore - 150) {
                chipClass = 'good';
              } else if (ev.score <= topScore - 500) {
                chipClass = 'bad';
              }
            }

            return (
              <div
                key={coord}
                role="gridcell"
                data-coord={coord}
                className={[
                  'cell',
                  alt ? 'alt' : '',
                  canHumanPlay && isLegal ? 'clickable' : '',
                  isLast ? 'last-move' : '',
                  isBest ? 'pv-best' : '',
                ]
                  .filter(Boolean)
                  .join(' ')}
                onClick={() => {
                  if (canHumanPlay && isLegal) {
                    onPlay(coord);
                  }
                }}
                title={
                  ev
                    ? `${coord.toUpperCase()} · 预计净胜子 ${formatScore(ev.score, ev.certainty === 'exact')} (${ev.certainty === 'exact' ? '精确终局' : '估值'})`
                    : coord.toUpperCase()
                }
              >
                {val !== 0 ? (
                  <div className={`disc ${val === 1 ? 'black' : 'white'}`}>
                    {isLast && <span className="disc-last-dot" />}
                  </div>
                ) : isLegal ? (
                  showHeatmap && ev ? (
                    <span className={`eval-chip ${chipClass}`}>
                      {formatScore(ev.score, ev.certainty === 'exact')}
                    </span>
                  ) : (
                    <span className="legal-dot" />
                  )
                ) : null}
              </div>
            );
          })}
        </div>
      </div>
    </div>
  );
};
