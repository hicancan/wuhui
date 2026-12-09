#!/usr/bin/env python3
"""One fresh pair of candidate referee adapters; never adjudicate a fault as W/D/L."""
from __future__ import annotations

import argparse
import datetime as dt
import hashlib
import json
import os
import platform
import queue
import secrets
import signal
import subprocess
import sys
import threading
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
from goal1_referee.protocol import encode_hello, parse_ready, encode_turn, parse_reply
from goal1_referee.rules import Board

now = time.monotonic_ns
COLORS = ("black", "white")
SIDE = {"black": "X", "white": "O"}
MAX_LINE = 4096


def utc():
    return dt.datetime.now(dt.timezone.utc).isoformat()


def digest(file):
    with file.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def jsonfile(path, val):
    with path.open("x", encoding="utf-8") as f:
        json.dump(val, f, ensure_ascii=True, allow_nan=False, indent=2)
        f.write("\n")


class Fault(Exception):
    def __init__(self, status, reason, offender=None, **details):
        super().__init__(reason)
        self.status, self.reason, self.offender, self.details = status, reason, offender, details


def validate(cfg):
    if not isinstance(cfg, dict) or not {"black", "white", "clock_ms"} <= set(cfg):
        raise ValueError("need black/white argv and clock_ms")
    if set(cfg) - {"black","white","clock_ms","setup_ms","cleanup_ms","threads","opening","observer_lag_ms"}:
        raise ValueError("unknown config key")
    for c in COLORS:
        if not isinstance(cfg[c],list) or not cfg[c] or not all(type(x) is str and x and "\x00" not in x for x in cfg[c]):
            raise ValueError(c + " requires a nonempty argv list; no command shell")
    for k,default,maximum in (("clock_ms",None,86_400_000),("setup_ms",30_000,300_000),
                              ("cleanup_ms",2_000,30_000),("observer_lag_ms",25,1000)):
        cfg.setdefault(k,default)
        if type(cfg[k]) is not int or not 1 <= cfg[k] <= maximum:
            raise ValueError(f"bad {k}")
    cfg.setdefault("threads",1)
    if type(cfg["threads"]) is not int or cfg["threads"] not in (1,4):
        raise ValueError("threads must be 1 or 4")
    cfg.setdefault("opening",[])
    if type(cfg["opening"]) is not list or len(cfg["opening"]) > 122:
        raise ValueError("opening must be a list of moves from initial board")
    board=Board.initial()
    for mv in cfg["opening"]:
        board=board.play(mv)
    return board


class Seat:
    def __init__(self, color, argv, root, events):
        self.color, self.events, self.root = color, events, root
        self.writer_q, self.threads = queue.Queue(), []
        self.eof_seen_at = None
        self.job=None
        self.p=None
        self.infile=self.outfile=self.errfile=None
        try:
            self.infile = (root/f"{color}.stdin.bin").open("xb", buffering=0)
            self.outfile = (root/f"{color}.stdout.bin").open("xb", buffering=0)
            self.errfile = (root/f"{color}.stderr.bin").open("xb", buffering=0)
            native=root/f"{color}.native"
            native.mkdir()
            start=subprocess.Popen
            if os.name=="nt":
                from goal1_referee.windows_job import WinJob
                self.job=WinJob();start=self.job.start
            self.p = start(argv, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                stderr=self.errfile, bufsize=0, shell=False, start_new_session=(os.name=="posix"),
                env={**os.environ, "GOAL1_AUDIT_DIR":str(native.resolve()), "GOAL1_COLOR":color})
            self.errfile.close()  # child owns a duplicate
            for fn in (self.read, self.write, self.wait):
                t=threading.Thread(target=fn,daemon=True,name=color+"-"+fn.__name__)
                t.start();self.threads.append(t)
        except BaseException:
            self.writer_q.put(None)
            if self.p is not None:
                try:self.kill_tree()
                except OSError:pass
                self.p.wait(timeout=2)
            if self.job:self.job.close()
            for t in self.threads:t.join(1)
            for f in (self.infile,self.outfile,self.errfile):
                if f is not None and not f.closed:f.close()
            if self.p is not None:
                for f in (self.p.stdin,self.p.stdout):
                    if f is not None and not f.closed:f.close()
            raise

    def emit(self, kind, **fields):
        self.events.put((now(),self.color,kind,fields))

    def read(self):
        # Retain every output byte, including malformed, partial and post-fault data.
        buf=bytearray()
        reported=False
        try:
            while True:
                chunk=os.read(self.p.stdout.fileno(),65536)
                if not chunk: break
                t=now()
                self.outfile.write(chunk)
                if reported: continue
                buf.extend(chunk)
                while True:
                    end=buf.find(b"\n")
                    if end>=MAX_LINE or (end<0 and len(buf)>=MAX_LINE):
                        self.events.put((t,self.color,"oversize",{}));reported=True;buf.clear();break
                    if end<0: break
                    line=bytes(buf[:end+1]); del buf[:end+1]
                    self.events.put((t,self.color,"line",{"line":line}))
            if buf and not reported: self.emit("partial",length=len(buf))
            self.emit("eof")
        except (OSError,ValueError) as e:
            self.emit("capture_error",detail=str(e))
        finally:
            self.p.stdout.close();self.outfile.close()

    def write(self):
        try:
            while True:
                buf=self.writer_q.get()
                if buf is None: break
                view=memoryview(buf)
                while view:
                    n=os.write(self.p.stdin.fileno(),view)
                    if not n: raise OSError("short pipe write")
                    self.infile.write(view[:n]);view=view[n:]
        except (OSError,ValueError) as e:
            self.emit("write_error",detail=str(e))
        finally:
            self.p.stdin.close();self.infile.close()

    def wait(self):
        self.emit("exit",code=self.p.wait())

    def command(self,line):
        self.writer_q.put(line)

    def kill_tree(self):
        # On POSIX signal the entire fresh adapter process group, even after leader exit.
        try:
            if os.name=="posix": os.killpg(self.p.pid,signal.SIGKILL)
            elif self.job:self.job.kill()
            elif self.p.poll() is None: self.p.kill()
        except ProcessLookupError: pass


class Game:
    def __init__(self,cfg,root):
        self.cfg,self.root=cfg,root
        self.game=secrets.token_hex(16)
        self.seats={}
        self.events=queue.Queue()
        self.log=(root/"events.jsonl").open("x",encoding="utf-8",buffering=1)
        self.banks={c:cfg["clock_ms"]*1_000_000 for c in COLORS}
        self.history=list(cfg["opening"])
        self.replies=0
        self.exit_seen={}
        self.cleaning=False
        self.record("start",game=self.game,utc=utc(),platform=platform.platform(),
                    monotonic_clock=time.get_clock_info("monotonic").implementation)

    def record(self, event, **data):
        self.log.write(json.dumps({"seen_ns":now(),"event":event,**data},separators=(",",":"))+"\n")

    def event(self, item, deadline):
        t,c,k,f=item
        self.record("io",kind=k,color=c,at_ns=t,**({a:v for a,v in f.items() if a!="line"}),
                    **({"line_bytes":len(f["line"])} if k=="line" else {}))
        if k=="exit": self.exit_seen[c]=(t,f["code"])
        if k=="eof": self.seats[c].eof_seen_at=t
        if self.cleaning: return
        if k in ("oversize","partial"): raise Fault("protocol_error",k,c)
        if k=="capture_error": raise Fault("observer_invalid",k,c,**f)
        if k in ("exit","eof","write_error"):
            p=self.seats[c].p
            if k=="eof" and p.poll() is None:
                # EOF can be visible just before the kernel publishes a child exit.
                try: p.wait(timeout=.05)
                except subprocess.TimeoutExpired: pass
            rc=p.poll()
            if rc is not None:
                status="abnormal_exit" if t<=deadline else "observer_invalid"
                raise Fault(status,"adapter exited before natural terminal" if status=="abnormal_exit"
                            else "exit/deadline order unresolved",c,exit_code=rc,observation=k,at_ns=t)
            raise Fault("protocol_error","adapter "+k+" while live",c,at_ns=t)

    def receive(self,c,start,deadline,setup=False):
        while True:
            try:
                item=self.events.get(timeout=max(0,deadline-now())/1e9)
            except queue.Empty:
                # One final queue inspection *before* consulting process liveness. An exited
                # child with no timely observation is not proof of a clock flag.
                try: item=self.events.get_nowait()
                except queue.Empty:
                    check=now()
                    for name,s in self.seats.items():
                        if s.p.poll() is not None:
                            raise Fault("observer_invalid","exit/deadline order unresolved",name,
                                        exit_code=s.p.returncode,deadline_ns=deadline,observed_ns=check)
                    if check-deadline>self.cfg["observer_lag_ms"]*1_000_000:
                        raise Fault("observer_invalid","deadline observer late",c,deadline_ns=deadline,observed_ns=check)
                    raise Fault("setup_error" if setup else "timeout",
                                "readiness deadline (unscored)" if setup else "live adapter exceeded its bank",
                                c,deadline_ns=deadline,observed_ns=check)
            t,name,k,f=item
            self.event(item,deadline)
            if k!="line": continue
            if name!=c or t<start:
                raise Fault("protocol_error","unsolicited adapter output",name)
            if t>deadline:
                rc=self.seats[c].p.poll()
                if rc is not None or t-deadline>self.cfg["observer_lag_ms"]*1_000_000:
                    raise Fault("observer_invalid","late line: exit or observer ordering unresolved",c,
                                deadline_ns=deadline,observed_ns=t,exit_code=rc)
                raise Fault("setup_error" if setup else "timeout","complete line received past deadline",c,
                            deadline_ns=deadline,observed_ns=t)
            return t,f["line"]

    def exchange(self,c,line,parse,*,setup=False):
        # Clock starts before dispatch to writer, ends at observed LF, not after parsing.
        # Captured receipt timestamp, not queue-consumer scheduling, decides timeliness.
        budget=self.cfg["setup_ms"]*1_000_000 if setup else self.banks[c]
        s=now(); deadline=s+budget
        self.seats[c].command(line)
        self.record("send",phase="setup" if setup else "turn",color=c,seq=self.replies,
                    start_ns=s,deadline_ns=deadline,budget_before_ns=budget)
        try:
            t,reply=self.receive(c,s,deadline,setup)
        except Fault as fault:
            if not setup and fault.status=="timeout":self.banks[c]=0
            self.record("exchange_fault",phase="setup" if setup else "turn",color=c,seq=self.replies,
                        start_ns=s,deadline_ns=deadline,budget_before_ns=budget,status=fault.status,
                        exhausted=(not setup and fault.status=="timeout"),details=fault.details)
            raise
        if not setup:self.banks[c]-=t-s
        self.record("receive",phase="setup" if setup else "turn",color=c,seq=self.replies,
                    start_ns=s,end_ns=t,charge_ns=0 if setup else t-s,budget_after_ns=self.banks[c])
        try: return parse(reply)
        except (ValueError,TypeError,KeyError) as e: raise Fault("protocol_error",str(e),c) from e

    def freeze(self,board):
        # Linearization point: persistence of the legal board precedes every advisory
        # send/close. No result observed after this record can change this board verdict.
        frozen={"game":self.game,"at_ns":now(),"utc":utc(),"wdl":board.wdl(),
                "discs":list(board.discs()),"obf":board.obf(),"history":list(self.history),
                "formal_eligible":False}
        path=self.root/"terminal.json"
        with path.open("x",encoding="utf-8") as f:
            json.dump(frozen,f,separators=(",",":")); f.write("\n");f.flush();os.fsync(f.fileno())
        self.record("terminal_frozen",at_ns=frozen["at_ns"],wdl=frozen["wdl"],discs=frozen["discs"])

    def play(self,board):
        cfg=self.cfg
        for c in COLORS:
            try: self.seats[c]=Seat(c,cfg[c],self.root,self.events)
            except Exception as e: raise Fault("setup_error",str(e),c) from e
            self.record("spawn",color=c,pid=self.seats[c].p.pid,argv=cfg[c])
        for c in COLORS:
            self.exchange(c,encode_hello(self.game,SIDE[c],self.banks[c],cfg["threads"],self.history),
                          lambda line:parse_ready(line,self.game),setup=True)
        while not board.natural_terminal():
            c="black" if board.side=="X" else "white"
            if not board.legal_moves():
                # An individual forced pass is not a terminal board, nor a W/D/L.
                mv="pass"
                self.record("forced_pass",color=c,ply=len(self.history),board=board.obf())
            else:
                seq=self.replies
                mv=self.exchange(c,encode_turn(self.game,seq,board,self.banks[c],self.history),
                                 lambda line:parse_reply(line,self.game,seq))
                self.replies+=1
            try: updated=board.play(mv)
            except (ValueError,TypeError) as e: raise Fault("illegal_move",str(e),c,move=mv) from e
            self.record("move",color=c,ply=len(self.history),move=mv,before=board.obf(),after=updated.obf())
            self.history.append(mv);board=updated
        self.freeze(board)
        return board

    def cleanup(self,board):
        natural=board is not None
        self.cleaning=True
        unexpected=[]
        # Close adapter stdin gracefully for natural terminals. The adapters are persistent:
        # early exit is an error. Preserve pre-close observation state as well as exit codes.
        for c,seat in self.seats.items():
            if natural and seat.p.poll() is not None:
                unexpected.append((c,"premature_exit",seat.p.returncode))
        if natural:
            from goal1_referee.protocol import encode_final
            for color,seat in self.seats.items():
                try:
                    seat.command(encode_final(self.game,board,self.history))
                    self.record("final_advisory",color=color)
                except Exception as e:
                    unexpected.append((color,"final_advisory_error",str(e)))
        for s in self.seats.values(): s.writer_q.put(None)
        if not natural:
            for s in self.seats.values(): s.kill_tree()
        end=now()+self.cfg["cleanup_ms"]*1_000_000
        for c,s in self.seats.items():
            try: rc=s.p.wait(timeout=max(0,(end-now())/1e9))
            except subprocess.TimeoutExpired:
                unexpected.append((c,"shutdown_timeout",None)); s.kill_tree()
                try: rc=s.p.wait(1)
                except subprocess.TimeoutExpired: rc=None
            if natural and rc!=0:unexpected.append((c,"nonzero_close",rc))
            self.record("close",color=c,exit_code=rc)
            # If the adapter left descendants in its own POSIX group, invalidate natural outcome.
            if os.name=="posix":
                try: os.killpg(s.p.pid,0)
                except ProcessLookupError: pass
                else:
                    unexpected.append((c,"orphan_process_group",None));s.kill_tree()
            if s.job:
                try:
                    if s.job.active():
                        unexpected.append((c,"job_descendants_after_close",s.job.active()));s.job.kill()
                finally:s.job.close()
        for c,s in self.seats.items():
            for th in s.threads:
                th.join(1)
                if th.is_alive(): unexpected.append((c,"undrained_capture",th.name))
        while True:
            try: item=self.events.get_nowait()
            except queue.Empty:break
            self.event(item,end)
            if item[2] not in ("eof","exit"):unexpected.append((item[1],item[2],item[3].get("detail")))
        return unexpected


def run(cfg,root,board):
    game=Game(cfg,root)
    endboard=None
    result={"schema":1,"game":game.game,"wdl":None,"offender":None,"discs":None,"formal_eligible":False}
    try:
        endboard=game.play(board)
        result.update(status="natural",reason="neither side has a legal placement")
    except Fault as e:
        result.update(status=e.status,reason=e.reason,offender=e.offender,details=e.details)
    except Exception as e:
        result.update(status="observer_invalid",reason=type(e).__name__+": "+str(e))
    if endboard is not None:
        result.update(wdl=endboard.wdl(),discs=list(endboard.discs()),final_obf=endboard.obf())
    try:
        issues=game.cleanup(endboard)
    except Exception as e:
        issues=[(None,"cleanup_error",repr(e))]
        for seat in game.seats.values():
            try:seat.kill_tree()
            except OSError:pass
    result.update(utc_end=utc(),banks_ns=game.banks,history=game.history,engine_replies=game.replies,
                  cleanup_observations=issues,clock_note="Separate wall banks. Non-timeout failed exchanges have no completed charge; see exchange_fault.")
    game.record("result",status=result["status"],wdl=result["wdl"])
    game.log.close()
    result["artifacts"]={str(p.relative_to(root)):{"bytes":p.stat().st_size,"sha256":digest(p)}
                         for p in sorted(root.rglob("*")) if p.is_file() and not p.is_symlink()}
    jsonfile(root/"result.json",result)
    return 0 if result["status"]=="natural" else 2


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--config",required=True,type=Path)
    parser.add_argument("--out",required=True,type=Path)
    opts=parser.parse_args()
    try:
        original=opts.config.read_bytes()
        cfg=json.loads(original)
        board=validate(cfg)
        opts.out.mkdir(parents=True,exist_ok=False)
        (opts.out/"input.json").write_bytes(original)
        jsonfile(opts.out/"settings.json",cfg)
        return run(cfg,opts.out,board)
    except (OSError,ValueError,TypeError) as e:
        print("referee: "+str(e),file=sys.stderr)
        return 2


if __name__=="__main__":
    raise SystemExit(main())
