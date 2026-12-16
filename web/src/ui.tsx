import { useEffect, useState } from 'react';
import words from '../../design/strings.json';
import tokens from '../../design/tokens.json';
import product from '../../product.json';
import mark from '../../design/wordmark.json';
import { moveName, type Seat, type Side, type PositionView, type LineView, type Player } from './types';
import { discText } from './display';
export { tokens, product };
export const t = (key: string, args: Record<string, string | number> = {}) =>
  ((words as Record<string, string>)[key] ?? '').replace(/\{(\w+)\}/g, (_, k) => String(args[k] ?? ''));
export const sq = (n: number) => (n === 64 ? t('move.pass') : moveName(n).toUpperCase());
export const name = (s: Seat, second = false) =>
  s.kind === 'human'
    ? t(second ? 'seat.opponent' : 'seat.you')
    : s.kind === 'remote'
      ? t('seat.remote')
      : t('seat.wuhui', { level: t('level.' + s.level) });
export const credit = (s: Player | null, side: Side) =>
  s?.kind === 'wuhui' ? name(s) : s?.kind === 'remote' ? t('seat.remote') : t('side.' + side);
export const lead = (n: number | null, exact: boolean) =>
  n === null
    ? '—'
    : n === 0
      ? t(exact ? 'play.sure.draw' : 'play.lead.even')
      : t((exact ? 'play.sure.' : 'play.lead.') + (n > 0 ? 'black' : 'white') + (exact ? '_wins' : ''), {
          discs: discText(Math.abs(n / 100)),
        });
export const resultText = (g: LineView) => {
  const r = g.result;
  if (!r) return '';
  const p = g.positions.at(-1)!;
  return r.forfeit === null
    ? t('play.over.' + (r.black_points === 1 ? 'black' : r.black_points === 0 ? 'white' : 'draw'), {
        black: p.black_count,
        white: p.white_count,
      })
    : t(
        r.forfeit.cause.kind === 'timeout'
          ? 'play.over.time'
          : r.forfeit.cause.kind === 'illegal'
            ? 'play.over.illegal'
            : 'play.over.failure',
        {
          side: t('side.' + r.forfeit.side),
        },
      );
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
          <svg className="wm" viewBox={mark.viewBox} role="img" aria-label={product.name}>
            <path d={mark.d} />
          </svg>
          <span className="en">{product.latin}</span>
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
  suggestion: false,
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
      return { ...defaults, ...JSON.parse(localStorage.getItem('wuhui.settings') || '{}') };
    } catch {
      return defaults;
    }
  });
  useEffect(() => {
    try {
      localStorage.setItem('wuhui.settings', JSON.stringify(prefs));
    } catch {
      /* Preferences stay in memory when storage is disabled. */
    }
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
