#!/usr/bin/env python3
"""A048-A6. No engine, network or solver. Run (without -O): python3 replay.py
Re-extract the same three public archives: python3 replay.py --raw-root <goal1-a>.
Preserve every input manifest SHA, legal board and clock, both seats, not machine paths."""
import argparse, collections, hashlib, json, pathlib, re
from decimal import Decimal
from itertools import product
P=pathlib.Path
MS=1_000_000
S=1000*MS
CASES=(('A023','#1793','a023/matches/4-BergLarge-1793-stock-AlphaW',4,1,'white'),
       ('A027','#10195','a027/matches/01-BergLarge-10195-edax-AlphaB',15,0,'black'),
       ('A037','#1588','a037/matches/1-BergLarge-1588-edax-AlphaB-1T',60,0,'black'))
COLORS=('black','white')
DIR=P(__file__).resolve().parent
def check(ok,why):
    if not ok: raise ValueError(why)
def j(path): return json.loads(path.read_bytes())
def lines(path): return list(map(json.loads,path.read_bytes().splitlines()))
def source_sha(path): return hashlib.sha256(path.read_bytes()).hexdigest()
def packed(o): return json.dumps(o,ensure_ascii=False,sort_keys=True,indent=2)+'\n'
def same_clock(info,expected):
    for k in ('source','implementation','resolution_seconds'): check(info[k]==expected[k],('clock',k))
def extract(root,spec):
    key,family,rel,initial,inc,alpha=spec
    p=root/rel
    sources=[p/n for n in ('events.jsonl','result.json','settings.json')]
    evt,res,cfg=lines(sources[0]),j(sources[1]),j(sources[2])
    check(cfg['clock_ms']*MS==initial*S and cfg.get('fischer_nonforced_ms',0)*MS==inc*S,'clock rule changed')
    check(res['status']=='natural' and res['clock']['monotonic'] and not res['clock']['adjustable'],'not a natural monotonic recording')
    turn_send=[e for e in evt if e['event']=='send' and e['phase']=='turn']
    turn_recv=[e for e in evt if e['event']=='receive' and e['phase']=='turn']
    check(len(turn_send)==len(turn_recv),'incomplete exchange')
    caps={(e['color'],e['at_ns']):e['capture_batch'] for e in evt if e['event']=='io' and e.get('kind')=='line'}
    forced={e['ply'] for e in evt if e['event']=='forced_pass'}
    native={}; settings={}; fingerprints={}
    for side in COLORS:
        streams=list((p/(side+'.native')).rglob('events.jsonl'))
        check(len(streams)==1,'native sidecar not singular')
        stream=streams[0]; wire=stream.parent/'stdin.bin'; sources += [stream,wire]; ev=lines(stream)
        if side==alpha:
            ident=stream.parent/'identity.json'; sources += [ident]; ident=j(ident)
            same_clock(ident['dispatch_clock'],res['clock']); fingerprints[side]=ident['executable_sha256']
        else:
            same_clock(next(e for e in ev if e['event']=='dispatch_clock'),res['clock'])
            # Not every Edax sidecar records the executable digest; no inference.
            ident=next((e for e in ev if e['event']=='identity'),{})
            fingerprints[side]=ident.get('executable_sha256') or ident.get('binary_sha256')
        text=wire.read_text(encoding='ascii')
        settings[side]=re.findall(r'(?m)^\d+ time_settings (.+)$',text)
        bank=[e for e in ev if e['event']=='bank']; time=re.findall(r'(?m)^(\d+) time_left (black|white) (\d+(?:\.\d+)?) 0$',text)
        gen=re.findall(r'(?m)^(\d+) genmove (black|white)$',text)
        check(len(bank)==len(time)==len(gen),'native command count')
        seq=[]
        for e,(ident,who,seconds),(gid,gwho) in zip(bank,time,gen,strict=True):
            check(side==who==gwho and int(gid)==int(ident)+1 and e['wire_quantum_ns']==MS,'wire sequence/quantum')
            raw_wire=int(Decimal(seconds)*S)
            stored=e['native_ns'] if 'native_ns' in e else e['native_milliseconds']*MS
            check(stored==raw_wire,'wire not equal to sidecar')
            seq.append((e['received_ns'],e['sampled_ns'],e.get('request_ns',e.get('frame_remaining_ns')),raw_wire))
        native[side]=collections.deque(seq)
    out=[]; turns=collections.deque(zip(turn_send,turn_recv))
    for m in [e for e in evt if e['event']=='move']:
        side=m['color']; row={k:m[k] for k in ('ply','color','move','before','after')}
        row['observed_credit_ns']=m.get('credit_ns'); row['observed_postcredit_ns']=m.get('after_credit_ns')
        row['observed_legal_count']=m.get('legal_placements')
        if m['move']=='pass':
            check(m['ply'] in forced,'pass was not observer-managed'); row['turn']=None
        else:
            s,r=turns.popleft()
            check(s['seq']==r['seq'] and s['color']==r['color']==side and s['start_ns']==r['start_ns'],'turn alignment')
            entered,sampled,frame_hint,wire_hint=native[side].popleft()
            check((side,r['end_ns']) in caps,'no captured complete frame at debit endpoint')
            row['turn']={'seq':s['seq'],'start_ns':s['start_ns'],'deadline_ns':s['deadline_ns'],
                         'bank_before_ns':s['budget_before_ns'],'arrival_ns':entered,'sample_ns':sampled,
                         'frame_hint_ns':frame_hint,'wire_hint_ns':wire_hint,'end_ns':r['end_ns'],
                         'capture_batch':caps[(side,r['end_ns'])],'debit_ns':r['charge_ns'],'postcharge_ns':r['budget_after_ns']}
        out.append(row)
    check(not turns and not any(native.values()),'unmatched records')
    return dict(id=key,root_label=family,archive=rel,opening=cfg['opening'],alpha=alpha,threads=cfg['threads'],
                initial_ns=initial*S,increment_ns=inc*S,native_time_settings=settings,clock_info=res['clock'],
                end_banks=res['banks_ns'],discs=res['discs'],native_elf_sha256=fingerprints,
                input_sources={f.relative_to(p).as_posix():source_sha(f) for f in sources},rows=out)
def legal(obf):
    board,color=obf.split()
    check(len(board)==64 and color in ('X','O'),'bad board')
    other='O' if color=='X' else 'X'
    def flips(x,y):
        total=[]
        for dx,dy in product((-1,0,1),repeat=2):
            if not dx and not dy: continue
            a,b=x+dx,y+dy; line=[]
            while 0<=a<8 and 0<=b<8 and board[8*b+a]==other:
                line.append(8*b+a); a+=dx; b+=dy
            if line and 0<=a<8 and 0<=b<8 and board[8*b+a]==color: total.extend(line)
        return total
    opts={}
    for i,ch in enumerate(board):
        if ch!='-': continue
        sq=chr(97+i%8)+str(1+i//8); f=flips(i%8,i//8)
        if f:
            nxt=list(board)
            for pos in f+[i]: nxt[pos]=color
            opts[sq]=''.join(nxt)+' '+other
    return opts or {'pass':board+' '+other}
def sample_hint(deadline,sampled):
    # Return None = quiet; only the referee adjudicates deadline/terminal.
    ms=max(0,deadline-sampled)//MS
    return ms*MS if ms else None
def on_time(captured,deadline): return captured<=deadline
def replay(g):
    ns=g['initial_ns']; increment=g['increment_ns']; banks={c:ns for c in COLORS}
    entries=[]; overhead=[]; credits=collections.Counter(); nturn=collections.Counter()
    start='---------------------------OX------XO--------------------------- X'
    for mv in g['opening']: start=legal(start)[mv]
    for row in g['rows']:
        c=row['color']; mv=row['move']; before=row['before']; t=row['turn']
        check(start==before and before.endswith('X' if c=='black' else 'O'),'board chain/color')
        options=legal(before); check(options.get(mv)==row['after'],'illegal game history'); start=row['after']
        nopt=len(options) if mv!='pass' else 0
        check(row['observed_legal_count'] in (None,nopt),'wrong legal count')
        credit=increment if nopt>1 else 0
        check(row['observed_credit_ns'] in (None,credit),'credit differs from legal rule')
        if t:
            s,dl,e,n,a=[t[k] for k in ('start_ns','deadline_ns','end_ns','sample_ns','arrival_ns')]
            B=banks[c]; check(B==dl-s==t['bank_before_ns']==t['frame_hint_ns'],'wrong bank')
            check(s<=a<=n<=e and on_time(e,dl),'nonmonotonic or late frame')
            debit=e-s; check(debit==t['debit_ns'] and B-debit==t['postcharge_ns'],'debit mismatch')
            hint=t['wire_hint_ns']; check(hint==(B-(n-a))//MS*MS,'bank hint basis changed')
            cap=sample_hint(dl,n); diff=hint-(dl-n); delta=hint-(cap or 0)
            nturn[c]+=1
            if diff>0: overhead.append((diff,row['ply']+1,c,delta))
            entries.append({'ply_1indexed':row['ply']+1,'turn_seq':t['seq'],'engine':'alpha' if c==g['alpha'] else 'edax','color':c,
                            'move':mv,'choices':nopt,'before_ns':B,'outer_debit_ns':debit,'credit_ns':credit,'after_ns':B-debit+credit,
                            'wire_ns':hint,'asof_remaining_ns':dl-n,'ceiling_wire_ns':cap,'wire_excess_ns':max(diff,0)})
            banks[c]=B-debit+credit; credits[c]+=credit
        else:
            check(mv=='pass' and not credit,'timed-data omission on placement')
            entries.append({'ply_1indexed':row['ply']+1,'turn_seq':None,'engine':'alpha' if c==g['alpha'] else 'edax','color':c,'move':'pass','choices':0,'before_ns':banks[c],'outer_debit_ns':0,'credit_ns':0,'after_ns':banks[c],
                            'wire_ns':None,'asof_remaining_ns':None,'ceiling_wire_ns':None,'wire_excess_ns':None})
        check(row['observed_postcredit_ns'] in (None,banks[c]),'post-credit mismatch')
    check(banks==g['end_banks'],'final bank mismatch')
    check([start[:64].count(x) for x in ('X','O')]==g['discs'],'disc mismatch')
    check(sum(e['before_ns']-e['outer_debit_ns']+e['credit_ns']!=e['after_ns'] for e in entries)==0,'per-turn arithmetic')
    over=max(overhead,default=(0,None,None,None))
    return dict(id=g['id'],family=g['root_label'],initial_s=ns//S,credit_s=increment//S,alpha=g['alpha'],threads=g['threads'],
                natural_discs_black_white=g['discs'],timed_requests=sum(nturn.values()),nturn=dict(nturn),forced_pass_rows=sum(r['turn'] is None for r in g['rows']),
                forced_placement_rows=sum(e['choices']==1 for e in entries),posted_credit_ns={k:credits[k] for k in COLORS},final_banks_ns=banks,
                overshoot_turns=len(overhead),max_excess_ns=over[0],max_excess_ply_1indexed=over[1],max_excess_color=over[2],
                max_case_wire_cut_ns=over[3],min_native_grant_ns=min(r['wire_ns'] for r in entries if r['wire_ns'] is not None)),entries
def tests(data,counts):
    # Isolated immutable-clock checks. No epsilon and no change to winner/timeout classification.
    checks=[('deadline_equality_valid',on_time(1_999_999,1_999_999)),
            ('deadline_plus_ns_late',not on_time(2_000_000,1_999_999)),
            ('sub_ms_quiet',sample_hint(4_999_999,4_000_000) is None),
            ('exact_ms_integer',sample_hint(5_000_000,4_000_000)==MS),
            ('expired_quiet',sample_hint(5,6) is None),
            ('1ns_below_2ms_is_1ms',sample_hint(1_999_999,0)==MS),
            ('post_credit_distinct_from_no_increment',data[0]['increment_ns']==S and not any(g['increment_ns'] for g in data[1:])),
            ('forced_pass_and_forced_placement_no_increment',all(r['observed_credit_ns']==0 for r in data[0]['rows'] if r['observed_legal_count'] in (0,1))),
            ('no_extra_searches',sum(c['timed_requests'] for c in counts)==156)]
    for name,ok in checks: check(ok,name)
    return [k for k,_ in checks]
def main():
    ap=argparse.ArgumentParser(description=__doc__); ap.add_argument('--raw-root',type=P); ap.add_argument('--write-fixture',type=P); ap.add_argument('--write-rows',type=P)
    args=ap.parse_args()
    if args.raw_root:
        data=[extract(args.raw_root,s) for s in CASES]
        if args.write_fixture: args.write_fixture.write_text(packed(data))
    else: data=j(DIR/'public-fixture.json')
    got=[replay(x) for x in data]; summary=[x[0] for x in got]
    if args.write_rows: args.write_rows.write_text(''.join(json.dumps(dict(game=g['id'],**row),sort_keys=True,separators=(',',':'))+'\n' for g,rows in got for row in rows))
    print(packed({'schema':'a048-a6-v1','source_set':[s[0] for s in CASES],'invariant_tests':tests(data,summary),
                  'game_level':summary,'total_native_turns':sum(c['timed_requests'] for c in summary),'total_adjusted':sum(c['overshoot_turns'] for c in summary),
                  'solver_nodes':0,'signed_scope':'public finished games only; no replay of engine search; no WDL/strength attribution'}),end='')
if __name__=='__main__': main()
