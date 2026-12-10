import { useEffect, useState } from 'react';
import { Board } from './Board';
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
  review: () => void;
}) {
  const v = s.view!,
    g = v.game,
    n = g.plies.length,
    [preview, setPreview] = useState<number | null>(null),
    [hover, setHover] = useState<number | null>(null),
    [heat, setHeat] = useState(false);
  const live = preview === null,
    at = live ? n : Math.min(n, preview),
    p = g.positions[at],
    r = g.result,
    lens = live ? s.hint : null,
    analysis = v.audits.find((a) => a.ply === at),
    ply = g.plies[at];
  const from = g.positions
      .slice(0, n)
      .reduce((at, q, i) => (q.legal.length && g[q.turn].kind === 'human' ? i : at), -1),
    both = g.white.kind !== 'human' && g.black.kind !== 'human';
  useEffect(() => {
    if (live && !s.locked && !s.paused && (heat || prefs.suggestion)) void table.lens(heat);
  }, [p.position, table, live, heat, prefs.suggestion, s.locked, s.paused, g.white.kind, g.black.kind]);
  const jump = (i: number) => {
    if (live) table.pause();
    setPreview(i);
  };
  const goLive = () => {
    setPreview(null);
    setHover(null);
    table.resume();
  };
  const value = lens?.reply.value ?? analysis?.best_value ?? ply?.value ?? null;
  const black =
      p.terminal && r?.black_discs != null ? r.black_discs * 100 : value != null ? pov(p, value) : null,
    exact = p.terminal || !!(lens?.reply.exact ?? analysis?.exact ?? ply?.exact);
  const best = lens?.reply.best ?? analysis?.best ?? ply?.best,
    human = live && !s.paused && !s.locked && g[p.turn].kind === 'human' && !r;
  const seat = (side: Side) => (
    <div className={'seat ' + side[0] + ' ' + (p.turn === side && !p.terminal ? 'is-turn' : '')}>
      <span className={'seat-disc ' + side[0]} />
      <div className="seat-id">
        <button className="occupant" data-seat={side} onClick={() => choose(side)}>
          {name(g[side], side)} <span>⌄</span>
        </button>
        <span className="seat-state">
          {live && p.turn === side && !r
            ? s.error
              ? t(s.error)
              : s.paused
                ? t('action.pause')
                : g[side].kind === 'human'
                  ? t(side === 'black' ? 'play.turn.yours' : 'play.turn.side', {
                      side: name(g[side], side),
                    })
                  : t('play.thinking', { name: name(g[side], side) })
            : t('seat.plays_' + side)}
        </span>
      </div>
      <b className="seat-count">{side === 'black' ? p.black_count : p.white_count}</b>
    </div>
  );
  return (
    <main className="play">
      <section className="stage">
        <div className="seats">
          {seat('black')}
          <div className="seat-mid">
            <b>{t('play.move_number', { n: at + (p.terminal ? 0 : 1) })}</b>
          </div>
          {seat('white')}
        </div>
        <Board
          pos={p}
          prefs={prefs}
          onMove={human ? (i) => void table.human(i) : undefined}
          best={prefs.suggestion || heat ? best : undefined}
          heat={heat ? lens?.move_evals : undefined}
          animate={live}
        >
          {live && s.pass && !r && (
            <div className="toast glass" role="status">
              {t('play.pass', {
                side: t('side.' + s.pass),
                other: t('side.' + (s.pass === 'black' ? 'white' : 'black')),
              })}
            </div>
          )}
          {live && r && (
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
                <button className="btn" onClick={review}>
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
          <div className="vbar" aria-label={t('play.chart')}>
            <i style={{ width: 50 + 50 * Math.tanh((black ?? 0) / 2000) + '%' }} />
          </div>
          <div className="readout">
            <b>{lead(black, exact)}</b>
            <span>{at ? sq(g.plies[at - 1].mv) : t('review.start')}</span>
          </div>
          <div className="toolbar">
            <button
              className="btn plain"
              disabled={from < 0}
              onClick={() => {
                setPreview(null);
                void table.branch(from);
              }}
            >
              <Icon n="undo" />
              {t('action.undo')}
            </button>
            <button
              className="btn plain"
              disabled={live}
              onClick={() => {
                setPreview(null);
                void table.branch(at);
              }}
            >
              <Icon n="branch" />
              {t('action.redo_here')}
            </button>
            <button
              className="btn plain"
              disabled={!live || !!r}
              aria-pressed={heat}
              onClick={() => setHeat(!heat)}
            >
              <Icon n="hint" />
              {t('action.hint')}
            </button>
            <button
              className="btn primary"
              onClick={() => {
                setPreview(null);
                setHover(null);
                void table.newGame();
              }}
            >
              <Icon n="new" />
              {t('action.new')}
            </button>
          </div>
          {!live ? (
            <button className="btn" onClick={goLive}>
              {t('action.back_to_game')}
            </button>
          ) : (
            both &&
            !r && (
              <button className="btn" onClick={() => (s.paused ? table.resume() : table.pause())}>
                {t(s.paused ? 'action.resume' : 'action.pause')}
              </button>
            )
          )}
        </div>
      </section>
      <aside className="insp">
        <section>
          <h2>{t(r && live ? 'series.current' : 'play.suggestion')}</h2>
          <div className="rec">
            <span className={'seat-disc ' + p.turn[0]} />
            <div className="rec-move">{r && live ? resultText(g) : best != null ? sq(best) : '—'}</div>
            <div className="rec-meta">{lead(black, exact)}</div>
          </div>
          {prefs.details && lens && (
            <p className="cap">{t('play.details', { seconds: (lens.elapsed_ms / 1000).toFixed(2) })}</p>
          )}
        </section>
        <section>
          <h2>{t('play.chart')}</h2>
          <ScoreGraph view={v} at={at} hover={hover} onHover={setHover} jump={jump} />
        </section>
        <section>
          <h2>
            {t('play.moves')}
            <small>{n}</small>
          </h2>
          <Moves view={v} at={at} hover={hover} onHover={setHover} jump={jump} />
        </section>
      </aside>
    </main>
  );
}
