"""Strict neutral official-XOT referee for GTP v2 and Egaroucid console engines.

Drives any pair of engines over pre-verified balanced 8-ply XOT openings (e.g. Matthias Berg's
`openingssmall.txt` or `openingslarge.txt`) in color-swapped pairs with:
- Fresh cold engine processes per game (zero cross-game TT leakage, zero opening book).
- Nanosecond monotonic cumulative decision clocks (`perf_counter_ns`) with hard deadline
  enforcement (no free time, no illegal-move auto-repair).
- Transcript synchronization barriers for Egaroucid console mode and strict framed-GTP
  compatibility for upstream Edax's single literal `*** SEARCH STILL RUNNING ? (0) ***`
  diagnostic line (verified against full `showboard` board & side-to-move equality).
- Paired-opening bootstrap 95% CI, single-game Elo CI, board-only disc diff, and JSONL logs.
"""

from __future__ import annotations

import argparse
import json
import math
import os
import queue
import random
import re
import shlex
import statistics
import subprocess
import threading
import time
from pathlib import Path

from edax_bench import apply_move, init_board, legal_moves

EDAX_WARN_LINE = "*** SEARCH STILL RUNNING ? (0) ***"


class ClockFlag(Exception):
    pass


class IllegalReply(Exception):
    pass


class ProtocolError(Exception):
    pass


def load_xot_openings(path: Path, pairs: int, seed: int, start_pair: int = 0) -> list[list[str]]:
    raw_lines = [ln.strip() for ln in path.read_text(encoding="utf-8").splitlines() if ln.strip()]
    rng = random.Random(seed)
    rng.shuffle(raw_lines)
    chosen = raw_lines[start_pair : start_pair + pairs]
    openings: list[list[str]] = []
    for line in chosen:
        s = line.lower()
        if not re.fullmatch(r"(?:[a-h][1-8])+", s):
            raise ProtocolError(f"invalid XOT opening sequence: {line!r}")
        openings.append([s[i : i + 2] for i in range(0, len(s), 2)])
    return openings


def parse_edax_showboard(text: str) -> tuple[list[list[int]], int]:
    rows = re.findall(r"(?m)^([1-8]) ((?:[.*O-] ){8})\1(?:\s|$)", text)
    if [n for n, _ in rows] != list("12345678"):
        raise ProtocolError(f"unparseable Edax showboard: {text!r}")
    mapping = {"*": 1, "O": -1, "-": 0, ".": 0}
    grid = [[mapping[tok] for tok in row.split()] for _, row in rows]
    turns = re.findall(r"([*O]) to move", text)
    if len(turns) != 1:
        raise ProtocolError(f"unparseable Edax turn in showboard: {turns!r}")
    return grid, 1 if turns[0] == "*" else -1


class EngineDriver:
    """Strict non-blocking stdin/stdout driver for GTP v2 or Egaroucid native console."""

    def __init__(
        self,
        cmd: str,
        mode: str,
        reserve_sec: float = 0.0,
        whole_second_advice: bool = False,
        cwd: Path | None = None,
    ) -> None:
        self.cmd = cmd
        self.mode = mode
        self.is_console = mode == "egaroucid-time"
        self.reserve_ns = int(round(reserve_sec * 1_000_000_000))
        self.whole_second_advice = whole_second_advice
        self.is_edax = False
        self.trans: list[str] = []
        self.warn_events = 0

        argv = [a.strip('"') for a in shlex.split(cmd, posix=False)]
        work_dir = str(cwd) if cwd else str(Path(argv[0]).resolve().parent)
        self.proc = subprocess.Popen(
            argv,
            cwd=work_dir,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            bufsize=0,
        )
        self.q: queue.Queue[tuple[int, str | None]] = queue.Queue()

        def reader() -> None:
            assert self.proc.stdout is not None
            try:
                for raw in self.proc.stdout:
                    self.q.put((time.perf_counter_ns(), raw.decode(errors="replace").rstrip("\r\n")))
            finally:
                self.q.put((time.perf_counter_ns(), None))

        self.thread = threading.Thread(target=reader, daemon=True)
        self.thread.start()

    def _write(self, line: str) -> None:
        assert self.proc.stdin is not None
        try:
            self.proc.stdin.write((line + "\n").encode("utf-8"))
            self.proc.stdin.flush()
        except (BrokenPipeError, OSError) as exc:
            raise ProtocolError(f"engine pipe failed ({self.cmd}): {exc}") from exc

    def _readline(self, deadline_ns: int) -> tuple[int, str]:
        timeout = max(0.0, (deadline_ns - time.perf_counter_ns()) / 1e9)
        try:
            ts, line = self.q.get(timeout=timeout)
        except queue.Empty as exc:
            raise ClockFlag("no reply before deadline") from exc
        if ts >= deadline_ns:
            raise ClockFlag("late reply after deadline")
        if line is None:
            raise ProtocolError(f"unexpected EOF from engine ({self.cmd})")
        return ts, line

    def _gtp(self, command: str, deadline_ns: int | None = None, allow_edax_warn: bool = False) -> tuple[int, str]:
        dl = deadline_ns if deadline_ns is not None else (time.perf_counter_ns() + 15_000_000_000)
        self._write(command)
        lines: list[str] | None = None
        warn_seen = False
        while True:
            ts, line = self._readline(dl)
            stripped = line.strip()
            if allow_edax_warn and lines is None and not warn_seen and stripped == EDAX_WARN_LINE:
                warn_seen = True
                self.warn_events += 1
                continue
            if stripped.startswith("=") and lines is None:
                lines = [stripped[1:].strip()]
            elif stripped.startswith("?"):
                raise ProtocolError(f"GTP error on {command!r}: {stripped!r} ({self.cmd})")
            elif lines is not None:
                if not stripped:
                    return ts, "\n".join(lines).strip()
                lines.append(stripped)
            elif stripped:
                raise ProtocolError(f"unexpected GTP output on {command!r}: {stripped!r} ({self.cmd})")

    def _console_sync(self) -> None:
        self._write("transcript")
        try:
            _, txt = self._readline(time.perf_counter_ns() + 15_000_000_000)
        except ClockFlag as exc:
            raise ProtocolError("console transcript barrier timed out") from exc
        got = txt.strip().lower().replace("ps", "").replace("--", "")
        exp = "".join(m for m in self.trans if m != "pass")
        if got != exp:
            raise ProtocolError(f"console transcript mismatch: got={got!r}, expected={exp!r}")

    def setup(self, opening: list[str], game_sec: float | None) -> None:
        if self.is_console:
            self._write("mode 3")
            self._write("init")
            self._write("clearcache")
            self.trans = []
            b = init_board()
            color = 1
            for mv in opening:
                if not legal_moves(b, color):
                    self._write("play ps")
                    self.trans.append("pass")
                    color = -color
                self._write(f"play {mv}")
                self.trans.append(mv)
                apply_move(b, mv, color)
                color = -color
            self._console_sync()
        else:
            _, name = self._gtp("name")
            self.is_edax = name.strip().lower() == "edax"
            self._gtp("clear_board")
            if game_sec is not None:
                adv_sec = max(1, int(round(game_sec)) - self.reserve_ns // 1_000_000_000)
                self._gtp(f"time_settings {adv_sec} 0 0")
            b = init_board()
            color = 1
            for mv in opening:
                if not legal_moves(b, color):
                    self.play_move(color, "pass")
                    color = -color
                self.play_move(color, mv)
                apply_move(b, mv, color)
                color = -color

    def play_move(self, color: int, mv: str) -> None:
        if self.is_console:
            self._write(f"play {'ps' if mv == 'pass' else mv}")
            self.trans.append(mv)
            self._console_sync()
        else:
            c_str = "b" if color == 1 else "w"
            self._gtp(f"play {c_str} {mv}")

    def verify_edax_board(self, expected_grid: list[list[int]], expected_color: int) -> None:
        if not self.is_edax:
            return
        _, txt = self._gtp("showboard")
        got_grid, got_color = parse_edax_showboard(txt)
        if got_grid != expected_grid or got_color != expected_color:
            raise ProtocolError("Edax showboard verification mismatch after diagnostic warning")

    def genmove(
        self,
        color: int,
        rem_ns: int | None,
        lms: list[str],
    ) -> tuple[str, int, bool]:
        c_str = "b" if color == 1 else "w"
        if rem_ns is not None:
            plan_ns = max(0, rem_ns - self.reserve_ns)
            if self.whole_second_advice:
                sec = plan_ns // 1_000_000_000
                if self.is_console:
                    self._write(f"settime {c_str.upper()} {sec}")
                    self._console_sync()
                plan_ns = sec * 1_000_000_000
            if not self.is_console:
                self._gtp(f"time_left {c_str} {plan_ns / 1e9:.6f} 0")

        t0 = time.perf_counter_ns()
        dl = (t0 + rem_ns) if rem_ns is not None else (t0 + 600_000_000_000)
        warns_before = self.warn_events
        if self.is_console:
            self._write("go")
            t1, raw = self._readline(dl)
            tok = raw.strip().lower().lstrip("> ").strip()
        else:
            t1, raw = self._gtp(f"genmove {c_str}", deadline_ns=dl, allow_edax_warn=self.is_edax)
            tok = raw.strip().lower().split()[-1] if raw.strip() else ""
        elapsed_ns = t1 - t0
        if rem_ns is not None and elapsed_ns >= rem_ns:
            raise ClockFlag(f"reply {tok!r} exceeded remaining {rem_ns / 1e9:.3f}s")
        if tok not in lms:
            raise IllegalReply(f"illegal reply {tok!r} not in {lms} ({self.cmd})")
        if self.is_console:
            self.trans.append(tok)
            self._console_sync()
        return tok, elapsed_ns, (self.warn_events > warns_before)

    def close(self) -> None:
        try:
            if self.proc.poll() is None:
                self._write("exit" if self.is_console else "quit")
                self.proc.wait(timeout=2)
        except Exception:
            pass
        if self.proc.poll() is None:
            self.proc.kill()
            self.proc.wait(timeout=3)
        try:
            if self.proc.stdin:
                self.proc.stdin.close()
            if self.proc.stdout:
                self.proc.stdout.close()
        except Exception:
            pass
        self.thread.join(timeout=1)


def play_one_game(
    a_cmd: str,
    a_mode: str,
    b_cmd: str,
    b_mode: str,
    opening: list[str],
    a_is_black: bool,
    game_sec: float | None,
    reserve_sec: float,
    whole_second_advice: bool,
) -> dict:
    b = init_board()
    color = 1
    for mv in opening:
        if not legal_moves(b, color):
            color = -color
        apply_move(b, mv, color)
        color = -color

    eng_a = EngineDriver(a_cmd, a_mode, reserve_sec, whole_second_advice)
    eng_b = EngineDriver(b_cmd, b_mode, reserve_sec, whole_second_advice)
    used_ns = [0, 0]
    limit_ns = int(round(game_sec * 1_000_000_000)) if game_sec is not None else None
    moves_log: list[dict] = []

    try:
        eng_a.setup(opening, game_sec)
        eng_b.setup(opening, game_sec)
        engines = [eng_a, eng_b]

        while True:
            lms = legal_moves(b, color)
            if not lms:
                if not legal_moves(b, -color):
                    break
                eng_a.play_move(color, "pass")
                eng_b.play_move(color, "pass")
                moves_log.append({"side": "b" if color == 1 else "w", "move": "pass", "forced": True, "ns": 0})
                color = -color
                continue

            turn_idx = 0 if ((color == 1) == a_is_black) else 1
            if len(lms) == 1:
                mv = lms[0]
                eng_a.play_move(color, mv)
                eng_b.play_move(color, mv)
                apply_move(b, mv, color)
                moves_log.append({"side": "b" if color == 1 else "w", "move": mv, "forced": True, "ns": 0})
                color = -color
                continue

            rem_ns = (limit_ns - used_ns[turn_idx]) if limit_ns is not None else None
            try:
                if rem_ns is not None and rem_ns <= 0:
                    raise ClockFlag("clock already exhausted")
                mv, dt_ns, warned = engines[turn_idx].genmove(color, rem_ns, lms)
            except (ClockFlag, IllegalReply) as exc:
                reason = "flag" if isinstance(exc, ClockFlag) else "illegal"
                if reason == "flag" and limit_ns is not None:
                    used_ns[turn_idx] = limit_ns
                return {
                    "opening": "".join(opening),
                    "a_color": "b" if a_is_black else "w",
                    "a_score": float(turn_idx),
                    "a_diff": None,
                    "termination": reason,
                    "offender": "A" if turn_idx == 0 else "B",
                    "detail": str(exc),
                    "clock_used_s": [used_ns[0] / 1e9, used_ns[1] / 1e9],
                    "moves": moves_log,
                }

            used_ns[turn_idx] += dt_ns
            apply_move(b, mv, color)
            if warned:
                engines[turn_idx].verify_edax_board(b, -color)
            engines[1 - turn_idx].play_move(color, mv)
            moves_log.append({"side": "b" if color == 1 else "w", "move": mv, "forced": False, "ns": dt_ns})
            color = -color
    finally:
        eng_a.close()
        eng_b.close()

    bc = sum(cell == 1 for row in b for cell in row)
    wc = sum(cell == -1 for row in b for cell in row)
    empty = 64 - bc - wc
    diff_black = bc - wc
    if diff_black > 0:
        diff_black += empty
    elif diff_black < 0:
        diff_black -= empty
    diff_a = diff_black if a_is_black else -diff_black
    a_score = 1.0 if diff_a > 0 else (0.0 if diff_a < 0 else 0.5)
    return {
        "opening": "".join(opening),
        "a_color": "b" if a_is_black else "w",
        "a_score": a_score,
        "a_diff": diff_a,
        "termination": "board",
        "offender": None,
        "detail": None,
        "clock_used_s": [used_ns[0] / 1e9, used_ns[1] / 1e9],
        "moves": moves_log,
    }


def elo_ci(w: int, d: int, l: int) -> tuple[float, float, float]:
    n = max(1, w + d + l)
    p = (w + 0.5 * d) / n
    p_c = min(0.9999, max(0.0001, p))
    elo = -400.0 * math.log10(1.0 / p_c - 1.0)
    var = (w * (1.0 - p) ** 2 + d * (0.5 - p) ** 2 + l * (0.0 - p) ** 2) / n
    se = math.sqrt(max(var, 1e-12) / n)
    p_lo = min(0.9999, max(0.0001, p - 1.96 * se))
    p_hi = min(0.9999, max(0.0001, p + 1.96 * se))
    err = 0.5 * (
        (-400.0 * math.log10(1.0 / p_hi - 1.0)) - (-400.0 * math.log10(1.0 / p_lo - 1.0))
    )
    return p * 100.0, elo, err


def paired_bootstrap_ci(pair_scores: list[float], n_boot: int = 10_000) -> tuple[float, float]:
    if not pair_scores:
        return 0.0, 0.0
    rng = random.Random(283335)
    k = len(pair_scores)
    boot = sorted(sum(rng.choices(pair_scores, k=k)) / k for _ in range(n_boot))
    return boot[int(0.025 * n_boot)] * 100.0, boot[int(0.975 * n_boot)] * 100.0


def main() -> None:
    ap = argparse.ArgumentParser(description="Strict Neutral Official-XOT GTP / Console Referee")
    ap.add_argument("--xot-file", type=Path, required=True)
    ap.add_argument("--a-name", default="EngineA")
    ap.add_argument("--a-cmd", required=True)
    ap.add_argument("--a-mode", choices=["gtp", "egaroucid-time"], default="gtp")
    ap.add_argument("--b-name", default="EngineB")
    ap.add_argument("--b-cmd", required=True)
    ap.add_argument("--b-mode", choices=["gtp", "egaroucid-time"], default="gtp")
    ap.add_argument("--pairs", type=int, default=30)
    ap.add_argument("--start-pair", type=int, default=0)
    ap.add_argument("--seed", type=int, default=57)
    ap.add_argument("--game-sec", type=float, default=None)
    ap.add_argument("--reserve-sec", type=float, default=1.0)
    ap.add_argument("--whole-second-advice", action="store_true")
    ap.add_argument("--out-jsonl", type=Path, default=None)
    args = ap.parse_args()

    openings = load_xot_openings(args.xot_file, args.pairs, args.seed, args.start_pair)
    if args.out_jsonl:
        args.out_jsonl.parent.mkdir(parents=True, exist_ok=True)

    w = d = l = 0
    pw = pd = pl = 0
    board_diffs: list[int] = []
    pair_scores: list[float] = []
    pair_disc_means: list[float] = []
    tot_a_s = 0.0
    tot_b_s = 0.0
    terminations: dict[str, int] = {}
    t0 = time.time()

    for i, op in enumerate(openings, start=1):
        pair_rows: list[dict] = []
        for a_black in (i % 2 == 1, i % 2 == 0):
            row = play_one_game(
                args.a_cmd,
                args.a_mode,
                args.b_cmd,
                args.b_mode,
                op,
                a_black,
                args.game_sec,
                args.reserve_sec if args.game_sec is not None else 0.0,
                args.whole_second_advice,
            )
            row["pair"] = i
            pair_rows.append(row)
            if args.out_jsonl:
                with args.out_jsonl.open("a", encoding="utf-8") as fp:
                    fp.write(json.dumps(row, separators=(",", ":")) + "\n")
                    fp.flush()
                    os.fsync(fp.fileno())

            terminations[row["termination"]] = terminations.get(row["termination"], 0) + 1
            tot_a_s += row["clock_used_s"][0]
            tot_b_s += row["clock_used_s"][1]
            if row["a_score"] == 1.0:
                w += 1
            elif row["a_score"] == 0.0:
                l += 1
            else:
                d += 1
            if row["a_diff"] is not None:
                board_diffs.append(row["a_diff"])

        pair_scores.append(0.5 * (pair_rows[0]["a_score"] + pair_rows[1]["a_score"]))
        if pair_rows[0]["a_diff"] is not None and pair_rows[1]["a_diff"] is not None:
            s2 = pair_rows[0]["a_diff"] + pair_rows[1]["a_diff"]
            pair_disc_means.append(0.5 * s2)
            if s2 > 0:
                pw += 1
            elif s2 < 0:
                pl += 1
            else:
                pd += 1

        if i % 5 == 0 or i == len(openings):
            wr, elo, ci = elo_ci(w, d, l)
            b_lo, b_hi = paired_bootstrap_ci(pair_scores)
            md = statistics.mean(board_diffs) if board_diffs else 0.0
            print(
                f"[pair {i:3d}/{len(openings)}] "
                f"Games: {w}W-{d}D-{l}L ({wr:.1f}%, boot95=[{b_lo:.1f}%, {b_hi:.1f}%], "
                f"board_diff={md:+.2f}d, elo={elo:+.1f}±{ci:.1f}) | terms={terminations}",
                flush=True,
            )

    n_games = w + d + l
    wr, elo, ci = elo_ci(w, d, l)
    b_lo, b_hi = paired_bootstrap_ci(pair_scores)
    mean_d = statistics.mean(board_diffs) if board_diffs else 0.0
    se_p = (
        math.sqrt(statistics.variance(pair_disc_means) / len(pair_disc_means))
        if len(pair_disc_means) > 1
        else 0.0
    )

    print(
        f"\n=== STRICT OFFICIAL XOT RESULT: {args.a_name} vs {args.b_name} "
        f"({n_games} games, seed={args.seed}, game_sec={args.game_sec}) ==="
    )
    print(f"  Games: {w}W - {d}D - {l}L ({wr:.2f}%, paired-boot95=[{b_lo:.2f}%, {b_hi:.2f}%])")
    print(f"  Elo: {elo:+.1f} ± {ci:.1f} (95% CI) | Board Pairs (net discs): {pw}W - {pd}D - {pl}L")
    print(
        f"  Board-Terminal Avg Disc Diff ({len(board_diffs)}/{n_games}): "
        f"{mean_d:+.2f} ± {1.96 * se_p:.2f} | Terminations: {terminations}"
    )
    print(
        f"  Avg Clock Used: {args.a_name}={tot_a_s / max(1, n_games):.2f}s/g vs "
        f"{args.b_name}={tot_b_s / max(1, n_games):.2f}s/g | Wall={time.time() - t0:.1f}s"
    )


if __name__ == "__main__":
    main()
