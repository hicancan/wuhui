import './Seats.css';
import { useEffect, useRef, useState, useSyncExternalStore } from 'react';
import { Icon, t, name, product, type Prefs } from '../ui';
import type { Seat, Level } from '../types';
export function SeatPicker({
  label,
  second,
  seat,
  urls,
  probe,
  save,
  close,
  choose,
}: {
  label: string | null;
  second: boolean;
  seat: Seat;
  urls: string[];
  probe: (url: string, signal: AbortSignal) => Promise<boolean>;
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
  const cancel = () => {
    ac.current?.abort();
    setStatus('');
  };
  const select = (s: Seat) => {
    cancel();
    choose(s);
    close();
  };
  async function connect(value: string) {
    ac.current?.abort();
    const c = new AbortController();
    ac.current = c;
    setStatus('seat.remote.connecting');
    try {
      const ok = await probe(value, c.signal);
      if (c.signal.aborted) return;
      if (!ok) {
        setStatus('seat.remote.incompatible');
        return;
      }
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
          if (e.clientX < b.left || e.clientX > b.right || e.clientY < b.top || e.clientY > b.bottom) close();
        }
      }}
    >
      <div className="picker-head">
        <h2>{t(label ? 'seat.title' : 'seat.remote.add')}</h2>
        {label && <span>{label}</span>}
      </div>
      {label && (
        <div className="seg" role="radiogroup" aria-label={label}>
          {(['human', 'wuhui', 'remote'] as const).map((k) => (
            <button
              key={k}
              aria-checked={kind === k}
              role="radio"
              onClick={() => {
                cancel();
                setKind(k);
              }}
            >
              <Icon n={k === 'wuhui' ? 'engine' : k} />
              {k === 'wuhui'
                ? product.latin
                : t(k === 'human' ? (second ? 'seat.opponent' : 'seat.you') : 'seat.remote')}
            </button>
          ))}
        </div>
      )}
      {kind === 'wuhui' ? (
        <div className="opts">
          {(['novice', 'casual', 'club', 'expert', 'master'] as Level[]).map((l) => (
            <button
              className="opt"
              aria-pressed={seat.kind === 'wuhui' && seat.level === l}
              key={l}
              onClick={() => select({ kind: 'wuhui', level: l })}
            >
              <div>
                <b>{t('level.' + l)}</b>
                <span>{t('level.' + l + '.note')}</span>
              </div>
            </button>
          ))}
        </div>
      ) : kind === 'human' ? (
        <button
          className="opt"
          aria-pressed={seat.kind === 'human'}
          onClick={() => select({ kind: 'human' })}
        >
          <b>{name({ kind: 'human' }, second)}</b>
        </button>
      ) : (
        <>
          <div className="opts">
            {urls.map((u) => (
              <button
                key={u}
                className="opt"
                aria-pressed={seat.kind === 'remote' && seat.url === u}
                onClick={() => connect(u)}
              >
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
              onChange={(e) => {
                cancel();
                setUrl(e.target.value);
              }}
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

function watchOffline(update: () => void) {
  navigator.serviceWorker?.addEventListener('controllerchange', update);
  return () => navigator.serviceWorker?.removeEventListener('controllerchange', update);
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
  const offline = useSyncExternalStore(watchOffline, () => !!navigator.serviceWorker?.controller);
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
          <div className="seg" role="radiogroup" aria-label={t('settings.appearance')}>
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
          <div className="row">
            <b>{t('settings.offline')}</b>
            <span role="status">{t(offline ? 'settings.ready' : 'settings.not_ready')}</span>
          </div>
          {[
            ['settings.license', '/license.txt'],
            ['settings.integration', '/protocol/'],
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
