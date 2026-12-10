import React, { useState } from 'react';
import type { Level, Seat, Side } from '../types';
import { pingRemoteEngine } from '../ws/remoteSeat';

interface SeatSelectorProps {
  side: Side;
  seat: Seat;
  onChange: (seat: Seat) => void;
}

const LEVELS: [Level, string][] = [
  ['novice', '入门（1 层）'],
  ['casual', '休闲（4 层）'],
  ['club', '棋社（8 层）'],
  ['expert', '高手（14 层）'],
  ['master', '大师（21 层）'],
];

export const SeatSelector: React.FC<SeatSelectorProps> = ({ side, seat, onChange }) => {
  const [wsUrl, setWsUrl] = useState(seat.kind === 'remote' ? seat.url : 'ws://127.0.0.1:9001');
  const [pingMsg, setPingMsg] = useState<{ ok: boolean; text: string } | null>(null);

  const label = side === 'black' ? '黑方（先手）' : '白方（后手）';

  const handleSelect = (val: string) => {
    setPingMsg(null);
    if (val === 'human') {
      onChange({ kind: 'human' });
    } else if (val === 'remote') {
      onChange({ kind: 'remote', url: wsUrl });
    } else {
      onChange({ kind: 'verum', level: 'club' });
    }
  };

  const handlePing = async () => {
    setPingMsg({ ok: true, text: '正在探测...' });
    try {
      const res = await pingRemoteEngine(wsUrl);
      setPingMsg({
        ok: true,
        text: `已连通 ${res.protocol} (${res.rttMs.toFixed(0)}ms)`,
      });
      onChange({ kind: 'remote', url: wsUrl });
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
      <select value={seat.kind} onChange={(e) => handleSelect(e.target.value)}>
        <option value="human">人类玩家（鼠标点击落子）</option>
        <option value="verum">Verum 本地引擎（端侧 WASM）</option>
        <option value="remote">外部 WebSocket JSON 引擎</option>
      </select>

      {seat.kind === 'verum' && (
        <select value={seat.level} onChange={(e) => onChange({ kind: 'verum', level: e.target.value as Level })}>
          {LEVELS.map(([level, label]) => (
            <option key={level} value={level}>
              {label}
            </option>
          ))}
        </select>
      )}

      {seat.kind === 'remote' && (
        <>
          <div className="ws-row">
            <input
              type="text"
              value={wsUrl}
              onChange={(e) => {
                setWsUrl(e.target.value);
                onChange({ kind: 'remote', url: e.target.value });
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
