import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import {
  Activity,
  ChevronLeft,
  ChevronRight,
  Cpu,
  Eye,
  EyeOff,
  Pause,
  Play,
  RotateCcw,
  Sparkles,
} from 'lucide-react';
import { Board } from './components/Board';
import { ScoreGraph } from './components/ScoreGraph';
import { SeatSelector } from './components/SeatSelector';
import type {
  Blunder,
  EngineMoveReply,
  HistoryEntry,
  LoadedModels,
  SeatKind,
  StateSnapshot,
} from './types';
import { thinkRemoteEngine } from './ws/remoteSeat';

class WorkerBridge {
  private worker: Worker;
  private nextId = 1;
  private pending = new Map<number, { resolve: (v: any) => void; reject: (e: any) => void }>();

  constructor() {
    this.worker = new Worker(new URL('./worker/engine.worker.ts', import.meta.url), {
      type: 'module',
    });
    this.worker.onmessage = (ev: MessageEvent) => {
      const { reqId, ok, data, error } = ev.data;
      const p = this.pending.get(reqId);
      if (!p) return;
      this.pending.delete(reqId);
      if (ok) p.resolve(data);
      else p.reject(new Error(error));
    };
  }

  call<T>(cmd: string, payload?: unknown): Promise<T> {
    const reqId = this.nextId++;
    return new Promise((resolve, reject) => {
      this.pending.set(reqId, { resolve, reject });
      this.worker.postMessage({ reqId, cmd, payload });
    });
  }

  terminate() {
    this.worker.terminate();
  }
}

export const App: React.FC = () => {
  const bridgeRef = useRef<WorkerBridge | null>(null);
  const [ready, setReady] = useState(false);
  const [models, setModels] = useState<LoadedModels>({
    pattern: false,
    resnet: false,
    patternBytes: 0,
    resnetBytes: 0,
  });

  const [history, setHistory] = useState<HistoryEntry[]>([]);
  const [cursor, setCursor] = useState(0);

  const [blackSeat, setBlackSeat] = useState<SeatKind>({ kind: 'human' });
  const [whiteSeat, setWhiteSeat] = useState<SeatKind>({
    kind: 'local',
    engine: 'pattern',
    search: 'pvs',
  });

  const [budgetMs, setBudgetMs] = useState(400);
  const [showHeatmap, setShowHeatmap] = useState(true);
  const [autoPlay, setAutoPlay] = useState(true);
  const [thinking, setThinking] = useState(false);
  const [analysis, setAnalysis] = useState<EngineMoveReply | null>(null);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);

  const runTokenRef = useRef(0);

  // Initialize Rust WASM worker once
  useEffect(() => {
    const bridge = new WorkerBridge();
    bridgeRef.current = bridge;
    bridge
      .call<{ initial: StateSnapshot; models: LoadedModels }>('init')
      .then(({ initial, models: loaded }) => {
        setModels(loaded);
        if (!loaded.pattern) {
          setWhiteSeat({ kind: 'local', engine: 'heuristic', search: 'pvs' });
        }
        setHistory([
          {
            snapshot: initial,
            lastMove: null,
            evalBlack: 0,
            certainty: 'heuristic',
          },
        ]);
        setCursor(0);
        setReady(true);
      })
      .catch((e) => setErrorMsg(`WASM 初始化失败: ${e.message}`));

    return () => bridge.terminate();
  }, []);

  const currentEntry = history[cursor] ?? null;
  const snapshot = currentEntry?.snapshot ?? null;

  const activeSeat: SeatKind = useMemo(() => {
    if (!snapshot) return { kind: 'human' };
    return snapshot.turn === 'black' ? blackSeat : whiteSeat;
  }, [snapshot, blackSeat, whiteSeat]);

  // Apply move via Rust WASM single source of truth (supports branching from any historical ply)
  const applyMove = useCallback(
    async (move: string, evalAfterForPriorMover?: { score: number; certainty: 'heuristic' | 'exact' }) => {
      if (!bridgeRef.current || !snapshot) return;
      try {
        setErrorMsg(null);
        const nextSnap = await bridgeRef.current.call<StateSnapshot>('apply', {
          board: snapshot.board,
          turn: snapshot.turn,
          move,
        });
        setHistory((prev) => {
          const head = prev.slice(0, cursor + 1).map((item, i) => {
            if (i === cursor && evalAfterForPriorMover) {
              const blackScore =
                item.snapshot.turn === 'black'
                  ? evalAfterForPriorMover.score
                  : -evalAfterForPriorMover.score;
              return {
                ...item,
                evalBlack: blackScore,
                certainty: evalAfterForPriorMover.certainty,
              };
            }
            return item;
          });
          const nextEvalBlack =
            nextSnap.terminal && nextSnap.final_diff_black !== null
              ? nextSnap.final_diff_black * 100
              : null;
          head.push({
            snapshot: nextSnap,
            lastMove: move,
            evalBlack: nextEvalBlack,
            certainty: nextSnap.terminal ? 'exact' : null,
          });
          return head;
        });
        setCursor((c) => c + 1);
      } catch (e) {
        setErrorMsg(e instanceof Error ? e.message : String(e));
      }
    },
    [snapshot, cursor],
  );

  // Automatic pass when current side has only `pass` available
  useEffect(() => {
    if (!ready || !snapshot || snapshot.terminal) return;
    if (snapshot.legal_moves.length === 1 && snapshot.legal_moves[0] === 'pass') {
      const t = window.setTimeout(() => {
        applyMove('pass');
      }, 320);
      return () => window.clearTimeout(t);
    }
  }, [ready, snapshot, applyMove]);

  // Trigger engine move OR background analysis lens whenever position/seat changes
  useEffect(() => {
    if (!ready || !snapshot || snapshot.terminal || !bridgeRef.current) {
      setThinking(false);
      return;
    }
    if (snapshot.legal_moves.length === 1 && snapshot.legal_moves[0] === 'pass') {
      return;
    }

    const token = ++runTokenRef.current;
    const isHumanTurn = activeSeat.kind === 'human';
    const shouldEngineMove = !isHumanTurn && autoPlay;
    const shouldAnalyze = showHeatmap || shouldEngineMove;

    if (!shouldAnalyze) {
      setAnalysis(null);
      return;
    }

    let cancelled = false;
    setThinking(true);
    setErrorMsg(null);

    const run = async () => {
      try {
        let reply: EngineMoveReply;
        if (shouldEngineMove && activeSeat.kind === 'remote_ws') {
          reply = await thinkRemoteEngine(
            activeSeat.url,
            snapshot.board,
            snapshot.turn,
            snapshot.legal_moves,
            budgetMs,
            showHeatmap,
          );
        } else {
          const eng =
            activeSeat.kind === 'local'
              ? activeSeat.engine
              : models.pattern
                ? 'pattern'
                : 'heuristic';
          const srch = activeSeat.kind === 'local' ? activeSeat.search : 'pvs';
          reply = await bridgeRef.current!.call<EngineMoveReply>('think', {
            type: 'think',
            id: `req-${token}`,
            board: snapshot.board,
            turn: snapshot.turn,
            legal_moves: snapshot.legal_moves,
            engine: eng,
            search: srch,
            budget: {
              max_time_ms: isHumanTurn ? Math.min(budgetMs, 450) : budgetMs,
              analyze_all_moves: showHeatmap,
            },
          });
        }

        if (cancelled || token !== runTokenRef.current) return;
        setAnalysis(reply);
        setThinking(false);

        // Stamp live evaluation on current ply for the ScoreGraph timeline
        const blackScore = snapshot.turn === 'black' ? reply.score : -reply.score;
        setHistory((prev) =>
          prev.map((h, i) =>
            i === cursor
              ? { ...h, evalBlack: blackScore, certainty: reply.certainty }
              : h,
          ),
        );

        if (shouldEngineMove && reply.move) {
          // Small pacing pause in engine-vs-engine mode so spectators can follow every move cleanly
          const bothEngines = blackSeat.kind !== 'human' && whiteSeat.kind !== 'human';
          const delay = bothEngines ? 220 : 60;
          window.setTimeout(() => {
            if (!cancelled && token === runTokenRef.current) {
              applyMove(reply.move, { score: reply.score, certainty: reply.certainty });
            }
          }, delay);
        }
      } catch (e) {
        if (cancelled || token !== runTokenRef.current) return;
        setThinking(false);
        setErrorMsg(e instanceof Error ? e.message : String(e));
        setAutoPlay(false);
      }
    };

    run();
    return () => {
      cancelled = true;
    };
  }, [ready, snapshot, cursor, activeSeat, autoPlay, showHeatmap, budgetMs, models.pattern, blackSeat.kind, whiteSeat.kind, applyMove]);

  const handleReset = async () => {
    if (!bridgeRef.current) return;
    runTokenRef.current++;
    setThinking(false);
    setAnalysis(null);
    setErrorMsg(null);
    const initial = await bridgeRef.current.call<StateSnapshot>('initial');
    setHistory([
      {
        snapshot: initial,
        lastMove: null,
        evalBlack: 0,
        certainty: 'heuristic',
      },
    ]);
    setCursor(0);
    setAutoPlay(true);
  };

  // Detect blunders (expected disc drop >= 4.0 discs) across the game timeline
  const blunders: Blunder[] = useMemo(() => {
    const out: Blunder[] = [];
    for (let i = 1; i < history.length; i++) {
      const prev = history[i - 1];
      const curr = history[i];
      if (prev.evalBlack === null || curr.evalBlack === null || !curr.lastMove || curr.lastMove === 'pass') {
        continue;
      }
      const mover = prev.snapshot.turn;
      const deltaCenti =
        mover === 'black'
          ? curr.evalBlack - prev.evalBlack
          : prev.evalBlack - curr.evalBlack;
      if (deltaCenti <= -400) {
        out.push({
          ply: i,
          side: mover,
          played: curr.lastMove,
          swingDiscs: deltaCenti / 100,
          beforeBlack: prev.evalBlack / 100,
          afterBlack: curr.evalBlack / 100,
        });
      }
    }
    return out.sort((a, b) => a.swingDiscs - b.swingDiscs).slice(0, 5);
  }, [history]);

  const applyPreset = (mode: 'pve' | 'pvp' | 'ava') => {
    if (mode === 'pve') {
      setBlackSeat({ kind: 'human' });
      setWhiteSeat({
        kind: 'local',
        engine: models.pattern ? 'pattern' : 'heuristic',
        search: 'pvs',
      });
    } else if (mode === 'pvp') {
      setBlackSeat({ kind: 'human' });
      setWhiteSeat({ kind: 'human' });
    } else {
      setBlackSeat({
        kind: 'local',
        engine: models.pattern ? 'pattern' : 'heuristic',
        search: 'pvs',
      });
      setWhiteSeat({
        kind: 'local',
        engine: models.resnet ? 'resnet' : 'heuristic',
        search: models.resnet ? 'mcts' : 'pvs',
      });
    }
    setAutoPlay(true);
  };

  const blackEval = currentEntry?.evalBlack ?? 0;
  const blackBarPct = Math.max(5, Math.min(95, 50 + (blackEval / 100 / 32) * 50));
  const isExact = currentEntry?.certainty === 'exact' || analysis?.certainty === 'exact';
  const nps =
    analysis && analysis.elapsed_ms > 0.1
      ? Math.round((analysis.nodes / analysis.elapsed_ms) * 1000)
      : 0;

  return (
    <div className="app-shell">
      <header className="topbar">
        <div className="brand">
          <span className="brand-mark" />
          <span className="brand-title">AlphaOthello</span>
          <span className="brand-sub">gamecore · bitboard wasm · open-othello-ws/1</span>
        </div>
        <div className="status-pills">
          <span className={`pill ${ready ? 'ok' : ''}`}>
            <Cpu size={12} />
            {ready ? 'Rust WASM 就绪' : '加载内核...'}
          </span>
          {models.pattern && (
            <span className="pill ok">
              Othello-NNUE {(models.patternBytes / 1024 / 1024).toFixed(1)} MB
            </span>
          )}
          {models.resnet && (
            <span className="pill ok">
              SE-ResNet {(models.resnetBytes / 1024).toFixed(0)} KB
            </span>
          )}
          {isExact && (
            <span className="pill exact">
              <Sparkles size={12} />
              EXACT SOLVED
            </span>
          )}
        </div>
      </header>

      <main className="workspace">
        {/* Left Column: Unified Seat Control & Budget */}
        <aside className="left-col stack">
          <section className="card">
            <div className="card-header">
              <span className="card-title">对弈模式（统一席位）</span>
            </div>
            <div className="btn-group" style={{ marginBottom: '12px', width: '100%' }}>
              <button type="button" className="btn" style={{ flex: 1, justifyContent: 'center' }} onClick={() => applyPreset('pve')}>
                人机
              </button>
              <button type="button" className="btn" style={{ flex: 1, justifyContent: 'center' }} onClick={() => applyPreset('pvp')}>
                人人
              </button>
              <button type="button" className="btn" style={{ flex: 1, justifyContent: 'center' }} onClick={() => applyPreset('ava')}>
                引擎擂台
              </button>
            </div>
            <SeatSelector side="black" seat={blackSeat} models={models} onChange={setBlackSeat} />
            <SeatSelector side="white" seat={whiteSeat} models={models} onChange={setWhiteSeat} />
          </section>

          <section className="card">
            <div className="card-header">
              <span className="card-title">算力预算（无阶段魔数）</span>
              <span style={{ fontFamily: 'var(--mono)', fontSize: '12px', color: 'var(--accent)' }}>
                {budgetMs} ms
              </span>
            </div>
            <div className="btn-group" style={{ width: '100%' }}>
              {[150, 400, 1000, 2000].map((ms) => (
                <button
                  key={ms}
                  type="button"
                  className={`btn ${budgetMs === ms ? 'active-toggle' : ''}`}
                  style={{ flex: 1, justifyContent: 'center' }}
                  onClick={() => setBudgetMs(ms)}
                >
                  {ms >= 1000 ? `${ms / 1000}s` : `${ms}ms`}
                </button>
              ))}
            </div>
            <p style={{ fontSize: '11.5px', color: 'var(--text-dim)', marginTop: '10px', lineHeight: 1.5 }}>
              预算驱动迭代加深搜索与 MCTS-Solver：剩余分支一旦在预算内自然触达终局叶子，即自动收敛为精确解 <code style={{ color: 'var(--gold)' }}>EXACT</code>。
            </p>
          </section>
        </aside>

        {/* Center Column: Scoreboard + Board + Controls */}
        <section className="center-col">
          {snapshot && (
            <>
              <div className="scoreboard">
                <div className={`side-badge ${!snapshot.terminal && snapshot.turn === 'black' ? 'active' : ''}`}>
                  <span className="mini-disc black" />
                  <div>
                    <div className="disc-count">{snapshot.black_count}</div>
                    <div className="side-label">黑方 · {blackSeat.kind === 'human' ? '人类' : blackSeat.kind === 'remote_ws' ? 'WS 引擎' : blackSeat.engine}</div>
                  </div>
                </div>

                <div className="center-meta">
                  <div className={`eval-readout ${isExact ? 'exact' : ''}`}>
                    {isExact ? 'EXACT ' : ''}
                    {blackEval >= 0 ? '+' : ''}
                    {(blackEval / 100).toFixed(isExact ? 0 : 1)}
                  </div>
                  <div className="ply-readout">
                    第 {snapshot.ply} 手 · 剩 {64 - snapshot.black_count - snapshot.white_count} 空
                  </div>
                </div>

                <div className={`side-badge right ${!snapshot.terminal && snapshot.turn === 'white' ? 'active' : ''}`}>
                  <div>
                    <div className="disc-count">{snapshot.white_count}</div>
                    <div className="side-label">白方 · {whiteSeat.kind === 'human' ? '人类' : whiteSeat.kind === 'remote_ws' ? 'WS 引擎' : whiteSeat.engine}</div>
                  </div>
                  <span className="mini-disc white" />
                </div>
              </div>

              <div className="adv-bar" title={`黑方评估 ${(blackEval / 100).toFixed(1)} 子`}>
                <div className="adv-bar-black" style={{ width: `${blackBarPct}%` }} />
                <div className="adv-bar-mid" />
              </div>

              {snapshot.terminal && (
                <div className="banner">
                  <span>
                    终局判定：
                    {snapshot.black_count > snapshot.white_count
                      ? `黑方胜（${snapshot.black_count} : ${snapshot.white_count}）`
                      : snapshot.white_count > snapshot.black_count
                        ? `白方胜（${snapshot.white_count} : ${snapshot.black_count}）`
                        : `平局（${snapshot.black_count} : ${snapshot.white_count}）`}
                  </span>
                  <button type="button" className="btn primary" onClick={handleReset}>
                    再来一局
                  </button>
                </div>
              )}

              {errorMsg && <div className="error-banner">{errorMsg}</div>}

              <Board
                snapshot={snapshot}
                lastMove={currentEntry?.lastMove ?? null}
                canHumanPlay={!snapshot.terminal && activeSeat.kind === 'human'}
                showHeatmap={showHeatmap}
                moveEvals={analysis?.move_evals ?? []}
                bestMove={analysis?.move ?? null}
                onPlay={(m) => applyMove(m)}
              />

              <div className="controls-bar">
                <div className="btn-group">
                  <button
                    type="button"
                    className="btn"
                    disabled={cursor <= 0}
                    onClick={() => {
                      setAutoPlay(false);
                      setCursor((c) => Math.max(0, c - 1));
                    }}
                    title="悔棋 / 上一步"
                  >
                    <ChevronLeft size={15} /> 上一步
                  </button>
                  <button
                    type="button"
                    className="btn"
                    disabled={cursor >= history.length - 1}
                    onClick={() => {
                      setAutoPlay(false);
                      setCursor((c) => Math.min(history.length - 1, c + 1));
                    }}
                    title="下一步"
                  >
                    下一步 <ChevronRight size={15} />
                  </button>
                  <button type="button" className="btn" onClick={handleReset}>
                    <RotateCcw size={14} /> 重开
                  </button>
                </div>

                <div className="btn-group">
                  <button
                    type="button"
                    className={`btn ${showHeatmap ? 'active-toggle' : ''}`}
                    onClick={() => setShowHeatmap((v) => !v)}
                  >
                    {showHeatmap ? <Eye size={14} /> : <EyeOff size={14} />}
                    推荐热力图
                  </button>
                  <button
                    type="button"
                    className={`btn ${autoPlay ? 'primary' : ''}`}
                    onClick={() => setAutoPlay((v) => !v)}
                  >
                    {autoPlay ? <Pause size={14} /> : <Play size={14} />}
                    {autoPlay ? '自动应手' : '已暂停'}
                  </button>
                </div>
              </div>
            </>
          )}
        </section>

        {/* Right Column: Live Telemetry, Timeline Graph, Move List & Blunders */}
        <aside className="stack">
          <section className="card">
            <div className="card-header">
              <span className="card-title">引擎透视遥测</span>
              <span style={{ fontFamily: 'var(--mono)', fontSize: '11px', color: thinking ? 'var(--accent)' : 'var(--text-dim)' }}>
                <Activity size={12} style={{ verticalAlign: '-2px', marginRight: 4 }} />
                {thinking ? '思考中...' : '空闲'}
              </span>
            </div>

            <div className="metrics-grid">
              <div className="metric-box">
                <div className="metric-label">搜索深度 / 模拟</div>
                <div className="metric-val">{analysis ? `${analysis.depth} ply` : '—'}</div>
              </div>
              <div className="metric-box">
                <div className="metric-label">吞吐速率</div>
                <div className="metric-val">
                  {nps > 0 ? (nps >= 1_000_000 ? `${(nps / 1e6).toFixed(2)}M/s` : `${(nps / 1e3).toFixed(1)}k/s`) : '—'}
                </div>
              </div>
              <div className="metric-box">
                <div className="metric-label">节点数</div>
                <div className="metric-val">{analysis ? analysis.nodes.toLocaleString() : '—'}</div>
              </div>
              <div className="metric-box">
                <div className="metric-label">耗时</div>
                <div className="metric-val">{analysis ? `${analysis.elapsed_ms.toFixed(0)} ms` : '—'}</div>
              </div>
            </div>

            <div className="pv-strip">
              <span style={{ color: 'var(--text-dim)', marginRight: 6 }}>PV:</span>
              {analysis && analysis.pv.length > 0 ? (
                analysis.pv.slice(0, 12).map((m, idx) => (
                  <span key={`${m}-${idx}`} style={{ marginRight: 6 }}>
                    {idx === 0 ? <strong>{m.toUpperCase()}</strong> : m.toUpperCase()}
                  </span>
                ))
              ) : (
                <span>—</span>
              )}
            </div>
          </section>

          <section className="card">
            <div className="card-header">
              <span className="card-title">全盘局势曲线</span>
              <span style={{ fontFamily: 'var(--mono)', fontSize: '11px', color: 'var(--text-dim)' }}>
                {history.length - 1} 手
              </span>
            </div>
            <ScoreGraph
              history={history}
              cursor={cursor}
              onJump={(i) => {
                setAutoPlay(false);
                setCursor(i);
              }}
            />
          </section>

          <section className="card">
            <div className="card-header">
              <span className="card-title">棋谱历史（点击任意步分叉）</span>
            </div>
            <div className="moves-list">
              {history.map((h, i) => (
                <button
                  key={i}
                  type="button"
                  className={`move-chip ${i === cursor ? 'current' : ''}`}
                  onClick={() => {
                    setAutoPlay(false);
                    setCursor(i);
                  }}
                >
                  {i === 0 ? '开局' : `${i}.${(h.lastMove || '').toUpperCase()}`}
                </button>
              ))}
            </div>
          </section>

          {blunders.length > 0 && (
            <section className="card">
              <div className="card-header">
                <span className="card-title">恶手复盘（Δ ≥ 4 子）</span>
              </div>
              {blunders.map((b) => (
                <div
                  key={b.ply}
                  className="blunder-item"
                  onClick={() => {
                    setAutoPlay(false);
                    setCursor(b.ply - 1);
                  }}
                >
                  <span>
                    第 {b.ply} 手 {b.side === 'black' ? '黑' : '白'} <strong>{b.played.toUpperCase()}</strong>
                  </span>
                  <span style={{ fontFamily: 'var(--mono)', fontWeight: 700 }}>
                    {b.swingDiscs.toFixed(1)} 子
                  </span>
                </div>
              ))}
            </section>
          )}
        </aside>
      </main>
    </div>
  );
};
