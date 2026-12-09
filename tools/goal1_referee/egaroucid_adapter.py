"""External-referee adapter for the clocked, source-pinned Egaroucid Console build.

Use python -m tools.goal1_referee.egaroucid_adapter --native ... --native-sha256 ...
The referee owns both hard clocks, the process group, legality and WDL.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import queue
import re
import subprocess
import sys
import threading
import time

from . import protocol
from .rules import Board, replay

ASSETS = {
    "resources/eval.egev2": "0a8acbcbc23067933627f1bcc83c3f7ae6b7ff3e603d174a3364271fcaeeef2f",
    "resources/eval_move_ordering_end.egev": "bd908885e8bb85e72a9be2b0399f8ca52ed40a138bcaaecca3d13710945b9a93",
    "resources/hash/hash25.eghs": "66f2a6828037b27aff883ed45ce3b499aa653727789d1d2ef65f1bd3f42fda3c",
}


def file_hash(p):
    with p.open("rb") as f:
        h = hashlib.sha256()
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
        return h.hexdigest()


def serve(native, pin):
    stream = os.fdopen(os.dup(0), "rb", buffering=0)
    game, side, bank, threads, opening = protocol.parse_hello(stream.readline(protocol.MAX_LINE_BYTES + 1))
    position = replay(Board.initial(), opening)
    history = tuple(opening)
    # Capture is create-only: never overlay a completed or partial game's native evidence.
    work = Path(os.environ["GOAL1_AUDIT_DIR"]) / ("egaroucid-" + side)
    work.mkdir(parents=True, exist_ok=False)
    e = (work / "events.jsonl").open("x", buffering=1)
    def event(kind, **data):
        e.write(json.dumps(dict(kind=kind, monotonic_ns=time.monotonic_ns(), **data),
                           separators=(",", ":")) + "\n")
    if not re.fullmatch(r"[0-9a-f]{64}", pin) or file_hash(native) != pin:
        raise ValueError("unexpected native executable SHA-256")
    for name, expected in ASSETS.items():
        if file_hash(native.parent / name) != expected:
            raise ValueError(f"unexpected runtime asset: {name}")
    argv = [str(native), "-thread", str(threads)]
    event("launch", game=game, side=side, argv=argv, binary_sha256=pin, assets=ASSETS,
          hash_level=25, book=False, ponder=False, opening_plies=len(opening))
    box = queue.Queue()
    err = (work / "stderr.bin").open("xb", buffering=0)
    sent = (work / "stdin.bin").open("xb", buffering=0)
    received = (work / "stdout.bin").open("xb", buffering=0)
    proc = subprocess.Popen(argv, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=err,
                            bufsize=0, cwd=native.parent)  # inherit the referee's containment
    def pump_input():
        # os.read on a private FD avoids a blocked daemon thread holding BufferedReader's
        # interpreter-shutdown lock when the native process exits before the controller.
        # Start only after handshake. Parent waits for ready before sending another frame.
        try:
            with stream as pipe:
                while True:
                    line = pipe.readline(protocol.MAX_LINE_BYTES + 1)
                    box.put(("outer", line, time.monotonic_ns()))
                    if not line or len(line) > protocol.MAX_LINE_BYTES: break
        except Exception as exc:
            box.put(("outer-error", repr(exc), time.monotonic_ns()))

    def pump_native():
        try:
            pending = bytearray()
            with proc.stdout:
                while True:
                    chunk = os.read(proc.stdout.fileno(), 4096)
                    if not chunk:
                        box.put(("native", b"", time.monotonic_ns()))
                        break
                    received.write(chunk)  # preserve even partial / malformed frames immediately
                    pending.extend(chunk)
                    while b"\n" in pending:
                        end = pending.index(10) + 1
                        line = bytes(pending[:end])
                        del pending[:end]
                        if len(line) > 256:
                            raise ValueError("oversize native line")
                        box.put(("native", line, time.monotonic_ns()))
                    if len(pending) > 255:
                        raise ValueError("oversize incomplete native line")
        except Exception as exc:
            box.put(("native-error", repr(exc), time.monotonic_ns()))

    def get(which, *, final=False):
        channel, line, at_ns = box.get()
        if final and channel == "outer" and not line:
            # Referee closes stdin immediately after best-effort terminal delivery.
            channel, line, at_ns = box.get()
        if channel == "native" and not line:
            # Native closed output unexpectedly, including an early status-zero exit.
            event("native-stdout-eof", observed_ns=at_ns, rc_at_observation=proc.poll())
            raise RuntimeError("native closed stdout before clean shutdown")
        if channel != which:
            raise ValueError(f"expected {which}, got {channel}")
        return line, at_ns

    def request(line, *, final=False):
        sent.write(line)
        proc.stdin.write(line)
        proc.stdin.flush()
        reply, _ = get("native", final=final)
        if not reply.endswith(b"\n") or len(reply) > 256:
            raise RuntimeError("bad native frame")
        return reply.rstrip(b"\r\n")

    def emit(line):
        sys.stdout.buffer.write(line)
        sys.stdout.buffer.flush()

    orderly = False
    native_thread = threading.Thread(target=pump_native, daemon=True)
    native_thread.start()
    try:
        banner, _ = get("native")
        if not re.fullmatch(rb"ready goal1-ega-ms-v1 "+str(threads).encode()+rb" 7\.8\.2 [ -~]+\r?\n", banner):
            raise RuntimeError("unexpected native identity/readiness")
        obf = position.obf().encode("ascii")
        if request(b"setup 0 " + obf + b"\n") != b"setup " + obf:
            raise RuntimeError("native opening mismatch")
        event("native-ready", pid=proc.pid, banner=banner.decode().strip())
        threading.Thread(target=pump_input, daemon=True).start()
        emit(protocol.encode_ready(game))
        previous = -1
        while True:
            frame, entered = get("outer")
            if not frame:
                orderly = True
                break
            try:
                g, seq, board, remaining, moves = protocol.parse_turn(frame)
            except protocol.ProtocolError:
                final_board, final_history = protocol.parse_final(frame, game)
                if (tuple(final_history[:len(history)]) != history or
                        replay(position, final_history[len(history):]) != final_board):
                    raise ValueError("final history does not continue the recorded game")
                obf = final_board.obf().encode("ascii")
                if request(b"setup 0 " + obf + b"\n", final=True) != b"setup " + obf:
                    raise RuntimeError("native final board mismatch")
                event("native-final", plies=len(final_history), obf=final_board.obf())
                orderly = True  # terminal.json precedes this notification; send no wire reply
                break
            if not (g == game and board.side == side and seq > previous and 0 < remaining <= bank):
                raise ValueError("wrong seat, sequence, game or bank")
            if tuple(moves[:len(history)]) != history or replay(position, moves[len(history):]) != board:
                raise ValueError("history does not continue the recorded game to OBF")
            if board.natural_terminal():
                raise ValueError("turn requested after natural ending")
            ns = max(0, remaining - (time.monotonic_ns() - entered))
            millis = ns // 1_000_000  # no upward rounding, exact hard bank remains with referee
            prefix = f"{seq} {millis} ".encode("ascii")
            raw_move = request(prefix + board.obf().encode("ascii") + b"\n")
            if not raw_move.startswith(prefix):
                raise RuntimeError("native response sequence/bank mismatch")
            move = raw_move[len(prefix):].decode("ascii")
            if not re.fullmatch(r"(?:[a-h][1-8]|pass)", move):
                raise RuntimeError("native invalid move token")
            position = board.play(move)  # reject native reply that is illegal on the exact OBF
            history = tuple(moves) + (move,)
            event("native-reply", seq=seq, referee_bank_ns=remaining, dispatched_ms=millis, move=move)
            previous, bank = seq, remaining
            emit(protocol.encode_reply(game, seq, move))
    finally:
        try:
            proc.stdin.close()
        except BrokenPipeError:
            pass
        try:
            rc = proc.wait(timeout=1 if orderly else .1)
        except subprocess.TimeoutExpired:
            proc.kill()
            rc = proc.wait()
        native_thread.join(timeout=2)
        event("exit", native_rc=rc, controller_eof=orderly)
        err.close(); sent.close(); received.close(); e.close()
        if orderly and rc:
            raise RuntimeError(f"native exit {rc} on shutdown")


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--native", type=Path, required=True)
    p.add_argument("--native-sha256", required=True)
    args = p.parse_args()
    try:
        serve(args.native.resolve(strict=True), args.native_sha256)
    except (OSError, ValueError, RuntimeError, KeyError) as exc:
        print(f"egaroucid adapter: {exc}", file=sys.stderr, flush=True)
        return 65
    return 0


if __name__ == "__main__":
    sys.exit(main())
