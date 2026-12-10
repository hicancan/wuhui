"""Zero-search regression: fake monotonic samples and previously published input only."""
from decimal import Decimal
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from types import SimpleNamespace
from unittest.mock import patch

HERE=Path(__file__).resolve().parent
TOOLS=HERE.parents[1]
ROOT=TOOLS.parent
sys.path.insert(0,str(ROOT))
from tools.goal1_referee import alpha_adapter as alpha, edax_adapter as edax
from tools.goal1_referee import deadline_advice as da, protocol, referee
from importlib.util import find_spec
if find_spec("tools.goal1_referee.egaroucid_adapter"):
    from tools.goal1_referee import egaroucid_adapter as ega
else:
    ega=None  # The A023 research overlay intentionally ships only Alpha and Edax.
from tools.goal1_referee.dispatch_clock import available_ns
from tools.goal1_referee.rules import Board
Q=1_000_000
GAME='a049'*8
MOVES=['f5', 'f4', 'f3', 'f6', 'd3', 'f2', 'g5', 'c4', 'g3', 'g6', 'f7', 'c6', 'd6', 'h4', 'h6', 'g4', 'e3', 'e6', 'h2', 'e7', 'c5', 'c2', 'd2', 'c3', 'f8', 'b5', 'e2', 'e1', 'f1', 'd1', 'b4', 'd7', 'g2', 'b3', 'a5', 'e8', 'a4', 'a3', 'h5', 'h3', 'g7', 'a6', 'c1', 'h1', 'g1', 'b1', 'c8', 'd8', 'c7', 'h7', 'b7', 'a8', 'a7', 'b8', 'b6', 'g8', 'h8', 'pass', 'b2', 'a1', 'a2']
# Same published pass and forced placement as A048 A6's source A023, no searches.
TAIL=5


class TimeAdvice(unittest.TestCase):
    def test_versioned_domain_and_boundaries(self):
        game,bank,D=GAME,4*Q,'a'*64
        for side in ('X','O'):
            base=protocol.encode_hello(game,side,bank,1)
            self.assertEqual(da.wrap(base,None),base)
            self.assertIsNone(da.hello(base)[-1])
            extended=da.wrap(base,D)
            with patch.object(da,'clock_domain',return_value=D):
                self.assertEqual(da.hello(extended)[-1],D)
            with patch.object(da,'clock_domain',return_value='b'*64),self.assertRaises(ValueError):
                da.hello(extended)
            for bad in (protocol.encode_ready(game),da.wrap(protocol.encode_ready(game),'b'*64)):
                with self.assertRaises(ValueError): da.ready(bad,game,D)
            self.assertEqual(da.ready(da.wrap(protocol.encode_ready(game),D),game,D),game)
        hello=da.wrap(protocol.encode_hello(game,'X',bank,1),D)
        with self.assertRaises(ValueError): protocol.parse_hello(hello)
        old=protocol.encode_turn(game,0,Board.initial(),bank)
        with self.assertRaises(ValueError): da.turn(old,D,100)
        new=da.wrap(old,D,deadline_ns=bank+100)
        with self.assertRaises(ValueError): da.turn(new,None,100)
        with self.assertRaises(ValueError): da.turn(new,D,99)
        self.assertEqual(da.turn(new,D,100)[-1],bank+100)
        unknown=new.replace(b'"seq":0',b'"seq":0,"surplus":0')
        with self.assertRaises(ValueError): da.turn(unknown,D,100)
        doubled=new.replace(b'"seq":0',b'"seq":0,"seq":0')
        with self.assertRaises(ValueError): da.turn(doubled,D,100)

    def test_unverified_platform_refuses_no_fallback(self):
        with patch.object(da.sys,'platform','unattested'):
            with self.assertRaisesRegex(ValueError,'attested'): da.clock_domain()
        # Even a matching implementation name is insufficient if Linux cannot establish identity.
        with patch.object(da.sys,'platform','linux'),patch.object(da.os,'stat',side_effect=FileNotFoundError),              patch.object(da.gzip,'open',side_effect=FileNotFoundError):
            with self.assertRaises(ValueError): da.clock_domain()

    def test_both_seats_all_native_quantizers_and_final_sample(self):
        # Referee bank=3ms, issue=10ms, receipt=11.2ms. Legacy would ignore 1.2ms.
        # When the first GTP sample has 1,000,100 ns, its ACK can leave 999,900ns.
        # No genmove then. Ega has a single combined command sampled after payload setup.
        bank=3*Q; deadline=13*Q; receipt=11_200_000
        for color,board in [('black',Board.initial()),('white',Board.initial().play('d3'))]:
            for remaining,final,ms,go in [(1_000_100,999_900,1,False),(Q,Q,1,True),
                                         (Q-1,Q-1,0,False),(0,-1,0,False),(-2,-3,0,False)]:
                with self.subTest(color=color,remaining=remaining,final=final):
                    first,last=deadline-remaining,deadline-final
                    moves=sorted(board.legal_moves()); out=[]; notes=[]
                    a=SimpleNamespace(ack=out.append,rpc=lambda x:(out.append(x),moves[0])[1],
                        note=lambda kind,**kw:notes.append((kind,kw)))
                    got=alpha.dispatch_move(a,color,bank,receipt,8,now=iter([first,last]).__next__,
                                            deadline_ns=deadline)
                    self.assertEqual(got,moves[0] if go else None)
                    if ms: self.assertEqual(Decimal(out[0].split()[2])*1000,ms)
                    self.assertEqual(any(x.startswith('genmove ') for x in out),go)
                    out.clear()
                    e=SimpleNamespace(sync=lambda h:None,board=board,history=(),
                        event=lambda *_a,**_k:None,expect=out.append,
                        cmd=lambda x:(out.append(x),moves[0])[1],p=SimpleNamespace(poll=lambda:None))
                    with patch.object(edax,"perf_counter_ns",side_effect=[first,last]):
                        got=edax.Edax.choose(e,board,(),bank,receipt,8,deadline_ns=deadline)
                    self.assertEqual(got,moves[0] if go else None)
                    if ms: self.assertEqual(Decimal(out[0].split()[2])*1000,ms)
                    self.assertEqual(any(x.startswith('genmove ') for x in out),go)
                    # The Ega wire budget is sampled when its single native command is ready.
                    if ega is not None:
                        actual,prefix=ega.decision_prefix(8,bank,receipt,last,deadline_ns=deadline)
                        expected=max(0,final)//Q
                        self.assertEqual((actual,prefix),(expected,f"8 {expected} ".encode() if expected else None))

    def test_opt_in_real_two_seat_pipes_pass_forced_move_and_capture(self):
        try: da.clock_domain()
        except ValueError as ex: self.skipTest(str(ex))
        # Actual referee CLI and separate OS children/monotonic domains. They only echo
        # the recorded public moves; no native engine, search, or new match.
        cfg={"black":[sys.executable,"-B",str(Path(__file__).resolve()),"seat"],
             "white":[sys.executable,"-B",str(Path(__file__).resolve()),"seat"],
             "clock_ms":4000,"opening":MOVES[:-TAIL],"absolute_deadline_advice":True,
             "threads":1,"setup_ms":3000}
        overlay='fischer_nonforced_ms' in (HERE.parent/'referee.py').read_text()
        if overlay: cfg["fischer_nonforced_ms"]=1000
        with tempfile.TemporaryDirectory() as temp:
            temp=Path(temp); config=temp/"config.json"; target=temp/"case"
            config.write_text(json.dumps(cfg))
            proc=subprocess.run([sys.executable,"-B",str(HERE.parent/'referee.py'),
                "--config",str(config),"--out",str(target)],capture_output=True,timeout=6,cwd=ROOT)
            self.assertEqual(proc.returncode,0,(proc.stderr,(target/'result.json').read_text() if (target/'result.json').exists() else ''))
            result=json.loads((target/'result.json').read_text());self.assertEqual(result['status'],'natural')
            self.assertEqual(result['history'],MOVES); self.assertEqual(result['discs'],[26,38])
            grab=lambda name:[json.loads(line) for line in (target/name).read_bytes().splitlines()]
            ev=grab('events.jsonl');sends=[x for x in ev if x['event']=='send' and x['phase']=='turn']
            recv={e['seq']:e for e in ev if e['event']=='receive' and e['phase']=='turn'}
            moves=[x for x in ev if x['event']=='move']
            self.assertEqual(len(sends),len(moves)-1) # exactly one untimed forced pass
            self.assertEqual(len([x for x in ev if x['event']=='forced_pass']),1)
            self.assertEqual({s['color'] for s in sends},{'black','white'})
            domain=da.clock_domain()
            for c in ('black','white'):
                inn=grab(c+'.stdin.bin');out=grab(c+'.stdout.bin')
                self.assertEqual((inn[0]['clock_domain'],out[0]['clock_domain']),(domain,domain))
                self.assertEqual([o['v'] for o in inn if o['op']=='final'],[1])
                for o in [x for x in inn if x['op']=='turn']:
                    s=next(x for x in sends if x['seq']==o['seq']);r=recv[o['seq']]
                    self.assertEqual(o['clock_domain'],domain)
                    self.assertEqual(o['deadline_ns'],s['start_ns']+o['remaining_ns'])
                    self.assertEqual(o['deadline_ns'],s['deadline_ns'])
                    self.assertEqual(r['charge_ns'],r['end_ns']-s['start_ns'])
                    self.assertEqual(r['budget_after_ns'],o['remaining_ns']-r['charge_ns'])
            if overlay:
                self.assertTrue(any(m['legal_placements']==1 for m in moves))
                self.assertTrue(any(m['legal_placements']>=2 for m in moves))
                self.assertTrue(any(m['move']=='pass' and m['legal_placements']==0 for m in moves))
                for m in moves:
                    self.assertEqual(m['credit_ns'],1000*Q if m['legal_placements']>=2 else 0)
                    self.assertEqual(m['after_credit_ns'],m['postcharge_ns']+m['credit_ns'])
            # The forced placement has a real exchange; the forced pass has none.
            wire=[json.loads(v) for c in ('black','white') for v in
                  (target/(c+'.stdin.bin')).read_bytes().splitlines()]
            timed=[x for x in wire if x['op']=='turn']
            for m in moves:
                n=len(Board.from_obf(m['before']).legal_moves())
                mturn=[x for x in timed if x['obf']==m['before']]
                self.assertEqual(len(mturn),1 if n else 0)


def fixed_seat():
    # Standalone child. Referee is the only arbiter.
    first=sys.stdin.buffer.readline(); g,side,_,_,_,D=da.hello(first)
    out=sys.stdout.buffer
    out.write(da.wrap(protocol.encode_ready(g),D));out.flush()
    from time import perf_counter_ns
    for row in sys.stdin.buffer:
        entered=perf_counter_ns()
        if json.loads(row)['op']=='final':
            protocol.parse_final(row,g);return
        game,seq,board,bank,h,deadline=da.turn(row,D,entered)
        assert game==g and board.side==side and tuple(MOVES[:len(h)])==h
        assert available_ns(bank,entered,perf_counter_ns(),Q,deadline_ns=deadline)>0
        out.write(protocol.encode_reply(g,seq,MOVES[len(h)]));out.flush()


if __name__=='__main__':
    if sys.argv[1:]==['seat']: fixed_seat()
    else: unittest.main()
