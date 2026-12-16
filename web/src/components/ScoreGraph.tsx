import './ScoreGraph.css';
import { useRef, useEffect } from 'react';
import { pov, t, sq } from '../ui';
import type { LineView, AuditView } from '../types';
import { point } from '../display';
type Props = {
  view: LineView;
  rows?: AuditView[];
  at: number;
  hover: number | null;
  onHover: (n: number | null) => void;
  jump: (n: number, from: HTMLElement | SVGSVGElement) => void;
};
export function ScoreGraph({ view, rows, at, hover, onHover, jump }: Props) {
  const g = view,
    n = g.plies.length,
    points = g.positions.map((p, i) => {
      const a = rows?.find((a) => a.ply === i);
      const raw = rows ? a?.best_value : g.plies[i]?.value;
      return i === n && g.result?.black_discs != null
        ? g.result.black_discs
        : raw != null
          ? pov(p, raw) / 100
          : null;
    });
  const max = Math.max(4, ...points.map((v) => Math.abs(v ?? 0))),
    x = (i: number) => 8 + (i / Math.max(1, n)) * 384,
    y = (v: number) => 89 - (73 * v) / max;
  const data = points.flatMap((v, i) => {
    if (v == null) return [];
    const row = rows?.find((a) => a.ply === i);
    return [{ i, x: x(i), y: y(v), exact: i === n || (row ? point(row.before) : g.plies[i]?.exact) }];
  });
  const target = hover ?? at;
  const pos = (e: React.PointerEvent<SVGSVGElement>) => {
    const r = e.currentTarget.getBoundingClientRect();
    return Math.max(0, Math.min(n, Math.round(((((e.clientX - r.left) / r.width) * 400 - 8) / 384) * n)));
  };
  return (
    <div className="chart">
      <span>{t('play.chart.black')}</span>
      <svg
        viewBox="0 0 400 178"
        preserveAspectRatio="none"
        role="slider"
        aria-label={t('play.chart')}
        aria-valuemin={0}
        aria-valuemax={n}
        aria-valuenow={at}
        aria-valuetext={
          at < n ? t('review.before', { n: at + 1 }) : t(g.result ? 'review.end' : 'review.latest')
        }
        tabIndex={0}
        onKeyDown={(e) => {
          const keys: Record<string, number> = {
            Home: 0,
            End: n,
            ArrowLeft: at - 1,
            ArrowDown: at - 1,
            ArrowRight: at + 1,
            ArrowUp: at + 1,
          };
          const index = keys[e.key];
          if (index == null) return;
          e.preventDefault();
          jump(Math.min(n, Math.max(0, index)), e.currentTarget);
        }}
        onPointerDown={(e) => {
          e.currentTarget.setPointerCapture(e.pointerId);
          onHover(pos(e));
        }}
        onPointerMove={(e) => {
          onHover(pos(e));
        }}
        onPointerLeave={() => onHover(null)}
        onPointerCancel={() => onHover(null)}
        onPointerUp={(e) => {
          if (e.currentTarget.hasPointerCapture(e.pointerId)) jump(pos(e), e.currentTarget);
          onHover(null);
        }}
      >
        <line className="tl-zero" x1="5" y1="89" x2="395" y2="89" />
        {data.map((d, k) => {
          const prev = data[k - 1];
          return (
            <g key={d.i}>
              {prev && prev.i + 1 === d.i && (
                <line
                  x1={prev.x}
                  y1={prev.y}
                  x2={d.x}
                  y2={d.y}
                  className={'tl-line ' + (prev.exact && d.exact ? 'exact' : 'est')}
                />
              )}
              <circle
                cx={d.x}
                cy={d.y}
                r={d.exact ? 2.5 : 1.9}
                fill={d.exact ? 'var(--brand)' : 'var(--muted)'}
              />
            </g>
          );
        })}
        <line className="tl-cursor" x1={x(target)} y1="2" x2={x(target)} y2="176" />
        {points[target] != null && (
          <circle className="tl-point" cx={x(target)} cy={y(points[target]!)} r="4" />
        )}
      </svg>
      <span>{t('play.chart.white')}</span>
      {!data.length && <small>{t('play.empty_chart')}</small>}
    </div>
  );
}
export function Moves({ view, at, hover, onHover, jump }: Props) {
  const box = useRef<HTMLDivElement>(null);
  // A move, its value and the position where the player chose it all share one index.
  const selected = Math.min(hover ?? at, view.plies.length - 1);
  useEffect(() => {
    const b = box.current,
      el = b?.children[selected] as HTMLElement | undefined;
    if (b && el) {
      const y = el.offsetTop;
      if (y < b.scrollTop) b.scrollTop = y;
      else if (y + el.offsetHeight > b.scrollTop + b.clientHeight)
        b.scrollTop = y + el.offsetHeight - b.clientHeight;
    }
  }, [selected]);
  return (
    <div className="moves" ref={box} onMouseLeave={() => onHover(null)}>
      {view.plies.map((p, i) => (
        <button
          key={i}
          className={'mv ' + (selected === i ? 'on' : '')}
          aria-current={at === i ? 'step' : undefined}
          onFocus={() => onHover(i)}
          onBlur={() => onHover(null)}
          onMouseEnter={() => onHover(i)}
          aria-label={t('review.position', { n: i + 1, move: sq(p.mv) })}
          onClick={(e) => jump(i, e.currentTarget)}
        >
          <span className="n">{i + 1}</span>
          <span>{sq(p.mv)}</span>
        </button>
      ))}
    </div>
  );
}
