/** Transport only; the contract builds requests and interprets move replies. */
export function exchange(
  url: string,
  request: string,
  signal: AbortSignal,
  timeout = 60000,
): Promise<string> {
  return new Promise((resolve, reject) => {
    if (signal.aborted) {
      reject(new DOMException('', 'AbortError'));
      return;
    }
    const socket = new WebSocket(url);
    const finish = (value?: string) => {
      clearTimeout(timer);
      signal.removeEventListener('abort', abort);
      socket.onclose = socket.onerror = socket.onmessage = socket.onopen = null;
      if (socket.readyState < 2) socket.close();
      value === undefined ? reject(new Error('connection closed')) : resolve(value);
    };
    const abort = () => finish();
    const timer = setTimeout(abort, timeout);
    signal.addEventListener('abort', abort, { once: true });
    socket.onopen = () => socket.send(request);
    socket.onmessage = (e) => finish(String(e.data));
    socket.onerror = abort;
    socket.onclose = abort;
  });
}
export async function ping(url: string, signal: AbortSignal) {
  if (!/^wss?:$/.test(new URL(url).protocol)) throw new Error();
  const r = JSON.parse(await exchange(url, JSON.stringify({ type: 'ping' }), signal, 3500));
  if (r.type !== 'pong') throw new Error();
}
