import { readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { createHash } from 'node:crypto';
import { join } from 'node:path';
import type { Plugin } from 'vite';
import wordmark from '../design/wordmark.json';
import tokens from '../design/tokens.json';
import strings from '../design/strings.json';
import product from '../product.json';
import edgeone from './edgeone.json';

import { downloadContent, downloads } from './download/page';
import { protocolContent } from './protocol/page';

const read = (name: string) => readFileSync(new URL(name, import.meta.url), 'utf8').trim();
const esc = (s: string) =>
  s.replaceAll('&', '&amp;').replaceAll('"', '&quot;').replaceAll('<', '&lt;').replaceAll('>', '&gt;');
const words: Record<string, string> = strings;
function palette(theme: 'light' | 'dark') {
  const { paper, surface, surfaceSunken, ink, muted, line, brand, onBrand, focus, selection } =
    tokens.color[theme];
  const { felt, feltLit, feltShade, edge, grid, star, shadow } = tokens.board[theme];
  return vars({
    paper,
    surface,
    surfaceSunken,
    ink,
    muted,
    line,
    brand,
    onBrand,
    focus,
    selection,
    felt,
    feltLit,
    feltShade,
    edge,
    grid,
    star,
    shadow: shadow.join(', '),
  });
}

function vars(properties: Record<string, string | number>) {
  return Object.entries(properties)
    .map(([k, v]) => `--${k}:${v};`)
    .join('');
}

function styles(route: string) {
  const { disc, frameRadius, marks, gridLine, starDiameter } = tokens.board;
  const { text, display } = tokens.font.web;
  const fonts = Object.fromEntries(
    Object.entries(tokens.type).map(([k, v]) => [
      k,
      `${v.weight} ${v.size}px/${v.line}px ${k === 'title' ? display : text}`,
    ]),
  );
  const px = (values: Record<string, number>) =>
    Object.fromEntries(Object.entries(values).map(([k, v]) => [k, `${v}px`]));
  return (
    `:root{${palette('light')}${vars({
      ...fonts,
      ...px(tokens.space),
      font: text,
      control: tokens.size.control + 'px',
      target: tokens.size.target + 'px',
      header: tokens.size.header + 'px',
      pill: tokens.radius.pill + 'px',
      radius: tokens.radius.control + 'px',
      frameRadius,
      diameter: disc.diameter,
      thickness: disc.thickness,
      last: marks.lastMove.diameter,
      contact: disc.contactShadow,
      ambient: disc.ambientShadow,
      gridLine: gridLine + 'px',
      starDiameter,
      blackLit: disc.black.lit,
      blackMid: disc.black.mid,
      blackCore: disc.black.core,
      blackRim: disc.black.rim,
      whiteLit: disc.white.lit,
      whiteMid: disc.white.mid,
      whiteCore: disc.white.core,
      whiteRim: disc.white.rim,
    })}}@media(prefers-color-scheme:dark){:root{${palette('dark')}}}\n` +
    (read('./site.css') + '\n' + read('./' + route + '/page.css')).replaceAll(
      '(--compact)',
      `(width < ${tokens.breakpoint.medium}px)`,
    )
  );
}

export function staticPages(): Plugin {
  return {
    name: 'static-pages',
    enforce: 'post',
    writeBundle({ dir }) {
      if (!dir) return;
      const paths = [
        '/',
        '/protocol/',
        '/license.txt',
        '/favicon.svg',
        '/apple-touch-icon.png',
        '/app.webmanifest',
        ...readdirSync(join(dir, 'assets'))
          .sort()
          .map((name) => '/assets/' + name),
      ];
      const hash = createHash('sha256');
      const integrity: Record<string, string> = {};
      const digest = (data: string | Buffer) => 'sha256-' + createHash('sha256').update(data).digest('base64');
      for (const name of paths) {
        const file = name.endsWith('/') ? name + 'index.html' : name;
        const bytes = readFileSync(join(dir, file));
        hash.update(name).update(bytes);
        integrity[name] = digest(bytes);
      }
      const worker = read('./offline.js');
      hash.update(worker);
      const version = 'wuhui-' + hash.digest('hex').slice(0, 20);
      // Stamp the document *after* hashing the inputs, then pin its final bytes.
      // A web-only deployment can have the same product version as its predecessor.
      const index = join(dir, 'index.html');
      const board = readFileSync(index, 'utf8').replace('<html ', `<html data-edition="${version}" `);
      writeFileSync(index, board);
      integrity['/'] = digest(board);
      // A wildcard would also cache missing assets (including 404s) for a year.
      const assets = paths.filter((path) => path.startsWith('/assets/')).map((source) => ({
        source,
        headers: [{ key: 'Cache-Control', value: 'public, max-age=31536000, immutable' }],
      }));
      writeFileSync(
        join(dir, 'edgeone.json'),
        JSON.stringify({ ...edgeone, headers: [...edgeone.headers, ...assets] }),
      );
      writeFileSync(
        join(dir, 'sw.js'),
        `const version=${JSON.stringify(version)},integrity=${JSON.stringify(integrity)};\n` +
          worker,
      );
    },
    generateBundle(_, bundle) {
      // wasm-bindgen's unused asynchronous loader still makes Vite emit a
      // plain binary. All workers receive the compiled module from the page.
      for (const name of Object.keys(bundle)) if (name.endsWith('.wasm')) delete bundle[name];
      this.emitFile({
        type: 'asset',
        fileName: 'app.webmanifest',
        source: JSON.stringify({
          name: product.name + ' ' + product.latin,
          short_name: product.name,
          lang: 'zh-CN',
          start_url: '/',
          display: 'standalone',
          theme_color: tokens.color.light.paper,
          background_color: tokens.color.light.paper,
          icons: [
            { src: '/favicon.svg', type: 'image/svg+xml', sizes: 'any' },
            { src: '/apple-touch-icon.png', type: 'image/png', sizes: '180x180' },
          ],
        }),
      });
      this.emitFile({
        type: 'asset',
        fileName: 'license.txt',
        source: readFileSync(new URL('../LICENSE', import.meta.url)),
      });
      // The released product: installed clients read it to learn of a newer version.
      this.emitFile({
        type: 'asset',
        fileName: 'product.json',
        source: JSON.stringify({ ...product, downloads }),
      });
      this.emitFile({
        type: 'asset',
        fileName: '404.html',
        source: `<!doctype html>
<html lang="zh-CN"><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="color-scheme" content="light dark"><meta name="robots" content="noindex">
<title>404 · ${esc(product.latin)}</title><main><h1>404</h1><a href="/">${esc(words['download.play_web'])}</a></main></html>
`,
      });
    },
    transformIndexHtml: {
      order: 'pre',
      handler(html, context) {
        const route = context.filename
          .replaceAll('\\', '/')
          .match(/\/(download|protocol)\/index\.html$/)?.[1];
        if (!route)
          return html
            .replace('{{title}}', esc(product.name + ' ' + product.latin))
            .replaceAll('{{origin}}', esc(product.origin))
            .replace('{{description}}', esc(words['download.lead']));
        const origin = new URL(product.origin);
        const data: Record<string, string> = {
          title: product.name + ' · ' + product.latin,
          'app.latin': product.latin,
          'download.title': product.name,
          canonical: new URL('/' + route + '/', origin).href,
          image: new URL('/og.png', origin).href,
          light: tokens.color.light.paper,
          dark: tokens.color.dark.paper,
          footer:
            words['download.footer'].replace('{version}', product.version) +
            ' · ' +
            new Date().getUTCFullYear(),
        };
        const content = route === 'protocol' ? protocolContent() : downloadContent(esc);
        const markup: Record<string, string> = {
          ...content,
          style: styles(route),
          definitions: `<svg class="defs" aria-hidden="true"><defs><g id="mark"><path d="${wordmark.d}"/></g></defs></svg>`,
          mark: `<svg class="mark" aria-hidden="true" viewBox="${wordmark.viewBox}"><use href="#mark"/></svg>`,
        };
        return html.replace(/\{\{([\w.]+)\}\}/g, (_, k: string) => markup[k] ?? esc(data[k] ?? words[k]));
      },
    },
  };
}
