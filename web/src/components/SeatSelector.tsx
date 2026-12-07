import React, { useState } from 'react';
import type { LoadedModels, SeatKind, Side } from '../types';
import { pingRemoteEngine } from '../ws/remoteSeat';

interface SeatSelectorProps {
  side: Side;
  seat: SeatKind;
  models: LoadedModels;
  onChange: (seat: SeatKind) => void;
}

function seatToKey(seat: SeatKind): string {
  if (seat.kind === 'human') return 'human';
  if (seat.kind === 'remote_ws') return 'remote_ws';
  return `${seat.engine}:${seat.search}`;
}

export const SeatSelector: React.FC<SeatSelectorProps> = ({ side, seat, models, onChange }) => {
  const [wsUrl, setWsUrl] = useState(seat.kind === 'remote_ws' ? seat.url : 'ws://127.0.0.1:9001');
  const [pingMsg, setPingMsg] = useState<{ ok: boolean; text: string } | null>(null);

  const label = side === 'black' ? '黑方（先手）' : '白方（后手）';

  const handleSelect = (val: string) => {
    setPingMsg(null);
    if (val === 'human') {
      onChange({ kind: 'human' });
    } else if (val === 'remote_ws') {
      onChange({ kind: 'remote_ws', url: wsUrl });
    } else {
      const [engine, search] = val.split(':') as ['pattern' | 'resnet' | 'heuristic', 'pvs' | 'mcts'];
      onChange({ kind: 'local', engine, search });
    }
  };

  const handlePing = async () => {
    setPingMsg({ ok: true, text: '正在探测...' });
    try {
      const res = await pingRemoteEngine(wsUrl);
      setPingMsg({
        ok: true,
        text: `已连通 ${res.engine}/${res.search} (${res.rttMs.toFixed(0)}ms)`,
      });
      onChange({ kind: 'remote_ws', url: wsUrl });
    } catch (e) {
      setPingMsg({ ok: false, text: e instanceof Error ? e.message : String(e) });
    }
  };

  return (
    <div className="field">
      <label>
        <span>{label}</span>
        <span style={{ fontFamily: 'var(--mono)', fontSize: '10.5px', color: 'var(--text-dim)' }}>
          {side === 'black' ? 'BLACK' : 'WHITE'}
        </span>
      </label>
      <select value={seatToKey(seat)} onChange={(e) => handleSelect(e.target.value)}>
        <option value="human">人类玩家（鼠标点击落子）</option>
        <option value="pattern:pvs" disabled={!models.pattern}>
          Othello-NNUE + PVS/MPC（端侧主力 WASM）{models.pattern ? '' : ' [未加载]'}
        </option>
        <option value="resnet:mcts" disabled={!models.resnet}>
          SE-ResNet + MCTS（端侧神经网络）{models.resnet ? '' : ' [未加载]'}
        </option>
        <option value="heuristic:pvs">Heuristic + PVS（端侧基准）</option>
        <option value="remote_ws">外部 WebSocket JSON 引擎</option>
      </select>

      {seat.kind === 'remote_ws' && (
        <>
          <div className="ws-row">
            <input
              type="text"
              value={wsUrl}
              onChange={(e) => {
                setWsUrl(e.target.value);
                onChange({ kind: 'remote_ws', url: e.target.value });
              }}
              placeholder="ws://127.0.0.1:9001"
            />
            <button type="button" className="btn" onClick={handlePing}>
              Ping
            </button>
          </div>
          {pingMsg && (
            <div className={`ws-status ${pingMsg.ok ? 'ok' : 'err'}`}>{pingMsg.text}</div>
          )}
        </>
      )}
    </div>
  );
};
