"""Fair equal-clock paired XOT benchmark harness against Egaroucid for Console (`-nobook`).

Both engines receive the exact same sudden-death game clock (`--game-sec` seconds per player per game),
the same thread count (`--threads`), and zero opening book (`-nobook`), playing color-swapped pairs
from identical balanced 8-ply XOT openings.
"""

from __future__ import annotations

import argparse
import asyncio
import json
import math
import subprocess
import time
from pathlib import Path

import websockets

from edax_bench import apply_move, generate_openings, init_board, legal_moves

ROOT = Path(__file__).resolve().parent.parent


def board_to_egaroucid(b: list[list[int]], color: int) -> str:
    mp = {1: "B", -1: "W", 0: "-"}
    cells = "".join(mp[b[r][c]] for r in range(8) for c in range(8))
    return f"{cells} {'B' if color == 1 else 'W'}"


class EgaroucidConsole:
    """Persistent stdin/stdout driver for `Egaroucid_for_Console` in quiet sudden-death mode."""

    def __init__(self, exe: Path, threads: int, game_sec: int, hash_level: int = 23) -> None:
        cmd = [
            str(exe),
            "-nobook",
            "-q",
            "-noboard",
            "-noautopass",
            "-t",
            str(threads),
            "-hash",
            str(hash_level),
            "-time",
            str(game_sec),
        ]
        self.proc = subprocess.Popen(
            cmd,
            cwd=str(exe.parent),
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            text=True,
            bufsize=1,
        )

    def send(self, line: str) -> None:
        assert self.proc.stdin is not None
        self.proc.stdin.write(line + "\n")
        self.proc.stdin.flush()

    def new_game(self, opening: list[str]) -> None:
        self.send("init")
        self.send("clearcache")
        self.send("mode 3")
        for mv in opening:
            self.send(f"play {mv}")

    def play_move(self, mv: str) -> None:
        self.send(f"play {mv}")

    def go(self, lms: list[str]) -> tuple[str, float]:
        assert self.proc.stdout is not None
        t0 = time.perf_counter()
        self.send("go")
        while True:
            line = self.proc.stdout.readline()
            if not line:
                raise RuntimeError("Egaroucid process exited unexpectedly")
            tok = line.strip().lower().lstrip("> ").strip()
            if not tok:
                continue
            dt = (time.perf_counter() - t0) * 1000.0
            if tok in lms:
                return tok, dt
            if tok in ("ps", "pass"):
                return "pass", dt
            if tok == "**":
                fallback = lms[0]
                self.play_move(fallback)
                return fallback, dt

    def close(self) -> None:
        try:
            self.send("exit")
            self.proc.wait(timeout=3)
        except Exception:
            self.proc.kill()


def allocate_budget_ms(rem_ms: float, empties: int, n_legal: int, solved_exact: bool) -> int:
    if n_legal <= 1:
        return 15
    avail = max(30.0, rem_ms - 180.0)
    if solved_exact:
        return int(min(avail, 600.0))
    if 21 <= empties <= 27:
        return int(min(avail * 0.48, 3400.0))
    rem_my_moves = max(2.2, (empties - 21.0) / 2.0 + 1.4)
    return int(max(35.0, min(avail / rem_my_moves, avail * 0.30)))


async def play_one_game(
    port: int,
    ega: EgaroucidConsole,
    opening: list[str],
    ours_is_black: bool,
    game_sec: int,
) -> tuple[int, float, float]:
    """Return `(disc_diff_ours, our_used_ms, ega_used_ms)` with symmetric fresh TT & native ms clocks."""
    b = init_board()
    color = 1
    for mv in opening:
        apply_move(b, mv, color)
        color = -color

    ega.new_game(opening)
    our_rem_ms = float(game_sec * 1000)
    our_used_ms = 0.0
    ega_used_ms = 0.0
    solved_exact = False

    async with websockets.connect(f"ws://127.0.0.1:{port}", max_size=4 * 1024 * 1024) as ws:
        while True:
            lms = legal_moves(b, color)
            if not lms:
                if not legal_moves(b, -color):
                    break
                ega.play_move("ps")
                color = -color
                continue

            is_ours = (color == 1) == ours_is_black
            if is_ours:
                empties = sum(cell == 0 for row in b for cell in row)
                budget_ms = allocate_budget_ms(our_rem_ms, empties, len(lms), solved_exact)
                t0 = time.perf_counter()
                req = {
                    "type": "think",
                    "id": "ega-bench",
                    "board": b,
                    "turn": "black" if color == 1 else "white",
                    "legal_moves": lms,
                    "budget": {"max_time_ms": budget_ms, "analyze_all_moves": False},
                }
                await ws.send(json.dumps(req))
                resp = json.loads(await ws.recv())
                dt = (time.perf_counter() - t0) * 1000.0
                our_used_ms += dt
                our_rem_ms = max(20.0, our_rem_ms - dt)
                if resp.get("type") != "move":
                    raise RuntimeError(f"WS engine error: {resp}")
                if resp.get("certainty") == "exact":
                    solved_exact = True
                mv = resp["move"].lower()
                if mv not in lms:
                    raise RuntimeError(f"Our engine returned illegal move {mv} not in {lms}")
                apply_move(b, mv, color)
                ega.play_move(mv)
            else:
                if len(lms) == 1:
                    mv, dt = lms[0], 0.0
                    ega.play_move(mv)
                else:
                    mv, dt = ega.go(lms)
                ega_used_ms += dt
                if mv != "pass":
                    if mv not in lms:
                        raise RuntimeError(f"Egaroucid returned illegal move {mv} not in {lms}")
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
    diff = diff_black if ours_is_black else -diff_black
    return diff, our_used_ms, ega_used_ms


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
        str(args.tt_mb),
        "--threads",
        str(args.threads),
    ]
    if args.weights:
        ws_cmd += ["--weights", str(args.weights)]

    srv = subprocess.Popen(ws_cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    ega = EgaroucidConsole(Path(args.egaroucid), args.threads, args.game_sec, args.ega_hash)
    opp_label = f"Egaroucid 7.8.2 ({args.game_sec}s/game x{args.threads}T)"
    try:
        await asyncio.sleep(0.8)
        async with websockets.connect(f"ws://127.0.0.1:{args.port}", max_size=4 * 1024 * 1024) as ws:
            await ws.send(json.dumps({"type": "ping"}))
            pong = json.loads(await ws.recv())
            assert pong["type"] == "pong", f"unexpected pong: {pong}"

        wins = draws = losses = 0
        disc_sum = 0
        pair_means = []
        tot_our_ms = 0.0
        tot_ega_ms = 0.0
        t0 = time.time()

        for idx, op in enumerate(openings[args.start_pair :], start=args.start_pair):
            diffs = []
            p_our = 0.0
            p_ega = 0.0
            for ours_black in (True, False):
                diff, o_ms, e_ms = await play_one_game(args.port, ega, op, ours_black, args.game_sec)
                diffs.append(diff)
                p_our += o_ms
                p_ega += e_ms
                tot_our_ms += o_ms
                tot_ega_ms += e_ms
                disc_sum += diff
                if diff > 0:
                    wins += 1
                elif diff < 0:
                    losses += 1
                else:
                    draws += 1
            pair_means.append(0.5 * (diffs[0] + diffs[1]))
            played_pairs = len(pair_means)
            print(
                f"  [{opp_label}] pair {idx+1:2d}/{len(openings)}: B={diffs[0]:+3d}, W={diffs[1]:+3d} "
                f"-> {wins}W-{draws}D-{losses}L | avg_diff={disc_sum/(2*played_pairs):+.2f} "
                f"| clock ours={p_our/2000:.1f}s ega={p_ega/2000:.1f}s ({time.time() - t0:.1f}s)",
                flush=True,
            )

        games = wins + draws + losses
        score = (wins + 0.5 * draws) / games
        clamped = max(0.001, min(0.999, score))
        elo = -400.0 * math.log10((1.0 / clamped) - 1.0)
        mean_d = disc_sum / games
        se_d = (
            math.sqrt(sum((x - mean_d) ** 2 for x in pair_means) / (len(pair_means) * (len(pair_means) - 1)))
            if len(pair_means) > 1
            else 0.0
        )
        print(
            f"RESULT {args.engine}/{args.search} ({args.game_sec}s/game x{args.threads}T) vs {opp_label} (book=off): "
            f"{wins}W-{draws}D-{losses}L ({score*100:.1f}%) | avg_diff={mean_d:+.2f} ± {1.96*se_d:.2f} (95% CI) | "
            f"Elo={elo:+.1f} | avg_clock ours={tot_our_ms/(1000*games):.1f}s ega={tot_ega_ms/(1000*games):.1f}s",
            flush=True,
        )
    finally:
        ega.close()
        srv.terminate()
        try:
            srv.wait(timeout=3)
        except Exception:
            srv.kill()


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--egaroucid", default="egaroucid")
    ap.add_argument("--engine", default="pattern")
    ap.add_argument("--search", default="pvs")
    ap.add_argument("--weights", default=str(ROOT / "weights" / "pattern.bin"))
    ap.add_argument("--threads", type=int, default=12)
    ap.add_argument("--game-sec", type=int, default=15)
    ap.add_argument("--tt-mb", type=int, default=128)
    ap.add_argument("--ega-hash", type=int, default=23)
    ap.add_argument("--openings", type=int, default=10)
    ap.add_argument("--start-pair", type=int, default=0)
    ap.add_argument("--port", type=int, default=9061)
    ap.add_argument("--seed", type=int, default=2026)
    args = ap.parse_args()
    asyncio.run(run_match(args))


if __name__ == "__main__":
    main()
