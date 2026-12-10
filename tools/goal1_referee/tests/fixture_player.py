"""Synthetic process-test seat. No engine, effects limited to its own stdio/lifetime."""
import json
import os
from pathlib import Path
import signal
import sys
import time

DIRS = [(dy, dx) for dy in (-1, 0, 1) for dx in (-1, 0, 1) if dx or dy]


def start_cells():
    # Independent scalar row/column implementation for constructing test fixtures.
    cells = list("-" * 64)
    cells[27], cells[28], cells[35], cells[36] = "OXXO"
    return "".join(cells)


def other(stone):
    return "O" if stone == "X" else "X"


def moves(cells, who):
    answer = {}
    for i, cell in enumerate(cells):
        if cell != "-":
            continue
        y, x = divmod(i, 8)
        flipped = []
        for dy, dx in DIRS:
            a, b, ray = y + dy, x + dx, []
            while 0 <= a < 8 and 0 <= b < 8 and cells[8*a+b] == other(who):
                ray.append(8*a+b)
                a, b = a+dy, b+dx
            if ray and 0 <= a < 8 and 0 <= b < 8 and cells[8*a+b] == who:
                flipped.extend(ray)
        if flipped:
            answer[chr(97+x) + str(y+1)] = (i, *flipped)
    return answer


def played(cells, who, indices):
    b = list(cells)
    for i in indices:
        b[i] = who
    return "".join(b)


def emit(obj):
    os.write(1, json.dumps(obj, separators=(",", ":")).encode("ascii") + b"\n")


def run(mode):
    # A durable unique marker verifies the referee records stderr without interpreting it.
    os.write(2, ("fixture-seat:" + mode + "\n").encode("ascii"))
    if sys.platform.startswith("linux"):
        # Distinguish an orphan/zombie from PID reuse after the referee exits.
        born = Path("/proc/self/stat").read_text().rsplit(") ", 1)[1].split()[19]
        os.write(2, f"fixture-identity:{os.getpid()}:{born}\n".encode("ascii"))
    for line in sys.stdin.buffer:
        req = json.loads(line)
        if req["op"] == "hello":
            if mode == "early-eof":
                return 9
            if mode == "wrong-ready":
                emit({"v": 1, "op": "ready", "game": "not-this-game"})
            else:
                emit({"v": 1, "op": "ready", "game": req["game"]})
            continue
        if req["op"] == "final":
            if mode == "witness-final":
                # Only happens after the terminal move was accepted by the actual referee.
                Path("fixture-winner-received-final").write_bytes(line)
            return 0
        if req["op"] != "turn":
            return 82
        reply = {"v": 1, "op": "move", "game": req["game"], "seq": req["seq"]}
        cells, side = req["obf"].split(" ")
        choices = moves(cells, side)
        reply["move"] = next(iter(choices), "pass")
        if mode == "break-final-input":
            # Own last legal reply still succeeds; any subsequent write to *this* seat
            # must fail with a real OS pipe error. Stay alive until the winning peer
            # explicitly observes the referee's post-terminal notification. The marker
            # lives in this unique case directory and never participates in the protocol.
            os.close(0)
            emit(reply)
            deadline = time.monotonic() + 8
            while not Path("fixture-winner-received-final").is_file() and time.monotonic() < deadline:
                time.sleep(0.005)
            return 0
        if mode == "exit-7":
            os._exit(7)
        if mode == "exit-0":
            os._exit(0)
        if mode == "sigterm":
            os.kill(os.getpid(), signal.SIGTERM)
        if mode == "stall":
            # Parent is required to return well before this finishes.
            time.sleep(30)
        elif mode == "silent-eof-alive":
            os.close(1)
            time.sleep(30)
        elif mode == "stderr-only":
            os.write(2, b'{"diagnostic":"not a move"}\n')
            time.sleep(30)
        elif mode == "fragment-stall":
            # Received bytes but no complete LF-delimited line by the deadline.
            os.write(1, b'{"v":1,"op":"move",')
            time.sleep(30)
        elif mode == "truncated-exit":
            os.write(1, b'{"v":1,"op":"move",')
            os._exit(23)
        elif mode == "duplicate-atomic":
            frame = json.dumps(reply).encode("ascii") + b"\n"
            os.write(1, frame + frame)
            continue
        elif mode == "duplicate":
            emit(reply)
            emit(reply)
            continue
        elif mode == "too-long":
            os.write(1, b" " * 4096 + b"\n")
            continue
        elif mode == "garbled":
            os.write(1, b'that is not JSON\n')
            continue
        elif mode == "illegal":
            reply["move"] = "a1"
        elif mode == "bad-pass":
            reply["move"] = "pass"
        elif mode == "wrong-seq":
            reply["seq"] += 1
        elif mode == "wrong-game":
            reply["game"] = "f" * 32 if req["game"] != "f" * 32 else "e" * 32
        elif mode == "fragment-ok":
            payload = json.dumps(reply).encode("ascii") + b"\n"
            os.write(1, payload[:5])
            time.sleep(0.005)
            os.write(1, payload[5:])
            continue
        elif mode == "buffered-exit":
            emit(reply)
            os.write(2, b'last-buffered-line\n')
            os._exit(17)
        elif mode not in ("good", "witness-final"):
            return 83
        emit(reply)
    return 0


if __name__ == "__main__":
    sys.exit(run(sys.argv[1]))
