import type { EngineMoveReply, EnginePongReply, Side } from '../types';

export async function pingRemoteEngine(url: string, timeoutMs = 2500): Promise<EnginePongReply & { rttMs: number }> {
  const t0 = performance.now();
  return new Promise((resolve, reject) => {
    const ws = new WebSocket(url);
    const timer = window.setTimeout(() => {
      ws.close();
      reject(new Error('WebSocket 连接超时'));
    }, timeoutMs);

    ws.onopen = () => {
      ws.send(JSON.stringify({ type: 'ping' }));
    };
    ws.onmessage = (ev) => {
      window.clearTimeout(timer);
      try {
        const data = JSON.parse(String(ev.data));
        ws.close();
        if (data.type === 'pong') {
          resolve({ ...data, rttMs: performance.now() - t0 });
        } else {
          reject(new Error(`未知响应: ${data.type}`));
        }
      } catch (e) {
        ws.close();
        reject(e);
      }
    };
    ws.onerror = () => {
      window.clearTimeout(timer);
      reject(new Error('无法连接到 WebSocket 引擎'));
    };
  });
}

export async function thinkRemoteEngine(
  url: string,
  board: number[][],
  turn: Side,
  legalMoves: string[],
  budgetMs: number,
  analyzeAllMoves: boolean,
): Promise<EngineMoveReply> {
  const id = `ws-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`;
  const timeoutMs = Math.max(budgetMs + 6000, 10000);
  return new Promise((resolve, reject) => {
    const ws = new WebSocket(url);
    const timer = window.setTimeout(() => {
      ws.close();
      reject(new Error('外部 WebSocket 引擎思考超时'));
    }, timeoutMs);

    ws.onopen = () => {
      ws.send(
        JSON.stringify({
          type: 'think',
          id,
          board,
          turn,
          legal_moves: legalMoves,
          budget: { max_time_ms: budgetMs, analyze_all_moves: analyzeAllMoves },
        }),
      );
    };
    ws.onmessage = (ev) => {
      window.clearTimeout(timer);
      try {
        const data = JSON.parse(String(ev.data));
        ws.close();
        if (data.type === 'move') {
          resolve({
            type: 'move',
            id: data.id ?? id,
            move: data.move,
            row: data.row ?? null,
            col: data.col ?? null,
            score: data.score ?? 0,
            certainty: data.certainty ?? 'heuristic',
            depth: data.depth ?? 0,
            nodes: data.nodes ?? 0,
            elapsed_ms: data.elapsed_ms ?? 0,
            pv: data.pv ?? [],
            move_evals: data.move_evals ?? [],
          });
        } else {
          reject(new Error(data.message || '外部引擎返回错误'));
        }
      } catch (e) {
        ws.close();
        reject(e);
      }
    };
    ws.onerror = () => {
      window.clearTimeout(timer);
      reject(new Error(`连接 ${url} 失败`));
    };
  });
}
