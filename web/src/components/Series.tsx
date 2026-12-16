import './Series.css';
import { Button, Choice, Field, Heading, Row, SelectField, StatusView } from '@hicancan/linen-ui';
import { useState, useEffect } from 'react';
import { download } from '../library';
import { margin, percent } from '../display';
import { GameIndex } from './GameIndex';
import { Board } from './Board';
import { name, t, Icon, type Prefs } from '../ui';
import type { Seat, Side, SeriesView } from '../types';
import { maxSeed, validSeed, seriesPlan, type State, type Table } from '../table';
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
  const { mode, xot, standard, openings, max_seconds, pairs, seconds } = s.setup;
  const random = mode === 'xot';
  const preview = random ? xot.preview : standard;
  const series = s.series,
    g = s.view,
    p = g.positions.at(-1)!,
    { a, b } = series ?? s.setup;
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
    const valid = seriesPlan(s) != null;
    return (
      <main className="page series setup">
        <form
          onSubmit={(e) => {
            e.preventDefault();
            window.scrollTo(0, 0);
            void table.series();
          }}
        >
          <Heading title={t('series.title')} detail={t(random ? 'series.setup' : 'series.standardHint')} />
          <Choice
            className="opening-choice"
            label={t('series.opening')}
            selected={mode}
            items={[
              { key: 'standard', label: t('series.standard'), disabled: s.locked },
              { key: 'xot', label: t('series.xot'), disabled: s.locked },
            ]}
            onSelect={(mode) => table.configure({ mode })}
          />
          <div className="contenders">
            {contender(a, 0)}
            {contender(b, 1)}
          </div>
          <div className="series-controls">
            {random && (
              <Field
                label={t('series.pairs')}
                required
                min="1"
                max={openings}
                type="number"
                inputMode="numeric"
                value={pairs || ''}
                disabled={s.locked}
                onChange={(e) => table.configure({ pairs: +e.target.value })}
              />
            )}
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
          {random && <Draw table={table} seed={xot.seed} draft={s.seedDraft} locked={s.locked} />}
          <div className="start-series">
            <span role="status">
              {s.engine === 'loading'
                ? t('engine.loading')
                : valid && t('series.games', { n: random ? pairs * 2 : 2 })}
            </span>
            <Button type="submit" variant="primary" busy={s.locked} disabled={!valid}>
              {t('series.start')}
            </Button>
          </div>
        </form>
        <figure className="preview" aria-hidden={random && s.seedDraft != null}>
          <Board pos={preview} prefs={{ ...prefs, legal: false }} animate={false} />
          <figcaption>
            <b>{t(random ? 'series.preview' : 'series.standard')}</b>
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
  const seatName = (first: boolean) =>
    playerName(true) === playerName(false) ? t(first ? 'series.first' : 'series.second') : playerName(first);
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
              {seatName((k === 'black') === firstBlack)}
              <b>{p[k === 'black' ? 'black_count' : 'white_count']}</b>
            </span>
          ))}
        </div>
        <Board pos={p} prefs={prefs} onMove={s.canPlay && live ? (i) => void table.human(i) : undefined} />
      </section>
      <section className="ledger">
        <Score series={series} first={playerName(true)} second={playerName(false)} seconds={seconds} />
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

function Draw({
  table,
  seed,
  draft,
  locked,
}: {
  table: Table;
  seed: number;
  draft?: string;
  locked: boolean;
}) {
  const [editing, setEditing] = useState(draft != null);
  const invalid = draft != null && !validSeed(draft);
  return (
    <div className="draw">
      <div className="draw-actions">
        <Button disabled={locked} onClick={() => void table.setSeed()}>
          {t('series.shuffle')}
        </Button>
        <Button
          variant="text"
          aria-expanded={editing}
          disabled={locked || invalid}
          onClick={() => setEditing(!editing)}
        >
          {t(editing ? 'action.done' : 'series.editSeed')}
        </Button>
      </div>
      {editing ? (
        <Field
          className="series-seed"
          label={t('series.seed')}
          hint={invalid ? undefined : t('series.seedHint')}
          error={invalid ? '0 – ' + maxSeed : undefined}
          required
          inputMode="numeric"
          autoComplete="off"
          autoFocus
          onFocus={(e) => e.currentTarget.select()}
          value={draft ?? String(seed)}
          disabled={locked}
          onChange={(e) => void table.setSeed(e.currentTarget.value)}
        />
      ) : (
        <div className="cap">{t('series.xotHint')}</div>
      )}
    </div>
  );
}

function Score({
  series,
  first,
  second,
  seconds,
}: {
  series: SeriesView;
  first: string;
  second: string;
  seconds: number;
}) {
  const { seed, wins, draws, losses, paired, rate, score95, forfeits, assessment } = series;
  const conclusion =
    assessment === 'first' || assessment === 'second'
      ? t('series.advantage', { seat: t('series.' + assessment) })
      : assessment === 'playing' || assessment === 'forfeits'
        ? ''
        : t('series.' + assessment);
  return (
    <>
      <div className="series-spec">
        {seed == null ? (
          t('series.standard')
        ) : (
          <>
            {t('series.xot')} · {t('series.seed')} <b>{seed}</b>
          </>
        )}
        {' · '}
        {t('series.per_move')} {t('unit.seconds', { n: seconds })}
      </div>
      <h1 className="scoreboard">
        <span>
          <small>{t('series.first')}</small>
          {first}
        </span>
        <strong className="points" title={t('series.points')}>
          {wins + draws / 2} <span>:</span> {losses + draws / 2}
        </strong>
        <span>
          <small>{t('series.second')}</small>
          {second}
        </span>
      </h1>
      <div className="tally">
        <div className="stats">
          <span>
            {t('series.first')} · {wins} {t('series.win')} {draws} {t('series.draw')} {losses}{' '}
            {t('series.loss')}
          </span>
          <span>
            {t('series.rate')} <b>{rate == null ? '—' : percent(rate)}</b>
          </span>
        </div>
        {(paired || forfeits > 0) && (
          <div className="stats">
            {paired && <span>{t('series.margin_per_game', { discs: margin(paired.margin) })}</span>}
            <span>{t('series.counted', { n: paired?.count ?? 0 })}</span>
          </div>
        )}
        {score95 && (
          <>
            <div className="stats">
              <span>{t('series.score95')}</span>
              <span>
                {percent(score95.low)} – {percent(score95.high)}
              </span>
            </div>
            <p className="cap">{t('series.intervalHint')}</p>
          </>
        )}
        {forfeits > 0 && <p>{t('series.forfeits', { n: forfeits })}</p>}
        {conclusion && <p>{conclusion}</p>}
        {series.current == null && paired && (paired.a_min > 0 || paired.b_min > 0) && (
          <small className="cap">{t('series.lower', { a: paired.a_min, b: paired.b_min })}</small>
        )}
      </div>
    </>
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
              <span className="open">{x.opening.toUpperCase() || t('series.standard')}</span>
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
