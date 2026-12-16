import { readFileSync, writeFileSync } from 'node:fs';
import { dimensions, properties, theme } from '@hicancan/linen-ui/theme';
const t = JSON.parse(readFileSync(new URL('../design/tokens.json', import.meta.url)));
const disc = (side, prefix) =>
  Object.fromEntries(Object.entries(t.board.disc[side]).map(([k, v]) => [prefix + k, v]));
const palette = (theme) => {
  const { edge, shadow, ...board } = t.board[theme];
  return { ...t.color[theme], ...board, feltEdge: edge, boardShadow: shadow.join(',') };
};
const common = {
  ...dimensions(
    theme({
      size: t.size,
      radius: t.radius,
      space: t.space,
      motion: Object.fromEntries(Object.entries(t.motion).filter(([, v]) => Number.isInteger(v))),
      type: Object.fromEntries(
        Object.entries(t.type).map(([k, { size, line, weight }]) => [k, { size, line, weight }]),
      ),
    }),
  ),
  ...disc('black', 'disc-b-'),
  ...disc('white', 'disc-w-'),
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
  selector + ' {\n  color-scheme: ' + theme + ';\n' + properties(o) + '\n}\n';
writeFileSync(
  new URL('./src/tokens.css', import.meta.url),
  section(':root', 'light', { ...common, ...palette('light') }) +
    section(':root[data-theme="dark"]', 'dark', palette('dark')),
);
