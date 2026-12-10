"""External-referee adapter for the clocked, source-pinned Egaroucid Console build.

Use python -m tools.goal1_referee.egaroucid_adapter --native ... --native-sha256 ...
The referee owns both hard clocks, the process group, legality and WDL.
"""
from contextlib import ExitStack
import argparse
import hashlib
import json
import os
from pathlib import Path
import queue
import re
import subprocess
import sys
import time

from . import protocol, deadline_advice
from .adapter_input import AdapterInput
from .dispatch_clock import available_ns
from .rules import Board, replay

NATIVE_QUANTUM_NS = 1_000_000

ASSETS = {
    "resources/eval.egev2": "0a8acbcbc23067933627f1bcc83c3f7ae6b7ff3e603d174a3364271fcaeeef2f",
    "resources/eval_move_ordering_end.egev": "bd908885e8bb85e72a9be2b0399f8ca52ed40a138bcaaecca3d13710945b9a93",
    "resources/hash/hash25.eghs": "66f2a6828037b27aff883ed45ce3b499aa653727789d1d2ef65f1bd3f42fda3c",
}


def decision_prefix(seq, bank_ns, received_ns, sampled_ns, *, deadline_ns=None):
    """Return exactly the prefix to put on native stdin; no positive ms means no decision."""
    ms = available_ns(bank_ns, received_ns, sampled_ns, NATIVE_QUANTUM_NS, deadline_ns=deadline_ns) // NATIVE_QUANTUM_NS
    return (ms, f"{seq} {ms} ".encode("ascii") if ms else None)


def file_hash(p):
    with p.open("rb") as f:
        h = hashlib.sha256()
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
        return h.hexdigest()


class NativeFault(RuntimeError):
    def __init__(self, kind, detail, code=None):
        self.kind = kind
        self.detail = " ".join("".join(c if c.isprintable() else " " for c in str(detail)).split())[:240] or kind
        self.code = code
        super().__init__(self.detail)


def serve(native, pin):
    with ExitStack() as stack:
        return _run(native, pin, stack)


def _run(native, pin, stack):
    box = queue.Queue()
    def pump(channel, fd, max_line, on_chunk=None):
        reader = AdapterInput(
            lambda line: box.put((channel, line, time.perf_counter_ns())),
            lambda error: box.put((channel + "-error", error, time.perf_counter_ns())),
            fd=fd, max_line=max_line, on_chunk=on_chunk)
        stack.callback(reader.stop)
        return reader.start()
    controller = pump("outer", 0, protocol.MAX_LINE_BYTES)
    ch, hello, _ = box.get()
    if ch != "outer":
        raise ValueError("controller input failed during hello")
    game, side, bank, threads, opening, domain = deadline_advice.hello(hello)
    position = replay(Board.initial(), opening)
    history = tuple(opening)
    # Only a valid, fully replayable hello binds this attempt to a game ID.
    # Before that point, even a startup failure must not invent a wire identity.
    def emit(line):
        sys.stdout.buffer.write(line)
        sys.stdout.buffer.flush()

    e = None
    def event(kind, **data):
        if e is not None:
            e.write(json.dumps(dict(kind=kind, monotonic_ns=time.perf_counter_ns(), **data),
                               separators=(",", ":")) + "\n")

    def phase_fault(phase, fault):
        emit(protocol.encode_phase_fault(game, phase, fault.kind, fault.detail, fault.code))
        event("phase-fault", phase=phase, fault_kind=fault.kind,
              detail=fault.detail, native_exit_code=fault.code)

    try:
        work = Path(os.environ["GOAL1_AUDIT_DIR"]) / ("egaroucid-" + side)
        work.mkdir(parents=True, exist_ok=False)
        e = stack.enter_context((work / "events.jsonl").open("x", buffering=1))
        native = native.resolve(strict=True)  # missing executable is setup, not anonymous exit
        if not re.fullmatch(r"[0-9a-f]{64}", pin) or file_hash(native) != pin:
            raise ValueError("unexpected native executable SHA-256")
        for name, expected in ASSETS.items():
            if file_hash(native.parent / name) != expected:
                raise ValueError(f"unexpected runtime asset: {name}")
        argv = [str(native), "-thread", str(threads)]
        event("launch", game=game, side=side, argv=argv, binary_sha256=pin, assets=ASSETS,
              hash_level=25, book=False, ponder=False, clock="perf_counter_ns", opening_plies=len(opening))
        err = stack.enter_context((work / "stderr.bin").open("xb", buffering=0))
        sent = stack.enter_context((work / "stdin.bin").open("xb", buffering=0))
        received = stack.enter_context((work / "stdout.bin").open("xb", buffering=0))
        proc = subprocess.Popen(argv, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=err,
                                bufsize=0, cwd=native.parent)  # inherit referee containment
    except (OSError, ValueError, KeyError) as exc:
        detail = str(exc) if isinstance(exc, ValueError) else f"native setup failed: {type(exc).__name__}"
        fault = NativeFault("native_adapter_error", detail)
        phase_fault("setup", fault)
        raise fault from exc

    def exited_or(kind, detail):
        # A child can close stdout without exiting. Only a real, pre-cleanup
        # wait status is native_exit (including zero); never use our own kill.
        try:
            rc = proc.wait(timeout=.02)
        except subprocess.TimeoutExpired:
            return NativeFault(kind, detail)
        return NativeFault("native_exit", f"native process exited ({rc})", rc)

    def get(which, *, final=False):
        # A descendant may keep stdout open after the native process exits.
        # The normal path is event-driven; this passive liveness check is not a clock.
        while True:
            try:
                channel, line, at_ns = box.get(timeout=.05)
                if final and channel == "outer" and not line:
                    continue  # controller closes stdin after terminal delivery
                break
            except queue.Empty:
                rc = proc.poll()
                if rc is not None:
                    raise NativeFault("native_exit", f"native process exited ({rc})", rc)
        if channel == "native" and not line:
            # Native closed output unexpectedly, including an early status-zero exit.
            event("native-stdout-eof", observed_ns=at_ns, rc_at_observation=proc.poll())
            raise exited_or("native_protocol_error", "native stdout closed before a complete reply")
        if channel == "native-error":
            if isinstance(line, ValueError):
                raise NativeFault("native_protocol_error", "invalid framing: " + str(line))
            raise exited_or("native_adapter_error", "native pipe read failed")
        if channel == "native" and which == "outer":
            raise NativeFault("native_protocol_error", "unsolicited native line")
        if channel != which:
            raise ValueError(f"expected {which}, got {channel}")
        return line, at_ns

    def request(line, *, final=False):
        try:
            proc.stdin.write(line)
            proc.stdin.flush()
        except OSError as exc:
            raise exited_or("native_adapter_error", "native pipe write failed") from exc
        finally:
            # Preserve attempted wire bytes, but do not interpose audit-file I/O
            # between the dispatch clock sample and the native command write.
            sent.write(line)

        reply, _ = get("native", final=final)
        if not reply.endswith(b"\n") or len(reply) > 256:
            raise NativeFault("native_protocol_error", "bad native frame")
        body = reply[:-1].removesuffix(b"\r")
        if b"\r" in body or b"\n" in body:
            raise NativeFault("native_protocol_error", "embedded newline in native frame")
        return body

    orderly = False
    active_seq = None
    stage = "setup"
    native_reader = None
    try:
        try:
            native_reader = pump("native", proc.stdout.fileno(), 256, on_chunk=received.write)
        except (OSError, RuntimeError) as exc:
            raise NativeFault("native_adapter_error", "cannot start native output reader") from exc
        banner, _ = get("native")
        if not re.fullmatch(rb"ready goal1-ega-ms-v2 "+str(threads).encode()+rb" 7\.8\.2 [ -~]+\r?\n", banner):
            raise NativeFault("native_protocol_error", "unexpected native identity/readiness")
        obf = position.obf().encode("ascii")
        if request(b"setup 0 " + obf + b"\n") != b"setup " + obf:
            raise NativeFault("native_protocol_error", "native opening mismatch")
        event("native-ready", pid=proc.pid, banner=banner.decode().strip())
        emit(deadline_advice.wrap(protocol.encode_ready(game),domain))
        stage = "idle"
        previous = -1
        while True:
            frame, entered = get("outer")
            if not frame:
                stage = "cleanup"
                orderly = True
                break
            try:
                g, seq, board, remaining, moves, deadline = deadline_advice.turn(frame,domain,entered)
            except protocol.ProtocolError:
                final_board, final_history = protocol.parse_final(frame, game)
                stage = "cleanup"  # never emit a phase fault for post-terminal notification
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
            stage = "turn"
            active_seq = seq  # only a validated timed turn can produce a fault frame
            payload = board.obf().encode("ascii") + b"\n"
            sampled = time.perf_counter_ns()
            millis, prefix = decision_prefix(seq, remaining, entered, sampled, deadline_ns=deadline)
            if prefix is None:
                # A still-positive fraction of a millisecond is NOT a local
                # timeout or a pass. No search, retry or reply is authorized.
                active_seq, stage = None, "suppressed"
                event("dispatch_suppressed", seq=seq, referee_bank_ns=remaining,
                      received_ns=entered, sampled_ns=sampled, wire_quantum_ns=NATIVE_QUANTUM_NS,
                      dispatched_ms=0, native_decision_sent=False, **({"deadline_ns":deadline} if deadline is not None else {}))
                # No pending native request; await external teardown without a
                # deadline or liveness claim. Raw native stdout is still captured.
                while True:
                    channel, data, observed = box.get()
                    if channel == "outer" and not data:
                        break
                    if channel == "outer-error":
                        raise ValueError("controller input failed during suppressed dispatch")
                    event("ignored-after-suppression", channel=channel, observed_ns=observed)
                orderly = True
                break
            try:
                raw_move = request(prefix + payload)
            finally:
                event("decision_dispatch", seq=seq, referee_bank_ns=remaining, received_ns=entered,
                      sampled_ns=sampled, wire_quantum_ns=NATIVE_QUANTUM_NS, dispatched_ms=millis, **({"deadline_ns":deadline} if deadline is not None else {}))
            if not raw_move.startswith(prefix):
                raise NativeFault("native_protocol_error", "native response sequence/bank mismatch")
            try:
                move = raw_move[len(prefix):].decode("ascii")
            except UnicodeDecodeError as exc:
                raise NativeFault("native_protocol_error", "non-ASCII native move token") from exc
            if not re.fullmatch(r"(?:[a-h][1-8]|pass)", move):
                raise NativeFault("native_protocol_error", "malformed native move token")
            try:
                position = board.play(move)
            except ValueError as exc:
                raise NativeFault("native_illegal_move", f"illegal move: {move}") from exc
            history = tuple(moves) + (move,)
            event("native-reply", seq=seq, referee_bank_ns=remaining, dispatched_ms=millis, move=move)
            previous, bank = seq, remaining
            emit(protocol.encode_reply(game, seq, move))
            active_seq = None
            stage = "idle"
    except NativeFault as fault:
        # Exactly one frame before teardown, bound to either a turn or a phase.
        # Cleanup (after a validated final / EOF) is strictly wire-silent.
        if active_seq is not None:
            emit(protocol.encode_fault(game, active_seq, fault.kind, fault.detail, fault.code))
            event("fault-frame", seq=active_seq, fault_kind=fault.kind, detail=fault.detail,
                  native_exit_code=fault.code)
        elif stage in ("setup", "idle"):
            phase_fault(stage, fault)
        raise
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
        # Drain pipe data even when the native process has already exited. A
        # forgotten downstream pipe holder cannot prevent stop()/join().
        if native_reader is not None:
            native_reader.join(timeout=1)
            native_reader.stop()
        controller.stop()
        proc.stdout.close()
        event("exit", native_rc=rc, controller_eof=orderly,
              controller_joined=controller.join(0), native_reader_joined=(native_reader is None or native_reader.join(0)))
        if orderly and rc:
            raise RuntimeError(f"native exit {rc} on shutdown")


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--native", type=Path, required=True)
    p.add_argument("--native-sha256", required=True)
    args = p.parse_args()
    try:
        serve(args.native, args.native_sha256)
    except (OSError, ValueError, RuntimeError, KeyError) as exc:
        print(f"egaroucid adapter: {exc}", file=sys.stderr, flush=True)
        return 65
    return 0


if __name__ == "__main__":
    sys.exit(main())
