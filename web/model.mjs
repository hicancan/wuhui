import { createHash } from 'node:crypto';
import { readFileSync, writeFileSync } from 'node:fs';
import { gzipSync } from 'node:zlib';
import { initSync, Wuhui } from './src/wasm-pkg/wuhui_wasm.js';

const file = (name) => new URL('./src/wasm-pkg/' + name, import.meta.url);
const integrity = (bytes) => 'sha256-' + createHash('sha256').update(bytes).digest('base64');
const rules = readFileSync(file('wuhui_wasm_bg.wasm'));
initSync({ module: rules });
const kernel = gzipSync(rules, { level: 9 });
// A .gz suffix makes some hosts apply HTTP content decoding before integrity verification.
writeFileSync(file('rules.bin'), kernel);
const [offset, stages, stride] = Wuhui.model_layout();
const model = readFileSync(new URL('../weights/model.bin', import.meta.url));
const digest = createHash('sha256').update(model).digest('base64');

// Most changes between stages of the same parity are small. Zigzag the
// signed 16-bit differences, separating the nearly constant high bytes.
const count = stages * stride;
const lag = 2 * stride;
const linear = new DataView(model.buffer, model.byteOffset + offset, count * 2);
const columns = new Uint8Array(count * 2);
for (let i = 0; i < count; i++) {
  const prev = i < lag ? 0 : linear.getInt16(2 * (i - lag), true);
  const delta = ((linear.getInt16(2 * i, true) - prev) << 16) >> 16;
  const code = (delta << 1) ^ (delta >> 15);
  columns[i] = code;
  columns[i + count] = code >> 8;
}
model.set(columns, offset);

// A sixth HTTP/1.1 connection must remain available for navigation or a worker.
const packed = gzipSync(model, { level: 9 });
const size = Math.ceil(packed.length / 5);
const parts = [];
for (let start = 0; start < packed.length; start += size) {
  const name = 'model-' + parts.length;
  const bytes = packed.subarray(start, start + size);
  writeFileSync(file(name + '.bin'), bytes);
  parts.push({ name, integrity: integrity(bytes) });
}
writeFileSync(
  file('model.json'),
  JSON.stringify({ rulesHash: integrity(kernel), digest, parts, offset, count, lag }),
);
