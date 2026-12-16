import { count, digest, lag, offset } from '../wasm-pkg/model.json';

// Undo model.mjs once per page. Workers share the verified immutable file,
// and only the search workers expand it into their own evaluation tables.
async function unpack(packed: Blob) {
  const stream = packed.stream().pipeThrough(new DecompressionStream('gzip'));
  const buffer = await new Response(stream).arrayBuffer();
  const columns = new Uint8Array(buffer, offset, 2 * count).slice();
  const linear = new DataView(buffer, offset, 2 * count);
  for (let i = 0; i < count; i++) {
    const code = columns[i] | (columns[i + count] << 8);
    const prev = i < lag ? 0 : linear.getInt16(2 * (i - lag), true);
    linear.setInt16(2 * i, prev + ((code >> 1) ^ -(code & 1)), true);
  }
  const hash = await crypto.subtle.digest('SHA-256', buffer);
  if (btoa(String.fromCharCode(...new Uint8Array(hash))) !== digest) throw new Error('Invalid model');
  return new Blob([buffer]);
}

self.onmessage = ({ data }: MessageEvent<Blob>) => {
  void unpack(data).then(
    (file) => self.postMessage(file),
    () => self.postMessage(null),
  );
};
