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
import { moveName, timeBudget, type Analysis, type Move, type Reply, type Seat, type Side, type View } from './types';
import { WorkerBridge } from './worker/bridge';
import { exchange } from './ws/remoteSeat';

const seatName = (seat: Seat) =>
  seat.kind === 'human' ? '人类' : seat.kind === 'remote' ? 'WS 引擎' : `Verum · ${seat.level}`;

const errorText = (e: unknown) => (e instanceof Error ? e.message : String(e));

export const App: React.FC = () => {
  const bridgeRef = useRef<WorkerBridge | null>(null);
  const [view, setView] = useState<View | null>(null);
  const viewRef = useRef(view);
  viewRef.current = view;
  const ready = view !== null;
  // Bumped when the moves of the record change, not when only its audit advances.
  const [recordGen, setRecordGen] = useState(0);
  // The position on display: an index into `view.game.positions`.
  const [cursor, setCursor] = useState(0);

  const game = view?.game ?? null;
  const blackSeat: Seat = game?.black ?? { kind: 'human' };
  const whiteSeat: Seat = game?.white ?? { kind: 'human' };
  const seatKey = JSON.stringify([blackSeat, whiteSeat]);

  // The budget of the analysis lens and the audit; engine seats play at their level.
  const [budgetMs, setBudgetMs] = useState(400);
  const budgetRef = useRef(budgetMs);
  budgetRef.current = budgetMs;
  const [showHeatmap, setShowHeatmap] = useState(true);
  const [autoPlay, setAutoPlay] = useState(true);
  const [thinking, setThinking] = useState(false);
  // The last search of the displayed record, tagged with the position it searched.
  const [analysis, setAnalysis] = useState<{ at: number; analysis: Analysis } | null>(null);
  const [telemetry, setTelemetry] = useState<Analysis | null>(null);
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

  /** Show a record whose moves changed, at its last position. */
  const showGame = useCallback((v: View) => {
    setView(v);
    setCursor(v.game.plies.length);
    setRecordGen((g) => g + 1);
    setAnalysis(null);
    setErrorMsg(null);
  }, []);

  const play = useCallback(
    async (position: string, reply: Reply) => {
      try {
        showGame(await bridgeRef.current!.call('play', { position, reply }));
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
      while (v && v.audited < v.game.plies.length && token === auditRun.current) {
        v = await bridgeRef.current!.call('audit_step', { budget: timeBudget(budgetRef.current, false) });
        if (token === auditRun.current) setView(v);
      }
    } catch (e) {
      setErrorMsg(errorText(e));
    } finally {
      if (token === auditRun.current) setAuditing(false);
    }
  }, []);

  const replaceGame = async (task: () => Promise<View>, auto: boolean) => {
    stopAudit();
    try {
      showGame(await task());
      setAutoPlay(auto);
    } catch (e) {
      fail(e);
    }
  };

  const newGame = () => {
    setImported(null);
    replaceGame(() => bridgeRef.current!.call('new_game', { start: { kind: 'initial' } }), true);
  };

  /** Play on from the displayed position: the moves after it are dropped. */
  const branchHere = () => replaceGame(() => bridgeRef.current!.call('branch', { at: cursor }), true);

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

  const setSeat = async (side: Side, seat: Seat) => {
    try {
      setView(await bridgeRef.current!.call('set_seat', { side, seat }));
    } catch (e) {
      fail(e);
    }
  };

  // The turn the kernel asks for at the end of the record, else the analysis lens on display.
  useEffect(() => {
    const v = viewRef.current;
    if (!v) return;
    const pos = v.game.positions[cursor];
    if (pos.terminal) return;
    const atEnd = cursor === v.game.plies.length;
    const bridge = bridgeRef.current!;
    let cancelled = false;
    let timer = 0;
    (async () => {
      if (atEnd && autoPlay) {
        const { turn, view: stepped } = await bridge.call('next');
        if (cancelled) return;
        // The kernel played forced moves on the way.
        if (stepped.game.plies.length !== v.game.plies.length) return showGame(stepped);
        if (turn.kind === 'over') return;
        if (turn.kind !== 'human') {
          setThinking(true);
          const answer =
            turn.kind === 'engine'
              ? await bridge.call('think', { position: turn.position, budget: turn.budget })
              : await bridge.call('read_reply', { text: await exchange(turn.url, turn.request, 60000) });
          if (cancelled) return;
          setAnalysis({ at: cursor, analysis: answer });
          setTelemetry(answer);
          setThinking(false);
          // A pause in engine-vs-engine games so spectators can follow every move.
          const spectators = v.game.black.kind !== 'human' && v.game.white.kind !== 'human';
          timer = window.setTimeout(() => play(turn.position, answer.reply), spectators ? 220 : 60);
          return;
        }
      }
      if (!showHeatmap || pos.legal.length === 0) return;
      setThinking(true);
      const lens = await bridge.call('think', {
        position: pos.position,
        budget: timeBudget(Math.min(budgetMs, 450), true),
      });
      if (cancelled) return;
      setAnalysis({ at: cursor, analysis: lens });
      setTelemetry(lens);
      setThinking(false);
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
  }, [ready, recordGen, cursor, seatKey, autoPlay, showHeatmap, budgetMs, play, fail, showGame]);

  // Audit a game once it has ended.
  useEffect(() => {
    const v = viewRef.current;
    if (v && v.game.result && v.audited < v.game.plies.length) runAudit();
  }, [recordGen, runAudit]);

  const applyPreset = async (mode: 'pve' | 'pvp' | 'ava') => {
    const engine: Seat = { kind: 'verum', level: 'club' };
    await setSeat('black', mode === 'ava' ? engine : { kind: 'human' });
    await setSeat('white', mode === 'pvp' ? { kind: 'human' } : engine);
    setAutoPlay(true);
  };

  const jump = (at: number) => {
    setAutoPlay(false);
    setCursor(at);
  };

  const pos = game?.positions[cursor] ?? null;
  const ply = game?.plies[cursor] ?? null;
  const lens = analysis && analysis.at === cursor ? analysis.analysis : null;
  const activeSeat = pos?.turn === 'white' ? whiteSeat : blackSeat;

  const humanPlay = async (mv: Move) => {
    const v = viewRef.current;
    if (!v) return;
    const position = v.game.positions[cursor].position;
    const reply: Reply = lens
      ? { mv, value: lens.reply.value, best: null, exact: lens.reply.exact }
      : { mv, value: null, best: null, exact: false };
    try {
      if (cursor < v.game.plies.length) {
        stopAudit();
        await bridgeRef.current!.call('branch', { at: cursor });
      }
      await play(position, reply);
    } catch (e) {
      fail(e);
    }
  };

  // The displayed value, Black's view: the result, else the lens, else what the record holds.
  const moverValue =
    lens && lens.reply.value !== null
      ? { value: lens.reply.value, exact: lens.reply.exact }
      : ply && ply.value !== null
        ? { value: ply.value, exact: ply.exact }
        : null;
  const blackDiscs = game?.result?.black_discs ?? null;
  const shown =
    pos?.terminal && blackDiscs !== null
      ? { black: blackDiscs * 100, exact: true }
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
            <SeatSelector side="black" seat={blackSeat} onChange={(seat) => setSeat('black', seat)} />
            <SeatSelector side="white" seat={whiteSeat} onChange={(seat) => setSeat('white', seat)} />
          </section>

          <section className="card">
            <div className="card-header">
              <span className="card-title">分析预算</span>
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
              推荐热力图与悔值审计每手使用此预算；引擎席位按其等级下棋，同一等级在每台设备上走出相同的棋。剩余分支在预算内触达终局叶子时，估值收敛为精确解 <code style={{ color: 'var(--gold)' }}>EXACT</code>。
            </p>
          </section>
        </aside>

        {/* Center Column: Scoreboard + Board + Controls */}
        <section className="center-col">
          {view && game && pos && (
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

              {game.result && cursor === game.plies.length && (
                <div className="banner">
                  <span>
                    终局判定：
                    {game.result.black_points > 0.5 ? '黑方胜' : game.result.black_points < 0.5 ? '白方胜' : '平局'}
                    {game.result.black_discs !== null
                      ? `（${pos.black_count} : ${pos.white_count}，净胜 ${Math.abs(game.result.black_discs)} 子）`
                      : `（${game.result.end.kind === 'time_forfeit' ? '超时判负' : game.result.end.kind}）`}
                  </span>
                  <button type="button" className="btn primary" onClick={newGame}>
                    再来一局
                  </button>
                </div>
              )}

              {errorMsg && <div className="error-banner">{errorMsg}</div>}

              <Board
                position={pos}
                lastMove={pos.last}
                canHumanPlay={!pos.terminal && !game.result && activeSeat.kind === 'human'}
                showHeatmap={showHeatmap}
                moveEvals={lens?.move_evals ?? []}
                bestMove={lens?.reply.mv ?? null}
                onPlay={humanPlay}
              />

              <div className="controls-bar">
                <div className="btn-group">
                  <button type="button" className="btn" disabled={cursor <= 0} onClick={() => jump(cursor - 1)} title="悔棋 / 上一步">
                    <ChevronLeft size={15} /> 上一步
                  </button>
                  <button
                    type="button"
                    className="btn"
                    disabled={cursor >= game.plies.length}
                    onClick={() => jump(cursor + 1)}
                    title="下一步"
                  >
                    下一步 <ChevronRight size={15} />
                  </button>
                  <button type="button" className="btn" onClick={newGame}>
                    <RotateCcw size={14} /> 重开
                  </button>
                  <button
                    type="button"
                    className="btn"
                    disabled={cursor === game.plies.length}
                    onClick={branchHere}
                    title="删去此后的着法，从当前局面续弈"
                  >
                    <GitBranch size={14} /> 从此续弈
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
                    {idx === 0 ? <strong>{moveName(m).toUpperCase()}</strong> : moveName(m).toUpperCase()}
                  </span>
                ))
              ) : (
                <span>—</span>
              )}
            </div>
          </section>

          {view && game && (
            <>
              <section className="card">
                <div className="card-header">
                  <span className="card-title">全盘局势曲线</span>
                  <span style={{ fontFamily: 'var(--mono)', fontSize: '11px', color: 'var(--text-dim)' }}>
                    {game.plies.length} 手
                  </span>
                </div>
                <ScoreGraph game={game} cursor={cursor} onJump={jump} />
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
                  {game.positions.map((_, i) => (
                    <button
                      key={i}
                      type="button"
                      className={`move-chip ${i === cursor ? 'current' : ''}`}
                      onClick={() => jump(i)}
                    >
                      {i === 0 ? '开局' : `${i}.${moveName(game.plies[i - 1].mv).toUpperCase()}`}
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
