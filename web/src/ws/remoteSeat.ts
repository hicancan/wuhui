export async function pingRemoteEngine(url: string, timeoutMs = 2500): Promise<{ protocol: string; rttMs: number }> {
  const t0 = performance.now();
  const reply = JSON.parse(await exchange(url, JSON.stringify({ type: 'ping' }), timeoutMs, 'WebSocket 连接超时'));
  if (reply.type !== 'pong') throw new Error(`未知响应: ${reply.type}`);
  return { protocol: reply.protocol, rttMs: performance.now() - t0 };
}

/** Send one protocol request built by the kernel and return the engine's raw reply text. */
export function exchange(url: string, request: string, timeoutMs: number, timeoutMsg = '外部 WebSocket 引擎思考超时'): Promise<string> {
  return new Promise((resolve, reject) => {
    const ws = new WebSocket(url);
    const timer = window.setTimeout(() => {
      ws.close();
      reject(new Error(timeoutMsg));
    }, timeoutMs);
    ws.onopen = () => ws.send(request);
    ws.onmessage = (ev) => {
      window.clearTimeout(timer);
      ws.close();
      resolve(String(ev.data));
    };
    ws.onerror = () => {
      window.clearTimeout(timer);
      reject(new Error(`连接 ${url} 失败`));
    };
  });
}
