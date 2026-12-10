#!/usr/bin/env python3
"""A049.A5: hold the root split and cache publication constant, toggle pending ownership only."""
from collections import Counter, deque
from concurrent.futures import ThreadPoolExecutor
import argparse, gzip, hashlib, json, struct, threading
from pathlib import Path
import board

HERE = Path(__file__).resolve().parent
N, ROUNDS, PER_SLOT, CAP, HARD = 4, 16, 1024, 2049, 1_000_000
PH = 'a2ccc323dc62dd4a6d0a96d221e89ff2138645cbcfa654d093d354d8865aa1ec'
PARTIAL = Counter()

def charge(k,n=1):
    PARTIAL[k] += n
    if PARTIAL.total()>HARD:
        raise RuntimeError('entire invocation operation budget exceeded')

def statekey(st, ply):
    return (*st, ply)

def mobility(st):
    b,w,t=st[:3]
    return board.legal(w,b) if t else board.legal(b,w)

def work(group):
    # Worker-private counter and outputs. No lock/atomic shared increment in the hot loop.
    xs=[(k, mobility(k)) for k in group]
    return xs, len(xs), threading.get_ident()

def root_stream(root):
    moves=list(board.indices(mobility(root)))
    assert len(moves)>=N
    lanes=[deque() for _ in range(N)]
    for j,m in enumerate(moves):
        lane=j*N//len(moves)          # IDENTICAL contiguous ownership in both arms
        charge('generated_edges')
        lanes[lane].append((board.apply(root,m),1,(m,)))
    seq=[]
    for q in range(PER_SLOT):
        for i in range(N):
            st,ply,path=lanes[i].popleft()
            charge('stream_dequeues')
            seq.append((i,statekey(st,ply),path))
            if q+1==PER_SLOT: continue
            choices=list(board.indices(mobility(st)))
            if choices:
                charge('generated_edges',len(choices))
                for m in choices:
                    lanes[i].append((board.apply(st,m),ply+1,path+(m,)))
            elif mobility((st[0],st[1],1-st[2])):
                charge('generated_edges')
                lanes[i].append(((st[0],st[1],1-st[2]),ply+1,path+(64,)))
    return seq

def drive(root, seq, share, pool, ids, limit):
    # A single coordinator grants evaluator permits. All counters merge once per slot/batch.
    # All cache hits still consume a recorded request; no cutoff/TT bound is inferred.
    cap = limit if limit is not None else len(seq)+1
    charged=1; charge('root_and_worker_evaluations')  # real root eval
    completed={statekey(root,0):mobility(root)}
    serial=0; wave=0; events=[]; rawlanes=[Counter() for i in range(N)]
    while serial<len(seq) and charged<cap:
        pending={}; local=[set() for i in range(N)]; groups=[[] for i in range(N)]
        reserved=0; rows=[]
        for _ in range(ROUNDS*N):
            if serial>=len(seq) or charged+reserved>=cap: break
            slot,k,path=seq[serial]; serial+=1; charge('issued_probes')
            lc=rawlanes[slot]; lc['requests']+=1
            if k in completed:
                reason='committed_hit'; run=False; first=None
            elif k in local[slot]:
                reason='slot_pending_hit'; run=False; first=None
            elif k in pending:
                first=pending[k]  # owner slot, root move, serial of the FIRST pending claim
                reason='remote_pending_join' if share else 'remote_pending_repeat'; run=not share
            else:
                reason='first_miss'; run=True; first=None
                pending[k]=(slot,path[0],serial)
            # Local in-flight views include joined owners in either arm.
            if k not in completed:
                local[slot].add(k)
            if run: groups[slot].append(k); reserved+=1
            lc[reason]+=1
            rows.append((serial,wave,slot,k,path,reason,int(run),first))
        futures=[p.submit(work,group) for p,group in zip(pool,groups)]
        done=0; wave_values={}
        for slot,f in enumerate(futures):
            xs,c,ident=f.result()
            assert ident==ids[slot] and c==len(groups[slot])==len(xs)
            done+=c; rawlanes[slot]['evaluations']+=c
            for k,v in xs:
                if k in wave_values: assert wave_values[k]==v
                wave_values[k]=v
        assert done==reserved and charged+done<=cap
        charge('root_and_worker_evaluations',done)
        charged+=done
        completed.update(wave_values) # publish ONLY at same fixed batch boundary in both arms
        events.extend((r,completed[r[3]]) for r in rows)
        wave+=1
    if limit is not None: assert charged==limit, ('trace too short',charged)
    counts=Counter(r[5] for r,_ in events)
    assert charged==1+counts['first_miss']+counts['remote_pending_repeat']
    assert len(completed)==1+counts['first_miss']
    assert sum(c['evaluations'] for c in rawlanes)==charged-1
    return events,dict(variant='single_global_owner' if share else 'slot_local_pending',
                       evals_incl_root=charged,unique_evals_incl_root=len(completed),
                       completed_requests=len(events),causes=dict(counts),slots=[dict(c) for c in rawlanes],
                       root_count=1,distinct_physical_thread_ids=len(set(ids)))

def verify_common(x,y):
    k=min(len(x),len(y)); hx=hashlib.sha256(); hy=hashlib.sha256()
    execs=[1,1]
    for (a,va),(b,vb) in zip(x[:k],y[:k]):
        assert a[:5]==b[:5] and va==vb
        for r,v,h in ((a,va,hx),(b,vb,hy)):
            serial,wave,slot,key,path=r[:5]
            h.update(struct.pack('>IIBQQBBQB',serial,wave,slot,*key,v,len(path))+bytes(path))
        execs[0]+=a[6]; execs[1]+=b[6]
    assert hx.digest()==hy.digest()
    return {'requests':k,'same_key_path_slot_and_mask':k,'returned_values_path_stream_sha256':hx.hexdigest(),
            'slot_local_evals_incl_root':execs[0],'global_owner_evals_incl_root':execs[1]}

def run(out):
    assert hashlib.sha256((HERE/'preregister.json').read_bytes()).hexdigest()==PH
    report={'schema':'A049.A5.v1','preregister_sha256':PH,'arm_eval_budget':CAP,'fixed_batch_rounds':ROUNDS,
            'source':'legal public Othello roots in board.py, simulated delayed cache publication, real Python worker threads, no e86 search','cases':[]}
    out.mkdir(exist_ok=True,parents=True)
    fixtures=[]; args=[]
    for row,obf,line,source in board.BOARDS:
        st=board.root_input(line,obf); charge('opening_moves_replayed',len(line.split()))
        seq=root_stream(st)
        args.append((row,obf,line,source,st,seq))
    # Persistent one-thread executor per slot; synchronization here also proves 4 live threads.
    pool=[ThreadPoolExecutor(max_workers=1) for _ in range(N)]
    barrier=threading.Barrier(N)
    def physical_start():
        barrier.wait(); return threading.get_ident()
    futures=[p.submit(physical_start) for p in pool]; ids=[f.result() for f in futures]
    assert len(set(ids))==N
    try:
        st,seq=args[0][-2:]
        for tag,forced in [('disjoint',[(i,k,path) for i,k,path in seq[:N]]),
                           ('all_one_distinct_from_root',[(i,seq[0][1],seq[0][2]) for i in range(N)])]:
            t=[drive(st,forced,s,pool,ids,None) for s in (False,True)]
            common=verify_common(t[0][0],t[1][0])
            assert (common['slot_local_evals_incl_root'],common['global_owner_evals_incl_root'])==((5,5) if tag=='disjoint' else (5,2))
            fixtures.append({'name':tag,**common})
        with (out/'events.jsonl.gz').open('wb') as f, gzip.GzipFile(fileobj=f,mode='wb',mtime=0,filename='') as raw:
            for row,obf,line,src,st,seq in args:
                t=[drive(st,seq,s,pool,ids,CAP) for s in (False,True)]
                common=verify_common(t[0][0],t[1][0]); arms=[m for _,m in t]
                examples=[]
                for events,meta in t:
                    for r,value in events:
                        serial,wave,slot,key,path,reason,run_node,first=r
                        z={'row':row,'variant':meta['variant'],'request':serial,'batch':wave,'slot':slot,'b':f'{key[0]:016x}','w':f'{key[1]:016x}',
                           'side':'OX'[int(key[2]==0)],'ply':key[3],'moves':[board.algebraic(sq) if sq!=64 else 'pass' for sq in path],
                           'cause':reason,'eval':run_node,'mobility':f'{value:016x}','first_pending_owner':None if first is None else [first[0],board.algebraic(first[1]),first[2]]}
                        if reason=='remote_pending_repeat' and len(examples)<3: examples.append(z)
                        raw.write((json.dumps(z,sort_keys=True,separators=(',',':'))+'\n').encode())
                report['cases'].append({'row':row,'opening':line,'obf':obf,'provenance':src,'arms':arms,'equal_workload_prefix':common,
                                         'first_cross_pending_examples':examples})
    finally:
        for p in pool: p.shutdown()
    report['controls']=fixtures
    assert PARTIAL.total()<HARD
    report['work_ledger']={**dict(PARTIAL),'conservative_sum':PARTIAL.total(),'hard_cap':HARD}
    (out/'results.json').write_text(json.dumps(report,indent=2,sort_keys=True)+'\n')
    print(json.dumps({'cases':[(r['row'],r['equal_workload_prefix'],[(m['evals_incl_root'],m['unique_evals_incl_root'],m['completed_requests']) for m in r['arms']]) for r in report['cases']], 'ledger':report['work_ledger']},sort_keys=True))
if __name__=='__main__':
    ar=argparse.ArgumentParser();ar.add_argument('--out',type=Path,required=True)
    run(ar.parse_args().out)
