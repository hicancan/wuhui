import { useEffect, useRef, useState } from 'react';
import { Icon, t, name, type Prefs } from '../ui';
import { ping } from '../ws/remoteSeat';
import type { Seat, Side, Level } from '../types';
export function SeatPicker({
  side,
  seat,
  urls,
  save,
  close,
  choose,
}: {
  side: Side;
  seat: Seat;
  urls: string[];
  save: (url: string) => void;
  close: () => void;
  choose: (s: Seat) => void;
}) {
  const [kind, setKind] = useState(seat.kind),
    [url, setUrl] = useState(seat.kind === 'remote' ? seat.url : ''),
    [status, setStatus] = useState('');
  const dlg = useRef<HTMLDialogElement>(null),
    ac = useRef<AbortController | null>(null);
  useEffect(() => {
    dlg.current?.showModal();
    return () => {
      ac.current?.abort();
    };
  }, []);
  const select = (s: Seat) => {
    choose(s);
    close();
  };
  async function connect(value: string) {
    ac.current?.abort();
    const c = new AbortController();
    ac.current = c;
    setStatus('seat.remote.connecting');
    try {
      await ping(value, c.signal);
      if (c.signal.aborted) return;
      save(value);
      select({ kind: 'remote', url: value });
    } catch {
      if (!c.signal.aborted) setStatus('seat.remote.failed');
    }
  }
  return (
    <dialog
      ref={dlg}
      className="picker glass"
      onCancel={close}
      onClick={(e) => {
        if (e.target === dlg.current) {
          const b = dlg.current!.getBoundingClientRect();
          if (e.clientX < b.left || e.clientX > b.right || e.clientY < b.top || e.clientY > b.bottom)
            close();
        }
      }}
    >
      <div className="picker-head">
        <h2>{t('seat.title')}</h2>
        <span>{t('seat.plays_' + side)}</span>
      </div>
      <div className="seg">
        {(['human', 'verum', 'remote'] as const).map((k) => (
          <button key={k} aria-checked={kind === k} role="radio" onClick={() => setKind(k)}>
            <Icon n={k === 'verum' ? 'engine' : k} />
            {t(k === 'human' ? 'seat.you' : k === 'verum' ? 'app.latin' : 'seat.remote')}
          </button>
        ))}
      </div>
      {kind === 'verum' ? (
        <div className="opts">
          {(['novice', 'casual', 'club', 'expert', 'master'] as Level[]).map((l) => (
            <button className="opt" key={l} onClick={() => select({ kind: 'verum', level: l })}>
              <div>
                <b>{t('level.' + l)}</b>
                <span>{t('level.' + l + '.note')}</span>
              </div>
              {seat.kind === 'verum' && seat.level === l ? '✓' : ''}
            </button>
          ))}
        </div>
      ) : kind === 'human' ? (
        <button className="opt" onClick={() => select({ kind: 'human' })}>
          <b>{name({ kind: 'human' }, side)}</b>
        </button>
      ) : (
        <>
          <div className="opts">
            {urls.map((u) => (
              <button key={u} className="opt" onClick={() => connect(u)}>
                {u}
              </button>
            ))}
          </div>
          <form
            className="add-endpoint"
            onSubmit={(e) => {
              e.preventDefault();
              void connect(url.trim());
            }}
          >
            <input
              className="field"
              aria-label={t('seat.remote')}
              placeholder={t('seat.remote.placeholder')}
              value={url}
              onChange={(e) => setUrl(e.target.value)}
            />
            <button className="btn" disabled={!url.trim()}>
              {t('action.done')}
            </button>
          </form>
          <p role="status" className="cap">
            {status && t(status)}
          </p>
        </>
      )}
      <button className="btn plain cancel-picker" onClick={close}>
        {t('action.cancel')}
      </button>
    </dialog>
  );
}
export function Settings({
  prefs,
  change,
  add,
}: {
  prefs: Prefs;
  change: (p: Partial<Prefs>) => void;
  add: () => void;
}) {
  const group = (title: string, content: React.ReactNode) => (
    <section className="group">
      <h2>{t(title)}</h2>
      <div className="list">{content}</div>
    </section>
  );
  return (
    <main className="page settings">
      <div className="page-head">
        <h1>{t('nav.settings')}</h1>
      </div>
      {group(
        'settings.appearance',
        <div className="row">
          <b>{t('settings.appearance')}</b>
          <div className="seg">
            {['system', 'light', 'dark'].map((v) => (
              <button
                key={v}
                role="radio"
                aria-checked={prefs.theme === v}
                onClick={() => change({ theme: v })}
              >
                {t('settings.theme.' + v)}
              </button>
            ))}
          </div>
        </div>,
      )}
      {group(
        'settings.board',
        (
          [
            ['legal', 'show_legal'],
            ['suggestion', 'show_suggestion'],
            ['coords', 'show_coords'],
            ['details', 'show_details'],
            ...('vibrate' in navigator ? [['haptics', 'haptics']] : []),
            ['sound', 'sound'],
          ] as [keyof Prefs, string][]
        ).map(([k, s]) => (
          <label className="row" key={k}>
            <b>{t('settings.' + s)}</b>
            <input
              className="switch"
              type="checkbox"
              checked={Boolean(prefs[k])}
              onChange={(e) => change({ [k]: e.target.checked })}
            />
          </label>
        )),
      )}
      {group(
        'settings.engines',
        <>
          {!prefs.urls.length && (
            <div className="row">
              <span className="muted">{t('settings.engines.none')}</span>
            </div>
          )}
          {prefs.urls.map((u) => (
            <div className="row" key={u}>
              <code>{u}</code>
              <button className="btn" onClick={() => change({ urls: prefs.urls.filter((v) => v !== u) })}>
                {t('action.remove')}
              </button>
            </div>
          ))}
          <div className="row">
            <button className="btn" onClick={add}>
              {t('seat.remote.add')}
            </button>
          </div>
        </>,
      )}
      {group(
        'settings.about',
        <>
          <div className="row">
            <b>{t('app.tagline')}</b>
            <span>{t('settings.version', { version: product.version })}</span>
          </div>
          {[
            ['settings.license', 'https://www.gnu.org/licenses/agpl-3.0.html'],
            ['settings.integration', new URL('/protocol/', product.origin).href],
            ['settings.other_clients', '/download/'],
          ].map(([label, url]) => (
            <a className="row" key={label} href={url}>
              <b>{t(label)}</b>
              <span>↗</span>
            </a>
          ))}
        </>,
      )}
    </main>
  );
}
import { product } from '../ui';
