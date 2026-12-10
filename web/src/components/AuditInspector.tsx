import React from 'react';
import { moveName, type View } from '../types';

interface AuditInspectorProps {
  view: View;
  running: boolean;
  onRun: () => void;
  onStop: () => void;
  onJump: (ply: number) => void;
}

/** The kernel audit: per-move regret against the best move, largest first. */
export const AuditInspector: React.FC<AuditInspectorProps> = ({ view, running, onRun, onStop, onJump }) => {
  const plies = view.game.plies.length;
  const done = view.audited === plies;
  const worst = view.audits
    .filter((a) => a.regret > 0)
    .sort((a, b) => b.regret - a.regret)
    .slice(0, 6);

  return (
    <section className="card">
      <div className="card-header">
        <span className="card-title">悔值审计</span>
        <span style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
          <span style={{ fontFamily: 'var(--mono)', fontSize: '11px', color: 'var(--text-dim)' }}>
            {view.audited}/{plies}
          </span>
          {running ? (
            <button type="button" className="btn" onClick={onStop}>
              停止
            </button>
          ) : (
            <button type="button" className="btn" disabled={done} onClick={onRun}>
              审计本局
            </button>
          )}
        </span>
      </div>
      {worst.map((a) => (
        <div key={a.ply} className="blunder-item" onClick={() => onJump(a.ply)}>
          <span>
            第 {a.ply + 1} 手 {a.side === 'black' ? '黑' : '白'} <strong>{moveName(a.played).toUpperCase()}</strong>
            <span style={{ color: 'var(--text-muted)' }}> → {moveName(a.best).toUpperCase()}</span>
          </span>
          <span style={{ fontFamily: 'var(--mono)', fontWeight: 700 }}>
            −{(a.regret / 100).toFixed(a.exact ? 0 : 1)} 子
            <span className={`audit-mark ${a.exact ? 'exact' : ''}`}>{a.exact ? '精确' : '估值'}</span>
          </span>
        </div>
      ))}
      {worst.length === 0 && (
        <p style={{ fontSize: '11.5px', color: 'var(--text-dim)', lineHeight: 1.5 }}>
          {done && plies > 0
            ? '没有发现损失：每一手都是最优，或预算内与最优手无法区分。'
            : '悔值 = 最优手的价值 − 实战手的价值（行棋方视角）；终局求解范围内为精确值。'}
        </p>
      )}
    </section>
  );
};
