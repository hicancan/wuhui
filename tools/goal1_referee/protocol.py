"""Bounded internal referee <-> adapter protocol. Not a native engine protocol."""
import json
import re

from .rules import Board, replay

MAX_LINE_BYTES = 4096  # includes required LF (optional immediately preceding CR)
_ID = re.compile(r"[0-9a-f]{32}")
_MOVE = re.compile(r"(?:[a-h][1-8]|pass)")
_MAX_INT = (1 << 63) - 1


class ProtocolError(ValueError):
    """Malformed or unexpected protocol message; never an engine move/score."""


def _fail(msg):
    raise ProtocolError(msg)


def _unique_pairs(pairs):
    d = {}
    for k, v in pairs:
        if k in d:
            _fail("duplicate JSON key")
        d[k] = v
    return d


def _token(v, pattern, label):
    if type(v) is not str or not pattern.fullmatch(v):
        _fail(f"invalid {label}")
    return v


def _number(v, minimum, label):
    if type(v) is not int or not minimum <= v <= _MAX_INT:
        _fail(f"invalid {label}")
    return v


def _encode(obj):
    return (json.dumps(obj, ensure_ascii=True, allow_nan=False, separators=(",", ":")) + "\n").encode("ascii")


def _decode(line):
    if type(line) is not bytes or not (1 <= len(line) <= MAX_LINE_BYTES) or not line.endswith(b"\n"):
        _fail("a bounded complete LF-terminated byte line is required")
    body = line[:-1].removesuffix(b"\r")
    if b"\r" in body or b"\n" in body:
        _fail("expected exactly one protocol line")
    try:
        obj = json.loads(body.decode("utf-8"), object_pairs_hook=_unique_pairs,
                         parse_constant=lambda _: _fail("non-finite number"))
    except (ValueError, RecursionError) as exc:
        raise ProtocolError("invalid JSON frame") from exc
    return obj


def _message_obj(obj, op, fields):
    if type(obj) is not dict or set(obj) != {"v", "op", "game"} | fields:
        _fail("unexpected or missing fields")
    if type(obj["v"]) is not int or obj["v"] != 1 or obj["op"] != op:
        _fail(f"expected version 1 {op} frame")
    _token(obj["game"], _ID, "game")
    return obj


def _message(line, op, fields):
    return _message_obj(_decode(line), op, fields)


def _base(game, op):
    return {"v": 1, "op": op, "game": _token(game, _ID, "game")}


def _seat(side, threads):
    if side not in ("X", "O") or type(threads) is not int or threads not in (1, 4):
        _fail("invalid seat or thread policy")


def encode_hello(game, side, clock_ns, threads, opening=()):
    _seat(side, threads)
    return _encode({**_base(game, "hello"), "side": side,
                    "clock_ns": _number(clock_ns, 1, "clock_ns"), "threads": threads, "opening": _history(opening)})


def parse_hello(line):
    d = _message(line, "hello", {"side", "clock_ns", "threads", "opening"})
    _seat(d["side"], d["threads"])
    return (d["game"], d["side"], _number(d["clock_ns"], 1, "clock_ns"),
            d["threads"], _history(d["opening"]))


def encode_ready(game):
    return _encode(_base(game, "ready"))


def parse_ready(line, game):
    d = _message(line, "ready", set())
    if d["game"] != _token(game, _ID, "expected game"):
        _fail("ready game mismatch")
    return d["game"]


def _history(values):
    if type(values) not in (list, tuple) or len(values) > 122:
        _fail("expected up to 122 history moves")
    return tuple(_token(value, _MOVE, "history move") for value in values)


def encode_turn(game, seq, board, remaining_ns, history=()):
    if not isinstance(board, Board):
        _fail("Board required")
    return _encode({**_base(game, "turn"), "seq": _number(seq, 0, "seq"), "obf": board.obf(),
                    "history": _history(history),
                    "remaining_ns": _number(remaining_ns, 1, "remaining_ns")})


def parse_turn(line):
    d = _message(line, "turn", {"seq", "obf", "remaining_ns", "history"})
    try:
        board = Board.from_obf(d["obf"])
    except ValueError as exc:
        raise ProtocolError("invalid board") from exc
    return (d["game"], _number(d["seq"], 0, "seq"), board,
            _number(d["remaining_ns"], 1, "remaining_ns"), _history(d["history"]))


def encode_reply(game, seq, move):
    return _encode({**_base(game, "move"), "seq": _number(seq, 0, "seq"), "move": _token(move, _MOVE, "move")})


def _bound_reply(d, game, seq):
    if d["game"] != _token(game, _ID, "expected game"):
        _fail("reply game mismatch")
    if _number(d["seq"], 0, "seq") != _number(seq, 0, "expected seq"):
        _fail("reply sequence mismatch")


def parse_reply(line, game, seq):
    d = _message(line, "move", {"seq", "move"})
    _bound_reply(d, game, seq)
    return _token(d["move"], _MOVE, "move")


_NATIVE_FAULTS = ("native_protocol_error", "native_illegal_move", "native_exit", "native_adapter_error")


def _fault_fields(kind, detail, code):
    if type(kind) is not str or kind not in _NATIVE_FAULTS:
        _fail("invalid native fault kind")
    if type(detail) is not str or not 1 <= len(detail) <= 240 or not detail.isprintable():
        _fail("invalid native fault detail")
    if kind == "native_exit":
        if type(code) is not int or not -_MAX_INT-1 <= code <= _MAX_INT:
            _fail("native_exit requires a signed integer code")
        return {"kind": kind, "detail": detail, "native_exit_code": code}
    if code is not None:
        _fail("unexpected native exit code")
    return {"kind": kind, "detail": detail}


def encode_fault(game, seq, kind, detail, native_exit_code=None):
    return _encode({**_base(game, "fault"), "seq": _number(seq, 0, "seq"),
                    **_fault_fields(kind, detail, native_exit_code)})


def encode_phase_fault(game, phase, kind, detail, native_exit_code=None):
    if phase not in ("setup", "idle"):
        _fail("invalid native fault phase")
    return _encode({**_base(game, "phase_fault"), "phase": phase,
                    **_fault_fields(kind, detail, native_exit_code)})


def parse_phase_fault(line, game):
    """Return a game-bound asynchronous fault, or None for a different frame."""
    obj = _decode(line)
    if type(obj) is not dict or obj.get("op") != "phase_fault":
        return None
    fields = {"phase", "kind", "detail"}
    if obj.get("kind") == "native_exit":
        fields.add("native_exit_code")
    d = _message_obj(obj, "phase_fault", fields)
    if d["game"] != _token(game, _ID, "expected game") or d["phase"] not in ("setup", "idle"):
        _fail("phase fault game or phase mismatch")
    return {"phase": d["phase"], **_fault_fields(d["kind"], d["detail"], d.get("native_exit_code"))}


def parse_decision(line, game, seq):
    """A move string, or validated structured native fault fields from the adapter."""
    obj = _decode(line)
    if type(obj) is dict and obj.get("op") == "fault":
        fields = {"seq", "kind", "detail"}
        if obj.get("kind") == "native_exit":
            fields.add("native_exit_code")
        d = _message_obj(obj, "fault", fields)
        _bound_reply(d, game, seq)
        return _fault_fields(d["kind"], d["detail"], d.get("native_exit_code"))
    d = _message_obj(obj, "move", {"seq", "move"})
    _bound_reply(d, game, seq)
    return _token(d["move"], _MOVE, "move")


def _final_state(board, history):
    history = _history(history)
    if not isinstance(board, Board):
        _fail("Board required")
    try:
        actual = replay(Board.initial(), history)
    except ValueError as exc:
        raise ProtocolError("illegal final history") from exc
    if actual != board or not actual.natural_terminal():
        _fail("final board must match a naturally terminal legal history")
    return board, history


def encode_final(game, board, history):
    board, history = _final_state(board, history)
    return _encode({**_base(game, "final"), "obf": board.obf(), "history": history})


def parse_final(line, game):
    """Advisory only, after terminal commit. No reply is required or permitted."""
    d = _message(line, "final", {"obf", "history"})
    if d["game"] != _token(game, _ID, "expected game"):
        _fail("final game mismatch")
    try:
        board = Board.from_obf(d["obf"])
    except ValueError as exc:
        raise ProtocolError("invalid final board") from exc
    return _final_state(board, d["history"])
