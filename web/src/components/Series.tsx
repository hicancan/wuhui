import { useState } from 'react';
import { discText } from '../display';
import { Board } from './Board';
import { name, t, Icon, type Prefs } from '../ui';
import type { Seat, Side } from '../types';
import type { State, Table } from '../table';
export function SeriesPage({
  table,
  s,
  prefs,
  players,
  choose,
}: {
  table: Table;
  s: State;
  prefs: Prefs;
  players: [Seat, Seat];
  choose: (i: number) => void;
}) {
  const [pairs, setPairs] = useState(1),
    [seconds, setSeconds] = useState(2),
    series = s.series,
    v = s.view,
    g = v?.game,
    p = g?.positions.at(-1),
    [a, b] = series ? [series.a, series.b] : players;
  const contender = (seat: Seat, i: number) => (
    <div className={'contender ' + (i ? 'r' : '')}>
      <button
        className="badge"
        disabled={!!series}
        onClick={() => choose(i)}
        aria-label={t('seat.plays_' + (i ? 'white' : 'black'))}
      >
        <Icon n={seat.kind === 'verum' ? 'engine' : seat.kind} />
      </button>
      <div>
        <b>{name(seat, i ? 'white' : 'black')}</b>
        <span>{seat.kind === 'remote' ? seat.url : t('seat.plays_' + (i ? 'white' : 'black'))}</span>
      </div>
    </div>
  );
  return (
    <main className="page series">
      <div className="page-head">
        <div>
          <h1>{t('series.title')}</h1>
          <p>{t('series.setup')}</p>
        </div>
      </div>
      <div className="versus">
        {contender(a, 0)}
        <div className="tally">
          <div className="nums">
            {(['win', 'draw', 'loss'] as const).map((k, i) => (
              <div key={k}>
                {series ? [series.wins, series.draws, series.losses][i] : 0}
                <small>{t('series.' + k)}</small>
              </div>
            ))}
          </div>
          {series?.disc_margin != null && (
            <p>
              {t('series.margin_per_game', {
                discs: discText(series.disc_margin),
              })}
            </p>
          )}
        </div>
        {contender(b, 1)}
      </div>
      {series && series.current == null && (
        <button className="btn" onClick={() => table.newGame()}>
          {t('play.over.again')}
        </button>
      )}
      {!series && (
        <form
          className="series-controls"
          onSubmit={(e) => {
            e.preventDefault();
            void table.series(...players, pairs, seconds * 1000);
          }}
        >
          <label>
            {t('series.pairs')}{' '}
            <input
              aria-label={t('series.pairs')}
              required
              min="1"
              max="50"
              type="number"
              value={pairs}
              onChange={(e) => setPairs(+e.target.value)}
            />
          </label>
          <span>{t('series.games', { n: pairs * 2 })}</span>
          <label>
            {t('series.per_move')}{' '}
            <select value={seconds} onChange={(e) => setSeconds(+e.target.value)}>
              {[1, 2, 5, 15, 30].map((n) => (
                <option key={n} value={n}>
                  {t('unit.seconds', { n })}
                </option>
              ))}
            </select>
          </label>
          <button className="btn primary">{t('action.start')}</button>
        </form>
      )}
      {series && p && g && (
        <div className="series-body">
          <section className="live">
            <div className="live-head">
              <b>{t('series.current')}</b>
              <span>
                {t('series.progress', {
                  n: (series.current ?? series.games.length - 1) + 1,
                  total: series.games.length,
                })}
              </span>
            </div>
            <Board
              pos={p}
              prefs={prefs}
              onMove={
                g[p.turn].kind === 'human' && series.current != null
                  ? (i) => void table.human(i)
                  : undefined
              }
            />
            <div className="live-seats">
              {(['black', 'white'] as Side[]).map((k) => (
                <span key={k}>
                  <i className={'mini-disc ' + k[0]} />
                  {name(g[k], k)} <b>{p[k === 'black' ? 'black_count' : 'white_count']}</b>
                </span>
              ))}
            </div>
          </section>
          <section>
            <h2>{t('series.results')}</h2>
            <ol className="pairs">
              {series.games.map((x, i) => (
                <li className={'pair ' + (series.current === i ? 'is-live' : '')} key={i}>
                  <b>{i + 1}</b>
                  <span className="open">{x.opening.toUpperCase()}</span>
                  <span>{t('seat.plays_' + (x.a_black ? 'black' : 'white'))}</span>
                  <span>
                    {x.score
                      ? t(
                          'series.' +
                            (x.score.points === 1 ? 'win' : x.score.points === 0 ? 'loss' : 'draw'),
                        )
                      : series.current === i
                        ? t('series.current')
                        : '—'}
                  </span>
                </li>
              ))}
            </ol>
          </section>
        </div>
      )}
    </main>
  );
}
