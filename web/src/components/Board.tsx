import { useLayoutEffect, useRef, type CSSProperties, type ReactNode } from 'react';
import { tokens, t, sq, signed, type Prefs } from '../ui';
import type { PositionView, MoveEval } from '../types';
const color = (c: number) => (c === 1 ? 'b' : 'w');
const ease = (x: number[]) => 'cubic-bezier(' + x.join(',') + ')';
function Disc({
  cell,
  i,
  last,
  animate,
}: {
  cell: number;
  i: number;
  last: number | null;
  animate: boolean;
}) {
  const el = useRef<HTMLDivElement>(null),
    previous = useRef(cell);
  useLayoutEffect(() => {
    const before = previous.current;
    previous.current = cell;
    const disc = el.current;
    if (!disc || !animate || last === null || last === 64 || !cell) return;
    const body = disc.querySelector<HTMLElement>('.disc-body')!,
      shade = disc.firstElementChild!;
    const layers: Animation[] = [];
    const m = tokens.motion;
    if (matchMedia('(prefers-reduced-motion: reduce)').matches) {
      if (before !== cell) layers.push(body.animate([{ opacity: 0.3 }, { opacity: 1 }], 160));
    } else if (i === last && !before) {
      layers.push(
        body.animate(
          [
            { transform: 'translateZ(26px)', opacity: 0 },
            { transform: 'translateZ(0)', opacity: 1 },
          ],
          { duration: m.place, easing: ease(m.curve.standard) },
        ),
      );
    } else if (before && before !== cell) {
      const dx = (i % 8) - (last % 8),
        dy = (i >> 3) - (last >> 3),
        length = Math.hypot(dx, dy),
        axis = [-dy / length, dx / length, 0].join(',');
      const options: KeyframeAnimationOptions = {
        duration: m.flip,
        delay: m.flipDelay + (Math.max(Math.abs(dx), Math.abs(dy)) - 1) * m.flipStagger,
        easing: ease(m.curve.flip),
        fill: 'backwards',
      };
      const back = body.querySelector<HTMLElement>('.back')!;
      back.style.transform = 'rotate3d(' + axis + ',180deg) translateZ(var(--half))';
      layers.push(
        body.animate(
          [
            { transform: 'rotate3d(' + axis + ',-180deg)' },
            {
              transform: 'translateZ(calc(var(--cell) * ' + m.flipLift + ')) rotate3d(' + axis + ',-90deg)',
            },
            { transform: 'rotate3d(' + axis + ',0deg)' },
          ],
          options,
        ),
        shade.animate(
          [
            { opacity: 1 },
            { transform: 'translate(10%,18%) scale(.9)', opacity: 0.45, filter: 'blur(3px)' },
            { opacity: 1 },
          ],
          options,
        ),
      );
    }
    return () => layers.forEach((a) => a.cancel());
  }, [cell, i, last, animate]);
  return cell ? (
    <div className="disc" ref={el} data-c={color(cell)}>
      <div className="disc-shadow" />
      <div className="disc-body">
        <span className={'face front ' + color(cell)} />
        <span className="slice s1" />
        <span className="slice s2" />
        <span className={'face back ' + color(-cell)} />
      </div>
      <span className="last-mark" />
    </div>
  ) : null;
}
export function Board({
  pos,
  prefs,
  onMove,
  best,
  ghost,
  heat = [],
  children,
  animate = true,
}: {
  pos: PositionView;
  prefs: Prefs;
  onMove?: (n: number) => void;
  best?: number | null;
  ghost?: number;
  heat?: MoveEval[];
  children?: ReactNode;
  animate?: boolean;
}) {
  const scores = heat.map((e) => e.score),
    lo = Math.min(...scores),
    hi = Math.max(...scores);
  return (
    <div className={'board-wrap ' + (prefs.coords ? 'has-coords' : '')}>
      {prefs.coords && (
        <>
          <div className="coords cols">
            {[...'ABCDEFGH'].map((c) => (
              <span key={c}>{c}</span>
            ))}
          </div>
          <div className="coords rows">
            {[1, 2, 3, 4, 5, 6, 7, 8].map((i) => (
              <span key={i}>{i}</span>
            ))}
          </div>
        </>
      )}
      <div
        className={
          'board ' + (heat.length ? 'show-heat ' : '') + (children && pos.terminal ? 'is-over' : '')
        }
        data-mover={pos.turn === 'black' ? 'b' : 'w'}
        role="group"
        aria-label={t('settings.board')}
      >
        <div className="felt" />
        <svg className="grid" viewBox="0 0 8 8" aria-hidden="true">
          <rect className="frame" x="0" y="0" width="8" height="8" />
          <path
            d={Array.from({ length: 7 }, (_, i) => 'M' + (i + 1) + ' 0V8M0 ' + (i + 1) + 'H8').join('')}
          />
          {[
            [2, 2],
            [6, 2],
            [2, 6],
            [6, 6],
          ].map(([x, y]) => (
            <circle key={x + ',' + y} cx={x} cy={y} r={tokens.board.starDiameter / 2} />
          ))}
        </svg>
        <div className="cells">
          {pos.cells.map((c, i) => {
            const legal = pos.legal.includes(i),
              h = heat.find((e) => e.action === i),
              strength = h ? (hi === lo ? 1 : (h.score - lo) / (hi - lo)) : 0,
              m = tokens.board.marks.heat;
            return (
              <button
                type="button"
                key={i}
                data-square={i}
                className={[
                  'cell',
                  legal && (prefs.legal || h) ? 'is-legal' : '',
                  i === best ? 'is-rec' : '',
                  i === ghost ? 'is-ghost' : '',
                  i === pos.last ? 'is-last' : '',
                  h && h.score === hi ? 'is-best' : '',
                ].join(' ')}
                disabled={!legal || !onMove}
                aria-label={sq(i)}
                onClick={() => onMove?.(i)}
                style={{ '--heat': m.lightMin + (m.lightMax - m.lightMin) * strength } as CSSProperties}
              >
                <span className="heat" />
                <span className="ghost" />
                <span className="mark" />
                {h && (
                  <span className="heat-label" style={{ opacity: 0.65 + 0.35 * strength }}>
                    {signed(h.score, h.certainty === 'exact')}
                  </span>
                )}
                <Disc cell={c} i={i} last={pos.last} animate={animate} />
              </button>
            );
          })}
        </div>
        <div className="board-overlay">{children}</div>
      </div>
    </div>
  );
}
