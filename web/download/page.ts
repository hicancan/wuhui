import { readFileSync } from 'node:fs';
import type { Plugin } from 'vite';
import tokens from '../../design/tokens.json';
import strings from '../../design/strings.json';
import product from '../../product.json';

const read = (name: string) => readFileSync(new URL(name, import.meta.url), 'utf8').trim();
const esc = (s: string) => s.replaceAll('&', '&amp;').replaceAll('"', '&quot;').replaceAll('<', '&lt;').replaceAll('>', '&gt;');
const words: Record<string, string> = strings;
const platforms = ['web', 'android', 'windows'] as const;
type Size = Partial<Record<'android' | 'windows', string>>;
const sizes: Size = (product as typeof product & { sizes?: Size }).sizes ?? {};

function palette(theme: 'light' | 'dark') {
  const { paper, surface, surfaceSunken, ink, muted, line, action, onAction, focus, selection } = tokens.color[theme];
  const { felt, feltLit, feltShade, edge, grid, star, shadow } = tokens.board[theme];
  return vars({paper, surface, surfaceSunken, ink, muted, line, action, onAction, focus, selection,
    felt, feltLit, feltShade, edge, grid, star, shadow: shadow.join(', ')});
}

function vars(properties: Record<string, string | number>) {
  return Object.entries(properties).map(([k, v]) => `--${k}:${v};`).join('');
}

function styles() {
  const { disc, frameRadius, marks, gridLine, starDiameter } = tokens.board;
  const { text, display } = tokens.font.web;
  const fonts = Object.fromEntries(Object.entries(tokens.type).map(([k, v]) =>
    [k, `${v.weight} ${v.size}px/${v.line}px ${k === 'title' ? display : text}`]));
  const px = (values: Record<string, number>) =>
    Object.fromEntries(Object.entries(values).map(([k, v]) => [k, `${v}px`]));
  return `:root{${palette('light')}${vars({...fonts, ...px(tokens.space), font: text,
    control: tokens.size.control + 'px', target: tokens.size.target + 'px', header: tokens.size.header + 'px',
    pill: tokens.radius.pill + 'px', radius: tokens.radius.control + 'px', frameRadius,
    diameter: disc.diameter, thickness: disc.thickness, last: marks.lastMove.diameter,
    contact: disc.contactShadow, ambient: disc.ambientShadow, gridLine: gridLine + 'px', starDiameter,
    blackLit: disc.black.lit, blackMid: disc.black.mid, blackCore: disc.black.core, blackRim: disc.black.rim,
    whiteLit: disc.white.lit, whiteMid: disc.white.mid, whiteCore: disc.white.core, whiteRim: disc.white.rim
  })}}@media(prefers-color-scheme:dark){:root{${palette('dark')}}}\n` +
    read('./page.css').replace('(--compact)', `(width < ${tokens.breakpoint.medium}px)`);
}

// The illustration is the 44th position in the reviewed artwork, not an interactive board.
function illustration() {
  const rows = ['...wwww.', 'b.wwww..', 'bbbwwwbb', 'wwbwwbbb', '.wwwwwww', 'bwwwwww.', '..wwww..', '.wwwww..'];
  const cells = [...rows.join('')].map((c, i) =>
    `<i${c === '.' ? '' : ` class="${c}${i === 6 ? ' last' : ''}"`}></i>`).join('');
  const stars = tokens.board.starPoints.map(p =>
    `<circle cx="${p.charCodeAt(0)-97}" cy="${Number(p[1])-1}" r="${tokens.board.starDiameter/2}"/>`).join('');
  const lines = Array.from({length: 7}, (_, i) => `M${i+1} 0V8M0 ${i+1}H8`).join('');
  return `<div class="board"><svg class="grid" viewBox="0 0 8 8"><rect width="8" height="8"/><path d="${lines}"/>${stars}</svg><div class="cells">${cells}</div></div>`;
}

function cards() {
  return platforms.map(key => {
    const s = (field = '') => words['download.' + key + field];
    const href = key === 'web' ? '/' : product.downloads[key];
    const size = key === 'web' ? '' : sizes[key];
    const meta = key === 'web' ? product.version : s('.meta')
      .replace('{version}', product.version)
      .replace('，{size}', size ? '，' + size : '');
    return `<article><svg class="icon" aria-hidden="true" viewBox="0 0 24 24"><path d="${tokens.glyph[key]}"/></svg>
      <h2>${esc(s())}</h2><p>${esc(s('.note'))}</p><small>${esc(meta)}</small>
      <a class="button${key === 'web' ? ' primary' : ''}" href="${esc(href)}">${esc(s('.action'))}</a></article>`;
  }).join('\n');
}

export function downloadPage(): Plugin {
  return {name: 'download-page', transformIndexHtml: {order: 'pre', handler(html, context) {
    if (!context.filename.replaceAll('\\', '/').endsWith('/download/index.html')) return html;
    const origin = new URL(product.origin);
    const wordmark = read('./wordmark.svg');
    const frame = wordmark.match(/viewBox="([^"]+)"/)![1];
    const data: Record<string, string> = {
      title: words['download.title'] + ' · ' + words['app.latin'],
      canonical: new URL('/download/', origin).href, image: new URL('/og.png', origin).href,
      light: tokens.color.light.paper, dark: tokens.color.dark.paper,
      footer: words['download.footer'].replace('{version}', product.version), year: String(new Date().getUTCFullYear()),
      repository: product.repository, repoName: new URL(product.repository).pathname.slice(1),
    };
    const markup: Record<string, string> = {style: styles(), board: illustration(), platforms: cards(),
      definitions: `<svg class="defs" aria-hidden="true"><defs><g id="mark">${wordmark.match(/<path[^>]+\/>/)![0]}</g></defs></svg>`,
      mark: `<svg class="mark" aria-hidden="true" viewBox="${frame}"><use href="#mark"/></svg>`};
    return html.replace(/\{\{([\w.]+)\}\}/g, (_, k: string) => markup[k] ?? esc(data[k] ?? words[k]));
  }}};
}
