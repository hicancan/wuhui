#!/usr/bin/env python3
"""Offline, independent raw-output recount; list board ray flipper for the actual collisions."""
from pathlib import Path
import argparse, gzip, json
from collections import Counter
DIRS=[(i,j) for i in (-1,0,1) for j in (-1,0,1) if i or j]

def rays(b,c,i):
    if b[i]!='-':return ()
    x,y=i%8,i//8; other={'X':'O','O':'X'}[c]; changes=[]
    for dx,dy in DIRS:
        a,d=x+dx,y+dy; run=[]
        while 0<=a<8 and 0<=d<8 and b[a+8*d]==other:
            run.append(a+8*d); a+=dx;d+=dy
        if 0<=a<8 and 0<=d<8 and b[a+8*d]==c: changes.extend(run)
    return changes

def replay(obf, moves):
    b,c=obf.split();b=list(b)
    for mv in moves:
        if mv=='pass':
            assert not any(rays(b,c,i) for i in range(64))
            assert any(rays(b,{'X':'O','O':'X'}[c],i) for i in range(64))
        else:
            i=ord(mv[0])-ord('a')+8*(int(mv[1])-1)
            flip=rays(b,c,i); assert flip
            for j in [i,*flip]:b[j]=c
        c={'X':'O','O':'X'}[c]
    mask=lambda token: sum(1<<i for i,t in enumerate(b) if t==token)
    legal=sum(1<<i for i in range(64) if rays(b,c,i))
    return f'{mask("X"):016x}',f'{mask("O"):016x}',c,len(moves),f'{legal:016x}'

def main(path):
    report=json.loads((path/'results.json').read_bytes())
    groups={}
    with gzip.open(path/'events.jsonl.gz','rt') as src:
        for line in src:
            r=json.loads(line); groups.setdefault((r['row'],r['variant']),[]).append(r)
    out=[]; ray_move_updates=0; ray_position_masks=0; record_recounts=0
    for c in report['cases']:
        row=c['row']; collisions=[]
        for m in c['arms']:
            logs=groups[row,m['variant']]; counts=Counter(); unique={}; evals=1
            for idx,e in enumerate(logs,1):
                record_recounts+=1
                assert e['request']==idx and e['slot']==(idx-1)%4 and e['batch']==(idx-1)//64
                pos=(e['b'],e['w'],e['side'],e['ply'],e['mobility'])
                counts[e['cause']]+=1
                if e['eval']:
                    evals+=1; unique[pos]=1
                if e['cause'] in ('remote_pending_repeat','remote_pending_join'):
                    owner,root_mov,serial=e['first_pending_owner']
                    original=logs[serial-1]
                    assert original['slot']==owner!=e['slot'] and original['cause']=='first_miss'
                    assert original['batch']==e['batch'] and original['moves'][0]==root_mov!=e['moves'][0]
                    assert all(e[k]==original[k] for k in ('b','w','side','ply','mobility'))
                    if e['cause']=='remote_pending_repeat':
                        for p in [e,original]:
                            assert replay(c['obf'],p['moves'])==pos
                            ray_move_updates+=len(p['moves']); ray_position_masks+=1
                        collisions.append([serial,idx,original['moves'],e['moves']])
            assert counts==m['causes'] and evals==m['evals_incl_root'] and len(unique)+1==m['unique_evals_incl_root']
        base,claim=[groups[row,m['variant']] for m in c['arms']]
        cm=c['equal_workload_prefix']
        for a,b in zip(base,claim):
            assert all(a[k]==b[k] for k in ['request','batch','slot','b','w','side','ply','moves','mobility'])
        assert len(base)==cm['requests']==cm['same_key_path_slot_and_mask']
        assert 1+sum(x['eval'] for x in claim[:len(base)])==cm['global_owner_evals_incl_root']
        out.append({'row':row,'baseline_paid_cross_slot_duplicates':len(collisions),'duplicate_witnesses':[{'owner_req':a,'duplicate_req':b,'owner_line':x,'duplicate_line':y} for a,b,x,y in collisions]})
    return {'scope':'Independent scalar Othello replay for both distinct paths to every cross-slot duplicate; full counter/common-prefix raw recount; no new search','cases':out,'event_lines_recounted':record_recounts,'audit_board_move_updates':ray_move_updates,'audit_position_masks':ray_position_masks,'native_nodes':0}
if __name__=='__main__':
    arg=argparse.ArgumentParser();arg.add_argument('path',type=Path)
    print(json.dumps(main(arg.parse_args().path),sort_keys=True,indent=2))
