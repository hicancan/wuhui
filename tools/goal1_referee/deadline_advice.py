"""Opt-in versioned envelope for **local** same-domain advisory deadlines.

Only setup and turn requests (and the setup echo) are extended; an adapter's move,
the captured-LF deadline and the referee's adjudication remain protocol v1.
"""
import gzip
import hashlib
import os
import sys
import time
import uuid
from pathlib import Path
from . import protocol as wire

KIND = "absolute-perf-v1"


def clock_domain():
    """An implementation name alone does not prove a shared monotonic epoch."""
    clock = time.get_clock_info("perf_counter")
    if (sys.platform != "linux" or not clock.monotonic or clock.adjustable or
            clock.implementation != "clock_gettime(CLOCK_MONOTONIC)"):
        raise ValueError("absolute advice requires an attested local clock domain")
    try:
        boot = str(uuid.UUID(Path("/proc/sys/kernel/random/boot_id").read_text().strip()))
        try:
            ns = os.stat("/proc/self/ns/time")
            key = f"ns:{ns.st_dev}:{ns.st_ino}"
        except FileNotFoundError:
            # Absence from /proc is not evidence that namespaces are disabled.
            with gzip.open("/proc/config.gz", "rb") as src:
                if b"# CONFIG_TIME_NS is not set" not in src.read(4*1024*1024).splitlines():
                    raise ValueError("time namespace unavailable; absolute advice refused")
            key = "kernel:no-time-namespaces"
    except (OSError, EOFError, ValueError) as exc:
        raise ValueError("unverified monotonic clock domain; absolute advice refused") from exc
    # Only a digest traverses the local pipe; neither the boot ID nor host paths are logged.
    return hashlib.sha256(f"{KIND}|{boot}|{key}".encode("ascii")).hexdigest()


def wrap(line, domain, *, deadline_ns=None):
    if domain is None:
        return line  # stock protocol byte-for-byte
    obj = wire._decode(line)
    if obj["op"] not in ("hello","ready","turn") or (obj["op"]=="turn") != (deadline_ns is not None):
        raise wire.ProtocolError("invalid advisory envelope")
    obj.update(v=2, clock_advice=KIND, clock_domain=domain)
    if deadline_ns is not None:
        obj["deadline_ns"] = wire._number(deadline_ns,1,"deadline_ns")
    return wire._encode(obj)


def bare(line, op, domain):
    if domain is None:
        return line, None  # the strict v1 parser rejects v2, including stray fields
    obj = wire._decode(line)
    if (type(obj) is not dict or type(obj.get("v")) is not int or obj.get("v")!=2 or
            obj.get("op")!=op or obj.pop("clock_advice",None)!=KIND or
            obj.pop("clock_domain",None)!=domain):
        raise wire.ProtocolError("missing or foreign absolute advice clock/domain")
    obj["v"] = 1
    deadline = wire._number(obj.pop("deadline_ns",None),1,"deadline_ns") if op=="turn" else None
    return wire._encode(obj), deadline  # remaining fields go through the original strict parser


def hello(line):
    obj=wire._decode(line)
    domain=clock_domain() if type(obj) is dict and obj.get("v")==2 else None
    plain,_=bare(line,"hello",domain)
    return (*wire.parse_hello(plain),domain)


def ready(line, game, domain):
    plain,_=bare(line,"ready",domain)
    return wire.parse_ready(plain,game)


def turn(line, domain, received_ns):
    plain,deadline=bare(line,"turn",domain)
    fields=wire.parse_turn(plain)
    # Reject a future issue time; an expired deadline is valid and suppresses search.
    if deadline is not None and not 0 <= deadline-fields[3] <= received_ns:
        raise wire.ProtocolError("absolute advice is inconsistent with the bank or local receipt")
    return (*fields,deadline)
