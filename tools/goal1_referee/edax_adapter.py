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
from threading import Thread
from time import monotonic_ns

if not __package__:
    sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
from tools.goal1_referee import protocol
from tools.goal1_referee.rules import Board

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


def parse_board(lines):
    """Stock showboard: '*' black, O white, '-' or '.' empty ('.' legal move)."""
    if len(lines) != 10 or lines[0].split() != list("ABCDEFGH") or lines[-1].split() != list("ABCDEFGH"):
        raise ValueError("incomplete GTP showboard")
    cells = []
    side = None
    for rank, line in enumerate(lines[1:9], 1):
        t = line.split()
        if len(t) < 10 or t[0] != str(rank) or t[9] != str(rank):
            raise ValueError("wrong GTP rank")
        cells.extend({"*": "X", "O": "O", "-": "-", ".": "-"}[c] for c in t[1:9])
        if rank == 2:
            if len(t) != 13 or t[11:] != ["to", "move"] or t[10] not in ("*", "O"):
                raise ValueError("missing GTP side")
            side = {"*": "X", "O": "O"}[t[10]]
    return Board("".join(cells), side)


class Edax:
    def __init__(self, binary, weights, root, threads, inbox):
        self.root = root
        self.root.mkdir(parents=True, exist_ok=False)
        self.events = (root / "events.jsonl").open("x", buffering=1, encoding="utf-8")
        self.streams = []
        self.p = None
        self.serial = 0
        self.native_chunks = Queue()
        self.activity = inbox
        self.pending = bytearray()
        self.pump = None
        self.files_closed = False
        self.cwd = root / "native"
        self.cwd.mkdir()
        self.board = Board.initial()
        self.history = ()
        try:
            bh, wh = sha(binary), sha(weights)
            self.event("identity", engine_sha256=bh, eval_sha256=wh, threads=threads)
            if bh != STOCK.get(sys.platform) or wh != EVAL:
                raise ValueError("stock executable or evaluation fingerprint mismatch")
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
            self.pump = Thread(target=self.collect_stdout, daemon=True)
            self.pump.start()
        except Exception:
            self.close()
            raise

    def _raw_file(self, name):
        f = (self.root / name).open("xb", buffering=0)
        self.streams.append(f)
        return f

    def event(self, event, **data):
        self.events.write(json.dumps({"event": event, "mono_ns": monotonic_ns(), **data},
                                    separators=(",", ":")) + "\n")

    def collect_stdout(self):
        # Capture bytes before parsing (including a partial line/EOF). Also notify
        # the idle main loop; a dead native process must not wait for next turn.
        try:
            while chunk := os.read(self.p.stdout.fileno(), 65536):
                self.rx.write(chunk)
                self.native_chunks.put(chunk)
        finally:
            self.native_chunks.put(None)
            self.activity.put(("native_stdout_eof", None, monotonic_ns()))

    def read_line(self):
        while b"\n" not in self.pending:
            chunk = self.native_chunks.get()
            if chunk is None:
                raise ChildProcessError(f"native stdout EOF (exit={self.p.poll()})")
            self.pending.extend(chunk)
            if len(self.pending) > 16384 and b"\n" not in self.pending[:16384]:
                raise ValueError("overlong native response")
        line, _, self.pending = self.pending.partition(b"\n")
        if len(line) > 16384:
            raise ValueError("overlong native response")
        return line.removesuffix(b"\r").decode("ascii")

    def cmd(self, msg, *, board=False):
        self.serial += 1
        tag = str(self.serial)
        frame = (f"{tag} {msg}\n").encode("ascii")
        self.tx.write(frame)
        self.p.stdin.write(frame)
        self.p.stdin.flush()
        # Native stdout is tiny/per-command and is never piped through a live
        # research observer. Neither these clocks nor engine stats award a result.
        first = self.read_line()
        marker = "= " + tag
        if first != marker and not first.startswith(marker + " "):
            raise ValueError(f"unexpected native response for id {tag}: {first[:128]}")
        data = first[len(marker):].strip()
        lines = []
        while True:
            line = self.read_line()
            if not line:
                break
            lines.append(line)
            if len(lines) > 64:
                raise ValueError("native response too long")
        if board:
            if data:
                raise ValueError("unexpected showboard header")
            return parse_board(lines)
        if lines:
            raise ValueError("unexpected multiline GTP response")
        return data

    def expect(self, msg, want=""):
        if self.cmd(msg) != want:
            raise ValueError(f"native {msg.split()[0]} acknowledgement mismatch")

    def sync(self, history):
        if history[:len(self.history)] != self.history:
            raise ValueError("history diverged from Edax's accepted prefix")
        for move in history[len(self.history):]:
            after = self.board.play(move)
            self.expect(f"play {COLOR[self.board.side]} {move}")
            self.board = after
        self.history = history
        if self.cmd("showboard", board=True) != self.board:
            raise ValueError("native absolute board, side or coordinates disagree with replay")

    def ready(self, clock_ns, opening):
        # Unmodified GTP uses integer seconds in time_settings, decimal in time_left.
        if not 1_000_000_000 <= clock_ns <= 2_147_000_000_000_000 or clock_ns % 1_000_000_000:
            raise ValueError("GTP supports whole-second initial bank within its C int range")
        for cmd, want in (("name", "Edax"), ("version", "4.7"), ("protocol_version", "2"),
                          ("set_game Othello", ""), ("boardsize 8", ""),
                          (f"time_settings {clock_ns // 1_000_000_000} 0 0", ""), ("clear_board", "")):
            self.expect(cmd, want)
        self.sync(opening)

    def choose(self, board, history, remaining_ns, received_ns, seq):
        self.sync(history)
        if self.board != board or board.natural_terminal():
            raise ValueError("turn OBF disagrees with native verified history or is terminal")
        # Subtract all elapsed adapter work after receipt, never refill on a move
        # or pass. The referee's end-to-end external deadline is authoritative.
        sampled = monotonic_ns()
        ms = max(0, (remaining_ns - max(0, sampled - received_ns)) // 1_000_000)
        self.event("bank", side=board.side, seq=seq, frame_remaining_ns=remaining_ns,
                   received_ns=received_ns, sampled_ns=sampled, native_milliseconds=ms)
        self.expect(f"time_left {COLOR[board.side]} {seconds_field(ms)} 0")
        move = self.cmd("genmove " + COLOR[board.side]).lower()
        if not re.fullmatch(r"(?:[a-h][1-8]|pass)", move):
            raise ValueError("unexpected native move")
        self.board = board.play(move)
        self.history += (move,)
        if self.p.poll() is not None:
            raise ChildProcessError(f"native exited before result: {self.p.returncode}")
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
                    self.pump.join(timeout=1.0)
                    clean = clean and not self.pump.is_alive()
                self.p.stdout.close()
                self.event("native_exit", returncode=self.p.returncode, graceful=clean)
                clean = clean and self.p.returncode == 0
        finally:
            for f in self.streams:
                f.close()
            self.events.close()
        return clean


def collect_requests(fd, inbox):
    # FileIO avoids holding a BufferedReader lock at interpreter shutdown if
    # native dies unexpectedly while the referee still owns its stdin pipe.
    pending = bytearray()
    try:
        while chunk := os.read(fd, 4096):
            pending.extend(chunk)
            while b"\n" in pending:
                line, _, pending = pending.partition(b"\n")
                inbox.put(("line", bytes(line) + b"\n", monotonic_ns()))
            if len(pending) >= protocol.MAX_LINE_BYTES:
                raise ValueError("adapter request exceeds line limit")
        if pending:
            raise ValueError("incomplete adapter request")
        inbox.put(("input_eof", None, monotonic_ns()))
    except (OSError, ValueError) as exc:
        inbox.put(("input_error", str(exc), monotonic_ns()))


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--bin", type=Path, required=True)
    ap.add_argument("--eval", type=Path, required=True)
    ap.add_argument("--audit", type=Path,
                    help="existing private game audit directory (or GOAL1_AUDIT_DIR); uses fresh per-seat subdir")
    args = ap.parse_args(argv)
    inbox = Queue()
    Thread(target=collect_requests, args=(sys.stdin.fileno(), inbox), daemon=True).start()
    kind, raw, _ = inbox.get()
    if kind != "line":
        raise ValueError("missing hello frame")
    game, side, limit, threads, opening = protocol.parse_hello(raw)
    parent = args.audit or (Path(os.environ["GOAL1_AUDIT_DIR"]) if "GOAL1_AUDIT_DIR" in os.environ else None)
    if parent is None:
        raise ValueError("an audit directory is required")
    driver = Edax(args.bin.resolve(), args.eval.resolve(), parent.resolve() / f"edax-{game}-{side}", threads, inbox)
    try:
        driver.ready(limit, opening)
        send = sys.stdout.buffer
        send.write(protocol.encode_ready(game))
        send.flush()
        prior_bank = limit
        prior_seq = -1
        while True:
            kind, raw, received = inbox.get()
            if kind == "input_eof":
                break
            if kind != "line":
                raise ChildProcessError(f"adapter input/native transport ended: {kind}")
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
            gid, seq, board, bank, history = protocol.parse_turn(raw)
            if (gid != game or seq <= prior_seq or board.side != side or bank > prior_bank):
                raise ValueError("game, sequence, seat or bank mismatch")
            move = driver.choose(board, history, bank, received, seq)
            send.write(protocol.encode_reply(game, seq, move))
            send.flush()
            prior_bank, prior_seq = bank, seq
    except BaseException as e:
        driver.event("adapter_failure", error=type(e).__name__, detail=str(e)[:300])
        raise
    finally:
        clean = driver.close()
    if not clean:
        raise ChildProcessError("native teardown failed (see audit)")


if __name__ == "__main__":
    try:
        main()
    except Exception as exc:
        print(f"edax adapter failed: {type(exc).__name__}: {exc}", file=sys.stderr, flush=True)
        raise SystemExit(2)
