import { readFileSync, writeFileSync } from 'node:fs';
const t = JSON.parse(readFileSync(new URL('../design/tokens.json', import.meta.url)));
const kebab = (k) => k.replace(/[A-Z]/g, (s) => '-' + s.toLowerCase());
const vars = (entries) =>
  Object.entries(entries)
    .map(([k, v]) => '  --' + kebab(k) + ': ' + v + ';')
    .join('\n');
const units = (o, prefix, unit) =>
  Object.fromEntries(Object.entries(o).map(([k, v]) => [prefix + k, v + unit]));
const palette = (theme) => {
  const { edge, shadow, ...board } = t.board[theme];
  return { ...t.color[theme], ...board, feltEdge: edge, boardShadow: shadow.join(',') };
};
const common = {
  ...units(t.size, 'size-', 'px'),
  ...units(t.radius, 'r-', 'px'),
  ...units(t.space, 's-', 'px'),
  ...units(
    Object.fromEntries(
      Object.entries(t.motion).filter(([, v]) => typeof v === 'number' && Number.isInteger(v)),
    ),
    'm-',
    'ms',
  ),
  ...units(t.board.disc.black, 'disc-b-', ''),
  ...units(t.board.disc.white, 'disc-w-', ''),
  legalSize: t.board.marks.legal.diameter,
  legalOpacity: t.board.marks.legal.opacity,
  recSize: t.board.marks.recommended.diameter,
  recRing: t.board.marks.recommended.ring,
  recRingOpacity: t.board.marks.recommended.ringOpacity,
  recOpacity: t.board.marks.recommended.fillOpacity,
  hoverOpacity: t.board.marks.hoverPreview.opacity,
  lastSize: t.board.marks.lastMove.diameter,
  lastOpacity: t.board.marks.lastMove.opacity,
  contactShadow: t.board.disc.contactShadow,
  ambientShadow: t.board.disc.ambientShadow,
  barHeight: t.board.valueBar.height + 'px',
  discD: t.board.disc.diameter,
  discT: t.board.disc.thickness,
  frameRadius: t.board.frameRadius,
  fontText: t.font.web.text,
  fontDisplay: t.font.web.display,
  glassBlur: t.material.glassRegular.blur + 'px',
  glassSaturate: t.material.glassRegular.saturate,
};
for (const [k, v] of Object.entries(t.type)) {
  common['t-' + k] =
    v.weight +
    ' ' +
    v.size +
    'px/' +
    v.line +
    'px var(--font-' +
    (['display', 'title'].includes(k) ? 'display' : 'text') +
    ')';
  if (v.tracking) common['tr-' + k] = v.tracking + 'em';
}
for (const [k, v] of Object.entries(t.motion.curve))
  if (Array.isArray(v)) common['ease-' + k] = 'cubic-bezier(' + v.join(',') + ')';
const section = (selector, theme, o) =>
  selector + ' {\n  color-scheme: ' + theme + ';\n' + vars(o) + '\n}\n';
writeFileSync(
  new URL('./src/tokens.css', import.meta.url),
  section(':root', 'light', { ...common, ...palette('light') }) +
    section(':root[data-theme="dark"]', 'dark', palette('dark')),
);
