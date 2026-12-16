import './Seats.css';
import { useEffect, useRef, useState, useSyncExternalStore } from 'react';
import { Button, Choice, Heading, Input, Page, Row, RowGroup, Sheet } from '@hicancan/linen-ui';
import { t, name, product, type Prefs } from '../ui';
import type { Seat } from '../types';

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
  const ac = useRef<AbortController | null>(null);
  useEffect(() => () => ac.current?.abort(), []);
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
    setUrl(value);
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
  const human = name({ kind: 'human' }, second);
  const check = (selected: boolean) => (
    <span aria-hidden="true" className="selected-seat">
      {selected && '✓'}
    </span>
  );
  return (
    <Sheet
      title={label ? t('seat.title') + ' · ' + label : t('seat.remote.add')}
      className="seat-picker"
      closeLabel={t('action.cancel')}
      onClose={close}
    >
      {label && (
        <Choice<Seat['kind']>
          label={label}
          selected={kind}
          items={[
            { key: 'human', label: human },
            { key: 'wuhui', label: product.latin },
            { key: 'remote', label: t('seat.remote') },
          ]}
          onSelect={(key) => {
            cancel();
            setKind(key);
          }}
        />
      )}
      {kind === 'wuhui' ? (
        <RowGroup>
          {(['novice', 'casual', 'club', 'expert', 'master'] as const).map((level) => (
            <Row
              key={level}
              title={t('level.' + level)}
              detail={t('level.' + level + '.note')}
              trailing={check(seat.kind === 'wuhui' && seat.level === level)}
              onClick={() => select({ kind: 'wuhui', level })}
            />
          ))}
        </RowGroup>
      ) : kind === 'human' ? (
        <Button variant="primary" className="human-seat" onClick={() => select({ kind: 'human' })}>
          {human} · {label}
        </Button>
      ) : (
        <>
          {label && urls.length > 0 && (
            <RowGroup>
              {urls.map((u) => (
                <Row
                  key={u}
                  title={u}
                  onClick={() => void connect(u)}
                  trailing={check(seat.kind === 'remote' && seat.url === u)}
                />
              ))}
            </RowGroup>
          )}
          <form
            className="add-endpoint"
            onSubmit={(e) => {
              e.preventDefault();
              void connect(url.trim());
            }}
          >
            <Input
              type="url"
              required
              data-initial-focus={!label || undefined}
              aria-label={t('seat.remote')}
              placeholder={t('seat.remote.placeholder')}
              value={url}
              onChange={(e) => {
                cancel();
                setUrl(e.target.value);
              }}
            />
            <Button
              type="submit"
              variant="primary"
              disabled={!url.trim()}
              busy={status === 'seat.remote.connecting'}
            >
              {t('action.done')}
            </Button>
          </form>
          <p role="status" className="muted">
            {status && t(status)}
          </p>
        </>
      )}
    </Sheet>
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
  const options = [
    ['legal', 'show_legal'],
    ['suggestion', 'show_suggestion'],
    ['coords', 'show_coords'],
    ['details', 'show_details'],
    ['haptics', 'haptics'],
    ['sound', 'sound'],
  ] as const;
  return (
    <main className="page settings">
      <Page width="reading">
        <Heading title={t('nav.settings')} />
        <section>
          <h2>{t('settings.appearance')}</h2>
          <Choice
            label={t('settings.appearance')}
            items={['system', 'light', 'dark'].map((key) => ({ key, label: t('settings.theme.' + key) }))}
            selected={prefs.theme}
            onSelect={(theme) => change({ theme })}
          />
        </section>
        <section>
          <h2>{t('settings.board')}</h2>
          {options.map(
            ([key, text]) =>
              (key !== 'haptics' || 'vibrate' in navigator) && (
                <Row
                  key={key}
                  title={t('settings.' + text)}
                  checked={prefs[key]}
                  onClick={() => change({ [key]: !prefs[key] })}
                />
              ),
          )}
        </section>
        <section>
          <h2>{t('settings.engines')}</h2>
          {prefs.urls.map((url) => (
            <Row
              key={url}
              title={<code>{url}</code>}
              trailing={
                <Button
                  variant="danger"
                  onClick={() => change({ urls: prefs.urls.filter((v) => v !== url) })}
                >
                  {t('action.remove')}
                </Button>
              }
            />
          ))}
          <Row
            title={t('seat.remote.add')}
            detail={!prefs.urls.length && t('settings.engines.none')}
            onClick={add}
          />
        </section>
        <section>
          <h2>{t('settings.about')}</h2>
          <Row title={t('app.tagline')} value={t('settings.version', { version: product.version })} />
          <Row
            title={t('settings.offline')}
            value={<span role="status">{t(offline ? 'settings.ready' : 'settings.not_ready')}</span>}
          />
          <Row title={t('settings.license')} href="/license.txt" />
          <Row title={t('settings.integration')} href="/protocol/" />
          <Row title={t('settings.other_clients')} href="/download/" />
        </section>
      </Page>
    </main>
  );
}
