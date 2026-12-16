import { execFileSync } from 'node:child_process';
import { statSync } from 'node:fs';
import { join } from 'node:path';
import tokens from '../../design/tokens.json';
import strings from '../../design/strings.json';
import product from '../../product.json';

const words: Record<string, string> = strings;
const platforms = ['web', 'android', 'windows'] as const;
const name = `${product.latin.toLowerCase()}-${product.version}`;
// A web-only release can change the source without changing either installer.
const revision = process.env.WUHUI_RELEASE_DIR
  ? '-' + execFileSync('git', ['rev-parse', '--short=12', 'HEAD'], { encoding: 'utf8' }).trim()
  : '';
const packages = {
  android: `android/${name}.apk`,
  windows: `windows/${product.id}-win-Setup.exe`,
  portable: `windows/${product.id}-win-Portable.zip`,
  source: `source/${name}${revision}-source.zip`,
};

export const downloads = Object.fromEntries(
  Object.entries(packages).map(([key, file]) => [key, `${product.downloadOrigin}/${file}`]),
);

function packageSize(key: keyof typeof packages) {
  const dir = process.env.WUHUI_RELEASE_DIR;
  if (!dir) return '';
  const file = statSync(join(dir, packages[key]));
  if (!file.isFile() || !file.size) throw new Error(`Empty or invalid release file: ${packages[key]}`);
  return `${(file.size / 1_000_000).toFixed(1)} MB`;
}

// The illustration is the 44th position in the reviewed artwork, not an interactive board.
function illustration() {
  const rows = [
    '...wwww.',
    'b.wwww..',
    'bbbwwwbb',
    'wwbwwbbb',
    '.wwwwwww',
    'bwwwwww.',
    '..wwww..',
    '.wwwww..',
  ];
  const cells = [...rows.join('')]
    .map((c, i) => `<i${c === '.' ? '' : ` class="${c}${i === 6 ? ' last' : ''}"`}></i>`)
    .join('');
  const stars = tokens.board.starPoints
    .map(
      (p) =>
        `<circle cx="${p.charCodeAt(0) - 97}" cy="${Number(p[1]) - 1}" r="${tokens.board.starDiameter / 2}"/>`,
    )
    .join('');
  const lines = Array.from({ length: 7 }, (_, i) => `M${i + 1} 0V8M0 ${i + 1}H8`).join('');
  return `<div class="board"><svg class="grid" viewBox="0 0 8 8"><rect width="8" height="8"/><path d="${lines}"/>${stars}</svg><div class="cells">${cells}</div></div>`;
}

function cards(esc: (s: string) => string) {
  return platforms
    .map((key) => {
      const s = (field = '') => words['download.' + key + field];
      const href = key === 'web' ? '/' : downloads[key];
      const size = key === 'web' ? '' : packageSize(key);
      const meta =
        key === 'web'
          ? product.version
          : s('.meta')
              .replace('{version}', product.version)
              .replace('，{size}', size ? '，' + size : '');
      const portable = key === 'windows'
        ? `<a class="button plain" href="${esc(downloads.portable)}">${esc(words['download.portable'])}</a>`
        : '';
      return `<article><svg class="icon" aria-hidden="true" viewBox="0 0 24 24"><path d="${tokens.glyph[key]}"/></svg>
      <h2>${esc(s())}</h2><p>${esc(s('.note'))}</p><small>${esc(meta)}</small>
      <div class="links"><a class="button${key === 'web' ? ' primary' : ''}" href="${esc(href)}">${esc(s('.action'))}</a>${portable}</div></article>`;
    })
    .join('\n');
}

export const downloadContent = (esc: (s: string) => string) => ({
  board: illustration(),
  platforms: cards(esc),
  sourceUrl: esc(downloads.source),
  sourceLabel: esc([words['download.source'], packageSize('source')].filter(Boolean).join(' · ')),
});
