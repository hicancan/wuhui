import { useEffect, useRef, useState, useSyncExternalStore } from 'react';
import { Table } from './table';
import { Study } from './study';
import { Nav, t, usePrefs, type Page, type Prefs } from './ui';
import { Play } from './components/Play';
import { Review } from './components/Review';
import { SeriesPage } from './components/Series';
import { Settings, SeatPicker } from './components/Seats';
import type { Seat, Side } from './types';
type Picker = { kind: 'play'; side: Side } | { kind: 'series'; player: 0 | 1 } | { kind: 'settings' };
const play = new Table(),
  series = new Table(true),
  study = new Study(play);
const pages = ['play', 'series', 'review', 'settings'];
const locationPage = (): Page =>
  pages.includes(location.hash.slice(1)) ? (location.hash.slice(1) as Page) : 'play';
export function App() {
  const [page, setPage] = useState<Page>(locationPage),
    [prefs, setPrefs] = usePrefs(),
    [sheet, show] = useState<Picker | null>(null);
  const a = useSyncExternalStore(play.subscribe, play.read),
    b = useSyncExternalStore(series.subscribe, series.read);
  const audio = useRef<AudioContext | null>(null);
  const previous = useRef({ n: 0, game: '' });
  useEffect(() => {
    const go = () => {
      const next = locationPage();
      show(null);
      setPage(next);
      window.scrollTo(0, 0);
    };
    addEventListener('hashchange', go);
    return () => removeEventListener('hashchange', go);
  }, []);

  useEffect(() => {
    play.show(page === 'play');
    if (page === 'review') void study.enter();
    return () => {
      if (page === 'review') study.leave();
    };
  }, [page]);
  useEffect(() => {
    if (!prefs.sound) return;
    const start = () => {
      audio.current ??= new AudioContext();
      void audio.current.resume();
    };
    document.addEventListener('pointerdown', start, { once: true });
    return () => document.removeEventListener('pointerdown', start);
  }, [prefs.sound]);
  useEffect(() => {
    const s = page === 'series' ? b : a,
      v = s.view,
      n = v?.plies.length ?? 0,
      stamp = v?.positions[0].position ?? '';
    if (page !== 'review' && v && stamp === previous.current.game && n > previous.current.n) {
      if (prefs.haptics && navigator.vibrate) navigator.vibrate(v.result ? 32 : 10);
      const ac = audio.current;
      if (prefs.sound && ac?.state === 'running') {
        const o = ac.createOscillator(),
          gain = ac.createGain();
        o.type = 'sine';
        o.frequency.value = 420;
        gain.gain.setValueAtTime(0.065, ac.currentTime);
        gain.gain.exponentialRampToValueAtTime(0.001, ac.currentTime + 0.045);
        o.connect(gain);
        gain.connect(ac.destination);
        o.start();
        o.stop(ac.currentTime + 0.045);
      }
    }
    previous.current = { n, game: stamp };
  }, [a.view?.plies.length, b.view?.plies.length, page, prefs.sound, prefs.haptics]);
  const go = (p: Page) => {
    show(null);
    location.hash = p;
    setPage(p);
    window.scrollTo(0, 0);
  };
  const change = (p: Partial<Prefs>) => setPrefs((v) => ({ ...v, ...p }));
  const save = (url: string) => setPrefs((v) => ({ ...v, urls: [...new Set([...v.urls, url])] }));
  const current = page === 'series' ? b : a;
  const picked =
    sheet?.kind === 'play'
      ? a.view?.[sheet.side]
      : sheet?.kind === 'series'
        ? b.setup?.plan[sheet.player ? 'b' : 'a']
        : ({ kind: 'remote', url: '' } as Seat);
  const choose = (s: Seat) => {
    if (sheet?.kind === 'play') void play.seats(sheet.side, s);
    else if (sheet?.kind === 'series') series.configure(sheet.player ? { b: s } : { a: s });
  };
  return (
    <>
      <Nav page={page} jump={go} />
      {current.storageError && (
        <div className="issue" role="alert">
          {t('storage.failed')}
        </div>
      )}
      {current.error && (
        <div className="issue" role="alert">
          {t(current.error)}{' '}
          <button
            className="btn"
            onClick={() => {
              (page === 'series' ? series : play).resume();
            }}
          >
            {t('action.retry')}
          </button>
        </div>
      )}
      {page === 'settings' ? (
        <Settings prefs={prefs} change={change} add={() => show({ kind: 'settings' })} />
      ) : page === 'series' ? (
        <SeriesPage
          s={b}
          table={series}
          prefs={prefs}
          review={async (index) => {
            if (await study.series(series, index)) go('review');
          }}
          choose={(player) => show({ kind: 'series', player })}
        />
      ) : a.view ? (
        page === 'review' ? (
          <Review
            study={study}
            prefs={prefs}
            practice={async () => {
              if (await play.practice()) go('play');
            }}
          />
        ) : (
          <Play
            table={play}
            s={a}
            prefs={prefs}
            review={(at) => {
              play.show(false);
              void study.current(at);
              go('review');
            }}
            choose={(side) => show({ kind: 'play', side })}
          />
        )
      ) : (
        <main className="page" role="status">
          {t('play.hint_pending')}
        </main>
      )}
      {sheet && picked && (
        <SeatPicker
          label={
            sheet.kind === 'play'
              ? t('seat.plays_' + sheet.side)
              : sheet.kind === 'series'
                ? t(sheet.player ? 'series.second' : 'series.first')
                : null
          }
          second={
            sheet.kind === 'play'
              ? sheet.side === 'white' && a.view?.black.kind === 'human'
              : sheet.kind === 'series' && sheet.player === 1 && b.setup?.plan.a.kind === 'human'
          }
          probe={(url, signal) => play.probe(url, signal)}
          seat={picked}
          urls={prefs.urls}
          save={save}
          close={() => show(null)}
          choose={choose}
        />
      )}
    </>
  );
}
