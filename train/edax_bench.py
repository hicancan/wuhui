"""Paired XOT tournament: AlphaOthello (over real Open Othello WebSocket JSON) vs Edax 4.7 (over GTP).

Simultaneously stress-tests:
1. True third-party Elo against Edax 4.7 (book=off) across multiple depth levels;
2. Real-time Open Othello WS/1 JSON interoperability over hundreds of full games.
"""

from __future__ import annotations

import argparse
import asyncio
import json
import math
import random
import subprocess
import sys
import time
from pathlib import Path

import websockets

ROOT = Path(__file__).resolve().parent.parent


class EdaxGtp:
    def __init__(self, edax_exe: Path, level: int):
        self.proc = subprocess.Popen(
            [
                str(edax_exe),
                "-gtp",
                "-l",
                str(level),
                "-book-usage",
                "off",
                "-eval-file",
                str(edax_exe.parent / "data" / "eval.dat"),
            ],
            cwd=str(edax_exe.parent),
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            text=True,
            bufsize=1,
        )

    def cmd(self, line: str) -> str:
        assert self.proc.stdin and self.proc.stdout
        self.proc.stdin.write(line + "\n")
        self.proc.stdin.flush()
        out = []
        while True:
            ln = self.proc.stdout.readline()
            if not ln:
                break
            s = ln.strip()
            if s == "":
                if out:
                    break
                continue
            out.append(s)
        joined = " ".join(out)
        if joined.startswith("="):
            return joined[1:].strip()
        raise RuntimeError(f"Edax GTP error on `{line}`: {joined}")

    def close(self) -> None:
        try:
            self.cmd("quit")
        except Exception:
            pass
        try:
            self.proc.wait(timeout=3)
        except Exception:
            self.proc.kill()


# Pure Python reference Othello board solely for driving the external tournament harness
DIRS = [(-1, -1), (-1, 0), (-1, 1), (0, -1), (0, 1), (1, -1), (1, 0), (1, 1)]


def init_board() -> list[list[int]]:
    b = [[0] * 8 for _ in range(8)]
    b[3][3] = -1
    b[4][4] = -1
    b[3][4] = 1
    b[4][3] = 1
    return b


def flips_for(b: list[list[int]], r: int, c: int, color: int) -> list[tuple[int, int]]:
    if b[r][c] != 0:
        return []
    res = []
    for dr, dc in DIRS:
        nr, nc = r + dr, c + dc
        line = []
        while 0 <= nr < 8 and 0 <= nc < 8 and b[nr][nc] == -color:
            line.append((nr, nc))
            nr += dr
            nc += dc
        if line and 0 <= nr < 8 and 0 <= nc < 8 and b[nr][nc] == color:
            res.extend(line)
    return res


def legal_moves(b: list[list[int]], color: int) -> list[str]:
    out = []
    for r in range(8):
        for c in range(8):
            if flips_for(b, r, c, color):
                out.append(f"{chr(97 + c)}{r + 1}")
    return out


def apply_move(b: list[list[int]], mv: str, color: int) -> None:
    if mv.lower() in ("pass", "ps", "--"):
        return
    c = ord(mv[0].lower()) - 97
    r = int(mv[1]) - 1
    fl = flips_for(b, r, c, color)
    if not fl:
        raise ValueError(f"illegal move {mv} for color {color}")
    b[r][c] = color
    for fr, fc in fl:
        b[fr][fc] = color


def generate_openings(count: int, seed: int = 2026) -> list[list[str]]:
    rng = random.Random(seed)
    seen = set()
    openings = []
    while len(openings) < count:
        b = init_board()
        color = 1
        seq = []
        ok = True
        for _ in range(8):
            lms = legal_moves(b, color)
            if not lms:
                ok = False
                break
            mv = rng.choice(lms)
            apply_move(b, mv, color)
            seq.append(mv)
            color = -color
        key = tuple(tuple(row) for row in b)
        if ok and key not in seen:
            seen.add(key)
            openings.append(seq)
    return openings


async def play_one_game(
    ws,
    edax: EdaxGtp,
    opening: list[str],
    ours_is_black: bool,
    budget_ms: int,
) -> int:
    """Return final disc diff (with empties to winner) from our engine's perspective."""
    b = init_board()
    edax.cmd("clear_board")
    color = 1  # 1 = black, -1 = white

    for mv in opening:
        apply_move(b, mv, color)
        edax.cmd(f"play {'b' if color == 1 else 'w'} {mv}")
        color = -color

    while True:
        lms = legal_moves(b, color)
        if not lms:
            if not legal_moves(b, -color):
                break
            # Pass turn
            edax.cmd(f"play {'b' if color == 1 else 'w'} pass")
            color = -color
            continue

        is_ours = (color == 1) == ours_is_black
        c_str = "b" if color == 1 else "w"
        if is_ours:
            req = {
                "type": "think",
                "id": "edax-bench",
                "board": b,
                "turn": "black" if color == 1 else "white",
                "legal_moves": lms,
                "budget": {"max_time_ms": budget_ms, "analyze_all_moves": False},
            }
            await ws.send(json.dumps(req))
            resp = json.loads(await ws.recv())
            if resp.get("type") != "move":
                raise RuntimeError(f"WS engine error: {resp}")
            mv = resp["move"].lower()
            apply_move(b, mv, color)
            edax.cmd(f"play {c_str} {mv}")
        else:
            mv = edax.cmd(f"genmove {c_str}").lower()
            if mv != "pass":
                apply_move(b, mv, color)
        color = -color

    bc = sum(cell == 1 for row in b for cell in row)
    wc = sum(cell == -1 for row in b for cell in row)
    empty = 64 - bc - wc
    diff_black = bc - wc
    if diff_black > 0:
        diff_black += empty
    elif diff_black < 0:
        diff_black -= empty
    return diff_black if ours_is_black else -diff_black


async def run_match(args) -> None:
    openings = generate_openings(args.openings, args.seed)
    ws_cmd = [
        str(ROOT / "target" / "release" / "alpha-othello.exe"),
        "serve",
        "--bind",
        f"127.0.0.1:{args.port}",
        "--engine",
        args.engine,
        "--search",
        args.search,
        "--tt-mb",
        "64",
    ]
    if args.weights:
        ws_cmd += ["--weights", str(args.weights)]

    srv = subprocess.Popen(ws_cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    edax = EdaxGtp(Path(args.edax), args.edax_level)
    try:
        await asyncio.sleep(0.6)
        async with websockets.connect(f"ws://127.0.0.1:{args.port}", max_size=4 * 1024 * 1024) as ws:
            await ws.send(json.dumps({"type": "ping"}))
            pong = json.loads(await ws.recv())
            assert pong["type"] == "pong", f"unexpected pong: {pong}"

            wins = draws = losses = 0
            disc_sum = 0
            t0 = time.time()
            for idx, op in enumerate(openings):
                for ours_black in (True, False):
                    diff = await play_one_game(ws, edax, op, ours_black, args.time_ms)
                    disc_sum += diff
                    if diff > 0:
                        wins += 1
                    elif diff < 0:
                        losses += 1
                    else:
                        draws += 1
                if (idx + 1) % 5 == 0 or idx + 1 == len(openings):
                    print(
                        f"  [Edax L{args.edax_level:02d}] {idx+1:2d}/{len(openings)} pairs -> "
                        f"{wins}W-{draws}D-{losses}L ({time.time() - t0:.1f}s)",
                        flush=True,
                    )

            games = wins + draws + losses
            score = (wins + 0.5 * draws) / games
            clamped = max(0.001, min(0.999, score))
            elo = -400.0 * math.log10((1.0 / clamped) - 1.0)
            print(
                f"RESULT {args.engine}/{args.search} ({args.time_ms}ms) vs Edax 4.7 L{args.edax_level} (book=off): "
                f"{wins}W-{draws}D-{losses}L ({score*100:.1f}%) | avg_diff={disc_sum/games:+.2f} | Elo={elo:+.1f}",
                flush=True,
            )
    finally:
        edax.close()
        srv.terminate()
        try:
            srv.wait(timeout=3)
        except Exception:
            srv.kill()


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--edax", default=r"D:\Temp\antigravity\edax\bin\edax.exe")
    ap.add_argument("--engine", default="pattern")
    ap.add_argument("--search", default="pvs")
    ap.add_argument("--weights", default=str(ROOT / "weights" / "pattern.bin"))
    ap.add_argument("--edax-level", type=int, default=6)
    ap.add_argument("--openings", type=int, default=20)
    ap.add_argument("--time-ms", type=int, default=250)
    ap.add_argument("--port", type=int, default=9011)
    ap.add_argument("--seed", type=int, default=2026)
    args = ap.parse_args()
    asyncio.run(run_match(args))


if __name__ == "__main__":
    main()
