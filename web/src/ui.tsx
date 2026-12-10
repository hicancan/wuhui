import { useEffect, useState } from 'react';
import words from '../../design/strings.json';
import tokens from '../../design/tokens.json';
import product from '../../product.json';
import mark from './wordmark.json';
import { moveName, type Seat, type Side, type PositionView, type GameView } from './types';
export { tokens, product };
export const t = (key: string, args: Record<string, string | number> = {}) =>
  ((words as Record<string, string>)[key] ?? '').replace(/\{(\w+)\}/g, (_, k) => String(args[k] ?? ''));
export const sq = (n: number) => (n === 64 ? t('move.pass') : moveName(n).toUpperCase());
export const name = (s: Seat, side: Side = 'black') =>
  s.kind === 'human'
    ? t(side === 'black' ? 'seat.you' : 'seat.opponent')
    : s.kind === 'remote'
      ? t('seat.remote')
      : t('seat.verum', { level: t('level.' + s.level) });
export const signed = (n: number, exact: boolean) =>
  (exact ? '' : '≈') + (n > 0 ? '+' : n < 0 ? '−' : '') + Math.abs(n / 100).toFixed(exact ? 0 : 1);
export const lead = (n: number | null, exact: boolean) =>
  n === null
    ? '—'
    : n === 0
      ? t(exact ? 'play.sure.draw' : 'play.lead.even')
      : t((exact ? 'play.sure.' : 'play.lead.') + (n > 0 ? 'black' : 'white') + (exact ? '_wins' : ''), {
          discs: Math.abs(n / 100).toFixed(exact ? 0 : 1),
        });
export const resultText = (g: GameView) => {
  const r = g.result;
  if (!r) return '';
  const p = g.positions.at(-1)!;
  return r.end.kind === 'finished'
    ? t('play.over.' + (r.black_points === 1 ? 'black' : r.black_points === 0 ? 'white' : 'draw'), {
        black: p.black_count,
        white: p.white_count,
      })
    : t(r.end.kind === 'time_forfeit' ? 'play.over.time' : 'play.over.failure', {
        side: t('side.' + r.end.side),
      });
};
export const pov = (p: PositionView, n: number) => (p.turn === 'black' ? n : -n);
export type Page = 'play' | 'series' | 'review' | 'settings';
export function Icon({ n }: { n: keyof typeof tokens.glyph }) {
  return (
    <svg aria-hidden="true" className="i" viewBox="0 0 24 24">
      <path d={tokens.glyph[n]} />
    </svg>
  );
}
export function Nav({ page, jump }: { page: Page; jump: (p: Page) => void }) {
  const pages: Page[] = ['play', 'series', 'review', 'settings'];
  const link = (p: Page, icon = false) => (
    <a
      key={p}
      href={'#' + p}
      aria-current={page === p ? 'page' : undefined}
      onClick={(e) => {
        e.preventDefault();
        jump(p);
      }}
    >
      {icon && <Icon n={p} />}
      <span>{t('nav.' + p)}</span>
    </a>
  );
  return (
    <>
      <header className="bar">
        <a
          href="#play"
          className="brand"
          onClick={(e) => {
            e.preventDefault();
            jump('play');
          }}
        >
          <svg className="wm" viewBox={mark.viewBox} role="img" aria-label={t('app.name')}>
            <path d={mark.d} />
          </svg>
          <span className="en">{t('app.latin')}</span>
        </a>
        <nav className="tabs">{pages.slice(0, 3).map((p) => link(p))}</nav>
        <div className="bar-end tabs wide-only">{link('settings')}</div>
      </header>
      <nav className="tabbar glass">{pages.map((p) => link(p, true))}</nav>
    </>
  );
}
export const defaults = {
  theme: 'system',
  legal: true,
  suggestion: true,
  coords: true,
  details: false,
  haptics: false,
  sound: false,
  urls: [] as string[],
};
export type Prefs = typeof defaults;
export function usePrefs() {
  const [prefs, set] = useState<Prefs>(() => {
    try {
      return { ...defaults, ...JSON.parse(localStorage.getItem('verum.settings') || '{}') };
    } catch {
      return defaults;
    }
  });
  useEffect(() => {
    localStorage.setItem('verum.settings', JSON.stringify(prefs));
    const media = matchMedia('(prefers-color-scheme: dark)');
    const apply = () =>
      (document.documentElement.dataset.theme =
        prefs.theme === 'system' ? (media.matches ? 'dark' : 'light') : prefs.theme);
    apply();
    media.addEventListener('change', apply);
    return () => media.removeEventListener('change', apply);
  }, [prefs]);
  return [prefs, set] as const;
}
