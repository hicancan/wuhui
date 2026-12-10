import { useEffect, useRef, useState } from 'react';
import { Board } from './Board';
import { ScoreGraph } from './ScoreGraph';
import { t, name, sq, signed, resultText, Icon, type Prefs } from '../ui';
import type { View } from '../types';
import { Table } from '../table';
export function Review({
  view,
  table,
  prefs,
  branch,
}: {
  view: View;
  table: Table;
  prefs: Prefs;
  branch: (i: number) => void;
}) {
  const g = view.game,
    n = g.plies.length,
    [at, setAt] = useState(n),
    idx = Math.min(at, n),
    [hover, setHover] = useState<number | null>(null),
    file = useRef<HTMLInputElement>(null);
  useEffect(() => {
    void table.audit();
    return () => table.endAudit();
  }, [table, n, g.positions[0].position]);
  const errors = [...view.audits].filter((a) => a.regret > 0).sort((a, b) => b.regret - a.regret),
    selected = errors.find((e) => e.ply === idx);
  async function download() {
    const bytes = await table.export(),
      url = URL.createObjectURL(new Blob([bytes.slice()]));
    const a = document.createElement('a');
    a.href = url;
    a.download = 'verum.games';
    a.click();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
  }
  const step = (i: number) => setAt(Math.max(0, Math.min(n, i)));
  return (
    <main className="page review">
      <div className="page-head">
        <div>
          <h1>{t('nav.review')}</h1>
          <p>
            {n
              ? t('review.title', { black: name(g.black), white: name(g.white, 'white') }) +
                '　' +
                resultText(g)
              : t('review.empty')}
          </p>
        </div>
        <div className="acts">
          <button className="btn" onClick={() => file.current?.click()}>
            <Icon n="import" />
            {t('action.import')}
          </button>
          <input
            hidden
            ref={file}
            type="file"
            accept=".games"
            onChange={async (e) => {
              const f = e.target.files?.[0];
              if (!f) return;
              const v = new Uint8Array(await f.arrayBuffer());
              const ok = await table.import(v);
              if (!ok) return;
              setAt(table.read().view?.game.plies.length ?? 0);
              e.target.value = '';
              void table.audit();
            }}
          />
          <button className="btn" disabled={!n} onClick={download}>
            <Icon n="export" />
            {t('action.export')}
          </button>
        </div>
      </div>
      {!!n && (
        <>
          <h2>{t('play.chart')}</h2>
          <ScoreGraph view={view} at={idx} hover={hover} onHover={setHover} jump={step} />
          <div className="review-body">
            <section className="review-board">
              <Board
                pos={g.positions[idx]}
                prefs={prefs}
                ghost={selected?.played}
                best={selected?.best}
                animate={false}
              />
              <div className="stepper">
                {(['first', 'prev', 'next', 'last'] as const).map((v, i) => (
                  <button
                    key={v}
                    className="btn icon-btn"
                    aria-label={t('action.' + v)}
                    onClick={() => step([0, idx - 1, idx + 1, n][i])}
                  >
                    <Icon n={v} />
                  </button>
                ))}
                <input
                  aria-label={t('play.moves')}
                  type="range"
                  min="0"
                  max={n}
                  value={idx}
                  onChange={(e) => step(+e.target.value)}
                />
              </div>
              <div className="ply-note">
                {selected
                  ? t('review.position', { n: selected.ply + 1, move: sq(selected.played) })
                  : idx
                    ? t('review.position', { n: idx, move: sq(g.plies[idx - 1].mv) })
                    : t('review.start')}
                <button className="btn" onClick={() => branch(idx)}>
                  {t('action.redo_here')}
                </button>
              </div>
            </section>
            <section className="audit">
              <h2>{t('review.mistakes')}</h2>
              {view.audited < n ? (
                <p role="status">
                  {t('review.analyzing')} {view.audited}/{n}
                </p>
              ) : (
                <p role="status">
                  {!errors.length
                    ? t('review.none')
                    : t('review.total_lost', {
                        discs: (errors.reduce((a, b) => a + b.regret, 0) / 100).toFixed(1),
                        count: errors.length,
                      })}
                </p>
              )}
              <ul className="regrets">
                {errors.map((e) => (
                  <li key={e.ply}>
                    <button className={'rg-row ' + (e.ply === idx ? 'on' : '')} onClick={() => step(e.ply)}>
                      <span className="k">{t('play.move_number', { n: e.ply + 1 })}</span>
                      <b>{sq(e.played)}</b>
                      <span className="alt">{t('review.better', { move: sq(e.best) })}</span>
                      <span className="loss">
                        {t('review.mistake', { discs: signed(e.regret, e.exact).replace('+', '') })}
                      </span>
                    </button>
                  </li>
                ))}
              </ul>
            </section>
          </div>
        </>
      )}
    </main>
  );
}
