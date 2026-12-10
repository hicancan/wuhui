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
from goal1_referee.protocol import encode_hello, parse_ready, encode_turn, parse_decision, parse_phase_fault, ProtocolError
from goal1_referee.rules import Board
from goal1_referee import deadline_advice

now = time.perf_counter_ns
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


def clock_metadata():
    info = time.get_clock_info("perf_counter")
    first, second = now(), now()
    if not info.monotonic or info.adjustable or not 0 < info.resolution < 1 or second < first:
        raise ValueError("non-monotonic or invalid performance-counter clock")
    return {"source": "perf_counter_ns", "implementation": info.implementation,
            "resolution_seconds": info.resolution, "monotonic": info.monotonic,
            "adjustable": info.adjustable}


class Fault(Exception):
    def __init__(self, status, reason, offender=None, **details):
        super().__init__(reason)
        self.status, self.reason, self.offender, self.details = status, reason, offender, details


def validate(cfg):
    if not isinstance(cfg, dict) or not {"black", "white", "clock_ms"} <= set(cfg):
        raise ValueError("need black/white argv and clock_ms")
    if type(cfg.get("absolute_deadline_advice",False)) is not bool:
        raise ValueError("absolute_deadline_advice must be a boolean")
    if set(cfg) - {"absolute_deadline_advice"} - {"black","white","clock_ms","setup_ms","cleanup_ms","threads","opening","observer_lag_ms"}:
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
    def __init__(self, color, argv, root, events, observation_lock):
        self.color, self.events, self.root = color, events, root
        self.observation_lock = observation_lock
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
        with self.observation_lock:
            self.events.put((now(),self.color,kind,fields))

    def read(self):
        # Each native read is one capture batch. Stamp and publish every complete
        # frame in that batch under the terminal gate's lock. Do not hold it over
        # blocking OS reads or raw-file writes.
        buf=bytearray()
        reported=False
        batch=0
        try:
            while True:
                chunk=os.read(self.p.stdout.fileno(),65536)
                if not chunk: break
                batch+=1
                if not reported:
                    with self.observation_lock:
                        t=now()
                        buf.extend(chunk)
                        while True:
                            end=buf.find(b"\n")
                            if end>=MAX_LINE or (end<0 and len(buf)>=MAX_LINE):
                                self.events.put((t,self.color,"oversize",{"capture_batch":batch}))
                                reported=True;buf.clear();break
                            if end<0: break
                            line=bytes(buf[:end+1]); del buf[:end+1]
                            self.events.put((t,self.color,"line",{"line":line,"capture_batch":batch}))
                self.outfile.write(chunk)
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
        self.observation_lock=threading.Lock()
        self.clock=clock_metadata()
        self.domain=deadline_advice.clock_domain() if cfg.get("absolute_deadline_advice",False) else None
        self.log=(root/"events.jsonl").open("x",encoding="utf-8",buffering=1)
        self.banks={c:cfg["clock_ms"]*1_000_000 for c in COLORS}
        self.history=list(cfg["opening"])
        self.replies=0
        self.exit_seen={}
        self.hello_sent=set()
        self.ready=set()
        self.cleaning=False
        self.record("start",game=self.game,utc=utc(),platform=platform.platform(),
                    monotonic_clock=self.clock["implementation"],clock=self.clock)

    def record(self, event, **data):
        self.log.write(json.dumps({"seen_ns":now(),"event":event,**data},separators=(",",":"))+"\n")

    def event(self, item, deadline, *, defer_exit=False, active=None):
        t,c,k,f=item
        self.record("io",kind=k,color=c,at_ns=t,**({a:v for a,v in f.items() if a!="line"}),
                    **({"line_bytes":len(f["line"])} if k=="line" else {}))
        if k=="exit": self.exit_seen[c]=(t,f["code"])
        if k=="eof": self.seats[c].eof_seen_at=t
        if self.cleaning or (defer_exit and k=="exit"): return
        if k=="line":
            self.phase_fault(item,deadline,active)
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
                status=("setup_error" if c not in self.ready else
                        ("abnormal_exit" if t<=deadline else "observer_invalid"))
                reason={"setup_error":"adapter exited before ready",
                        "abnormal_exit":"adapter exited before natural terminal",
                        "observer_invalid":"exit/deadline order unresolved"}[status]
                raise Fault(status,reason,c,exit_code=rc,observation=k,at_ns=t)
            raise Fault("protocol_error","adapter "+k+" while live",c,at_ns=t)

    def phase_fault(self,item,deadline,active):
        t,c,_,fields=item
        try: native=parse_phase_fault(fields["line"],self.game)
        except ProtocolError: return  # continue to the ordinary syntax/ownership gate
        if native is None: return
        phase=native["phase"]
        if phase=="setup" and (c not in self.hello_sent or c in self.ready):
            raise Fault("protocol_error","unexpected setup fault phase",c)
        if phase=="idle" and c not in self.ready:
            raise Fault("protocol_error","idle fault before ready",c)
        status={"native_exit":"abnormal_exit","native_illegal_move":"illegal_move",
                "native_protocol_error":"protocol_error","native_adapter_error":"observer_invalid"}[native["kind"]]
        overlap=phase=="idle" and active is not None and active[0]==c and t>=active[1]
        if phase=="setup":
            status="setup_error"
        elif overlap or t>deadline:
            # A dispatched turn need not have reached the adapter. Preserve the
            # fault provenance, but don't certify either phase or a clock flag.
            status="observer_invalid"
        self.record("native_fault",color=c,at_ns=t,dispatch_overlap=overlap,**native)
        raise Fault(status,native["detail"],c,native_fault=native,at_ns=t,dispatch_overlap=overlap)

    def receive(self,c,start,deadline,setup=False):
        while True:
            try:
                # A process exit notification can beat the stdout reader to
                # bytes the process already wrote. Keep reading through EOF or a
                # bounded grace period; this never extends a valid move deadline.
                exit_end=min((t+50_000_000 for t, _ in self.exit_seen.values()),default=deadline)
                wake=min(deadline,exit_end)
                item=self.events.get(timeout=max(0,wake-now())/1e9)
            except queue.Empty:
                # One final queue inspection *before* consulting process liveness. An exited
                # child with no timely observation is not proof of a clock flag.
                try: item=self.events.get_nowait()
                except queue.Empty:
                    check=now()
                    if self.exit_seen and check>=wake:
                        name,(t,rc)=min(self.exit_seen.items(),key=lambda x:x[1][0])
                        if t<=deadline:
                            status="abnormal_exit" if name in self.ready else "setup_error"
                            raise Fault(status,"adapter exited before a complete decision" if name in self.ready
                                        else "adapter exited before ready",name,exit_code=rc,observation="exit",at_ns=t)
                    if check<deadline: continue
                    for name,s in self.seats.items():
                        if s.p.poll() is not None:
                            status="observer_invalid" if name in self.ready else "setup_error"
                            raise Fault(status,"exit/deadline order unresolved" if name in self.ready
                                        else "adapter exited before ready",name,exit_code=s.p.returncode,
                                        deadline_ns=deadline,observed_ns=check)
                    if check-deadline>self.cfg["observer_lag_ms"]*1_000_000:
                        raise Fault("observer_invalid","deadline observer late",c,deadline_ns=deadline,observed_ns=check)
                    raise Fault("setup_error" if setup else "timeout",
                                "readiness deadline (unscored)" if setup else "live adapter exceeded its bank",
                                c,deadline_ns=deadline,observed_ns=check)
            t,name,k,f=item
            self.event(item,deadline,defer_exit=True,active=None if setup else (c,start))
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
        if self.domain is not None:
            line=deadline_advice.wrap(line,self.domain,deadline_ns=None if setup else deadline)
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
        # Establish the ordering cutoff with the same lock as batch capture;
        # bytes becoming observable later (including events in the same clock
        # tick) cannot cross it. Drain already-observed events before committing.
        with self.observation_lock:
            cutoff=now()
            pending=[]
            while True:
                try: pending.append(self.events.get_nowait())
                except queue.Empty: break
        self.record("terminal_gate",at_ns=cutoff,pending=len(pending))
        fault=None
        for item in pending:
            try:
                self.event(item,cutoff)
                if item[2]=="line":
                    raise Fault("protocol_error","unsolicited adapter output before terminal cutoff",item[1],
                                at_ns=item[0],cutoff_ns=cutoff,capture_batch=item[3]["capture_batch"])
            except Fault as e:
                if fault is None: fault=e
        if fault is not None: raise fault
        # receive() may have deferred an exit to read its buffered decision.
        # A valid move is not permission for that adapter to exit before cutoff.
        if self.exit_seen:
            color,(at,rc)=min(self.exit_seen.items(),key=lambda x:x[1][0])
            raise Fault("abnormal_exit","adapter exited before terminal cutoff",color,
                        exit_code=rc,observation="exit",at_ns=at,cutoff_ns=cutoff)
        frozen={"game":self.game,"at_ns":cutoff,"utc":utc(),"wdl":board.wdl(),
                "discs":list(board.discs()),"obf":board.obf(),"history":list(self.history),
                "formal_eligible":False}
        path=self.root/"terminal.json"
        with path.open("x",encoding="utf-8") as f:
            json.dump(frozen,f,separators=(",",":")); f.write("\n");f.flush();os.fsync(f.fileno())
        self.record("terminal_frozen",at_ns=frozen["at_ns"],persisted_ns=now(),wdl=frozen["wdl"],discs=frozen["discs"])

    def play(self,board):
        cfg=self.cfg
        for c in COLORS:
            try: self.seats[c]=Seat(c,cfg[c],self.root,self.events,self.observation_lock)
            except Exception as e: raise Fault("setup_error",str(e),c) from e
            self.record("spawn",color=c,pid=self.seats[c].p.pid,argv=cfg[c])
        for c in COLORS:
            self.hello_sent.add(c)
            self.exchange(c,encode_hello(self.game,SIDE[c],self.banks[c],cfg["threads"],self.history),
                          lambda line:deadline_advice.ready(line,self.game,self.domain),setup=True)
            self.ready.add(c)
        while not board.natural_terminal():
            c="black" if board.side=="X" else "white"
            if not board.legal_moves():
                # An individual forced pass is not a terminal board, nor a W/D/L.
                mv="pass"
                self.record("forced_pass",color=c,ply=len(self.history),board=board.obf())
            else:
                seq=self.replies
                if self.banks[c]==0:
                    self.record("clock_exhausted",color=c,seq=seq,ply=len(self.history),budget_before_ns=0)
                    raise Fault("timeout","zero bank before required placement",c,
                                budget_before_ns=0,deadline_policy="no_turn_dispatched")
                mv=self.exchange(c,encode_turn(self.game,seq,board,self.banks[c],self.history),
                                 lambda line:parse_decision(line,self.game,seq))
                if isinstance(mv,dict):
                    status={"native_exit":"abnormal_exit","native_illegal_move":"illegal_move",
                            "native_protocol_error":"protocol_error",
                            "native_adapter_error":"observer_invalid"}[mv["kind"]]
                    self.record("native_fault",color=c,seq=seq,**mv)
                    raise Fault(status,mv["detail"],c,native_fault=mv)
                self.replies+=1
            try: updated=board.play(mv)
            except (ValueError,TypeError) as e: raise Fault("illegal_move",str(e),c,move=mv) from e
            self.record("move",color=c,ply=len(self.history),move=mv,before=board.obf(),after=updated.obf())
            self.history.append(mv);board=updated
        self.freeze(board)
        return board

    def cleanup(self,board,*,native_fault=False):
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
        if not natural and not native_fault:
            for s in self.seats.values(): s.kill_tree()
        # A validated fault already ended the attempt without WDL. Let its
        # bridge reap its child and flush sidecars before enforcing custody.
        # This grace is untimed cleanup, unavailable to a live timed-out seat.
        grace_ms = min(self.cfg["cleanup_ms"],1000) if native_fault else self.cfg["cleanup_ms"]
        end=now()+grace_ms*1_000_000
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
        issues=game.cleanup(endboard,native_fault="native_fault" in result.get("details",{}))
    except Exception as e:
        issues=[(None,"cleanup_error",repr(e))]
        for seat in game.seats.values():
            try:seat.kill_tree()
            except OSError:pass
    result.update(utc_end=utc(),banks_ns=game.banks,history=game.history,engine_replies=game.replies,
                  cleanup_observations=issues,clock=game.clock,clock_note="Separate wall banks. Non-timeout failed exchanges have no completed charge; see exchange_fault.")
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
