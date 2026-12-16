import './Board.css';
import { useLayoutEffect, useRef, type CSSProperties, type ReactNode } from 'react';
import { tokens, t, sq, type Prefs } from '../ui';
import { candidate } from '../display';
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
    if (!disc || !animate || last === null || !cell || before === cell) return;
    const body = disc.querySelector<HTMLElement>('.disc-body')!,
      shade = disc.firstElementChild!;
    const layers: Animation[] = [];
    let settle: (() => void) | undefined;
    const m = tokens.motion;
    if (matchMedia('(prefers-reduced-motion: reduce)').matches) {
      layers.push(body.animate([{ opacity: 0.3 }, { opacity: 1 }], 160));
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
    } else if (before && i !== last) {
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
      // The position owns the resting face. The old face exists only while
      // flipping. At edge-on, switch the visible side on the rotation's clock.
      const front = body.firstElementChild!;
      const back = document.createElement('span');
      back.className = 'face ' + color(before);
      back.style.transform = 'rotate3d(' + axis + ',180deg) translateZ(var(--half))';
      body.append(back);
      body.classList.add('flipping');
      const side = (from: number, to: number) => [
        { opacity: from },
        { opacity: from, offset: 0.5 },
        { opacity: to, offset: 0.5 },
        { opacity: to },
      ];
      const oldFace = back.animate(side(1, 0), { ...options, fill: 'both' });
      settle = () => {
        oldFace.onfinish = null;
        back.remove();
        body.classList.remove('flipping');
      };
      oldFace.onfinish = settle;
      layers.push(
        oldFace,
        front.animate(side(0, 1), options),
        body.animate(
          [
            { transform: 'translateZ(0px) rotate3d(' + axis + ',-180deg)' },
            {
              transform: 'translateZ(calc(var(--cell) * ' + m.flipLift + ')) rotate3d(' + axis + ',-90deg)',
            },
            { transform: 'translateZ(0px) rotate3d(' + axis + ',0deg)' },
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
    return () => {
      layers.forEach((a) => a.cancel());
      settle?.();
    };
  }, [cell, i, last, animate]);
  return cell ? (
    <div className="disc" ref={el} data-c={color(cell)}>
      <div className="disc-shadow" />
      <div className="disc-body">
        <span className={'face front ' + color(cell)} />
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
  const scores = heat.map((e) => e.score).filter((s) => s != null),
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
        className={'board ' + (heat.length ? 'show-heat ' : '') + (children && pos.terminal ? 'is-over' : '')}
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
          {tokens.board.starPoints.map((p) => (
            <circle
              key={p}
              cx={p.charCodeAt(0) - 97}
              cy={Number(p[1]) - 1}
              r={tokens.board.starDiameter / 2}
            />
          ))}
        </svg>
        <div className="cells">
          {pos.cells.map((c, i) => {
            const legal = pos.legal.find((p) => p.mv === i),
              h = heat.find((e) => e.action === i),
              label = h && candidate(h),
              strength = h?.score != null ? (hi === lo ? 1 : (h.score - lo) / (hi - lo)) : 0,
              m = tokens.board.marks.heat;
            return (
              <button
                type="button"
                key={i}
                data-square={i}
                className={[
                  'cell',
                  h ? 'has-score' : '',
                  legal && (prefs.legal || h) ? 'is-legal' : '',
                  i === best ? 'is-rec' : '',
                  i === ghost ? 'is-ghost' : '',
                  i === pos.last ? 'is-last' : '',
                ].join(' ')}
                disabled={!legal || !onMove}
                aria-label={sq(i)}
                aria-description={
                  [
                    legal
                      ? t('play.legal', { n: legal.flips })
                      : c
                        ? t('side.' + (c > 0 ? 'black' : 'white'))
                        : '',
                    i === pos.last ? t('play.last') : '',
                    i === best ? t('play.suggestion') : i === ghost ? t('review.played') : '',
                    h ? candidate(h) : '',
                  ]
                    .filter(Boolean)
                    .join('，') || undefined
                }
                onClick={() => onMove?.(i)}
                style={{ '--heat': m.lightMin + (m.lightMax - m.lightMin) * strength } as CSSProperties}
              >
                <span className="heat" />
                <span className="ghost" />
                <span className="mark" />
                {label && (
                  <span
                    className="heat-label"
                    style={{
                      opacity: 0.65 + 0.35 * strength,
                      fontSize: label.length > 5 ? 'calc(var(--cell) * 0.16)' : undefined,
                    }}
                  >
                    {label}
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
