import React, { useCallback, useEffect, useRef, useState } from 'react';
import {
  Activity,
  ChevronLeft,
  ChevronRight,
  Cpu,
  Download,
  Eye,
  EyeOff,
  GitBranch,
  Pause,
  Play,
  RotateCcw,
  Sparkles,
  Upload,
} from 'lucide-react';
import { AuditInspector } from './components/AuditInspector';
import { Board } from './components/Board';
import { ScoreGraph } from './components/ScoreGraph';
import { SeatSelector } from './components/SeatSelector';
import type { EngineMoveReply, GameView, PlyInput, SeatKind, WireBudget } from './types';
import { WorkerBridge } from './worker/bridge';
import { exchange } from './ws/remoteSeat';

const seatName = (seat: SeatKind) =>
  seat.kind === 'human' ? '人类' : seat.kind === 'remote_ws' ? 'WS 引擎' : 'Verum';

const errorText = (e: unknown) => (e instanceof Error ? e.message : String(e));

export const App: React.FC = () => {
  const bridgeRef = useRef<WorkerBridge | null>(null);
  const [view, setView] = useState<GameView | null>(null);
  const viewRef = useRef(view);
  viewRef.current = view;
  const ready = view !== null;
  // Bumped when the moves of the record change, not when only its audit advances.
  const [recordGen, setRecordGen] = useState(0);
  // The position on display: an index into `view.positions`.
  const [cursor, setCursor] = useState(0);

  const [blackSeat, setBlackSeat] = useState<SeatKind>({ kind: 'human' });
  const [whiteSeat, setWhiteSeat] = useState<SeatKind>({ kind: 'local' });

  const [budgetMs, setBudgetMs] = useState(400);
  const budgetRef = useRef(budgetMs);
  budgetRef.current = budgetMs;
  const [showHeatmap, setShowHeatmap] = useState(true);
  const [autoPlay, setAutoPlay] = useState(true);
  const [thinking, setThinking] = useState(false);
  // The last search of the displayed record, tagged with the position it searched.
  const [analysis, setAnalysis] = useState<{ at: number; reply: EngineMoveReply } | null>(null);
  const [telemetry, setTelemetry] = useState<EngineMoveReply | null>(null);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [auditing, setAuditing] = useState(false);
  const auditRun = useRef(0);
  const [imported, setImported] = useState<{ bytes: Uint8Array; count: number; index: number; provenance: string } | null>(null);
  const fileRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    const bridge = new WorkerBridge();
    bridgeRef.current = bridge;
    bridge
      .call('init')
      .then(setView)
      .catch((e) => setErrorMsg(`WASM 初始化失败: ${errorText(e)}`));
    return () => bridge.terminate();
  }, []);

  const fail = useCallback((e: unknown) => {
    setErrorMsg(errorText(e));
    setAutoPlay(false);
  }, []);

  /** Show a record whose moves changed, at position `at`. */
  const showGame = useCallback((v: GameView, at: number) => {
    setView(v);
    setCursor(at);
    setRecordGen((g) => g + 1);
    setAnalysis(null);
    setErrorMsg(null);
  }, []);

  const play = useCallback(
    async (at: number, ply: PlyInput) => {
      try {
        showGame(await bridgeRef.current!.call('play', { at, ply }), at + 1);
      } catch (e) {
        fail(e);
      }
    },
    [showGame, fail],
  );

  const stopAudit = useCallback(() => {
    auditRun.current++;
    setAuditing(false);
  }, []);

  /** Audit the record one ply at a time in the worker until every ply is examined. */
  const runAudit = useCallback(async () => {
    const token = ++auditRun.current;
    setAuditing(true);
    try {
      let v = viewRef.current;
      while (v && v.audited < v.plies.length && token === auditRun.current) {
        const budget: WireBudget = { max_time_ms: budgetRef.current, analyze_all_moves: false };
        v = await bridgeRef.current!.call('audit_step', { budget });
        if (token === auditRun.current) setView(v);
      }
    } catch (e) {
      setErrorMsg(errorText(e));
    } finally {
      if (token === auditRun.current) setAuditing(false);
    }
  }, []);

  const replaceGame = async (task: () => Promise<GameView>, auto: boolean) => {
    stopAudit();
    try {
      showGame(await task(), 0);
      setAutoPlay(auto);
    } catch (e) {
      fail(e);
    }
  };

  const newGame = (from: number | null) => {
    setImported(null);
    replaceGame(() => bridgeRef.current!.call('new_game', { from }), true);
  };

  const loadImported = (bytes: Uint8Array, index: number) =>
    replaceGame(async () => {
      const r = await bridgeRef.current!.call('import_games', { bytes, index });
      setImported({ bytes, index, count: r.count, provenance: r.provenance });
      return r.view;
    }, false);

  const exportGame = async () => {
    try {
      const bytes = await bridgeRef.current!.call('export_games');
      const url = URL.createObjectURL(new Blob([bytes.slice()], { type: 'application/octet-stream' }));
      const a = document.createElement('a');
      a.href = url;
      a.download = 'verum.games';
      a.click();
      URL.revokeObjectURL(url);
    } catch (e) {
      fail(e);
    }
  };

  // Forced passes, engine moves and the analysis lens, whenever the displayed position changes.
  useEffect(() => {
    const v = viewRef.current;
    if (!v) return;
    const pos = v.positions[cursor];
    const atEnd = cursor === v.plies.length;
    if (pos.terminal) return;
    if (pos.legal_moves[0] === 'pass') {
      if (!atEnd && !autoPlay) return;
      const t = window.setTimeout(() => play(cursor, { move: 'pass' }), 320);
      return () => window.clearTimeout(t);
    }

    const seat = pos.turn === 'black' ? blackSeat : whiteSeat;
    const engineMoves = seat.kind !== 'human' && autoPlay;
    if (!engineMoves && !showHeatmap) return;

    let cancelled = false;
    let timer = 0;
    setThinking(true);
    const budget: WireBudget = {
      max_time_ms: engineMoves ? budgetMs : Math.min(budgetMs, 450),
      analyze_all_moves: showHeatmap,
    };
    const bridge = bridgeRef.current!;
    (async () => {
      let reply: EngineMoveReply;
      let timeMs: number;
      if (engineMoves && seat.kind === 'remote_ws') {
        const request = await bridge.call('think_request', { at: cursor, budget });
        const t0 = performance.now();
        const text = await exchange(seat.url, request, Math.max(budgetMs + 6000, 10000));
        timeMs = performance.now() - t0;
        reply = await bridge.call('read_reply', { text });
      } else {
        reply = await bridge.call('think', { at: cursor, budget });
        timeMs = reply.elapsed_ms;
      }
      if (cancelled) return;
      setAnalysis({ at: cursor, reply });
      setTelemetry(reply);
      setThinking(false);
      if (!engineMoves) return;
      // A pause in engine-vs-engine games so spectators can follow every move.
      const delay = blackSeat.kind !== 'human' && whiteSeat.kind !== 'human' ? 220 : 60;
      timer = window.setTimeout(
        () =>
          play(cursor, {
            move: reply.move,
            value: reply.score,
            best: reply.move,
            exact: reply.certainty === 'exact',
            time_ms: Math.round(timeMs),
          }),
        delay,
      );
    })().catch((e) => {
      if (cancelled) return;
      setThinking(false);
      fail(e);
    });
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
      setThinking(false);
    };
  }, [ready, recordGen, cursor, blackSeat, whiteSeat, autoPlay, showHeatmap, budgetMs, play, fail]);

  // Audit a game once it has reached its end.
  useEffect(() => {
    const v = viewRef.current;
    if (v && v.positions[v.plies.length].terminal && v.audited < v.plies.length) runAudit();
  }, [recordGen, runAudit]);

  const applyPreset = (mode: 'pve' | 'pvp' | 'ava') => {
    setBlackSeat({ kind: mode === 'ava' ? 'local' : 'human' });
    setWhiteSeat({ kind: mode === 'pvp' ? 'human' : 'local' });
    setAutoPlay(true);
  };

  const jump = (at: number) => {
    setAutoPlay(false);
    setCursor(at);
  };

  const pos = view?.positions[cursor] ?? null;
  const ply = view?.plies[cursor] ?? null;
  const lens = analysis && analysis.at === cursor ? analysis.reply : null;
  const activeSeat = pos?.turn === 'white' ? whiteSeat : blackSeat;

  // The displayed value, Black's view: the result, else the lens, else what the record holds.
  const moverValue =
    lens?.score !== undefined
      ? { value: lens.score, exact: lens.certainty === 'exact' }
      : ply && ply.value !== null
        ? { value: ply.value, exact: ply.exact }
        : null;
  const shown =
    pos?.terminal && view?.black_discs != null
      ? { black: view.black_discs * 100, exact: true }
      : moverValue && pos
        ? { black: pos.turn === 'black' ? moverValue.value : -moverValue.value, exact: moverValue.exact }
        : null;
  const blackEval = shown?.black ?? 0;
  const isExact = shown?.exact ?? false;
  const blackBarPct = Math.max(5, Math.min(95, 50 + (blackEval / 100 / 32) * 50));
  const nps =
    telemetry && telemetry.elapsed_ms > 0.1 ? Math.round((telemetry.nodes / telemetry.elapsed_ms) * 1000) : 0;

  return (
    <div className="app-shell">
      <header className="topbar">
        <div className="brand">
          <span className="brand-mark" />
          <span className="brand-title">无悔 · Verum</span>
          <span className="brand-sub">Othello engine · WASM · open-othello-ws/1</span>
        </div>
        <div className="status-pills">
          <span className={`pill ${ready ? 'ok' : ''}`}>
            <Cpu size={12} />
            {ready ? '内核就绪' : '加载内核...'}
          </span>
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
            <SeatSelector side="black" seat={blackSeat} onChange={setBlackSeat} />
            <SeatSelector side="white" seat={whiteSeat} onChange={setWhiteSeat} />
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
              预算驱动迭代加深搜索：剩余分支一旦在预算内自然触达终局叶子，即自动收敛为精确解 <code style={{ color: 'var(--gold)' }}>EXACT</code>。悔值审计每手使用同一预算。
            </p>
          </section>
        </aside>

        {/* Center Column: Scoreboard + Board + Controls */}
        <section className="center-col">
          {view && pos && (
            <>
              <div className="scoreboard">
                <div className={`side-badge ${!pos.terminal && pos.turn === 'black' ? 'active' : ''}`}>
                  <span className="mini-disc black" />
                  <div>
                    <div className="disc-count">{pos.black_count}</div>
                    <div className="side-label">黑方 · {seatName(blackSeat)}</div>
                  </div>
                </div>

                <div className="center-meta">
                  <div className={`eval-readout ${isExact ? 'exact' : ''}`}>
                    {shown === null ? '—' : `${isExact ? 'EXACT ' : ''}${blackEval >= 0 ? '+' : ''}${(blackEval / 100).toFixed(isExact ? 0 : 1)}`}
                  </div>
                  <div className="ply-readout">
                    第 {cursor} 手 · 剩 {pos.empties} 空
                  </div>
                </div>

                <div className={`side-badge right ${!pos.terminal && pos.turn === 'white' ? 'active' : ''}`}>
                  <div>
                    <div className="disc-count">{pos.white_count}</div>
                    <div className="side-label">白方 · {seatName(whiteSeat)}</div>
                  </div>
                  <span className="mini-disc white" />
                </div>
              </div>

              <div className="adv-bar" title={`黑方评估 ${(blackEval / 100).toFixed(1)} 子`}>
                <div className="adv-bar-black" style={{ width: `${blackBarPct}%` }} />
                <div className="adv-bar-mid" />
              </div>

              {pos.terminal && view.black_discs !== null && (
                <div className="banner">
                  <span>
                    终局判定：
                    {view.black_discs > 0 ? '黑方胜' : view.black_discs < 0 ? '白方胜' : '平局'}（{pos.black_count} : {pos.white_count}，净胜 {Math.abs(view.black_discs)} 子）
                  </span>
                  <button type="button" className="btn primary" onClick={() => newGame(null)}>
                    再来一局
                  </button>
                </div>
              )}

              {errorMsg && <div className="error-banner">{errorMsg}</div>}

              <Board
                position={pos}
                lastMove={cursor > 0 ? view.plies[cursor - 1].move : null}
                canHumanPlay={!pos.terminal && activeSeat.kind === 'human'}
                showHeatmap={showHeatmap}
                moveEvals={lens?.move_evals ?? []}
                bestMove={lens?.move ?? null}
                onPlay={(move) =>
                  play(cursor, lens ? { move, value: lens.score, exact: lens.certainty === 'exact' } : { move })
                }
              />

              <div className="controls-bar">
                <div className="btn-group">
                  <button type="button" className="btn" disabled={cursor <= 0} onClick={() => jump(cursor - 1)} title="悔棋 / 上一步">
                    <ChevronLeft size={15} /> 上一步
                  </button>
                  <button
                    type="button"
                    className="btn"
                    disabled={cursor >= view.plies.length}
                    onClick={() => jump(cursor + 1)}
                    title="下一步"
                  >
                    下一步 <ChevronRight size={15} />
                  </button>
                  <button type="button" className="btn" onClick={() => newGame(null)}>
                    <RotateCcw size={14} /> 重开
                  </button>
                  <button type="button" className="btn" disabled={cursor === 0} onClick={() => newGame(cursor)} title="以当前局面为起点开新局">
                    <GitBranch size={14} /> 从此新开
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

        {/* Right Column: Live Telemetry, Timeline Graph, Move List & Audit */}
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
                <div className="metric-label">搜索深度</div>
                <div className="metric-val">{telemetry ? `${telemetry.depth} ply` : '—'}</div>
              </div>
              <div className="metric-box">
                <div className="metric-label">吞吐速率</div>
                <div className="metric-val">
                  {nps > 0 ? (nps >= 1_000_000 ? `${(nps / 1e6).toFixed(2)}M/s` : `${(nps / 1e3).toFixed(1)}k/s`) : '—'}
                </div>
              </div>
              <div className="metric-box">
                <div className="metric-label">节点数</div>
                <div className="metric-val">{telemetry ? telemetry.nodes.toLocaleString() : '—'}</div>
              </div>
              <div className="metric-box">
                <div className="metric-label">耗时</div>
                <div className="metric-val">{telemetry ? `${telemetry.elapsed_ms.toFixed(0)} ms` : '—'}</div>
              </div>
            </div>

            <div className="pv-strip">
              <span style={{ color: 'var(--text-dim)', marginRight: 6 }}>PV:</span>
              {telemetry && telemetry.pv.length > 0 ? (
                telemetry.pv.slice(0, 12).map((m, idx) => (
                  <span key={`${m}-${idx}`} style={{ marginRight: 6 }}>
                    {idx === 0 ? <strong>{m.toUpperCase()}</strong> : m.toUpperCase()}
                  </span>
                ))
              ) : (
                <span>—</span>
              )}
            </div>
          </section>

          {view && (
            <>
              <section className="card">
                <div className="card-header">
                  <span className="card-title">全盘局势曲线</span>
                  <span style={{ fontFamily: 'var(--mono)', fontSize: '11px', color: 'var(--text-dim)' }}>
                    {view.plies.length} 手
                  </span>
                </div>
                <ScoreGraph view={view} cursor={cursor} onJump={jump} />
              </section>

              <section className="card">
                <div className="card-header">
                  <span className="card-title">棋谱（点击任意步分叉）</span>
                  <span className="btn-group">
                    <button type="button" className="btn" onClick={() => fileRef.current?.click()} title="导入 .games 棋谱">
                      <Upload size={13} /> 导入
                    </button>
                    <button type="button" className="btn" onClick={exportGame} title="导出 .games 棋谱">
                      <Download size={13} /> 导出
                    </button>
                  </span>
                  <input
                    ref={fileRef}
                    type="file"
                    accept=".games"
                    hidden
                    onChange={async (e) => {
                      const file = e.target.files?.[0];
                      e.target.value = '';
                      if (file) loadImported(new Uint8Array(await file.arrayBuffer()), 0);
                    }}
                  />
                </div>
                {imported && imported.count > 1 && (
                  <div className="field" title={imported.provenance}>
                    <label>
                      <span>文件中第几局（共 {imported.count} 局）</span>
                    </label>
                    <select value={imported.index} onChange={(e) => loadImported(imported.bytes, Number(e.target.value))}>
                      {Array.from({ length: imported.count }, (_, i) => (
                        <option key={i} value={i}>
                          第 {i + 1} 局
                        </option>
                      ))}
                    </select>
                  </div>
                )}
                <div className="moves-list">
                  {view.positions.map((_, i) => (
                    <button
                      key={i}
                      type="button"
                      className={`move-chip ${i === cursor ? 'current' : ''}`}
                      onClick={() => jump(i)}
                    >
                      {i === 0 ? '开局' : `${i}.${view.plies[i - 1].move.toUpperCase()}`}
                    </button>
                  ))}
                </div>
              </section>

              <AuditInspector view={view} running={auditing} onRun={runAudit} onStop={stopAudit} onJump={jump} />
            </>
          )}
        </aside>
      </main>
    </div>
  );
};
