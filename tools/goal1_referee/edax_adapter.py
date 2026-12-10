"""Unmodified Edax 4.7 GTP -> referee-v1 adapter. No win/loss adjudication here."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
from queue import Queue
from time import perf_counter_ns

if not __package__:
    sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
from tools.goal1_referee import protocol, deadline_advice
from tools.goal1_referee.adapter_input import AdapterInput
from tools.goal1_referee.dispatch_clock import available_ns, clock_info
from tools.goal1_referee.rules import Board, IllegalMove

# Hash the release member, not its filename. Only the v3 stock binary is qualified
# by each entry; no compilation, transparent CPU fallback or model substitution.
STOCK = {
    "linux": "0e15669070553eae3bdb7e785e4408419ee7bd3227416e47dc94813cec64da1c",
    "win32": "4fed41049af795126acdaa1c99b1d6b03e11de546db12273449ee4739637ca41",
}
EVAL = "f8b2299612d9fa4414157e70e932636e33111c2602d0c2fc382a7d90ef21b792"
COLOR = {"X": "black", "O": "white"}
# Stock book.c calls book_load even with book-usage off. This fully specified x86
# v4.7 header has zero positions and no opening or training data.
EMPTY_BOOK = b"XADEKOOB\x04\x07" + bytes(32)


def sha(path):
    with path.open("rb") as f:
        h = hashlib.sha256()
        for chunk in iter(lambda: f.read(1 << 16), b""):
            h.update(chunk)
        return h.hexdigest()


def seconds_field(ms):
    """Exactly integral milliseconds rendered as decimal seconds, never rounded up."""
    if type(ms) is not int or ms < 0:
        raise ValueError("invalid clock")
    return f"{ms // 1000}.{ms % 1000:03d}"


class NativeProtocolError(ValueError):
    """A timely native message could not be used as a GTP response."""


class NativeIllegalMove(ValueError):
    """GTP returned a well-formed square/pass that is illegal on this board."""


class NativeExit(ChildProcessError):
    def __init__(self, detail, code):
        super().__init__(detail)
        self.code = code


def detail(exc):
    # Raw engine bytes remain untouched in their audit; the correlated fault is
    # a small printable diagnosis, not a tunnel for native output.
    return "".join(ch if 32 <= ord(ch) < 127 else " " for ch in str(exc)).strip()[:240] or type(exc).__name__


def parse_board(lines):
    """Stock showboard: '*' black, O white, '-' or '.' empty ('.' legal move)."""
    if len(lines) != 10 or lines[0].split() != list("ABCDEFGH") or lines[-1].split() != list("ABCDEFGH"):
        raise NativeProtocolError("incomplete GTP showboard")
    cells = []
    side = None
    for rank, line in enumerate(lines[1:9], 1):
        t = line.split()
        if len(t) < 10 or t[0] != str(rank) or t[9] != str(rank):
            raise NativeProtocolError("wrong GTP rank")
        if any(c not in ("*", "O", "-", ".") for c in t[1:9]):
            raise NativeProtocolError("invalid GTP showboard cell")
        cells.extend({"*": "X", "O": "O", "-": "-", ".": "-"}[c] for c in t[1:9])
        if rank == 2:
            if len(t) != 13 or t[11:] != ["to", "move"] or t[10] not in ("*", "O"):
                raise NativeProtocolError("missing GTP side")
            side = {"*": "X", "O": "O"}[t[10]]
    return Board("".join(cells), side)


class Edax:
    def __init__(self, root, inbox):
        self.root = root
        self.root.mkdir(parents=True, exist_ok=False)
        self.events = (root / "events.jsonl").open("x", buffering=1, encoding="utf-8")
        self.streams = []
        self.p = None
        self.serial = 0
        self.native_chunks = Queue()
        self.activity = inbox
        self.pump = None
        self.files_closed = False
        self.cwd = root / "native"
        self.cwd.mkdir()
        self.board = Board.initial()
        self.history = ()

    def launch(self, binary, weights, threads):
        # All prelaunch checks are after validated hello. Do not close this audit
        # before the owner can send a correlated setup failure.
        bh, wh = sha(binary), sha(weights)
        self.event("identity", engine_sha256=bh, eval_sha256=wh, threads=threads)
        if bh != STOCK.get(sys.platform):
            raise ValueError("stock executable fingerprint mismatch")
        if wh != EVAL:
            raise ValueError("evaluation weights fingerprint mismatch")
        (self.cwd / "empty.dat").write_bytes(EMPTY_BOOK)
        # Upstream default hash table; disclose explicitly. -h is log2 entries,
        # not MiB. No artificial weak depth, increment, book, pondering or GPU.
        argv = [str(binary), "-gtp", "-n-tasks", str(threads), "-l", "60", "-ponder", "off",
                "-book-usage", "off", "-auto-store", "off", "-eval-file", str(weights),
                "-book-file", "empty.dat"]
        self.event("launch", argv=argv, cwd=str(self.cwd), empty_book_sha256=sha(self.cwd / "empty.dat"))
        self.tx, self.rx, self.err = [self._raw_file(name) for name in ("stdin.bin", "stdout.bin", "stderr.bin")]
        # Must remain in the referee's process group/job. No detached child.
        self.p = subprocess.Popen(argv, cwd=self.cwd, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                  stderr=self.err, bufsize=0)
        self.event("spawn", native_pid=self.p.pid)
        self.pump = AdapterInput(self.on_native_line, self.on_native_error, fd=self.p.stdout.fileno(),
                                 max_line=16384, on_chunk=self.rx.write)
        self.pump.start()

    def _raw_file(self, name):
        f = (self.root / name).open("xb", buffering=0)
        self.streams.append(f)
        return f

    def event(self, event, **data):
        self.events.write(json.dumps({"event": event, "mono_ns": perf_counter_ns(), **data},
                                    separators=(",", ":")) + "\n")

    def on_native_line(self, raw):
        self.native_chunks.put(raw)
        if not raw:
            self.activity.put(("native_stdout_eof", None, perf_counter_ns()))

    def on_native_error(self, exc):
        # Preserve native raw bytes independently of bounded line parsing.
        err = (NativeProtocolError(str(exc)) if isinstance(exc, ValueError)
               else RuntimeError(f"native stdout capture: {exc}"))
        self.native_chunks.put(err)
        self.activity.put(("native_stdout_error", err, perf_counter_ns()))

    def closed_stream(self, name):
        # EOF is observable even when the child stays alive with a closed pipe.
        # Reap an actual exit if available, never fabricate an exit code. A
        # short bounded observation is NOT the match deadline or a timeout.
        rc = self.p.poll()
        if rc is None:
            try:
                rc = self.p.wait(timeout=0.003)
            except subprocess.TimeoutExpired:
                raise NativeProtocolError(f"native {name} closed without observed exit") from None
        raise NativeExit(f"native {name} closed, process exited", rc)

    def read_line(self):
        raw = self.native_chunks.get()
        if isinstance(raw, Exception):
            raise raw
        if not raw:
            self.closed_stream("stdout")
        try:
            return raw.removesuffix(b"\n").removesuffix(b"\r").decode("ascii")
        except UnicodeDecodeError:
            raise NativeProtocolError("non-ASCII native GTP line") from None

    def cmd(self, msg, *, board=False):
        self.serial += 1
        tag = str(self.serial)
        frame = (f"{tag} {msg}\n").encode("ascii")
        self.tx.write(frame)
        try:
            self.p.stdin.write(frame)
            self.p.stdin.flush()
        except (BrokenPipeError, ConnectionResetError):
            self.closed_stream("stdin")
        # Native stdout is tiny/per-command and is never piped through a live
        # research observer. Neither these clocks nor engine stats award a result.
        first = self.read_line()
        marker = "= " + tag
        if first != marker and not first.startswith(marker + " "):
            raise NativeProtocolError(f"unexpected native response for id {tag}: {first[:128]}")
        data = first[len(marker):].strip()
        lines = []
        while True:
            line = self.read_line()
            if not line:
                break
            lines.append(line)
            if len(lines) > 64:
                raise NativeProtocolError("native response too long")
        if board:
            if data:
                raise NativeProtocolError("unexpected showboard header")
            return parse_board(lines)
        if lines:
            raise NativeProtocolError("unexpected multiline GTP response")
        return data

    def expect(self, msg, want=""):
        if self.cmd(msg) != want:
            raise NativeProtocolError(f"native {msg.split()[0]} acknowledgement mismatch")

    def sync(self, history):
        if history[:len(self.history)] != self.history:
            raise ValueError("history diverged from Edax's accepted prefix")
        for move in history[len(self.history):]:
            after = self.board.play(move)
            self.expect(f"play {COLOR[self.board.side]} {move}")
            self.board = after
        self.history = history
        if self.cmd("showboard", board=True) != self.board:
            raise NativeProtocolError("native absolute board, side or coordinates disagree with replay")

    def ready(self, clock_ns, opening):
        # Unmodified GTP uses integer seconds in time_settings, decimal in time_left.
        if not 1_000_000_000 <= clock_ns <= 2_147_000_000_000_000 or clock_ns % 1_000_000_000:
            raise ValueError("GTP supports whole-second initial bank within its C int range")
        for cmd, want in (("name", "Edax"), ("version", "4.7"), ("protocol_version", "2"),
                          ("set_game Othello", ""), ("boardsize 8", ""),
                          (f"time_settings {clock_ns // 1_000_000_000} 0 0", ""), ("clear_board", "")):
            self.expect(cmd, want)
        self.sync(opening)

    def choose(self, board, history, remaining_ns, received_ns, seq, *, deadline_ns=None):
        self.sync(history)
        if self.board != board or board.natural_terminal():
            raise ValueError("turn OBF disagrees with native verified history or is terminal")
        # Subtract all elapsed adapter work after receipt, never refill on a move
        # or pass. The referee's end-to-end external deadline is authoritative.
        sampled = perf_counter_ns()
        ms = available_ns(remaining_ns, received_ns, sampled, 1_000_000, deadline_ns=deadline_ns) // 1_000_000
        try:
            if ms:
                self.expect(f"time_left {COLOR[board.side]} {seconds_field(ms)} 0")
        finally:
            self.event("bank", side=board.side, seq=seq, frame_remaining_ns=remaining_ns,
                       received_ns=received_ns, sampled_ns=sampled, native_milliseconds=ms,
                       wire_quantum_ns=1_000_000, **({"deadline_ns":deadline_ns} if deadline_ns is not None else {}))
        before_genmove=perf_counter_ns()
        if not ms or not available_ns(remaining_ns, received_ns, before_genmove, 1_000_000, deadline_ns=deadline_ns):
            self.event("dispatch_suppressed",seq=seq,received_ns=received_ns,
                       sampled_ns=before_genmove,time_left_sent=bool(ms))
            return None  # no response; let the referee enforce its own deadline
        move = self.cmd("genmove " + COLOR[board.side]).lower()
        if not re.fullmatch(r"(?:[a-h][1-8]|pass)", move):
            raise NativeProtocolError("unexpected native move")
        try:
            self.board = board.play(move)
        except IllegalMove:
            raise NativeIllegalMove(f"native returned illegal move {move}") from None
        self.history += (move,)
        if self.p.poll() is not None:
            raise NativeExit("native exited before result", self.p.returncode)
        return move

    def close(self):
        if self.files_closed:
            return
        self.files_closed = True
        clean = True
        try:
            if self.p:
                # No blocking protocol read on teardown; even a broken engine must
                # not prevent bounded reap. Remaining stdout is preserved.
                if self.p.poll() is not None:
                    clean = False
                else:
                    self.serial += 1
                    q = f"{self.serial} quit\n".encode()
                    self.tx.write(q)
                    try:
                        self.p.stdin.write(q)
                        self.p.stdin.flush()
                    except (BrokenPipeError, OSError):
                        clean = False
                try:
                    self.p.stdin.close()
                except OSError:
                    clean = False
                try:
                    self.p.wait(timeout=1.0)
                except subprocess.TimeoutExpired:
                    clean = False
                    self.p.kill()
                    self.p.wait(timeout=1.0)
                if self.pump is not None:
                    drained = self.pump.join(timeout=1.0)
                    clean = clean and drained
                    self.pump.stop()
                self.p.stdout.close()
                self.event("native_exit", returncode=self.p.returncode, graceful=clean)
                clean = clean and self.p.returncode == 0
        finally:
            if self.pump is not None:
                self.pump.stop()
            for f in self.streams:
                f.close()
            self.events.close()
        return clean


def fault_fields(exc):
    if isinstance(exc, NativeExit):
        return "native_exit", exc.code
    if isinstance(exc, NativeIllegalMove):
        return "native_illegal_move", None
    if isinstance(exc, NativeProtocolError):
        return "native_protocol_error", None
    return "native_adapter_error", None


def phase_fault(driver, send, game, phase, exc):
    kind, code = fault_fields(exc)
    send.write(protocol.encode_phase_fault(game, phase, kind, detail(exc), native_exit_code=code))
    send.flush()
    if driver is not None:
        driver.event("phase_fault_sent", phase=phase, kind=kind, detail=detail(exc),
                     **({"native_exit_code": code} if code is not None else {}))


def timed_reply(driver, send, game, seq, board, history, bank, received, *, deadline_ns=None):
    try:
        move = driver.choose(board, history, bank, received, seq, **({"deadline_ns":deadline_ns} if deadline_ns is not None else {}))
    except Exception as exc:
        kind, code = fault_fields(exc)
        # A correlated fault competes with the same external time boundary as a
        # move. Publish it before any quit/wait/kill so cleanup cannot turn a
        # timely bad native reply into a spurious timeout.
        line = protocol.encode_fault(game, seq, kind, detail(exc), native_exit_code=code)
        send.write(line)
        send.flush()
        driver.event("turn_fault_sent", kind=kind, seq=seq, detail=detail(exc),
                     **({"native_exit_code": code} if code is not None else {}))
        raise
    if move is None:
        return False
    send.write(protocol.encode_reply(game, seq, move))
    send.flush()
    return True


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--bin", type=Path, required=True)
    ap.add_argument("--eval", type=Path, required=True)
    ap.add_argument("--audit", type=Path,
                    help="existing private game audit directory (or GOAL1_AUDIT_DIR); uses fresh per-seat subdir")
    args = ap.parse_args(argv)
    inbox = Queue()
    def on_line(raw):
        inbox.put(("line" if raw else "input_eof", raw, perf_counter_ns()))
    def on_error(exc):
        inbox.put(("input_error", detail(exc), perf_counter_ns()))
    pump = AdapterInput(on_line, on_error, fd=sys.stdin.fileno(), max_line=protocol.MAX_LINE_BYTES)
    pump.start()
    try:
        return run_adapter(args, inbox)
    finally:
        # Cancel/join even if the supervisor keeps its stdin write end OPEN
        # after a timed fault, before hello, or following a final advisory.
        pump.stop()


def run_adapter(args, inbox):
    kind, raw, _ = inbox.get()
    if kind != "line":
        raise ValueError("missing hello frame")
    game, side, limit, threads, opening, domain = deadline_advice.hello(raw)
    # Never send a phase fault on an unauthenticated/malformed hello.
    driver = None
    send = sys.stdout.buffer
    phase = "setup"
    try:
        parent = args.audit or (Path(os.environ["GOAL1_AUDIT_DIR"]) if "GOAL1_AUDIT_DIR" in os.environ else None)
        if parent is None:
            raise ValueError("an audit directory is required")
        driver = Edax(parent.resolve() / f"edax-{game}-{side}", inbox)
        driver.launch(args.bin.resolve(), args.eval.resolve(), threads)
        driver.event("dispatch_clock", **clock_info())
        driver.ready(limit, opening)
        if driver.p.poll() is not None:
            raise NativeExit("native exited before ready", driver.p.returncode)
        phase = "ready_write"
        send.write(deadline_advice.wrap(protocol.encode_ready(game),domain))
        send.flush()
        prior_bank = limit
        prior_seq = -1
        waiting_for_deadline = False
        while True:
            phase = "idle"
            kind, raw, received = inbox.get()
            if kind == "native_stdout_eof":
                driver.closed_stream("stdout")  # raises with observed native rc if available
            if kind == "native_stdout_error":
                raise raw
            phase = "controller_input"
            if kind == "input_eof":
                break
            if kind != "line":
                raise ValueError(f"invalid controller input: {kind}")
            if waiting_for_deadline:
                raise ValueError("unexpected input after suppressed dispatch")
            # Post-commit notification only. No final reply or outcome handling.
            # The canonical parser below validates keys and duplicate fields.
            peek = json.loads(raw)
            if isinstance(peek, dict) and peek.get("op") == "final":
                final, full_history = protocol.parse_final(raw, game)
                driver.sync(full_history)
                if driver.board != final or not final.natural_terminal():
                    raise ValueError("final OBF or terminal state mismatch")
                driver.event("post_terminal_sync", plies=len(full_history))
                break
            gid, seq, board, bank, history, deadline = deadline_advice.turn(raw,domain,received)
            if (gid != game or seq <= prior_seq or board.side != side or bank > prior_bank):
                raise ValueError("game, sequence, seat or bank mismatch")
            waiting_for_deadline = not timed_reply(driver, send, game, seq, board, history, bank, received, deadline_ns=deadline)
            prior_bank, prior_seq = bank, seq
    except Exception as e:
        # Timed faults have already been emitted with seq by timed_reply. No new
        # fault after a committed final; activity in cleanup is diagnostics.
        if phase in ("setup", "idle"):
            phase_fault(driver, send, game, phase, e)
        if driver is not None:
            driver.event("adapter_failure", error=type(e).__name__, detail=detail(e))
        raise
    finally:
        clean = driver is None or driver.close()
    if not clean:
        raise ChildProcessError("native teardown failed (see audit)")


if __name__ == "__main__":
    try:
        main()
    except Exception as exc:
        print(f"edax adapter failed: {type(exc).__name__}: {exc}", file=sys.stderr, flush=True)
        raise SystemExit(2)
