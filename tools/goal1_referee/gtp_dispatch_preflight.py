"""Unscored stock/native GTP budget receipts, portable to B's leased Win64 or Linux."""
import argparse
from contextlib import ExitStack
from decimal import Decimal
import hashlib
import json
import os
from pathlib import Path
import queue
import re
import signal
import subprocess
import sys
import time

from . import protocol
from .adapter_input import AdapterInput
from .rules import Board


def require(condition,message):
    if not condition: raise ValueError(message)


def sha(p):
    with p.open("rb") as f:
        return hashlib.file_digest(f,"sha256").hexdigest()


def fixture():
    b=Board.initial()
    hist=[]
    while len(b.legal_moves())!=1 or b.obf().count("-")>6:
        require(not b.natural_terminal(),"fixture produced no suitable board")
        move=(b.legal_moves() or ("pass",))[0]
        hist.append(move)
        b=b.play(move)
    return b,hist


def jlines(p):
    return [json.loads(x) for x in p.read_text(encoding="utf-8").splitlines()]


def check_case(a, out, threads, budget, suppress):
    out.mkdir()
    aroot=out/"native"
    aroot.mkdir()
    b,hist=fixture()
    windows=os.name=="nt"
    game=hashlib.sha256(out.name.encode()).hexdigest()[:32]
    src=Path(__file__).resolve().parent
    if a.role=="alpha":
        argv=[sys.executable,str(src/"alpha_adapter.py"),"--engine",str(a.engine),"--weights",str(a.weights),
              "--engine-sha256",a.engine_sha256,"--weights-sha256",a.weights_sha256]
        timeline=aroot/"events.jsonl"
    else:
        argv=[sys.executable,str(src/"edax_adapter.py"),"--bin",str(a.engine),"--eval",str(a.weights)]
        timeline=aroot/f"edax-{game}-{b.side}"/"events.jsonl"
    q=queue.Queue()
    with ExitStack() as stack:
        tx=stack.enter_context((out/"wire.stdin").open("xb",buffering=0))
        rx=stack.enter_context((out/"wire.stdout").open("xb",buffering=0))
        err=stack.enter_context((out/"adapter.stderr").open("xb",buffering=0))
        job=None
        if windows:
            from .windows_job import WinJob
            job=WinJob()
            stack.callback(job.close)
        opts=dict(stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=err,bufsize=0,shell=False,
                  env={**os.environ,"GOAL1_AUDIT_DIR":str(aroot),"GOAL1_COLOR":"black" if b.side=="X" else "white"})
        p=job.start(argv,**opts) if job else subprocess.Popen(argv,start_new_session=True,**opts)
        def cleanup():
            if p.poll() is None:
                if job: job.kill()
                else:
                    try: os.killpg(p.pid,signal.SIGKILL)
                    except ProcessLookupError: pass
                p.wait(timeout=4)
            if not p.stdin.closed: p.stdin.close()
        pump=AdapterInput(q.put,q.put,fd=p.stdout.fileno(),on_chunk=rx.write)
        stack.callback(p.stdout.close)
        stack.callback(pump.stop)
        stack.callback(cleanup)
        pump.start()
        def send(line):
            tx.write(line)
            p.stdin.write(line)
            p.stdin.flush()
        def recv():
            value=q.get(timeout=10)
            if isinstance(value,Exception): raise value
            return value
        send(protocol.encode_hello(game,b.side,15_000_000_000,threads,hist))
        protocol.parse_ready(recv(),game)
        send(protocol.encode_turn(game,0,b,budget,hist))
        move=None
        if suppress:
            # Wait for positive evidence the adapter considered the turn before
            # closing stdin. Neither EOF nor an arbitrary sleep is the proof.
            end=time.perf_counter_ns()+5_000_000_000
            while True:
                try: events=jlines(timeline)
                except (FileNotFoundError,json.JSONDecodeError): events=[]
                if any(e["event"]=="dispatch_suppressed" for e in events): break
                require(p.poll() is None and time.perf_counter_ns()<end,"no suppression event")
                time.sleep(.005)
        else:
            move=protocol.parse_reply(recv(),game,0)
            require(move in b.legal_moves(),"illegal real-engine reply")
        p.stdin.close()
        require(p.wait(timeout=6)==0,"adapter did not exit cleanly on controller EOF")
        require(recv()==b"","unexpected final reply or a suppressed turn emitted a move/fault")
        if job:require(job.active()==0,"adapter job has surviving processes")
        require(pump.join(2),"adapter stdout reader did not terminate")
    events=jlines(timeline)
    evt=next(e for e in events if e["event"]=="bank")
    fmt=1_000_000
    clock=(json.loads((aroot/"identity.json").read_text())["dispatch_clock"] if a.role=="alpha"
           else {k:v for k,v in next(e for e in events if e["event"]=="dispatch_clock").items()
                 if k in ("source","implementation","resolution_seconds")})
    require(clock["source"]=="perf_counter_ns" and clock["resolution_seconds"]>0,"wrong dispatch clock")
    if windows:
        require("QueryPerformanceCounter" in clock["implementation"] and
                clock["resolution_seconds"]<=1e-6,"Windows QPC provenance or resolution not qualified")
    t0,t1=evt["received_ns"],evt["sampled_ns"]
    require(t1>=t0,"clock ran backward")
    expected=max(0,budget-(t1-t0))//fmt*fmt
    actual=evt["native_ns"] if a.role=="alpha" else evt["native_milliseconds"]*fmt
    raw=(timeline.parent/"stdin.bin").read_text(encoding="ascii")
    commands=re.findall(r"^\d+ time_left (?:black|white) ([0-9.]+) 0\r?$",raw,re.M)
    searches=re.findall(r"^\d+ genmove (?:black|white)\r?$",raw,re.M)
    require(actual==expected and evt["wire_quantum_ns"]==fmt,"bank arithmetic exceeds or differs from exact floor")
    if suppress:require(actual==0 and not commands and not searches,"native dispatch despite zero transport credit")
    else:require(actual>0 and len(commands)==len(searches)==1 and
                 Decimal(commands[0])*1_000_000_000==actual,"native wire budget does not match exact floor")
    row=dict(role=a.role,threads=threads,input_bank_ns=budget,receipt_ns=t0,sampled_ns=t1,
             elapsed_ns=t1-t0,native_bank_ns=actual,quantum_ns=fmt,clock=clock,
             raw_time_left=commands,genmoves=len(searches),move=move,
             formal_games=0,formal_eligible=False,wdl=None)
    (out/"verdict.json").write_text(json.dumps(row,indent=2)+"\n",encoding="utf-8")
    return row


def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--role",choices=("alpha","edax"),required=True)
    for name in ("engine","weights","out"):p.add_argument("--"+name,type=Path,required=True)
    for name in ("engine-sha256","weights-sha256"):p.add_argument("--"+name,required=True)
    p.add_argument("--lease",default="")
    a=p.parse_args()
    a.engine=a.engine.resolve(strict=True)
    a.weights=a.weights.resolve(strict=True)
    a.out=a.out.resolve()
    require(os.name!="nt" or a.lease.strip(),"B-controlled unscored Windows lease required")
    require(not any((p/".git").is_file() or (p/".git"/"HEAD").is_file() for p in (a.out,*a.out.parents)),
            "evidence must be outside a Git checkout")
    require(sha(a.engine)==a.engine_sha256 and sha(a.weights)==a.weights_sha256,"engine or weight pin mismatch")
    a.out.mkdir(parents=True,exist_ok=False)
    cases=(("positive-1t",1,678_432_109,False),("positive-4t",4,321_987_654,False),
           ("unrepresentable",1,999_999,True))
    print(json.dumps([check_case(a,a.out/label,t,b,s) for label,t,b,s in cases],indent=2))


if __name__=="__main__":
    main()
