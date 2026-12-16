import './Review.css';
import { useRef, useState, useSyncExternalStore } from 'react';
import { ScoreGraph, Moves } from './ScoreGraph';
import { StudyBoard, moment } from './StudyBoard';
import { t, credit, sq, resultText, Icon, type Prefs } from '../ui';
import { discText, point, measured } from '../display';
import { download } from '../library';
import type { Study } from '../study';
import type { StudyView, StudyAction } from '../types';

type Inspect = (action: StudyAction, from: HTMLElement | SVGSVGElement) => void;
type ReviewProps = { study: Study; prefs: Prefs; practice: () => void };
export function Review({ study, prefs, practice }: ReviewProps) {
  const { view: v, book, shelf, error, opening } = useSyncExternalStore(study.subscribe, study.read);
  const file = useRef<HTMLInputElement>(null);
  const library = useRef<HTMLDialogElement>(null);
  const board = useRef<HTMLDivElement>(null);
  const [origin, setOrigin] = useState<{ from: HTMLElement | SVGSVGElement; top: number; y: number }>();
  const [concealed, conceal] = useState(false);
  const [position, setPosition] = useState('');
  const change = () => {
    conceal(false);
    setOrigin(undefined);
    library.current?.close();
    window.scrollTo(0, 0);
  };
  const act = (a: StudyAction) => {
    void study.act(a);
  };
  const inspect: Inspect = (action, from) => {
    if (matchMedia('(max-width: 719px)').matches) {
      setOrigin({ from, top: from.getBoundingClientRect().top, y: window.scrollY });
      board.current?.focus({ preventScroll: true });
      board.current?.scrollIntoView({ block: 'start' });
    }
    act(action);
  };
  const back =
    origin &&
    (() => {
      const { from, top, y } = origin;
      if (from.getClientRects().length) {
        from.focus({ preventScroll: true });
        window.scrollBy(0, from.getBoundingClientRect().top - top);
      } else {
        window.scrollTo(0, y);
      }
    });
  return (
    <main className="page review" aria-busy={opening}>
      <div className="study-bar">
        <button
          className="book-title"
          onClick={() => library.current?.showModal()}
          aria-label={t('review.library')}
        >
          <span>{concealed ? t('review.library') : book?.title || t('review.library')}</span> ⌄
        </button>
        {v && v.count > 1 && (
          <select
            disabled={opening}
            aria-label={t('review.choose')}
            value={v.index}
            onChange={(e) => {
              change();
              act({ kind: 'select', index: +e.target.value });
            }}
          >
            {Array.from({ length: v.count }, (_, i) => (
              <option key={i} value={i}>
                {t('review.game', { n: i + 1 })}
              </option>
            ))}
          </select>
        )}
        <div className="actions">
          <input
            type="file"
            accept=".games"
            hidden
            ref={file}
            onChange={async (e) => {
              const f = e.target.files?.[0];
              e.target.value = '';
              if (f && (await study.file(f))) change();
            }}
          />
          <button className="btn" aria-label={t('action.import')} onClick={() => file.current?.click()}>
            <Icon n="import" />
            <span>{t('action.import')}</span>
          </button>
          <button
            className="btn"
            aria-label={t('action.export')}
            disabled={!v || opening}
            onClick={async () => download(await study.export())}
          >
            <Icon n="export" />
            <span>{t('action.export')}</span>
          </button>
        </div>
      </div>
      {error && (
        <p className="issue" role="alert">
          {t(error)}
        </p>
      )}
      <dialog ref={library} className="picker bookshelf">
        <div className="picker-head">
          <h2>{t('review.library')}</h2>
          <button className="btn plain" onClick={change}>
            {t('action.done')}
          </button>
        </div>
        <div className="actions">
          <button
            className="btn primary"
            onClick={() => {
              change();
              void study.current();
            }}
          >
            {t('review.current')}
          </button>
          <button
            className="btn"
            onClick={() => {
              change();
              file.current?.click();
            }}
          >
            {t('action.import')}
          </button>
        </div>
        <details>
          <summary>{t('review.diagram')}</summary>
          <form
            onSubmit={async (e) => {
              e.preventDefault();
              change();
              if (await study.diagram(position)) setPosition('');
            }}
          >
            <p>{t('review.format')}</p>
            <textarea
              required
              aria-label={t('review.paste')}
              placeholder={t('review.paste')}
              value={position}
              onChange={(e) => setPosition(e.target.value)}
            />
            <button className="btn">{t('review.open')}</button>
          </form>
        </details>
        {shelf.map((b) => (
          <div className="book" key={b.id}>
            <button
              onClick={() => {
                change();
                void study.open(b);
              }}
              aria-current={b.id === book?.id}
            >
              <b>{b.title}</b>
              <time>
                {new Date(b.updated).toLocaleString('zh-CN', { dateStyle: 'medium', timeStyle: 'short' })}
              </time>
            </button>
            {b.id !== book?.id && (
              <button
                className="btn plain"
                onClick={() => {
                  if (confirm(t('review.confirm_remove', { title: b.title }))) void study.remove(b);
                }}
              >
                {t('action.remove')}
              </button>
            )}
          </div>
        ))}
      </dialog>
      {v && (
        <div className="review-body" inert={opening} ref={board} tabIndex={-1}>
          <StudyBoard
            view={v}
            prefs={prefs}
            act={act}
            practice={practice}
            back={back}
            concealed={concealed}
            conceal={conceal}
            key={book?.id + '-' + v.index}
          />
          <section className="audit" hidden={concealed}>
            <header>
              <h1>
                {v.black || v.white
                  ? t('seat.versus', { first: credit(v.black, 'black'), second: credit(v.white, 'white') })
                  : t('review.original_moves')}
              </h1>
              <p>
                {v.original.result
                  ? resultText(v.original)
                  : v.original.plies.length
                    ? t('review.record', { n: v.original.plies.length })
                    : t('review.empty')}
              </p>
            </header>
            <div hidden={!!v.draft}>
              <Decisions key={book?.id + '-' + v.index} view={v} inspect={inspect} />
            </div>
            {v.draft && (
              <section>
                <h2>{t('review.try')}</h2>
                <p>
                  {v.draft.plies.map((p) => sq(p.mv)).join('　') ||
                    t('review.turn', { side: t('side.' + v.draft.positions[0].turn) })}
                </p>
              </section>
            )}
            {!!v.saved.length && !v.draft && (
              <section>
                <h2>{t('review.saved')}</h2>
                {v.saved.map((s, i) => (
                  <div className="book" key={i}>
                    <button onClick={(e) => inspect({ kind: 'revisit', index: i }, e.currentTarget)}>
                      <small>{t('review.before', { n: s.at + 1 })}</small>
                      <b>{s.moves.map(sq).join(' ')}</b>
                    </button>
                    <button className="btn plain" onClick={() => act({ kind: 'remove', index: i })}>
                      {t('action.remove')}
                    </button>
                  </div>
                ))}
              </section>
            )}
          </section>
        </div>
      )}
    </main>
  );
}

function Decisions({ view: v, inspect }: { view: StudyView; inspect: Inspect }) {
  const [hover, onHover] = useState<number | null>(null);
  const [all, showAll] = useState(false);
  const entries = all ? [...v.rows].sort((a, b) => a.ply - b.ply) : v.rows.filter((r) => r.regret > 0);
  const moments = new Set([v.last_chance, v.largest ?? v.largest_known, v.previous_loss]);
  const jump = (at: number, from: HTMLElement | SVGSVGElement) => inspect({ kind: 'seek', at }, from);
  const graph = { view: v.original, at: v.at, hover, onHover, jump };
  return (
    <>
      {v.opening_len > 0 && <p>{t('review.opening', { n: v.opening_len })}</p>}
      {v.decisions > 0 && (
        <section>
          <div className="progress">
            <span>{t('review.checked', { n: v.rows.length, total: v.decisions })}</span>
            <span>{t('review.proved', { n: v.rows.filter((a) => point(a.loss)).length })}</span>
          </div>
          <progress value={v.rows.length} max={v.decisions} />
          <div className="moments">
            {[...moments].map((i) => {
              const a = v.rows.find((r) => r.ply === i);
              return (
                a && (
                  <button
                    key={a.ply}
                    aria-current={a.ply === v.at}
                    onClick={(e) => jump(a.ply, e.currentTarget)}
                  >
                    <span>{t('play.move_number', { n: a.ply + 1 })}</span>
                    <b>
                      {a.ply === v.largest_known && a.ply !== v.largest && a.ply !== v.last_chance
                        ? t('review.largest_known')
                        : moment(v, a)}
                    </b>
                    <strong>
                      {measured(a.best_value, a.before)} → {measured(a.played_value, a.after)}
                    </strong>
                  </button>
                )
              );
            })}
          </div>
        </section>
      )}
      {v.original.plies.length > 0 && (
        <section>
          {v.decisions > 0 ? (
            <>
              <h2>{t('review.chart_title')}</h2>
              <ScoreGraph {...graph} rows={v.rows} />
            </>
          ) : (
            v.original.plies.length > v.opening_len && <p>{t('review.untouched')}</p>
          )}
          <details>
            <summary>{t('review.original_moves')}</summary>
            <Moves {...graph} />
          </details>
        </section>
      )}
      {v.decisions > 0 && (
        <section>
          <div className="progress">
            <h2>{t('review.decisions')}</h2>
            <button className="btn plain" aria-pressed={all} onClick={() => showAll(!all)}>
              {t(all ? 'review.key' : 'review.all')}
            </button>
          </div>
          <div className="loss-cards">
            {v.losses.map(({ side, checked, proved, mistakes, cents, lower, upper }) => (
              <div className="loss-card" key={side}>
                <b>
                  <i className={'mini-disc ' + side[0]} />
                  {t('side.' + side)}
                </b>
                <span>
                  {!checked
                    ? '—'
                    : proved === checked
                      ? t('review.total_lost', { discs: discText(cents / 100, false), count: mistakes })
                      : t('review.loss', { n: discText(cents / 100, lower !== upper) })}
                </span>
                {lower < upper && lower > 0 && <small>{t('review.minimum', { n: lower / 100 })}</small>}
              </div>
            ))}
          </div>
          {(v.rows.length < v.decisions || v.rows.some((a) => !point(a.loss))) && (
            <p>{t('review.estimates')}</p>
          )}
          {!entries.length && v.rows.length === v.decisions && <p>{t('review.none')}</p>}
          <ul className="regrets">
            {entries.map((a) => (
              <li key={a.ply}>
                <button
                  className={'rg-row ' + (a.ply === v.at ? 'on' : '')}
                  onClick={(e) => jump(a.ply, e.currentTarget)}
                >
                  <span className="k">{t('play.move_number', { n: a.ply + 1 })}</span>
                  <b className="played-move">
                    <i role="img" aria-label={t('side.' + a.side)} className={'mini-disc ' + a.side[0]} />
                    {sq(a.played)}
                  </b>
                  <span className="alt">
                    {a.best == null || a.played === a.best
                      ? ''
                      : t(a.best_proved && a.loss.lower > 0 ? 'review.better' : 'play.suggest', {
                          move: sq(a.best),
                        })}
                  </span>
                  <span className="loss">
                    {a.loss.upper === 0
                      ? t('review.zero')
                      : t('review.loss', { n: discText(a.regret / 100, !point(a.loss)) })}
                  </span>
                </button>
              </li>
            ))}
          </ul>
        </section>
      )}
    </>
  );
}
