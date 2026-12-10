import { readFileSync } from 'node:fs';
import { marked, Renderer } from 'marked';

export function protocolContent() {
  const source = readFileSync(new URL('../../docs/protocol.md', import.meta.url), 'utf8');
  // The implementation pointer is useful in the checkout, not in the public wire reference.
  const publicText = source.replace(/\s+The Rust types are in\s+\[[^\]]+\]\(\.\.\/crates\/[^\s)]+\)\./, '');
  const renderer = new Renderer();
  const sections: string[] = [];
  renderer.heading = function ({ depth, tokens }) {
    const name = this.parser.parseInline(tokens);
    if (depth === 1) return `<p class="wire-name">${name}</p>`;
    const id = 'section-' + (sections.length + 1);
    sections.push(`<a href="#${id}">${name}</a>`);
    return `<h${depth} id="${id}">${name}</h${depth}>`;
  };
  // Only the page's own section links navigate. Repository references cannot become dead URLs.
  renderer.link = function ({ tokens }) { return this.parser.parseInline(tokens); };
  renderer.image = () => { throw new Error('Protocol reference cannot embed external images'); };
  renderer.html = () => { throw new Error('Protocol reference cannot embed raw HTML'); };
  const body = marked.parse(publicText, { renderer, async: false });
  return { reference: body, contents: sections.join('\n') };
}
