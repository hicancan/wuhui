/** Transport only; the contract builds requests and interprets move replies. */
export function exchange(
  url: string,
  request: string,
  signal: AbortSignal,
  timeout = 30000,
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
