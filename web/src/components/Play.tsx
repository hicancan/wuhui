import { useEffect, useState } from 'react';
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
  const lens = heat || prefs.suggestion ? s.hint : null;
  const black =
    r?.black_discs != null
      ? r.black_discs * 100
      : lens?.reply.value != null
        ? pov(p, lens.reply.value)
        : null;
  const exact = r?.black_discs != null || !!lens?.reply.exact;
  const best = lens?.reply.best;
  const suggestion = p.legal.find((m) => m.mv === best);
  const label = (side: Side) => name(g[side], side === 'white' && g.black.kind === 'human');
  useEffect(() => {
    if (s.canPlay && (heat || prefs.suggestion)) void table.lens(heat);
  }, [p.position, table, heat, prefs.suggestion, s.canPlay, g.white.kind, g.black.kind]);
  const graph = { view: g, at: n, hover, onHover: setHover, jump: review };
  const seat = (side: Side) => (
    <button
      className={'seat ' + side[0] + (p.turn === side && !r ? ' is-turn' : '')}
      data-seat={side}
      disabled={s.locked}
      aria-haspopup="dialog"
      aria-label={t('seat.plays_' + side) + ' · ' + label(side)}
      onClick={() => choose(side)}
    >
      <span className={'seat-disc ' + side[0]} />
      <span className="seat-id">
        <span className="occupant">{label(side)}</span>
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
                  : t('seat.thinking')
            : t('seat.plays_' + side)}
        </span>
      </span>
      <b className="seat-count">{side === 'black' ? p.black_count : p.white_count}</b>
    </button>
  );
  return (
    <main className="play">
      <section className="stage">
        <div className="seats">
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
          {r && (
            <div className="result glass">
              <h2>{resultText(g)}</h2>
              {r.black_discs != null && (
                <p>
                  {t(
                    r.black_discs === p.black_count - p.white_count
                      ? 'series.margin'
                      : 'play.over.margin_with_empty',
                    { discs: Math.abs(r.black_discs) },
                  )}
                </p>
              )}
              <div className="row">
                <button className="btn" onClick={() => review()}>
                  {t('play.over.review')}
                </button>
                <button className="btn primary" onClick={() => table.newGame()}>
                  {t('play.over.again')}
                </button>
              </div>
            </div>
          )}
        </Board>
        <div className="under">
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
            <button
              className="btn plain"
              disabled={g.undo_at == null || s.locked}
              onClick={() => void table.undo()}
            >
              <Icon n="undo" />
              {t('action.undo')}
            </button>
            <button className="btn plain" disabled={!n || s.locked} onClick={() => review()}>
              <Icon n="branch" />
              {t('nav.review')}
            </button>
            <button
              className="btn plain"
              disabled={!human}
              aria-pressed={heat}
              onClick={() => setHeat(!heat)}
            >
              <Icon n="hint" />
              {t('action.hint')}
            </button>
            <button
              className="btn primary"
              onClick={() => {
                setHeat(false);
                setHover(null);
                void table.newGame();
              }}
            >
              <Icon n="new" />
              {t('action.new')}
            </button>
          </div>
          {(both || s.paused) && !r && (
            <button className="btn" onClick={() => (s.paused ? table.resume() : table.pause())}>
              {t(s.paused ? 'action.resume' : 'action.pause')}
            </button>
          )}
        </div>
      </section>
      <aside className="insp">
        {!n && !r && best == null && (
          <section className="opening">
            <h2>{t('play.opening', { side: t('side.' + p.turn) })}</h2>
            <p>{t('play.opening_rule')}</p>
            <button className="btn plain" onClick={() => choose(p.turn === 'black' ? 'white' : 'black')}>
              {t('play.switch')}
            </button>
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
        {(g.plies.some((m) => m.value != null) || r?.black_discs != null) && (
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
