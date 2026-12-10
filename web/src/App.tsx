import { useEffect, useRef, useState, useSyncExternalStore } from 'react';
import { Table } from './table';
import { Nav, t, usePrefs, type Page, type Prefs } from './ui';
import { Play } from './components/Play';
import { Review } from './components/Review';
import { SeriesPage } from './components/Series';
import { Settings, SeatPicker } from './components/Seats';
import type { Seat, Side } from './types';
const play = new Table(),
  series = new Table();
const pages = ['play', 'series', 'review', 'settings'];
const locationPage = (): Page =>
  pages.includes(location.hash.slice(1)) ? (location.hash.slice(1) as Page) : 'play';
export function App() {
  const [page, setPage] = useState<Page>(locationPage),
    [prefs, setPrefs] = usePrefs(),
    [sheet, show] = useState<{ kind: 'play' | 'series' | 'settings'; side: Side } | null>(null),
    [players, setPlayers] = useState<[Seat, Seat]>([
      { kind: 'verum', level: 'casual' },
      { kind: 'verum', level: 'novice' },
    ]);
  const a = useSyncExternalStore(play.subscribe, play.read),
    b = useSyncExternalStore(series.subscribe, series.read);
  const audio = useRef<AudioContext | null>(null);
  const previous = useRef({ n: 0, game: '' });
  useEffect(() => {
    const go = () => {
      const next = locationPage();
      show(null);
      if (next === 'review' && !play.read().paused) play.pause();
      setPage(next);
      window.scrollTo(0, 0);
    };
    addEventListener('hashchange', go);
    document.title = t('app.name') + ' ' + t('app.latin');
    return () => removeEventListener('hashchange', go);
  }, []);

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
      n = v?.game.plies.length ?? 0,
      stamp = v?.game.positions[0].position ?? '';
    if (page !== 'review' && v && stamp === previous.current.game && n > previous.current.n) {
      if (prefs.haptics && navigator.vibrate) navigator.vibrate(v.game.result ? 32 : 10);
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
  }, [a.view?.game.plies.length, b.view?.game.plies.length, page, prefs.sound, prefs.haptics]);
  const go = (p: Page) => {
    if (p === 'review') play.pause();
    if (p === 'play' && page === 'review') play.resume();
    location.hash = p;
    setPage(p);
    window.scrollTo(0, 0);
  };
  const change = (p: Partial<Prefs>) => setPrefs((v) => ({ ...v, ...p }));
  const save = (url: string) => setPrefs((v) => ({ ...v, urls: [...new Set([...v.urls, url])] }));
  const current = page === 'series' ? b : a;
  const picked =
    sheet?.kind === 'play'
      ? a.view?.game[sheet.side]
      : sheet?.kind === 'series'
        ? players[sheet.side === 'black' ? 0 : 1]
        : ({ kind: 'remote', url: '' } as Seat);
  const choose = (s: Seat) => {
    if (sheet?.kind === 'play') void play.seats(sheet.side, s);
    else if (sheet?.kind === 'series') setPlayers((v) => (sheet.side === 'black' ? [s, v[1]] : [v[0], s]));
  };
  return (
    <>
      <Nav page={page} jump={go} />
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
        <Settings prefs={prefs} change={change} add={() => show({ kind: 'settings', side: 'black' })} />
      ) : page === 'series' ? (
        <SeriesPage
          s={b}
          table={series}
          prefs={prefs}
          players={players}
          choose={(i) => show({ kind: 'series', side: i ? 'white' : 'black' })}
        />
      ) : a.view ? (
        page === 'review' ? (
          <Review
            view={a.view}
            table={play}
            prefs={prefs}
            branch={(i) => {
              location.hash = 'play';
              setPage('play');
              void play.branch(i);
            }}
          />
        ) : (
          <Play
            table={play}
            s={a}
            prefs={prefs}
            review={() => go('review')}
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
          side={sheet.side}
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
