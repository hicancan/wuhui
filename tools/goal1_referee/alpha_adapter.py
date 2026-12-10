#!/usr/bin/env python3
"""Persistent Alpha GTP bridge; game/phase faults are distinct from timed turns."""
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
from contextlib import ExitStack
from pathlib import Path

sys.path.insert(0,str(Path(__file__).resolve().parent.parent))
from goal1_referee.adapter_input import AdapterInput
from goal1_referee import deadline_advice
from goal1_referee.dispatch_clock import available_ns, clock_info
from goal1_referee.protocol import (encode_fault, encode_phase_fault, encode_ready, encode_reply,
                                    parse_final, parse_hello, parse_turn)
from goal1_referee.rules import Board, IllegalMove


def sha(path):
    with path.open("rb") as f:return hashlib.file_digest(f,"sha256").hexdigest()


class NativeFault(Exception):
    def __init__(self,kind,detail,rc=None):
        super().__init__(detail)
        self.kind,self.code=kind,rc


class ControllerClosed(Exception):
    pass


def protocol_error(message):
    return NativeFault("native_protocol_error",message)


def seconds(ns):
    return "%d.%09d"%divmod(ns,1_000_000_000)



WIRE_QUANTUM_NS=1_000_000  # Both published advice and post-ack search gate use whole milliseconds.


def dispatch_move(native,label,bank_ns,received_ns,seq,now=time.perf_counter_ns,*,deadline_ns=None):
    """Return a native token, or None to wait silently for the referee's disposition."""
    sampled=now()
    advised=available_ns(bank_ns,received_ns,sampled,WIRE_QUANTUM_NS,deadline_ns=deadline_ns)
    try:
        if advised:
            native.ack("time_left "+label+" "+seconds(advised)+" 0")
    finally:
        native.note("bank",request_ns=bank_ns,received_ns=received_ns,sampled_ns=sampled,
                    native_ns=advised,wire_quantum_ns=WIRE_QUANTUM_NS, **({"deadline_ns":deadline_ns} if deadline_ns is not None else {}))
    before_move=now()
    available=available_ns(bank_ns,received_ns,before_move,WIRE_QUANTUM_NS,deadline_ns=deadline_ns)
    if not advised or not available:
        native.note("dispatch_suppressed",seq=seq,received_ns=received_ns,sampled_ns=before_move,
                    available_ns=available,wire_quantum_ns=WIRE_QUANTUM_NS,time_left_sent=bool(advised))
        return None
    return native.rpc("genmove "+label).lower()

def wire(frame):
    sys.stdout.buffer.write(frame);sys.stdout.buffer.flush()


class Native:
    def __init__(self,root,argv,outer):
        self.stack=ExitStack()
        self.p=self.pump=self.watcher=None
        self.closing=threading.Event()
        self.replies=queue.Queue()
        self.outer=outer
        self.lock=threading.Lock()
        self.seq=0
        self.packet_id=self.consumed_id=0
        try:
            self.log=self.stack.enter_context((root/"events.jsonl").open("x",encoding="utf-8",buffering=1))
            self.raw_in=self.stack.enter_context((root/"stdin.bin").open("xb",buffering=0))
            self.raw_out=self.stack.enter_context((root/"stdout.bin").open("xb",buffering=0))
            err=self.stack.enter_context((root/"stderr.bin").open("xb",buffering=0))
            self.p=subprocess.Popen(argv,stdin=subprocess.PIPE,stdout=subprocess.PIPE,
                                    stderr=err,bufsize=0,shell=False)
            self.note("spawn",argv=argv,pid=self.p.pid)
            # Publish a complete observed chunk at once, preserving even malformed
            # bytes. rpc() frames GTP directly and rejects surplus in the same chunk.
            def publish(kind,val):
                # Only the native capture thread publishes numbered packets. The
                # native RPC reader consumes them. An unused packet also wakes the
                # idle adapter without confusing an old, already-consumed reply.
                self.packet_id+=1
                packet_id=self.packet_id
                self.replies.put((kind,val,packet_id))
                self.outer.put(("native_notice",packet_id,time.perf_counter_ns()))
            def chunk(data):
                self.raw_out.write(data)
                publish("data",data)
            self.pump=AdapterInput(lambda line:publish("eof",None) if line==b"" else None,
                lambda error:publish("read_error",str(error)),
                fd=self.p.stdout.fileno(),max_line=16384,on_chunk=chunk)
            self.pump.start()
            self.watcher=threading.Thread(target=self.monitor,name="native-exit",daemon=False)
            self.watcher.start()
        except BaseException:
            self.close(False)
            raise

    def note(self,event,**details):
        with self.lock:
            self.log.write(json.dumps(dict(ns=time.perf_counter_ns(),event=event,**details))+"\n")

    def monitor(self):
        rc=self.p.wait()
        self.note("exit",code=rc,expected_shutdown=self.closing.is_set())
        self.replies.put(("exit",rc,0))
        self.outer.put(("native_exit",rc,time.perf_counter_ns()))

    def transport_fault(self,reason):
        rc=self.p.poll()
        if rc is None:
            # A pipe can report EOF one scheduler tick before waitpid reports an exit.
            try:rc=self.p.wait(timeout=.025)
            except subprocess.TimeoutExpired:pass
        if rc is not None:return NativeFault("native_exit",reason,rc)
        return protocol_error(reason+" while the native process is still alive")

    def read_event(self,event):
        kind,val,packet_id=event
        self.consumed_id=max(self.consumed_id,packet_id)
        if kind=="exit":raise NativeFault("native_exit","native exited during active request",val)
        if kind=="eof":raise self.transport_fault("native output closed")
        if kind=="read_error":raise self.transport_fault("native output error: "+val)
        if kind=="controller_eof":raise ControllerClosed()
        if kind!="data":raise NativeFault("native_adapter_error","unknown native stream event")
        return val

    def unexpected(self):
        # Do not let bytes observed outside a numbered GTP transaction become the
        # next numbered reply. The stock bridge has one outstanding command at a time.
        try:event=self.replies.get_nowait()
        except queue.Empty:return
        self.read_event(event)
        raise protocol_error("unsolicited or surplus native output")

    def rpc(self,cmd):
        self.unexpected()
        self.seq+=1
        raw=f"{self.seq} {cmd}\n".encode("ascii")
        try:
            view=memoryview(raw)
            while view:
                count=self.p.stdin.write(view)
                if not count:raise BrokenPipeError("zero-length write")
                self.raw_in.write(view[:count]);view=view[count:]
        except OSError as e:raise self.transport_fault("native input closed") from e
        buf=bytearray()
        while True:
            buf.extend(self.read_event(self.replies.get()))
            # All supported Alpha replies contain one GTP body line and one blank
            # delimiter. Accept LF or CRLF independently, never extra frames.
            lines=buf.split(b"\n")
            if len(buf)>16384:raise protocol_error("overlong native GTP frame")
            if len(lines)<3:continue
            if len(lines)!=3 or lines[1] not in (b"",b"\r") or lines[2]:
                raise protocol_error("malformed or extra native GTP frame")
            first=lines[0].removesuffix(b"\r")
            pat=rb"=([0-9]+)(?: ([ -~]*))?"
            m=re.fullmatch(pat,first)
            if m is None or m[1]!=str(self.seq).encode("ascii"):
                raise protocol_error("expected matching numbered native GTP success")
            self.unexpected()
            return (m[2] or b"").decode("ascii")

    def ack(self,cmd):
        if self.rpc(cmd)!="":raise protocol_error("unexpected native acknowledgement payload")

    def close(self,clean):
        self.closing.set()
        ok=True
        try:
            if self.p is not None:
                try:self.p.stdin.close()
                except OSError:ok=False
                # A broken native can ignore EOF. Don't block indefinitely on its
                # stdout before terminating/reaping it, and do not wait for the controller.
                if not clean and self.p.poll() is None:self.p.terminate()
                try:rc=self.p.wait(timeout=.5)
                except subprocess.TimeoutExpired:
                    self.p.kill();rc=self.p.wait();ok=False
                if self.watcher and self.watcher.is_alive():self.watcher.join()
                if self.pump:
                    if not self.pump.join(.5):ok=False
                    self.pump.stop()
                self.p.stdout.close()
                tail=0
                while not self.replies.empty():
                    kind,value,_=self.replies.get_nowait()
                    if kind=="data":tail+=len(value)
                self.note("reaped",code=rc,remaining_native_bytes=tail,clean_requested=clean)
                ok=ok and rc==0 and tail==0
        finally:self.stack.close()
        return ok


def main():
    ap=argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--engine",required=True,type=Path)
    ap.add_argument("--weights",required=True,type=Path)
    ap.add_argument("--tt-mb",type=int,default=64)
    ap.add_argument("--weights-sha256",help="optional preregistered SHA-256 for the weights file")
    ap.add_argument("--engine-sha256",help="optional preregistered SHA-256 for the CLI executable")
    opts=ap.parse_args()
    q=queue.Queue()
    native=None
    def input_line(line):
        q.put(("frame",line,time.perf_counter_ns()))
        if native is not None and not line:native.replies.put(("controller_eof",None,0))
    pump=AdapterInput(input_line,lambda e:q.put(("input_error",str(e),time.perf_counter_ns())))
    clean=False
    phase=None
    def outer():
        while True:
            kind,val,received=q.get()
            if kind=="native_notice":
                if native is not None and val>native.consumed_id:native.unexpected()
                continue
            if kind=="native_exit":raise NativeFault("native_exit","native exited with no active request",val)
            if kind=="input_error":raise ValueError("invalid controller framing: "+val)
            return val,received
    def report(fault,seq=None):
        detail="".join(c if 32<=ord(c)<=126 else " " for c in str(fault))[:240] or fault.kind
        payload=dict(kind=fault.kind,detail=detail)
        if fault.code is not None:payload["native_exit_code"]=fault.code
        if seq is None:
            if native is not None:native.note("phase_fault",game=game,phase=phase,**payload)
            wire(encode_phase_fault(game,phase,fault.kind,detail,fault.code))
        else:
            native.note("turn_fault",game=game,seq=seq,**payload)
            wire(encode_fault(game,seq,fault.kind,detail,fault.code))
    try:
        pump.start()
        first,_=outer()
        game,side,clock,threads,opening,domain=deadline_advice.hello(first)
        phase="setup"
        # Consume and authenticate the hello before resolving artifacts/launching.
        # Bad paths, mismatched preregistered pins and native load exits are distinct.
        if not 1<=opts.tt_mb<=4096:raise ValueError("invalid TT size")
        eng=opts.engine.resolve(strict=True);weights=opts.weights.resolve(strict=True)
        root=Path(os.environ["GOAL1_AUDIT_DIR"])
        pins={}
        for label,path,expected in (("executable",eng,opts.engine_sha256),("weights",weights,opts.weights_sha256)):
            actual=sha(path);pins[label+"_sha256"]=actual
            if expected is not None and expected!=actual:
                raise ValueError(label+" SHA-256 does not match the configured pin")
        argv=[str(eng),"gtp","--engine","pattern","--weights",str(weights),"--threads",str(threads),
              "--tt-mb",str(opts.tt_mb),"--game-time-sec",seconds(clock)]
        with (root/"identity.json").open("x") as f:
            json.dump({"adapter":"alpha-gtp-v1",**pins,
                       "argv":argv,"threads":threads,"clock_ns":clock,"tt_mb":opts.tt_mb,
                       "dispatch_clock":clock_info()},f)
        native=Native(root,argv,q)
        board=Board.initial();applied=[];seq_prev=-1;budget_prev=clock
        def sync(history):
            nonlocal board
            if len(history)<len(applied) or tuple(history[:len(applied)])!=tuple(applied):
                raise ValueError("history does not extend the native game")
            for token in history[len(applied):]:
                nxt=board.play(token)
                native.ack("play "+("black" if board.side=="X" else "white")+" "+token)
                applied.append(token);board=nxt
            if native.rpc("showboard")!=board.obf():raise protocol_error("native/official board mismatch")
        if native.rpc("protocol_version")!="2" or native.rpc("name")!="AlphaOthello":
            raise protocol_error("incorrect native GTP identity")
        native.ack("boardsize 8");native.ack("time_settings "+seconds(clock)+" 0 0")
        sync(opening);wire(deadline_advice.wrap(encode_ready(game),domain));phase="idle"
        waiting_for_deadline=False
        while True:
            line,received=outer()
            if not line:phase=None;clean=True;break
            if waiting_for_deadline:raise ValueError("unexpected input after suppressed dispatch")
            if json.loads(line).get("op")=="final":
                phase=None  # terminal advice is outside both eligibility and clocks
                final,history=parse_final(line,game)
                if tuple(history[:len(applied)])!=tuple(applied):raise ValueError("invalid final history")
                native.note("terminal_advisory",obf=final.obf(),plies=len(history))
                if outer()[0]!=b"":raise ValueError("expected EOF after final")
                clean=True;break
            g,s,requested,budget,history,deadline=deadline_advice.turn(line,domain,received)
            if g!=game or s<=seq_prev or requested.side!=side or budget>budget_prev:
                raise ValueError("game, sequence, side or bank mismatch")
            # A correctly bound, accepted turn now exists. Never report its fault
            # against a fabricated sequence during handshake, idle time or cleanup.
            phase="turn"
            fault=None
            try:
                sync(history)
                if requested!=board:raise ValueError("turn board disagrees with history")
                label="black" if side=="X" else "white"
                token=dispatch_move(native,label,budget,received,s,deadline_ns=deadline)
                if token is None:
                    waiting_for_deadline=True
                    continue
                if not re.fullmatch(r"[a-h][1-8]|pass",token):
                    raise protocol_error("native genmove payload is not a move token")
                try:updated=board.play(token)
                except IllegalMove as e:raise NativeFault("native_illegal_move",str(e)) from e
                if native.rpc("showboard")!=updated.obf():raise protocol_error("native board disagrees with move")
                native.unexpected()
            except ControllerClosed:raise
            except NativeFault as e:fault=e
            except (ValueError,OSError) as e:fault=NativeFault("native_adapter_error",str(e))
            if fault is not None:
                report(fault,seq=s)
                return  # clean adapter process exit; native cleanup still owned below
            applied.append(token);board=updated;seq_prev=s;budget_prev=budget
            wire(encode_reply(game,s,token));phase="idle"
    except NativeFault as fault:
        if phase not in ("setup","idle"):raise
        report(fault)
    except (ValueError,OSError,KeyError) as e:
        if phase!="setup":raise
        report(NativeFault("native_adapter_error",str(e)))
    finally:
        pump.stop()
        if native is not None:
            ok=native.close(clean)
            if clean and not ok:raise RuntimeError("unclean native shutdown; see retained stream")


if __name__=="__main__":
    try:main()
    except Exception as exc:
        print(type(exc).__name__+": "+str(exc),file=sys.stderr,flush=True)
        raise SystemExit(70)
