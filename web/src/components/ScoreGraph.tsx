import { useRef, useEffect } from 'react';
import { pov, t, sq } from '../ui';
import type { View } from '../types';
type Props = {
  view: View;
  at: number;
  hover: number | null;
  onHover: (n: number | null) => void;
  jump: (n: number) => void;
};
export function ScoreGraph({ view, at, hover, onHover, jump }: Props) {
  const { game: g, audits } = view,
    n = g.plies.length,
    points = g.positions.map((p, i) => {
      const a = audits.find((a) => a.ply === i);
      const raw = a?.best_value ?? g.plies[i]?.value;
      return i === n && g.result?.black_discs != null
        ? g.result.black_discs
        : raw != null
          ? pov(p, raw) / 100
          : null;
    });
  const max = Math.max(4, ...points.map((v) => Math.abs(v ?? 0))),
    x = (i: number) => 8 + (i / Math.max(1, n)) * 384,
    y = (v: number) => 89 - (73 * v) / max;
  const data = points.flatMap((v, i) => (v === null ? [] : [{ x: x(i), y: y(v) }]));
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
        tabIndex={0}
        onKeyDown={(e) => {
          if (e.key === 'ArrowLeft' || e.key === 'ArrowRight') {
            e.preventDefault();
            jump(Math.min(n, Math.max(0, at + (e.key === 'ArrowLeft' ? -1 : 1))));
          }
        }}
        onPointerDown={(e) => {
          e.currentTarget.setPointerCapture(e.pointerId);
          jump(pos(e));
        }}
        onPointerMove={(e) => {
          onHover(pos(e));
          if (e.buttons) jump(pos(e));
        }}
        onPointerLeave={() => onHover(null)}
        onPointerUp={() => onHover(null)}
      >
        <line className="tl-zero" x1="5" y1="89" x2="395" y2="89" />
        {data.length > 0 && (
          <>
            <path
              fill="var(--surface)"
              d={
                'M' +
                data[0].x +
                ' 89 ' +
                data.map((p) => 'L' + p.x + ' ' + p.y).join(' ') +
                ' L' +
                data.at(-1)!.x +
                ' 89Z'
              }
            />
            <polyline className="tl-line est" points={data.map((p) => p.x + ',' + p.y).join(' ')} />
          </>
        )}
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
  useEffect(() => {
    const b = box.current,
      el = b?.children[(hover ?? at) - 1] as HTMLElement | undefined;
    if (b && el) {
      const y = el.offsetTop - b.offsetTop;
      if (y < b.scrollTop) b.scrollTop = y;
      else if (y + el.offsetHeight > b.scrollTop + b.clientHeight)
        b.scrollTop = y + el.offsetHeight - b.clientHeight;
    }
  }, [at, hover]);
  return (
    <div className="moves" ref={box} onMouseLeave={() => onHover(null)}>
      {view.game.plies.map((p, i) => (
        <button
          key={i}
          className={'mv ' + ((hover ?? at) === i + 1 ? 'on' : '')}
          onFocus={() => onHover(i + 1)}
          onBlur={() => onHover(null)}
          onMouseEnter={() => onHover(i + 1)}
          onClick={() => jump(i + 1)}
        >
          <span className="n">{i + 1}</span>
          <span>{sq(p.mv)}</span>
        </button>
      ))}
    </div>
  );
}
