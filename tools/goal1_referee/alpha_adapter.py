#!/usr/bin/env python3
"""Private cold native Alpha GTP adapter for the goal1-referee JSON-line protocol."""
import argparse
import hashlib
import json
import os
import queue
import re
import subprocess
import sys
import threading
import time
from pathlib import Path

sys.path.insert(0,str(Path(__file__).resolve().parent.parent))
from goal1_referee.protocol import parse_hello, parse_turn, parse_final, encode_ready, encode_reply, MAX_LINE_BYTES
from goal1_referee.rules import Board


def sha(path):
    with path.open("rb") as f: return hashlib.file_digest(f,"sha256").hexdigest()


class Native:
    def __init__(self,root,argv):
        self.inraw=(root/"stdin.bin").open("xb",buffering=0)
        self.outraw=(root/"stdout.bin").open("xb",buffering=0)
        err=(root/"stderr.bin").open("xb",buffering=0)
        self.log=(root/"events.jsonl").open("x",encoding="utf-8",buffering=1)
        self.p=subprocess.Popen(argv,stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=err,
                                bufsize=0,shell=False)
        err.close()
        self.seq=0
        self.closing=threading.Event()
        self.inbox=queue.Queue()
        self.note("spawn",argv=argv,pid=self.p.pid)
        self.watch=threading.Thread(target=self.monitor,daemon=True)
        self.watch.start()

    def note(self,event,**fields):
        self.log.write(json.dumps(dict(ns=time.monotonic_ns(),event=event,**fields))+"\n")

    def monitor(self):
        rc=self.p.wait()
        self.note("exit",code=rc,expected_shutdown=self.closing.is_set())
        if not self.closing.is_set():
            # If idle, EOF on the native wire must not wait for the player's next turn.
            # If active, the main reader must retain any buffered bytes before returning.
            # stdin to the supervisor will get EOF when the adapter terminates.
            self.inbox.put(None)

    def rpc(self,cmd):
        self.seq+=1
        req=f"{self.seq} {cmd}\n".encode("ascii")
        self.inraw.write(req);self.p.stdin.write(req);self.p.stdin.flush()
        lines=[]
        while True:
            raw=self.p.stdout.readline(16385)
            self.outraw.write(raw)
            if not raw or len(raw)>16384 or not raw.endswith(b"\n"):
                raise ValueError(f"native incomplete/long frame for request {self.seq}")
            raw=raw[:-1].removesuffix(b"\r")
            if not raw:break
            lines.append(raw.decode("ascii"))
            if len(lines)>256:raise ValueError("native frame too long")
        if len(lines)!=1:raise ValueError("expected one native reply line")
        m=re.fullmatch(r"=([0-9]+)(?: (.*))?",lines[0])
        if m is None or m[1]!=str(self.seq):raise ValueError("unmatched native GTP success frame")
        return m[2] or ""

    def ack(self,cmd):
        if self.rpc(cmd)!="":raise ValueError("unexpected GTP acknowledgment payload")

    def close(self):
        self.closing.set()
        try:
            self.p.stdin.close()
            # Keep any unconsumed native tail; off-protocol bytes invalidate a clean close.
            tail=self.p.stdout.read()
            self.outraw.write(tail)
            rc=self.p.wait()
            if rc!=0 or tail:raise ValueError(f"unclean native close: code={rc}, trailing={len(tail)}")
        finally:
            self.watch.join(1)
            self.p.stdout.close()
            self.inraw.close();self.outraw.close();self.log.close()


def seconds(ns):
    return "%d.%09d"%divmod(ns,1_000_000_000)


def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--engine",required=True,type=Path)
    p.add_argument("--weights",required=True,type=Path)
    p.add_argument("--tt-mb",type=int,default=64)
    args=p.parse_args()
    if not 1<=args.tt_mb<=4096:raise ValueError("invalid TT size")
    eng=args.engine.resolve(strict=True); weights=args.weights.resolve(strict=True)
    root=Path(os.environ["GOAL1_AUDIT_DIR"])
    game,side,clock,threads,opening=parse_hello(sys.stdin.buffer.readline(MAX_LINE_BYTES+1))
    argv=[str(eng),"gtp","--engine","pattern","--weights",str(weights),"--threads",str(threads),
          "--tt-mb",str(args.tt_mb),"--game-time-sec",seconds(clock)]
    with (root/"identity.json").open("x") as f:
        json.dump({"adapter":"alpha-gtp-v1","executable_sha256":sha(eng),"weights_sha256":sha(weights),
                   "argv":argv,"threads":threads,"clock_ns":clock,"tt_mb":args.tt_mb},f)
    native=Native(root,argv)
    board=Board.initial()
    applied=[]
    seq_prev=-1
    budget_prev=clock

    def sync(history):
        nonlocal board
        if len(history)<len(applied) or tuple(history[:len(applied)])!=tuple(applied):
            raise ValueError("history is not an extension of this native game")
        for token in history[len(applied):]:
            next_board=board.play(token)
            native.ack("play "+("black" if board.side=="X" else "white")+" "+token)
            applied.append(token);board=next_board
        if native.rpc("showboard")!=board.obf():raise ValueError("native/official board mismatch")

    try:
        if native.rpc("protocol_version")!="2" or native.rpc("name")!="AlphaOthello":
            raise ValueError("unexpected engine on native wire")
        native.ack("boardsize 8")
        native.ack("time_settings "+seconds(clock)+" 0 0")
        sync(opening)
        sys.stdout.buffer.write(encode_ready(game));sys.stdout.buffer.flush()
        # Take engine death as an immediate adapter failure even when waiting for a turn.
        def pump():
            while True:
                line=sys.stdin.buffer.readline(MAX_LINE_BYTES+1);native.inbox.put(line)
                if not line:break
        threading.Thread(target=pump,daemon=True).start()
        while True:
            line=native.inbox.get()
            if line is None: raise ValueError("native process exited while idle")
            if not line:break
            if native.p.poll() is not None:raise ValueError("native process exited before turn")
            if json.loads(line).get("op")=="final":
                final,history=parse_final(line,game)
                if tuple(history[:len(applied)])!=tuple(applied):
                    raise ValueError("final does not extend this game")
                # Advisory only: do not ask the native engine for a move or spend either clock.
                native.note("terminal_advisory",obf=final.obf(),plies=len(history))
                extra=native.inbox.get()
                if extra!=b"":raise ValueError("expected EOF after final")
                break
            received_ns=time.monotonic_ns()
            g,s,requested,budget,history=parse_turn(line)
            if g!=game or s<=seq_prev or requested.side!=side or budget>budget_prev:
                raise ValueError("game, sequence, side or bank mismatch")
            sync(history)
            if requested!=board:raise ValueError("request board and legal history disagree")
            label="black" if side=="X" else "white"
            sampled_ns=time.monotonic_ns()
            native_ns=max(0,budget-(sampled_ns-received_ns))
            if not native_ns:raise ValueError("no remaining budget before native dispatch")
            native.note("bank",request_ns=budget,received_ns=received_ns,sampled_ns=sampled_ns,native_ns=native_ns)
            native.ack("time_left "+label+" "+seconds(native_ns)+" 0")
            token=native.rpc("genmove "+label).lower()
            updated=board.play(token)
            if native.rpc("showboard")!=updated.obf():raise ValueError("native move/board mismatch")
            applied.append(token);board=updated;seq_prev=s;budget_prev=budget
            sys.stdout.buffer.write(encode_reply(game,s,token));sys.stdout.buffer.flush()
    finally:
        native.close()


if __name__=="__main__":
    try:main()
    except Exception as exc:
        print(type(exc).__name__+": "+str(exc),file=sys.stderr,flush=True)
        raise SystemExit(70)
