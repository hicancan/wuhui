"""One reproducible non-scoring stock Edax exchange on a public synthetic board."""
import argparse
import hashlib
import json
import os
from pathlib import Path
from queue import Queue
import signal
import subprocess
import sys
from threading import Thread
from time import monotonic_ns

if not __package__:
    sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
from tools.goal1_referee import protocol
from tools.goal1_referee.rules import Board


def fixture(case):
    # Pure row-major legal play, no opening suite or real blind boards. No search.
    b, line = Board.initial(), []
    for _ in range({"black": 58, "white": 59, "pass": 18}[case]):
        m = (b.legal_moves() or ("pass",))[0]
        line.append(m)
        b = b.play(m)
    return b, line


def main():
    p = argparse.ArgumentParser(description=__doc__)
    for name in ("bin", "eval", "out"):
        p.add_argument("--" + name, type=Path, required=True)
    p.add_argument("--case", choices=("black", "white", "pass"), default="black")
    p.add_argument("--threads", type=int, choices=(1, 4), default=1)
    a = p.parse_args()
    out = a.out.resolve()
    out.mkdir(parents=True, exist_ok=False)
    b, history = fixture(a.case)
    game = hashlib.sha256(("edax-gtp-unscored-fixture-v1/" + a.case).encode()).hexdigest()[:32]
    frames = Queue()
    argv = [sys.executable, str(Path(__file__).with_name("edax_adapter.py").resolve()),
            "--bin", str(a.bin.resolve()), "--eval", str(a.eval.resolve()), "--audit", str(out)]
    with (out/"adapter.stdout").open("xb", buffering=0) as rx, (out/"adapter.stderr").open("xb", buffering=0) as err, (out/"adapter.stdin").open("xb", buffering=0) as tx:
        child = subprocess.Popen(argv, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=err,
                                 start_new_session=os.name == "posix")
        def collect():
            for line in iter(child.stdout.readline, b""):
                rx.write(line)
                frames.put(line)
            frames.put(b"")
        reader = Thread(target=collect, daemon=True)
        reader.start()
        def exchange(packet):
            tx.write(packet)
            child.stdin.write(packet)
            child.stdin.flush()
            return frames.get(timeout=12)
        verdict = dict(schema="stock-edax-preflight/1", argv=argv, case=a.case, threads=a.threads,
                       scored_games=0, formal_wdl=None, opened_from_standard=True,
                       opening_plies=len(history), opening_passes=history.count("pass"),
                       board=b.obf(), legal=list(b.legal_moves()), adapter_failure=None)
        try:
            protocol.parse_ready(exchange(protocol.encode_hello(game, b.side, 15_000_000_000, a.threads, history)), game)
            verdict["ready_observed"] = True
            t = monotonic_ns()
            # Deliberately non-round, *remaining*, not fresh initial 15 seconds.
            bank = 12_345_678_901
            move = protocol.parse_reply(exchange(protocol.encode_turn(game, 0, b, bank, history)), game, 0)
            after = b.play(move)
            verdict.update(initial_ns=15_000_000_000, supplied_remaining_ns=bank, move=move,
                           legal_reply=True, resulting_obf=after.obf(), roundtrip_ns=monotonic_ns()-t)
            # A legal sample never becomes game evidence, even if it fills a board.
            child.stdin.close(); child.wait(timeout=4); reader.join(timeout=2)
            if child.returncode or frames.get(timeout=1) != b"":
                raise RuntimeError("unclean exit or unsolicited post-reply output")
            verdict["exit_code"] = child.returncode
        except BaseException as e:
            verdict["adapter_failure"] = f"{type(e).__name__}: {e}"
            if child.poll() is None:
                if os.name == "posix":
                    os.killpg(child.pid, signal.SIGKILL)
                elif os.name == "nt":
                    subprocess.run(["taskkill", "/PID", str(child.pid), "/T", "/F"], capture_output=True)
                else:
                    child.kill()
                child.wait(timeout=4)
            reader.join(timeout=2)
            verdict["exit_code"] = child.returncode
            raise
        finally:
            child.stdout.close()
            if not child.stdin.closed:
                child.stdin.close()
            (out/"verdict.json").write_text(json.dumps(verdict, indent=2)+"\n", encoding="utf-8")
    print(json.dumps(verdict))


if __name__ == "__main__":
    main()
