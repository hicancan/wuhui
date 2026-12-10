"""CLI-level, synthetic-only referee tests. All attempts and pipe logs are retained.

GOAL1_FAULT_EVIDENCE=/path/to/parent, GOAL1_REFEREE=/abs/path/to/referee.py.
Run with: python3 -m unittest discover -s tools/goal1_referee/tests -p test_process.py -v
No network, weights, engine binaries, blind positions or official matches required.
"""
import collections
import datetime as dt
import hashlib
import json
import os
from pathlib import Path
import random
import re
import subprocess
import sys
import tempfile
import time
import unittest

from fixture_player import moves, other, played, start_cells

HERE = Path(__file__).resolve().parent
FIX = HERE / "fixture_player.py"
REFEREE = Path(os.environ.get("GOAL1_REFEREE", HERE.parent / "referee.py")).resolve()


def utc():
    return dt.datetime.now(dt.timezone.utc).isoformat(timespec="milliseconds")


def put(path, obj):
    path.write_text(json.dumps(obj, indent=2, sort_keys=True) + "\n", encoding="utf-8")


def play(cells, side, move):
    choices = moves(cells, side)
    if move == "pass":
        if choices or not moves(cells, other(side)):
            raise ValueError("not a single forced pass")
    else:
        cells = played(cells, side, choices[move])
    return cells, other(side)


def opening_from_seed(seed):
    # Deterministic legal synthetic positions generated before running the SUT.
    rng = random.Random(seed)
    cells, side, seq = start_cells(), "X", []
    while True:
        choices = moves(cells, side)
        if not choices and not moves(cells, other(side)):
            return seq
        m = rng.choice(sorted(choices)) if choices else "pass"
        cells, side = play(cells, side, m)
        seq.append(m)


def array(path):
    return [json.loads(line) for line in path.read_bytes().splitlines()]


class ProcessCases(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        if not REFEREE.is_file():
            raise RuntimeError("missing referee CLI " + str(REFEREE))
        bucket = Path(os.environ.get("GOAL1_FAULT_EVIDENCE", tempfile.gettempdir())).resolve()
        bucket.mkdir(parents=True, exist_ok=True)
        cls.evidence = Path(tempfile.mkdtemp(prefix="referee-fault-", dir=bucket))
        print("raw fault-injection evidence:", cls.evidence, file=sys.stderr, flush=True)
        files = [REFEREE, REFEREE.parent / "rules.py", REFEREE.parent / "protocol.py", FIX,
                 Path(__file__).resolve()]
        put(cls.evidence / "run.json", {"started_utc": utc(), "kind": "synthetic-cli-faults",
            "python": sys.version, "platform": sys.platform, "files": {
                str(f): hashlib.sha256(f.read_bytes()).hexdigest() for f in files if f.is_file()}})

    def attempt(self, label, black="good", white="good", opening=(), clock=2000,
                missing_second_executable=False):
        case = self.evidence / label
        case.mkdir()
        cfg = {"black": [sys.executable, str(FIX), black],
               "white": [sys.executable, str(FIX), white],
               "clock_ms": clock, "setup_ms": 2000, "opening": list(opening)}
        if missing_second_executable:
            absent = case / "nonexistent-white-binary"
            self.assertFalse(absent.exists())
            cfg["white"] = [str(absent)]
        put(case / "config.json", cfg)
        cmd = [sys.executable, str(REFEREE), "--config", str(case / "config.json"),
               "--out", str(case / "attempt")]
        start, tic = utc(), time.monotonic_ns()
        try:
            p = subprocess.run(cmd, cwd=case, capture_output=True, timeout=12, check=False)
        except subprocess.TimeoutExpired as error:
            (case / "referee.stdout").write_bytes(error.stdout or b"")
            (case / "referee.stderr").write_bytes(error.stderr or b"")
            put(case / "invocation.json", {"cmd": cmd, "started_utc": start, "ended_utc": utc(),
                                           "wall_ns": time.monotonic_ns()-tic, "driver_timeout": True})
            self.fail("referee did not finish within 12 s: " + str(case))
        wall, ended = time.monotonic_ns()-tic, utc()
        (case / "referee.stdout").write_bytes(p.stdout)
        (case / "referee.stderr").write_bytes(p.stderr)
        d = case / "attempt"
        fingerprint = {f.name: {"bytes": f.stat().st_size,
                                "sha256": hashlib.sha256(f.read_bytes()).hexdigest()}
                       for f in sorted(d.glob("*")) if f.is_file()}
        leases = []
        if sys.platform.startswith("linux"):
            for seat in ("black", "white"):
                logfile = d / (seat+".stderr.bin")
                for ident in re.finditer(rb"^fixture-identity:(\d+):(\d+)$", logfile.read_bytes() if logfile.is_file() else b"", re.M):
                    pid, born = (n.decode() for n in ident.groups())
                    stat = Path("/proc", pid, "stat")
                    try:
                        live = stat.read_text().rsplit(") ", 1)[1].split()[19] == born
                    except FileNotFoundError:
                        live = False
                    leases.append({"seat": seat, "pid": int(pid), "start_ticks": born,
                                   "still_present_after_referee_exit": live})
        put(case / "invocation.json", {"cmd": cmd, "started_utc": start, "ended_utc": ended, "process_ownership": leases,
                                       "wall_ns": wall, "exit_code": p.returncode, "files": fingerprint})
        self.assertFalse(any(x["still_present_after_referee_exit"] for x in leases), leases)
        self.assertTrue((d / "result.json").is_file(), str(case) + " stderr=" + repr(p.stderr))
        result = json.loads((d / "result.json").read_bytes())
        self.assertEqual(p.returncode, 0 if result.get("status") == "natural" else 2, str(case))
        self.assertTrue(array(d / "events.jsonl"), "event log missing/empty")
        return d, result

    def non_natural(self, label, mode, expected, *, marker=None, white_fault=False, clock=2000):
        d, result = self.attempt(label, **({"white": mode} if white_fault else {"black": mode}), clock=clock)
        self.assertIn(result["status"], (expected,) if isinstance(expected, str) else expected, result)
        self.assertFalse(result["formal_eligible"], "dummy seats must not enter formal WDL")
        self.assertIn("wdl", result)
        self.assertIsNone(result["wdl"], result)
        self.assertFalse((d / "terminal.json").exists(), str(d))
        color = "white" if white_fault else "black"
        self.assertEqual(result["offender"], color, result)
        self.assertIn(("fixture-seat:" + mode).encode(), (d / (color+".stderr.bin")).read_bytes())
        if marker is not None:
            self.assertIn(marker, (d / (color+".stdout.bin")).read_bytes())
        return result

    def natural_replayed(self, label, opening=(), black="good", white="good"):
        d, result = self.attempt(label, black, white, opening)
        self.assertEqual(result["status"], "natural", result)
        cells, who = start_cells(), "X"
        for move in opening:
            cells, who = play(cells, who, move)
        turns, replies = {}, {}
        for side, name in (("X", "black"), ("O", "white")):
            ins = array(d / (name + ".stdin.bin"))
            outs = array(d / (name + ".stdout.bin"))
            turns[side] = collections.deque(v for v in ins if v.get("op") == "turn")
            replies[side] = collections.deque(v for v in outs if v.get("op") == "move")
            self.assertEqual(len(turns[side]), len(replies[side]))
        n = 0
        while True:
            legal = moves(cells, who)
            if not legal and not moves(cells, other(who)):
                break
            obf = cells+" "+who
            if not legal and (not turns[who] or turns[who][0]["obf"] != obf):
                cells, who = play(cells, who, "pass")  # adjudicator may synthesize forced passes
                continue
            self.assertTrue(turns[who], ("missing turn", who, obf))
            req, ans = turns[who].popleft(), replies[who].popleft()
            self.assertEqual(req["obf"], obf)
            self.assertEqual((req["game"], req["seq"]), (ans["game"], ans["seq"]))
            cells, who = play(cells, who, ans["move"])
            n += 1
        self.assertFalse(any(turns.values()) or any(replies.values()), "extra turn after terminal")
        self.assertEqual(result["discs"], [cells.count("X"), cells.count("O")])
        self.assertEqual(result["final_obf"], cells+" "+who)
        self.assertFalse(result["formal_eligible"], "dummy seats must not enter formal WDL")
        disc_diff = cells.count("X") - cells.count("O")
        self.assertEqual(result["wdl"], "D" if disc_diff == 0 else "B" if disc_diff > 0 else "W")
        return n, (cells.count("X"), cells.count("O"), cells.count("-"))

    def test_exit_0_is_neither_timeout_nor_a_game(self):
        self.non_natural("exit0", "exit-0", "abnormal_exit")

    def test_exit_nonzero_white(self):
        self.non_natural("exit7-white", "exit-7", "abnormal_exit", white_fault=True)

    @unittest.skipUnless(os.name == "posix", "POSIX signal outcome only")
    def test_signal(self):
        self.non_natural("signal", "sigterm", "abnormal_exit")

    def test_silent_living_seat(self):
        self.non_natural("stall", "stall", "timeout", clock=400)

    def test_live_eof_is_not_late_move(self):
        self.non_natural("live-eof", "silent-eof-alive", "protocol_error")

    def test_stderr_is_not_move(self):
        self.non_natural("stderr-only", "stderr-only", "timeout", clock=400)

    def test_partial_line_is_not_a_response(self):
        self.non_natural("partial-live", "fragment-stall", "timeout", marker=b'{"v":1,"op":"move",', clock=400)

    def test_partial_line_then_exit(self):
        self.non_natural("partial-exit", "truncated-exit", ("abnormal_exit", "protocol_error"),
                         marker=b'{"v":1,"op":"move",')

    def test_buffered_move_before_early_exit(self):
        self.non_natural("buffered-exit", "buffered-exit", "abnormal_exit", marker=b'"op":"move"')

    def test_bad_json(self):
        self.non_natural("garbled", "garbled", "protocol_error", marker=b'that is not JSON\n')

    def test_duplicate_answer(self):
        self.non_natural("duplicate-line", "duplicate", "protocol_error")

    def test_line_bound(self):
        self.non_natural("overlong", "too-long", "protocol_error", marker=b" " * 4096)

    def test_seq(self):
        self.non_natural("cross-ply", "wrong-seq", "protocol_error")

    def test_game(self):
        self.non_natural("cross-game", "wrong-game", "protocol_error")

    def test_illegal_move(self):
        self.non_natural("illegal-square", "illegal", "illegal_move")

    def test_voluntary_pass(self):
        self.non_natural("voluntary-pass", "bad-pass", "illegal_move")

    def test_wrong_ready(self):
        self.non_natural("wrong-ready", "wrong-ready", ("setup_error", "protocol_error"))

    def test_broken_start_is_unscored(self):
        self.non_natural("early-eof", "early-eof", ("setup_error", "abnormal_exit"))

    def test_second_executable_missing_reaps_first(self):
        d, result = self.attempt("spawn2-missing", missing_second_executable=True)
        self.assertEqual((result["status"], result["offender"], result["wdl"]),
                         ("setup_error", "white", None), result)
        self.assertFalse(result["formal_eligible"])
        self.assertFalse((d / "terminal.json").exists())
        events = array(d / "events.jsonl")
        black = [x["pid"] for x in events if x.get("event") == "spawn" and x["color"] == "black"]
        self.assertEqual(len(black), 1, events)
        self.assertFalse(any(x.get("event") == "spawn" and x["color"] == "white" for x in events))
        self.assertTrue(any(x.get("event") == "close" and x["color"] == "black" and
                            isinstance(x.get("exit_code"), int) for x in events))
        if sys.platform.startswith("linux"):
            self.assertFalse(Path("/proc", str(black[0]), "stat").exists(),
                             "spawned first seat still alive/zombie after failed second spawn")

    def test_input_broken_before_terminal_is_not_score(self):
        # The seat cannot receive its *next genuine turn*; still not a completed game.
        self.non_natural("preterminal-write-error", "break-final-input", "protocol_error")

    def test_terminal_loser_pipe_cannot_erase_completed_game(self):
        # Oracle seed 0 has exactly two forced placements after the opening:
        # black h1 (the losing seat), white a5 (winning), raw discs black 12, white 52.
        # Losing seat closes only its READ pipe and remains alive until white sees final.
        hist = opening_from_seed(0)
        self.assertEqual(hist[-2:], ["h1", "a5"])
        n, counts = self.natural_replayed("postterminal-write-error", hist[:-2],
                                           black="break-final-input", white="witness-final")
        self.assertEqual((n, counts), (2, (12, 52, 0)))
        case = self.evidence / "postterminal-write-error"
        d = case / "attempt"
        terminal = json.loads((d / "terminal.json").read_bytes())
        result = json.loads((d / "result.json").read_bytes())
        self.assertEqual(terminal["wdl"], "W")
        self.assertEqual(result["wdl"], "W")
        self.assertEqual(result["history"], hist)
        self.assertFalse(result["formal_eligible"])
        notice = json.loads((case / "fixture-winner-received-final").read_bytes())
        self.assertEqual((notice["op"], notice["history"], notice["obf"]),
                         ("final", hist, result["final_obf"]))
        events = array(d / "events.jsonl")
        status = next(i for i,x in enumerate(events) if x.get("event") == "terminal_frozen")
        broken = next(i for i,x in enumerate(events)
                      if x.get("event") == "io" and x.get("kind") == "write_error" and x.get("color") == "black")
        self.assertLess(status, broken, "postterminal notification failure must be separate")
        self.assertTrue(any(x[:2] == ["black", "write_error"] for x in result["cleanup_observations"]),
                        result["cleanup_observations"])

    def test_same_batch_duplicate_cannot_score_final_move(self):
        history = opening_from_seed(0)
        d, result = self.attempt("pre-freeze-atomic", opening=history[:-1],
                                 white="duplicate-atomic")
        self.assertEqual((result["status"], result["offender"], result["wdl"]),
                         ("protocol_error", "white", None), result)
        self.assertFalse((d / "terminal.json").exists())
        self.assertEqual(len([x for x in array(d / "white.stdout.bin") if x["op"] == "move"]), 2)
        events = array(d / "events.jsonl")
        moves = [x for x in events if x.get("event") == "io" and x.get("kind") == "line"
                 and x.get("color") == "white"][1:]
        self.assertEqual(len(moves), 2)
        self.assertEqual((moves[0]["at_ns"], moves[0]["capture_batch"]),
                         (moves[1]["at_ns"], moves[1]["capture_batch"]))

    def test_natural_full_game_both_streams(self):
        n, counts = self.natural_replayed("natural-full", black="fragment-ok")
        self.assertGreaterEqual(n, 59)
        self.assertEqual(sum(counts), 64)

    def test_natural_controls(self):
        # 116 ends with one empty square, both sides immobile after a compulsory pass.
        # Minus one move forces a genuine turn at the CLI, not a terminal opening shortcut.
        for seed, want in [(0, (12,52,0)), (3,(44,20,0)), (14,(32,32,0)), (116,(25,38,1))]:
            with self.subTest(seed=seed):
                history = opening_from_seed(seed)
                opening = history[:-2] if seed == 116 else history[:-1]
                n, counts = self.natural_replayed("natural-"+str(seed), opening)
                self.assertGreater(n, 0)
                self.assertEqual(counts, want)


if __name__ == "__main__":
    unittest.main(verbosity=2)
