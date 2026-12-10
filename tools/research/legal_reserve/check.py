#!/usr/bin/env python3
"""python3 -B check.py PATH/TO/a027/overlay/tools ; no engine/process/socket/sleep.
Unchanged archived Edax.choose/timed_reply, GTP framing, Game.receive used in the
control. FakeNative supplies two synthetic candidate moves; no real Edax inner
iteration hook exists and no native ELF, search or re-adjudication is performed.
"""
import hashlib,io,json,queue,sys
from pathlib import Path
from types import SimpleNamespace as NS
from unittest.mock import patch
from candidate import LegalReserve,Snapshot,Turn
toolsdir=Path(sys.argv[1]).resolve()
pins={'edax_adapter.py':'a7dbe73004ad126228351dad275c6f26dc3fae3afb275d58aa30076e9a7f8989',
      'dispatch_clock.py':'726f78a53978aef3adebd10feadf4c75797b3cbc70bf74132a387209f5173dd0',
      'protocol.py':'1d556dd10ee3da7ad22cd5389ac9d21890f0aecac8d3320ead09b352ccd68c94',
      'referee.py':'5f8c52b092e73533c30f9abb399fc0e1579b5312c4444c1806a49f1d4a2a44d4',
      'rules.py':'7798a70e7405a44f84526503b0c3cce4d26adc0d5c569513607ff6c1ccf1cf76'}
for n,h in pins.items():
 assert hashlib.sha256((toolsdir/'goal1_referee'/n).read_bytes()).hexdigest()==h,n
sys.path.insert(0,str(toolsdir.parent));sys.path.insert(0,str(toolsdir))
from tools.goal1_referee import edax_adapter as E
from tools.goal1_referee import referee as R
MS=1_000_000; G='0123456789abcdef0123456789abcdef'; B=E.Board.initial()
T=Turn(G,0,B.obf()); legal=frozenset(B.legal_moves())
DEAD=8*MS
def reserve(dead=DEAD,finish=MS): return LegalReserve(T,legal,0,dead,finish)
def snapshot(move='f5',depth=1,t=2*MS):return Snapshot(T,move,depth,t)
def reject(fn):
 try:fn()
 except ValueError:return True
 raise AssertionError("invalid input accepted")
class Transport:
 def __init__(self,c,guard,ack_ns,next_bound,actual_finish,last_byte_at=None):
  self.deadline=c.deadline;self.t=c;self.guard=guard;self.ack=ack_ns;self.bound=next_bound;self.finish=actual_finish
  self.commands=[];self.q=[];self.action=None;self.stage_move=None;self.last=last_byte_at
 def get(self):
  at,b=self.q.pop(0);assert at>=self.t.now;self.t.now=at;return b
 def flush(self): pass
 def poll(self):return None
 def write(self,raw):
  self.commands.append(raw.decode().strip());i,cmd=raw.decode().strip().split(' ',1);tag=f'= {i}'
  at=self.t.now
  if cmd=='showboard':
   labels='  A B C D E F G H';d=[tag,labels]
   for row in range(8):
    cells=['*' if s=='X' else s for s in B.cells[8*row:8*row+8]]
    d.append(f"{row+1} "+' '.join(cells)+f" {row+1}"+(' * to move' if row==1 else ''))
   d.extend([labels,''])
  elif cmd.startswith('time_left '): at=self.ack;d=[tag,'']
  elif cmd=='genmove black':
   r=reserve(self.deadline); at=max(2*MS,at);r.completed(snapshot(t=at),at)
   self.action,chosen=r.boundary(at,self.bound,quiescent=True) if self.guard else ('START',None)
   if self.action=='PUBLISH': self.stage_move=chosen
   else:
    assert self.action=='START';at+=self.bound if self.bound is not None else 6*MS
    self.stage_move='d3'
   d=[f'{tag} {self.stage_move}','']
  else: raise ValueError(cmd)
  for line in d:self.q.append((at,(line+'\n').encode('ascii')))
  return len(raw)
class Capture(io.BytesIO):
 def __init__(self,t,transport): super().__init__();self.clock=t;self.transport=transport;self.records=[]
 def flush(self):
  data=self.getvalue()
  assert data.count(b'\n')==1 and data.endswith(b'\n')
  at=self.clock.now+self.transport.finish if self.transport.last is None else self.transport.last
  assert at>=self.clock.now;self.records=[(at,'black','line',{'line':data})]
def case(guard,credit=DEAD,ack_ns=MS,next_bound=6*MS,actual_finish=MS,last_byte_at=None):
 t=NS(now=0,deadline=credit); trans=Transport(t,guard,ack_ns,next_bound,actual_finish,last_byte_at);trans.stdin=trans
 ed=object.__new__(E.Edax);ed.tx=io.BytesIO();ed.p=trans;ed.native_chunks=trans;ed.serial=0
 ed.board=B;ed.history=();ed.event=lambda *args,**kwargs:None
 cap=Capture(t,trans)
 with patch.object(E,'perf_counter_ns',lambda:t.now):
  got=E.timed_reply(ed,cap,G,0,B,(),credit,0)
 game=object.__new__(R.Game);game.game=G;game.record=lambda *args,**kwargs:None;game.exit_seen={}
 game.cleaning=False;game.seats={'black':NS(p=trans)};game.events=queue.Queue()
 game.ready={'black'};game.cfg={'observer_lag_ms':25}
 for item in cap.records:game.events.put_nowait(item)
 # At or after virtual cutoff avoids real sleeps if no frame was emitted.
 end=max(credit,cap.records[0][0] if cap.records else credit)
 with patch.object(R,'now',lambda:end):
  try:
   at,fr=game.receive('black',0,credit)
   mv=R.parse_decision(fr,G,0);assert mv in legal
   status='accepted'
  except R.Fault as e:
   status=e.status;at=cap.records[0][0] if cap.records else None;mv=None
 return dict(status=status,captured_ns=at,accepted_move=mv,complete_outer_frames=len(cap.records),
             candidate_action=trans.action,commands=trans.commands,adapter_replied=got)
def run():
 a=case(False);b=case(True);assert (a['status'],a['captured_ns'])==('timeout',9*MS)
 assert (b['accepted_move'],b['captured_ns'])==('f5',3*MS)
 assert a['commands']==b['commands']==['1 showboard','2 time_left black 0.008 0','3 genmove black']
 exact=case(True,last_byte_at=DEAD);plus=case(True,last_byte_at=DEAD+1)
 assert exact['status']=='accepted' and plus['status']=='timeout'
 empty=case(True,credit=999999,ack_ns=0); ack=case(True,ack_ns=7*MS+1)
 assert not empty['adapter_replied'] and empty['commands']==['1 showboard'] and empty['status']=='timeout'
 assert not ack['adapter_replied'] and len(ack['commands'])==2 and ack['status']=='timeout'
 fits=case(True,next_bound=5*MS);assert fits['candidate_action']=='START' and fits['accepted_move']=='d3' and fits['captured_ns']==DEAD
 spill=case(True,next_bound=5*MS,actual_finish=MS+1);assert spill['status']=='timeout'
 r=reserve();assert r.boundary(0,None,quiescent=True)==('NO_SNAPSHOT',None)
 for bad in [snapshot('a1'),snapshot('pass'),Snapshot(Turn(G,1,B.obf()),'f5',1,2*MS),Snapshot(Turn(G,0,B.play('f5').obf()),'f5',1,2*MS),snapshot(depth=0),snapshot(t=3*MS)]:
  assert reject(lambda:r.completed(bad,2*MS))
 r.completed(snapshot(),2*MS);assert reject(lambda:r.boundary(2*MS,None,quiescent=False))
 assert reject(lambda:r.completed(snapshot('d3'),2*MS))
 assert r.boundary(2*MS,None,quiescent=True)==('PUBLISH','f5')
 assert reject(lambda:r.boundary(2*MS,None,quiescent=True))
 r=reserve();r.completed(snapshot(),2*MS);assert r.boundary(DEAD+1,None,quiescent=True)==('EXPIRED',None)
 return {'status':'pass','scope':'synthetic; production source pins and original adapter/referee Python paths, no Edax binary or WDL',
         'named_cases':{'control_without_guard':a,'candidate':b,'exact_deadline':exact,'late_by_1ns':plus,
         'sub_ms_suppressed':empty,'ack_consumes_dispatch':ack,'fits_exactly':fits,'actual_finish_bound_broken':spill},
         'snapshot_cases':'absent/stale-board/wrong-seq/illegal/pass/unfinished/future/nonquiescent/older-depth/duplicate/expired rejected or silent'}
if __name__=='__main__':print(json.dumps(run(),indent=2))
