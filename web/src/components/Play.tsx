import { useEffect, useState } from 'react';
import { Button, Heading, Notice } from '@hicancan/linen-ui';
import { Board } from './Board';
import './Play.css';
import { ScoreGraph, Moves } from './ScoreGraph';
import { t, name, sq, lead, pov, Icon, resultText, type Prefs } from '../ui';
import type { State, Table } from '../table';
import type { Side } from '../types';
export function Play({
  s,
  table,
  prefs,
  choose,
  review,
}: {
  s: State;
  table: Table;
  prefs: Prefs;
  choose: (side: Side) => void;
  review: (at?: number) => void;
}) {
  const g = s.view!,
    n = g.plies.length,
    [hover, setHover] = useState<number | null>(null),
    [heat, setHeat] = useState(false);
  const p = g.positions[n],
    r = g.result,
    both = g.white.kind !== 'human' && g.black.kind !== 'human';
  const human = s.canPlay && !r;
  const asking = human && (heat || prefs.suggestion);
  const lens = asking ? s.hint : null;
  const black = lens?.reply.value != null ? pov(p, lens.reply.value) : null;
  const exact = !!lens?.reply.exact;
  const best = lens?.reply.best;
  const suggestion = p.legal.find((m) => m.mv === best);
  const label = (side: Side) => name(g[side], side === 'white' && g.black.kind === 'human');
  useEffect(() => {
    if (s.canPlay && (heat || prefs.suggestion)) void table.lens(heat);
  }, [p.position, table, heat, prefs.suggestion, s.canPlay, g.white.kind, g.black.kind]);
  const graph = { view: g, at: n, hover, onHover: setHover, jump: review };
  const start = () => {
    setHeat(false);
    setHover(null);
    void table.newGame();
  };
  const undo = (
    <Button variant="text" disabled={g.undo_at == null || s.locked} onClick={() => void table.undo()}>
      <Icon n="undo" />
      {t('action.undo')}
    </Button>
  );
  const seat = (side: Side) => (
    <div className={'seat ' + side[0] + (p.turn === side && !r ? ' is-turn' : '')}>
      <span className={'seat-disc ' + side[0]} />
      <span className="seat-id">
        <Button
          variant="chip"
          className="occupant"
          data-seat={side}
          disabled={s.locked}
          aria-haspopup="dialog"
          aria-describedby={'count-' + side}
          aria-label={t('seat.plays_' + side) + ' · ' + label(side)}
          onClick={(e) => {
            e.currentTarget.focus({ preventScroll: true });
            choose(side);
          }}
        >
          {label(side)}
        </Button>
        <span className="seat-state">
          {p.turn === side && !r
            ? s.error
              ? t(s.error)
              : s.paused
                ? t('action.pause')
                : g[side].kind === 'human'
                  ? t(side === 'white' && g.black.kind === 'human' ? 'play.turn.side' : 'play.turn.yours', {
                      side: label(side),
                    })
                  : t(g[side].kind === 'wuhui' && s.engine === 'loading' ? 'engine.loading' : 'seat.thinking')
            : t('seat.plays_' + side)}
        </span>
      </span>
      <b className="seat-count" id={'count-' + side}>
        {side === 'black' ? p.black_count : p.white_count}
      </b>
    </div>
  );
  return (
    <main className="play">
      <section className="stage">
        <div className="seats" aria-live="polite">
          {seat('black')}
          <div className="seat-mid">
            <b>{t('play.move_number', { n: n + (r ? 0 : 1) })}</b>
          </div>
          {seat('white')}
        </div>
        <Board
          pos={p}
          prefs={prefs}
          onMove={human ? (i) => void table.human(i) : undefined}
          best={best}
          heat={heat ? lens?.move_evals : undefined}
          animate
        >
          {s.pass && !r && (
            <div className="toast glass" role="status">
              {t('play.pass', {
                side: t('side.' + s.pass),
                other: t('side.' + (s.pass === 'black' ? 'white' : 'black')),
              })}
            </div>
          )}
        </Board>
        <div className="under">
          {r ? (
            <div className="result" role="status">
              <h2>{resultText(g)}</h2>
              {r.black_discs != null && r.black_discs !== p.black_count - p.white_count && (
                <p>{t('play.over.margin_with_empty', { discs: Math.abs(r.black_discs) })}</p>
              )}
              <div className="result-actions">
                {g.undo_at != null && undo}
                <Button variant="primary" onClick={() => review()}>
                  {t('play.over.review')}
                </Button>
                <Button onClick={start}>{t('play.over.again')}</Button>
              </div>
            </div>
          ) : (
            <>
              {black !== null && (
                <div className="vbar" aria-label={t('play.chart')}>
                  <i style={{ width: 50 + 50 * Math.tanh((black ?? 0) / 2000) + '%' }} />
                </div>
              )}
              {black !== null && (
                <div className="readout">
                  <b>{lead(black, exact)}</b>
                </div>
              )}
              <div className="toolbar">
                {undo}
                <Button variant="text" disabled={!n || s.locked} onClick={() => review()}>
                  <Icon n="branch" />
                  {t('nav.review')}
                </Button>
                <Button variant="text" disabled={!human} aria-pressed={heat} onClick={() => setHeat(!heat)}>
                  <Icon n="hint" />
                  {t('action.hint')}
                </Button>
                <Button variant="text" disabled={s.locked} onClick={start}>
                  <Icon n="new" />
                  {t('action.new')}
                </Button>
              </div>
              {(both || s.paused) && !s.error && (
                <Button onClick={() => (s.paused ? table.resume() : table.pause())}>
                  {t(s.paused ? 'action.resume' : 'action.pause')}
                </Button>
              )}
            </>
          )}
        </div>
      </section>
      <aside className="insp">
        {!r && best == null && !both && !s.paused && (
          <section className="opening">
            <Heading
              title={t('play.opening', { side: t('side.' + p.turn) })}
              detail={
                asking && !lens
                  ? s.engine !== 'failed' &&
                    t(s.engine === 'loading' ? 'engine.loading' : 'play.hint_pending')
                  : !n && p.empties === 60 && t('play.opening_rule')
              }
            />
            {asking && s.engine === 'failed' && (
              <Notice
                tone="error"
                action={<Button onClick={() => void table.lens(heat)}>{t('action.retry')}</Button>}
              >
                {t('engine.failed')}
              </Notice>
            )}
            {!n && (
              <Button variant="text" onClick={() => choose(g.black.kind === 'human' ? 'white' : 'black')}>
                {t('play.switch')}
              </Button>
            )}
          </section>
        )}
        {best != null && (
          <section>
            <h2>{t('play.suggestion')}</h2>
            <div className="rec">
              <span className={'seat-disc ' + p.turn[0]} />
              <div className="rec-move">{sq(best)}</div>
              {suggestion && <div className="rec-meta">{t('play.flips', { n: suggestion.flips })}</div>}
            </div>
            {heat && lens?.higher_estimate && (
              <p className="cap">
                {t(lens.higher_estimate.fewer ? 'play.shallower' : 'play.higher', {
                  move: sq(lens.higher_estimate.mv),
                  n: lens.higher_estimate.fewer,
                })}
              </p>
            )}
            {prefs.details && lens && (
              <p className="cap">
                {t('play.details', { depth: lens.depth, seconds: (lens.elapsed_ms / 1000).toFixed(2) })}
              </p>
            )}
          </section>
        )}
        {g.plies.some((m) => m.value != null) && (
          <section>
            <h2>{t('play.chart')}</h2>
            <ScoreGraph {...graph} />
          </section>
        )}
        {n > 0 && (
          <section>
            <h2 className="moves-title">
              {t('play.moves')}
              <small>{n}</small>
            </h2>
            <Moves {...graph} />
          </section>
        )}
      </aside>
    </main>
  );
}
