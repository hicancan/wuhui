import './Review.css';
import {
  Button,
  Heading,
  Notice,
  Progress,
  Input,
  Sheet,
  TextareaField,
  requestConfirmation,
} from '@hicancan/linen-ui';
import { useRef, useState, useSyncExternalStore } from 'react';
import { GameIndex } from './GameIndex';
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
  const { view: v, book, shelf, error, opening, audit } = useSyncExternalStore(study.subscribe, study.read);
  const file = useRef<HTMLInputElement>(null);
  const [library, showLibrary] = useState(false);
  const [filter, setFilter] = useState('');
  const books = filter.trim()
    ? shelf.filter((b) => b.title.toLocaleLowerCase().includes(filter.trim().toLocaleLowerCase()))
    : shelf;
  const board = useRef<HTMLDivElement>(null);
  const [origin, setOrigin] = useState<{ from: HTMLElement | SVGSVGElement; top: number; y: number }>();
  const [concealed, conceal] = useState(false);
  const [position, setPosition] = useState('');
  const change = () => {
    conceal(false);
    setOrigin(undefined);
    showLibrary(false);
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
  const importFile = (
    <Button
      variant={v ? 'plain' : 'primary'}
      aria-label={t('action.import')}
      onClick={() => file.current?.click()}
    >
      <Icon n="import" />
      <span>{t('action.import')}</span>
    </Button>
  );
  const diagram = (
    <details>
      <summary>{t('review.diagram')}</summary>
      <form
        onSubmit={async (e) => {
          e.preventDefault();
          if (await study.diagram(position)) {
            setPosition('');
            change();
          }
        }}
      >
        <TextareaField
          required
          label={t('review.paste')}
          hint={t('review.format')}
          value={position}
          onChange={(e) => setPosition(e.target.value)}
        />
        <Button type="submit" variant="primary" busy={opening} disabled={!position.trim()}>
          {t('review.open')}
        </Button>
      </form>
    </details>
  );
  const current = study.hasGame && (
    <Button
      onClick={async () => {
        if (await study.current()) change();
      }}
    >
      {t('review.current')}
    </Button>
  );
  const issue = error && <Notice tone="error">{t(error)}</Notice>;
  return (
    <main className="page review" aria-busy={opening}>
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
      {v || shelf.length ? (
        <div className="study-bar">
          <span className="book-title">{concealed ? t('review.file') : book?.title}</span>
          {v && v.count > 1 && (
            <GameIndex
              disabled={opening}
              index={v.index}
              count={v.count}
              choose={(index) => {
                change();
                act({ kind: 'select', index });
              }}
            />
          )}
          <div className="actions">
            <Button
              className="open-library"
              aria-haspopup="dialog"
              onClick={(e) => {
                e.currentTarget.focus({ preventScroll: true });
                setFilter('');
                showLibrary(true);
              }}
            >
              <Icon n="library" />
              {t('review.library')}
            </Button>
            {importFile}
            <Button
              aria-label={t('action.export')}
              disabled={!v || opening}
              onClick={async () => download(await study.export())}
            >
              <Icon n="export" />
              <span>{t('action.export')}</span>
            </Button>
          </div>
        </div>
      ) : (
        <section className="empty-shelf">
          <Heading title={t('review.library')} detail={t('review.empty')} />
          <div className="actions">
            {importFile}
            {current}
          </div>
          {diagram}
        </section>
      )}
      {!library && issue}
      {library && (
        <Sheet
          title={t('review.library')}
          layerClassName="bookshelf"
          closeLabel={t('action.done')}
          onClose={() => showLibrary(false)}
        >
          <div className="book-content">
            <div className="actions">
              {current}
              {importFile}
            </div>
            {diagram}
            {issue}
            {(shelf.length > 1 || !!filter) && (
              <Input
                type="search"
                value={filter}
                placeholder={t('action.search')}
                aria-label={t('action.search')}
                onChange={(e) => setFilter(e.target.value)}
              />
            )}
            {!books.length && filter.trim() && (
              <p role="status" className="muted">
                {t('search.empty')}
              </p>
            )}
            {books.map((b) => (
              <div className="book" key={b.id}>
                <button
                  onClick={async () => {
                    if (b.id === book?.id) showLibrary(false);
                    else if (await study.open(b)) change();
                  }}
                  aria-current={b.id === book?.id}
                >
                  <b>{b.title}</b>
                  <time>
                    {new Date(b.updated).toLocaleString('zh-CN', { dateStyle: 'medium', timeStyle: 'short' })}
                  </time>
                </button>
                {b.id !== book?.id && (
                  <Button
                    variant="text"
                    onClick={async () => {
                      if (
                        await requestConfirmation({
                          title: t('review.confirm_remove', { title: b.title }),
                          accept: t('action.remove'),
                          cancel: t('action.cancel'),
                          destructive: true,
                        })
                      )
                        await study.remove(b);
                    }}
                  >
                    {t('action.remove')}
                  </Button>
                )}
              </div>
            ))}
          </div>
        </Sheet>
      )}
      {v && (
        <div className="review-body" inert={opening} ref={board} tabIndex={-1}>
          <StudyBoard
            view={v}
            auditing={audit === 'running'}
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
                    : t('review.turn', { side: t('side.' + v.original.positions[0].turn) })}
              </p>
            </header>
            {v.rows.length < v.decisions && audit === 'loading' && (
              <p role="status" className="muted">
                {t('engine.loading')}
              </p>
            )}
            {v.rows.length < v.decisions && audit === 'failed' && (
              <Notice
                tone="error"
                action={<Button onClick={() => void study.audit()}>{t('action.retry')}</Button>}
              >
                {t('engine.failed')}
              </Notice>
            )}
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
                    <Button variant="text" onClick={() => act({ kind: 'remove', index: i })}>
                      {t('action.remove')}
                    </Button>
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
          <Progress aria-label={t('review.decisions')} value={v.rows.length} max={v.decisions} />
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
            <Button variant="text" aria-pressed={all} onClick={() => showAll(!all)}>
              {t(all ? 'review.key' : 'review.all')}
            </Button>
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
