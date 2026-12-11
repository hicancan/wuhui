import { readFileSync } from 'node:fs';
import type { Plugin } from 'vite';
import tokens from '../design/tokens.json';
import strings from '../design/strings.json';
import product from '../product.json';

import { downloadContent } from './download/page';
import { protocolContent } from './protocol/page';

const read = (name: string) => readFileSync(new URL(name, import.meta.url), 'utf8').trim();
const esc = (s: string) => s.replaceAll('&', '&amp;').replaceAll('"', '&quot;').replaceAll('<', '&lt;').replaceAll('>', '&gt;');
const words: Record<string, string> = strings;
function palette(theme: 'light' | 'dark') {
  const { paper, surface, surfaceSunken, ink, muted, line, action, onAction, focus, selection } = tokens.color[theme];
  const { felt, feltLit, feltShade, edge, grid, star, shadow } = tokens.board[theme];
  return vars({paper, surface, surfaceSunken, ink, muted, line, action, onAction, focus, selection,
    felt, feltLit, feltShade, edge, grid, star, shadow: shadow.join(', ')});
}

function vars(properties: Record<string, string | number>) {
  return Object.entries(properties).map(([k, v]) => `--${k}:${v};`).join('');
}

function styles(route: string) {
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
    (read('./site.css') + '\n' + read('./' + route + '/page.css')).replaceAll('(--compact)', `(width < ${tokens.breakpoint.medium}px)`);
}

export function staticPages(): Plugin {
  return { name: 'static-pages',
    generateBundle() {
      // The released product: installed clients read it to learn of a newer version.
      this.emitFile({ type: 'asset', fileName: 'product.json', source: readFileSync(new URL('../product.json', import.meta.url)) });
      this.emitFile({ type: 'asset', fileName: 'edgeone.json', source: readFileSync(new URL('../edgeone.json', import.meta.url)) });
      this.emitFile({ type: 'asset', fileName: '404.html', source: `<!doctype html>
<html lang="zh-CN"><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="color-scheme" content="light dark"><meta name="robots" content="noindex">
<title>404 · ${esc(product.latin)}</title><main><h1>404</h1><a href="/">${esc(words['download.play_web'])}</a></main></html>
` });
    },
    transformIndexHtml: { order: 'pre', handler(html, context) {
    const route = context.filename.replaceAll('\\', '/').match(/\/(download|protocol)\/index\.html$/)?.[1];
    if (!route) return html;
    const origin = new URL(product.origin);
    const wordmark = read('./download/wordmark.svg');
    const frame = wordmark.match(/viewBox="([^"]+)"/)![1];
    const data: Record<string, string> = {
      title: words['download.title'] + ' · ' + words['app.latin'],
      canonical: new URL('/' + route + '/', origin).href, image: new URL('/og.png', origin).href,
      light: tokens.color.light.paper, dark: tokens.color.dark.paper,
      footer: words['download.footer'].replace('{version}', product.version) + ' · ' + new Date().getUTCFullYear(),
    };
    const content = route === 'protocol' ? protocolContent() : downloadContent(esc);
    const markup: Record<string, string> = { ...content, style: styles(route),
      definitions: `<svg class="defs" aria-hidden="true"><defs><g id="mark">${wordmark.match(/<path[^>]+\/>/)![0]}</g></defs></svg>`,
      mark: `<svg class="mark" aria-hidden="true" viewBox="${frame}"><use href="#mark"/></svg>` };
    return html.replace(/\{\{([\w.]+)\}\}/g, (_, k: string) => markup[k] ?? esc(data[k] ?? words[k]));
  } } };
}
