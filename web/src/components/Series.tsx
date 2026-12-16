import './Series.css';
import { Button, Field, Heading, Row, SelectField, StatusView } from '@hicancan/linen-ui';
import { useState, useEffect } from 'react';
import { download } from '../library';
import { GameIndex } from './GameIndex';
import { Board } from './Board';
import { name, t, Icon, type Prefs } from '../ui';
import type { Seat, Side, SeriesView } from '../types';
import { maxSeed, validSeed, type State, type Table } from '../table';
function Clock({ deadline, side }: { deadline: number; side: Side }) {
  const [time, setTime] = useState(() => performance.now());
  useEffect(() => {
    const timer = setInterval(() => setTime(performance.now()), 100);
    return () => clearInterval(timer);
  }, []);
  return (
    <span className="clock">
      {t('play.over.clock', {
        side: t('side.' + side),
        seconds: Math.max(0, (deadline - time) / 1000).toFixed(1),
      })}
    </span>
  );
}
export function SeriesPage({
  table,
  s,
  prefs,
  choose,
  review,
}: {
  table: Table;
  s: State;
  prefs: Prefs;
  choose: (player: 0 | 1) => void;
  review: (i: number) => void;
}) {
  if (!s.setup || !s.view)
    return (
      <main className="page">{!s.error && <StatusView state="loading" title={t('play.loading')} />}</main>
    );
  const { plan, openings, max_seconds, preview } = s.setup;
  const { pairs, seconds } = plan;
  const series = s.series,
    paired = series?.paired,
    g = s.view,
    p = g.positions.at(-1)!,
    { a, b } = series ?? plan;
  const playerName = (first: boolean) => (first ? name(a) : name(b, a.kind === 'human'));
  const contender = (seat: Seat, i: 0 | 1) => {
    const role = t(i ? 'series.second' : 'series.first');
    const firstColor = t('series.firstColor', { side: t(i ? 'seat.plays_white' : 'seat.plays_black') });
    return (
      <Row
        title={playerName(i === 0)}
        detail={[role, firstColor, seat.kind === 'remote' && seat.url].filter(Boolean).join(' · ')}
        leading={<span className={'seat-disc ' + (i ? 'w' : 'b')} />}
        disabled={s.locked}
        onClick={() => choose(i)}
      />
    );
  };

  if (!series) {
    const valid = Number.isInteger(pairs) && pairs > 0 && pairs <= openings && s.seedDraft == null;
    const invalid = s.seedDraft != null && !validSeed(s.seedDraft);
    return (
      <main className="page series setup">
        <form
          onSubmit={(e) => {
            e.preventDefault();
            window.scrollTo(0, 0);
            void table.series();
          }}
        >
          <Heading title={t('series.title')} detail={t('series.setup')} />
          <div className="contenders">
            {contender(a, 0)}
            {contender(b, 1)}
          </div>
          <div className="series-controls">
            <Field
              label={t('series.pairs')}
              required
              min="1"
              max={openings}
              type="number"
              value={pairs || ''}
              disabled={s.locked}
              onChange={(e) => table.configure({ pairs: +e.target.value })}
            />
            <SelectField
              label={t('series.per_move')}
              value={seconds}
              disabled={s.locked}
              onChange={(e) => table.configure({ seconds: +e.target.value })}
            >
              {Array.from({ length: max_seconds }, (_, i) => i + 1).map((n) => (
                <option key={n} value={n}>
                  {t('unit.seconds', { n })}
                </option>
              ))}
            </SelectField>
          </div>
          <div className="series-seed">
            <Field
              label={t('series.seed')}
              hint={invalid ? undefined : t('series.seedHint')}
              error={invalid ? '0 – ' + maxSeed : undefined}
              required
              inputMode="numeric"
              autoComplete="off"
              value={s.seedDraft ?? String(plan.seed)}
              disabled={s.locked}
              onChange={(e) => void table.setSeed(e.currentTarget.value)}
            />
            <Button type="button" disabled={s.locked} onClick={() => void table.setSeed()}>
              {t('series.shuffle')}
            </Button>
          </div>
          <div className="start-series">
            <span role="status">
              {s.engine === 'loading' ? t('engine.loading') : valid && t('series.games', { n: pairs * 2 })}
            </span>
            <Button type="submit" variant="primary" busy={s.locked} disabled={!valid}>
              {t('series.start')}
            </Button>
          </div>
        </form>
        <figure className="preview" aria-hidden={s.seedDraft != null}>
          <Board pos={preview} prefs={{ ...prefs, legal: false }} animate={false} />
          <figcaption>
            <b>{t('series.preview')}</b>
            <span>
              <i className="mini-disc b" role="img" aria-label={t('side.black')} />
              {preview.black_count}
            </span>
            <span>
              <i className="mini-disc w" role="img" aria-label={t('side.white')} />
              {preview.white_count}
            </span>
          </figcaption>
        </figure>
      </main>
    );
  }
  const live = series.current != null;
  const index = series.current ?? series.games.length - 1;
  const firstBlack = series.games[index].a_black;
  return (
    <main className="page series series-body" aria-label={t('series.title')}>
      <section className="live">
        <div className="live-head">
          <b>{t('series.progress', { n: index + 1, total: series.total })}</b>
          {live && s.deadline != null && <Clock key={s.deadline} deadline={s.deadline} side={p.turn} />}
        </div>
        <div className="live-seats">
          {(['black', 'white'] as Side[]).map((k) => (
            <span key={k}>
              <i className={'mini-disc ' + k[0]} />
              {playerName((k === 'black') === firstBlack)}
              <b>{p[k === 'black' ? 'black_count' : 'white_count']}</b>
            </span>
          ))}
        </div>
        <Board pos={p} prefs={prefs} onMove={s.canPlay && live ? (i) => void table.human(i) : undefined} />
      </section>
      <section className="ledger">
        <h1>{t('seat.versus', { first: playerName(true), second: playerName(false) })}</h1>
        <div className="series-spec">
          {t('series.seed')} <b>{series.seed}</b> · {t('series.per_move')} {t('unit.seconds', { n: seconds })}
        </div>
        <div className="tally">
          <div className="nums">
            {(['win', 'draw', 'loss'] as const).map((k, i) => (
              <div key={k}>
                {[series.wins, series.draws, series.losses][i]}
                <small>{t('series.' + k)}</small>
              </div>
            ))}
          </div>
          <small>{t('series.perspective')}</small>
          {paired && (
            <>
              <p>
                {t('series.margin_per_game', { discs: Number(paired.margin.toFixed(2)) })}
                {' · '}
                {t('series.counted', { n: paired.count })}
              </p>
              {[paired.a_min, paired.b_min].map(
                (n, i) =>
                  n > 0 && (
                    <p className="muted" key={i}>
                      {t('series.lower', { seat: t(i ? 'series.second' : 'series.first'), n })}
                    </p>
                  ),
              )}
            </>
          )}
        </div>
        <div className="series-actions">
          {!live && (
            <Button
              variant="primary"
              onClick={() => {
                window.scrollTo(0, 0);
                void table.newGame();
              }}
            >
              {t('series.new')}
            </Button>
          )}
          {series.games.length < series.total && (
            <Button onClick={() => void table.finishPair()}>{t('series.finish')}</Button>
          )}
          {series.games[0].score && (
            <Button onClick={async () => download(await table.game.call('export_series'))}>
              <Icon n="export" />
              {t('action.export')}
            </Button>
          )}
        </div>
        <Standings series={series} review={review} />
      </section>
    </main>
  );
}

function Standings({ series, review }: { series: SeriesView; review: (index: number) => void }) {
  // Never split a pair between pages. The latest game follows play until the reader selects an earlier one.
  const pageSize = 8;
  const [selected, select] = useState<number | null>(null);
  const count = series.games.length;
  const current = series.current ?? count - 1;
  const focus = selected ?? current;
  const start = Math.floor(focus / pageSize) * pageSize;
  return (
    <>
      <div className="results-header">
        <h2>{t('series.results')}</h2>
        {count > pageSize && (
          <GameIndex count={count} index={focus} choose={(i) => select(i === current ? null : i)} />
        )}
      </div>
      {series.current != null && selected != null && (
        <Button variant="text" onClick={() => select(null)}>
          {t('series.current')}
        </Button>
      )}
      <ol className="pairs" start={start + 1}>
        {series.games.slice(start, start + pageSize).map((x, offset) => {
          const i = start + offset;
          return (
            <li
              className="pair"
              aria-current={series.current === i}
              data-selected={selected === i || undefined}
              key={i}
            >
              <b>{i + 1}</b>
              <span className="open">{x.opening.toUpperCase()}</span>
              <span>{t('seat.plays_' + (x.a_black ? 'black' : 'white'))}</span>
              {x.score ? (
                <button
                  className="score-link"
                  onClick={() => review(i)}
                  aria-label={t('review.game', { n: i + 1 }) + ' · ' + t('nav.review')}
                >
                  {t('series.' + (x.score.points === 1 ? 'win' : x.score.points === 0 ? 'loss' : 'draw'))}
                  {x.score.discs == null
                    ? ' · ' + t('series.forfeit')
                    : ' ' + (x.score.discs > 0 ? '+' : '') + x.score.discs}{' '}
                  ›
                </button>
              ) : (
                <span>{series.current === i ? t('series.current') : '—'}</span>
              )}
            </li>
          );
        })}
      </ol>
    </>
  );
}
