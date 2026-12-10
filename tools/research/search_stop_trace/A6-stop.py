#!/usr/bin/env python3
"""A047 A6: offline native stop-cause reducer, no engine or match.
python3 -B A6-stop.py [--source PATH_TO_E86] [--trace PATH_TO_JSON_ARRAY]
Default: self-tests and two illustrative, fabricated observations.
Each input array is one coordinator request in capture order, no mixing of turns.
Hard referee deadlines and native move budgets are separate. No WDL is produced.
"""
import argparse, hashlib, json
from pathlib import Path

PINS = {
    'crates/cli/src/main.rs': 'a1b9e544bb6b9030f15940960d8b9bef9ce2b3b3f30d48f1b0f443e272c9b347',
    'crates/gamecore/src/alphabeta.rs': 'bdd83b42e236e6d0c5309af9bc971c30a67712510e1e27d9792398c8e6c4b9a6',
    'crates/gamecore/src/budget.rs': '391a1340eb7712bf43ba4014b0c50a846667525af732ad50c279c8e13a77fd9e',
}
def require(ok,msg):
    if not ok: raise ValueError(msg)
def verify(base):
    for f,sha in PINS.items():
        require(hashlib.sha256((base/f).read_bytes()).hexdigest()==sha,'source pin mismatch: '+f)
def classify(events):
    """Rows are prospective hook observations, not facts reconstructed from a GTP line."""
    require(isinstance(events,list) and events and events[0]['kind']=='begin','missing request start')
    t=events[0]; legal=t['legal']; turn=t['request']
    require(not t['terminal_at_request'] and len(legal)>1 and len(set(legal))==len(legal),'ordinary multi-choice root required')
    active=None; complete=None; stop=None; ret=None; recent=None; previous=0
    for e in events[1:]:
        require(e['request']==turn,'mixed request')
        require(not ret,'post-return event')
        k=e['kind']
        if k=='helper_stop':
            # Normal cutoff cancellation or post-search shutdown cannot by itself explain a root break.
            continue
        if k=='iter_begin':
            require(stop is None and active is None and e['iteration']>previous,'invalid start')
            active=(e['iteration'],e['depth'],e['mpc']); recent=active; previous=active[0]
        elif k=='iter_commit':
            require(active and active[0]==e['iteration'] and e['move'] in legal,'bad commit')
            proof=(e['all_exact'] or (e['score_centi']==6400 and e['best_exact']))
            require(proof == (e['certainty']=='Exact'),'native root proof/certainty disagree')
            complete=(active,e['move'],e['certainty']); active=None
        elif k=='root_exact_break':
            require(active is None and complete and complete[0][0]==e['iteration'] and complete[2]=='Exact' and stop is None,'no committed terminal proof')
            stop=('root_solved_to_terminal','completed_root_proof')
        elif k=='root_aborted':
            require(active and active[0]==e['iteration'] and stop is None,'abort outside current root iteration')
            why=e.get('first_root_cause')
            require(why in {None,'native_time_budget','node_budget','unresolved_external_stop','unproven_mtd','split_or_other_stop'},'unknown provenance token')
            stop=('iteration_unfinished',why or 'unknown')
        elif k=='return':
            require(e['move'] in legal,'illegal return')
            if stop and stop[0]=='root_solved_to_terminal':
                require(e['certainty']=='Exact' and e['move']==complete[1],'inconsistent exact return')
            if stop and stop[0]=='iteration_unfinished':
                require(e['certainty']!='Exact','mixed exact/aborted paths')
            ret=e
        else: raise ValueError('unsupported hook: '+k)
    require(ret is not None,'no return capture')
    if not stop: stop=('unknown','missing_root_stop_marker')
    desc=lambda x: None if x is None else dict(iteration=x[0],depth=x[1],mpc=x[2])
    return dict(request=turn,root_reason=stop[0],cause=stop[1],terminal_at_request=t['terminal_at_request'],
                last_started=desc(recent),last_genuinely_completed=desc(complete[0] if complete else None),
                returned_depth=ret['depth'],returned_certainty=ret['certainty'],returned_move=ret['move'],
                native_grant_ms=t['grant_ms'])
def ev(request,kind,**kw):return dict(request=request,kind=kind,**kw)
def fixture(solved):
    q='synthetic-4t-exact' if solved else 'synthetic-4t-abort'
    f=lambda kind,**kw:ev(q,kind,**kw)
    # Final two-pass suffix at E18 (earlier iterations deliberately not represented).
    # 4000 ms input, solved_exact[side]=false, >1 choice: allocation=1164 ms.
    a=[f('begin',terminal_at_request=False,legal=['c4','e3'],grant_ms=1164),
       f('iter_begin',iteration=6,depth=18,mpc=True),
       f('iter_commit',iteration=6,move='c4',score_centi=0,all_exact=False,best_exact=False,certainty='Heuristic'),
       f('iter_begin',iteration=7,depth=18,mpc=False)]
    if solved:
        a += [f('iter_commit',iteration=7,move='e3',score_centi=0,all_exact=True,best_exact=True,certainty='Exact'),
              f('root_exact_break',iteration=7)]
    else:
        a += [f('helper_stop',why='split_beta_cutoff'),f('root_aborted',iteration=7,first_root_cause='native_time_budget')]
    return a+[f('return',depth=18,certainty='Exact' if solved else 'Heuristic',move='e3' if solved else 'c4')]
def tests():
    a,b=fixture(True),fixture(False); x,y=classify(a),classify(b)
    require(x['root_reason']=='root_solved_to_terminal' and y['root_reason']=='iteration_unfinished','bad primary outcomes')
    require(x['returned_depth']==y['returned_depth']==18 and x['last_genuinely_completed']['iteration']==7 and y['last_genuinely_completed']['iteration']==6,'depth alias')
    require(classify([a[0],a[-1]])['root_reason']=='unknown','GTP/return alone is insufficient even if exact')
    require(classify([b[0],b[-3],b[-1]])['root_reason']=='unknown','helper stop misattributed to root')
    # e86 can set returned depth=1 for a partially searched first iteration, without a commit.
    c=[b[0],dict(b[1],iteration=1,depth=4,mpc=False),dict(b[-2],iteration=1,first_root_cause=None),dict(b[-1],depth=1)]
    z=classify(c);require(z['last_genuinely_completed'] is None and z['returned_depth']==1 and z['cause']=='unknown','partial fallback')
    # Probe or out-of-scope turn cannot be promoted to a root exact proof.
    for broken in ([a[0],a[1],a[-2],a[-1]],b[:-1]+[dict(b[-1],request='other')],a[:2]+[dict(a[2],certainty='Exact')]+a[3:]):
        try:classify(broken)
        except ValueError: pass
        else:raise AssertionError('invalid trace accepted')
    return {'evidence':'synthetic fixture only; no board was solved',
            'checks':'two primary cases + depth alias, missing root marker, helper-only, first partial fallback, three rejection cases',
            'cases':[x,y]}
if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('--source',type=Path);p.add_argument('--trace',type=Path);a=p.parse_args()
    if a.source:verify(a.source)
    print(json.dumps(classify(json.loads(a.trace.read_text())) if a.trace else tests(),indent=2))
