"""Minimal 50-line external WebSocket opponent implementing Open Othello WS/1.

Demonstrates cross-language interoperability: any classmate, teacher script, or
custom Python/Java/C++ engine can connect to AlphaOthello over WebSocket + JSON
with zero coupling to the Rust core or frontend.

Usage:
    uv run --with websockets python examples/external_ws_player.py --port 9002
Then select "WebSocket (ws://127.0.0.1:9002)" for either Black or White in the UI!
"""

from __future__ import annotations

import argparse
import asyncio
import json

import websockets

CORNER_BONUS = {
    "a1": 100, "h1": 100, "a8": 100, "h8": 100,
    "b2": -40, "g2": -40, "b7": -40, "g7": -40,
    "b1": -15, "a2": -15, "g1": -15, "h2": -15,
    "a7": -15, "b8": -15, "g8": -15, "h7": -15,
}


async def handle(ws):
    async for raw in ws:
        msg = json.loads(raw)
        if msg.get("type") == "ping":
            await ws.send(json.dumps({
                "type": "pong",
                "protocol": "open-othello-ws/1",
                "engine": "python-corner-demo",
                "search": "greedy",
            }))
        elif msg.get("type") == "think":
            legal = msg.get("legal_moves") or ["pass"]
            best = max(legal, key=lambda m: CORNER_BONUS.get(m, 0))
            row = ord(best[1]) - ord("1") if len(best) == 2 else None
            col = ord(best[0]) - ord("a") if len(best) == 2 else None
            await ws.send(json.dumps({
                "type": "move",
                "id": msg.get("id", ""),
                "move": best,
                "row": row,
                "col": col,
                "score": CORNER_BONUS.get(best, 0) * 10,
                "certainty": "heuristic",
                "depth": 1,
                "nodes": len(legal),
                "elapsed_ms": 0.2,
                "pv": [best],
            }))


async def main(host: str, port: int):
    async with websockets.serve(handle, host, port):
        print(f"Python external WebSocket opponent listening on ws://{host}:{port}")
        await asyncio.Future()


if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    ap.add_argument("--host", default="127.0.0.1")
    ap.add_argument("--port", type=int, default=9002)
    args = ap.parse_args()
    asyncio.run(main(args.host, args.port))
