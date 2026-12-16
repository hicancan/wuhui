import { useState } from 'react';
import { Button } from '@hicancan/linen-ui';
import { t, sq, Icon, resultText, type Prefs } from '../ui';
import type { StudyView, StudyAction, Side, LineView, AuditView } from '../types';
import { discText, measured, point } from '../display';
import { Board } from './Board';

const color = (side: Side) => t('side.' + side);
function outcome(line: LineView, side: Side = 'black') {
  const discs = line.result?.black_discs;
  return discs == null
    ? resultText(line)
    : discs === 0
      ? t('review.draw')
      : t(
          side === 'black'
            ? discs > 0
              ? 'review.black_win'
              : 'review.black_loss'
            : discs > 0
              ? 'review.white_loss'
              : 'review.white_win',
          { n: Math.abs(discs) },
        );
}

export function moment(v: StudyView, a: AuditView) {
  if (v.last_chance === a.ply) return t('review.last_win');
  if (v.largest === a.ply) return t('review.largest');
  if (a.lost_lead) return t('review.lead_lost', { side: color(a.side) });
  if (v.largest_known === a.ply) return t('review.largest_known');
  if (a.loss.upper === 0) return t('review.good');
  return a.regret > 0
    ? t('review.mistake', { discs: discText(a.regret / 100, !point(a.loss)) })
    : t('review.position', { n: a.ply + 1, move: sq(a.played) });
}

type Props = {
  view: StudyView;
  auditing: boolean;
  prefs: Prefs;
  act: (a: StudyAction) => void;
  practice: () => void;
  back?: () => void;
  concealed: boolean;
  conceal: (v: boolean) => void;
};
export function StudyBoard({ view: v, auditing, prefs, act, practice, back, concealed, conceal }: Props) {
  const { original: g, at, draft: d, comparison: c } = v;
  const n = g.plies.length;
  const p = d ? d.positions.at(-1)! : g.positions[at];
  const row = v.rows.find((a) => a.ply === at);
  const played = g.plies[at]?.mv;
  const other = row && row.played !== row.best ? row.best : null;
  const [answer, setAnswer] = useState<number | null>(null);
  const [compared, compare] = useState(false);
  const placement = d ? d.plies.length - (d.plies.at(-1)?.mv === 64 ? 2 : 1) : -1;
  const passed = d?.plies.at(-1)?.mv === 64;
  const turn = color(p.turn);
  const passSide = color(p.turn === 'black' ? 'white' : 'black');
  const title =
    d && placement >= 0
      ? t('review.trying', { side: color(d.positions[placement].turn), move: sq(d.plies[placement].mv) })
      : d
        ? t('review.try')
        : at < n
          ? t('review.before', { n: at + 1 })
          : g.result
            ? t('review.end')
            : n
              ? t('review.latest')
              : t('review.start');
  const seek = (i: number) => {
    if (i < 0 || i > n) return;
    setAnswer(null);
    conceal(false);
    compare(false);
    act({ kind: 'seek', at: i });
  };
  const place = (mv: number) => {
    if (concealed) {
      setAnswer(mv);
      conceal(false);
    }
    act({ kind: 'place', mv });
  };
  const move = (mv: number, tryIt = false) => (
    <Button variant="primary" onClick={() => place(mv)}>
      {t(tryIt ? 'review.try_move' : 'review.play_move', { move: sq(mv) })}
    </Button>
  );
  const next = d?.plies.length && p.legal.length === 1 ? p.legal[0].mv : null;
  const original = g.result ? t('review.original', { result: outcome(g, g.positions[at].turn) }) : '';
  const canPlace = !!p.legal.length && !p.terminal;
  const lost = !!row && row.loss.lower > 0;
  const compareTitle =
    other != null && row?.best_proved && lost
      ? t('review.better', { move: sq(other) })
      : other != null
        ? t('play.suggest', { move: sq(other) })
        : row && row.best == null
          ? t('review.unknown')
          : '';
  return (
    <section className="review-board">
      <div className="position-header">
        {back && !d && !concealed && (
          <Button variant="text" className="back-to-list" onClick={back}>
            <Icon n="prev" />
            {t('play.moves')}
          </Button>
        )}
        <strong>{title}</strong>
        <span>
          <i className="mini-disc b" aria-label={color('black')} />
          {p.black_count}
        </span>
        <span>
          <i className="mini-disc w" aria-label={color('white')} />
          {p.white_count}
        </span>
      </div>
      <Board
        pos={p}
        prefs={prefs}
        onMove={canPlace ? place : undefined}
        ghost={!d && !concealed && other != null ? played : undefined}
        best={!d && !concealed ? row?.best : undefined}
        animate={!!d}
      />
      <section className="story" aria-live="polite">
        {d ? (
          <>
            <h2>
              {d.result
                ? outcome(d, d.positions[0].turn)
                : passed
                  ? t('review.stopped', { side: passSide })
                  : t('review.turn', { side: turn })}
            </h2>
            {answer != null && row?.best != null && (
              <p>
                {answer === row.best
                  ? t('review.correct')
                  : t('review.answer', { move: sq(answer), best: sq(row.best) })}
              </p>
            )}
            {passed && (
              <p>
                {t('review.passed', { side: passSide, other: turn })}
                {next != null && t('review.only', { move: sq(next) })}
              </p>
            )}

            {original && <p>{original}</p>}
            <div className="actions">
              <Button
                variant="text"
                onClick={() => {
                  setAnswer(null);
                  act({ kind: 'return' });
                }}
              >
                {t(at < n ? 'review.back' : 'review.return', { n: at + 1 })}
              </Button>
              {d.plies.length > 0 && (
                <Button
                  onClick={() => {
                    setAnswer(null);
                    act({ kind: 'undo' });
                  }}
                >
                  {t('review.undo')}
                </Button>
              )}
              {next != null && move(next)}
            </div>
            {!!d.plies.length && (
              <div className="actions">
                <Button
                  variant={next == null ? 'primary' : 'plain'}
                  onClick={() => {
                    setAnswer(null);
                    act({ kind: 'keep' });
                  }}
                >
                  {t('review.keep')}
                </Button>
                {!d.result && (
                  <Button variant="text" onClick={practice}>
                    {t('review.practice')}
                  </Button>
                )}
              </div>
            )}
          </>
        ) : concealed ? (
          <>
            <h2>{t('review.guess')}</h2>
            <div className="actions">
              <span>{t('review.turn', { side: turn })}</span>
              <Button onClick={() => conceal(false)}>{t('review.show')}</Button>
            </div>
          </>
        ) : (
          <>
            <h2>
              {row
                ? moment(v, row)
                : at === n && g.result
                  ? outcome(g, g.result.black_points === 0 ? 'white' : 'black')
                  : !p.legal.length && !p.terminal
                    ? t('review.stopped', { side: turn })
                    : p.legal.length === 1
                      ? t('review.forced', { move: sq(p.legal[0].mv) })
                      : t('review.turn', { side: turn })}
            </h2>
            {row ? (
              <>
                <p>
                  {original && at === v.last_chance
                    ? t('review.played_outcome', { move: sq(row.played), result: outcome(g, row.side) })
                    : t('review.played_line', { played: sq(row.played) })}
                  {other != null && c && c.best_flips === c.played_flips
                    ? t('review.same_flips', { best: sq(other), n: c.best_flips })
                    : compareTitle}
                </p>
                {other != null && (
                  <>
                    <div className="actions">
                      <Button
                        variant="text"
                        className="linen-disclosure"
                        aria-expanded={compared}
                        onClick={() => compare(!compared)}
                      >
                        {t('review.compare')}
                      </Button>
                      {move(other, true)}
                    </div>
                    {compared && (
                      <div className="comparison">
                        <p>{t('review.value', { side: turn })}</p>
                        <div>
                          <span>
                            {t('review.played')} {sq(row.played)}
                          </span>
                          <b>{measured(row.played_value, row.after)}</b>
                        </div>
                        <div>
                          <span>{compareTitle}</span>
                          <b>
                            {measured(
                              row.best_value,
                              row.best_proved ? row.before : { lower: -6400, upper: 6400 },
                            )}
                          </b>
                        </div>
                        {c?.forces_pass && (
                          <p>
                            {t('review.next', { move: sq(other), side: passSide })}
                            {c.next_only != null && t('review.only', { move: sq(c.next_only) })}
                          </p>
                        )}
                      </div>
                    )}
                  </>
                )}
                {other == null && canPlace && (
                  <Button onClick={() => act({ kind: 'begin' })}>{t('review.try')}</Button>
                )}
              </>
            ) : (
              <>
                {at < n && (
                  <p>
                    {t(at < v.opening_len ? 'review.prescribed' : 'review.played_line', {
                      played: sq(played),
                    })}{' '}
                    {auditing && at >= v.opening_len && p.legal.length > 1 ? t('review.pending') : ''}
                  </p>
                )}
                {canPlace && <Button onClick={() => act({ kind: 'begin' })}>{t('review.try')}</Button>}
              </>
            )}
          </>
        )}
      </section>
      {!d && !concealed && (
        <>
          {n > 0 && (
            <div className="stepper">
              {(['first', 'prev'] as const).map((v, i) => (
                <Button
                  className="icon-btn"
                  key={v}
                  disabled={at === 0}
                  aria-label={t('action.' + v)}
                  onClick={() => seek(i ? at - 1 : 0)}
                >
                  <Icon n={v} />
                </Button>
              ))}
              <input
                aria-label={t('play.moves')}
                type="range"
                min="0"
                max={n}
                value={at}
                onChange={(e) => seek(+e.target.value)}
              />
              {(['next', 'last'] as const).map((v, i) => (
                <Button
                  className="icon-btn"
                  key={v}
                  disabled={at === n}
                  aria-label={t('action.' + v)}
                  onClick={() => seek(i ? n : at + 1)}
                >
                  <Icon n={v} />
                </Button>
              ))}
            </div>
          )}
          {canPlace && (
            <div className="actions more">
              {row?.best != null && (
                <Button variant="text" onClick={() => conceal(true)}>
                  {t('review.quiz')}
                </Button>
              )}
              <Button variant="text" onClick={practice}>
                {t('review.practice')}
              </Button>
            </div>
          )}
        </>
      )}
    </section>
  );
}
