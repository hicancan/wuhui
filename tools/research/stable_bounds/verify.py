#!/usr/bin/env python3
"""A049/A4: bounded, stock-native A/B plus independent square-wise exhaustive oracle."""
import argparse, contextlib, hashlib, json, pathlib, subprocess, tempfile, time
from collections import Counter
from dataclasses import dataclass
P=pathlib.Path(__file__).resolve().parent
L=json.loads((P/"lock.json").read_text()); CAP=L["per_run_limit"]
def sha(x):return hashlib.sha256(x).hexdigest()
ct=Counter(); chk=Counter()
def count(k,n=1):
    if n<0 or sum(ct.values())+n>CAP:raise ValueError("shared per-run node limit")
    ct[k]+=n
def check(k,cond):
    if not cond:raise AssertionError(k)
    chk[k]+=1
def other(p):return "O" if p=="X" else "X"
directions=[(x,y) for x in [-1,0,1] for y in [-1,0,1] if (x,y)!=(0,0)]
def opp_colors(b):return b.translate(str.maketrans("XO","OX"))
def bits(b,p):return sum(1<<i for i,x in enumerate(b) if x==p)
def children(b,p):
    opp=other(p);ret=[]
    for i,cell in enumerate(b):
        if cell!="-":continue
        flipped=set()
        for dx,dy in directions:
            x=i%8+dx;y=i//8+dy;f=[]
            while 0<=x<8 and 0<=y<8:
                j=y*8+x;c=b[j]
                if c!=opp:
                    if c==p:flipped.update(f)
                    break
                f.append(j);x+=dx;y+=dy
        if not flipped:continue
        r=list(b);r[i]=p
        for u in flipped:r[u]=p
        ret.append((i,"".join(r)))
    return ret
def generated(seed,e):
    b=list("-"*64);b[27]=b[36]="O";b[28]=b[35]="X";b="".join(b);p="X";x=seed;seq=[]
    while b.count("-")>e:
        count("generated_prefix_states")
        m=children(b,p)
        if not m:
            assert children(b,other(p));p=other(p);seq.append("pass");continue
        x=(6364136223846793005*x+1442695040888963407)&((1<<64)-1)
        i,b=m[(x>>32)%len(m)];seq.append(chr(97+i%8)+str(i//8+1));p=other(p)
    return b,p,seq
def value(b,p):
    d=b.count(p)-b.count(other(p));return d+(int(d>0)-int(d<0))*b.count("-")
memo={}
def exhaust(b,p):
    count("oracle_calls_including_cache_hits")
    if (b,p) in memo:return memo[b,p]
    mx,mo=bits(b,"X"),bits(b,"O"); cs=children(b,p)
    if not cs and children(b,other(p)):cs=[(-1,b)]
    if not cs:v=value(b,p)
    else:
        vv=[]
        for _,bb in cs:
            s,x,o=exhaust(bb,other(p));vv.append(-s);mx&=x;mo&=o
        v=max(vv)
    memo[b,p]=(v,mx,mo);return v,mx,mo
def trans(i,k):
    x,y=i%8,i//8
    if k//4:x=7-x
    for _ in range(k%4):x,y=7-y,x
    return y*8+x
def trb(b,k):
    r=["-"]*64
    for i,c in enumerate(b):r[trans(i,k)]=c
    return "".join(r)
def trm(x,k):return sum(1<<trans(i,k) for i in range(64) if x>>i&1)
@dataclass(frozen=True)
class Evidence:
    lo:int|None
    hi:int|None
    def neg(self):
        return Evidence(None if self.hi is None else -self.hi,None if self.lo is None else -self.lo)
    def exact(self):
        if self.lo is None or self.hi is None or self.lo!=self.hi:raise ValueError("not a point proof")
        return self.lo
    def meet(self,x):
        lows=[v for v in [self.lo,x.lo] if v is not None];highs=[v for v in [self.hi,x.hi] if v is not None]
        r=Evidence(max(lows,default=None),min(highs,default=None))
        if r.lo is not None and r.hi is not None and r.lo>r.hi:raise ValueError("conflicting bounds")
        return r
def reject(f):
    try:f()
    except ValueError:return True
    return False
def provenance(src,cache,rustc):
    end=(src/"crates/othello/src/endgame.rs").read_bytes()
    b=(src/"crates/othello/src/board.rs").read_bytes()
    assert sha(end)==L["e86_endgame_rs_sha256"] and sha(b)==L["e86_board_rs_sha256"]
    gc,=cache.glob("gamecore/*/out/libgamecore-*.rlib");ot,=cache.glob("othello/*/out/libothello-*.rlib")
    return end.decode(),gc,ot,dict(board_rs_sha256=sha(b),endgame_rs_sha256=sha(end),gamecore_rlib_sha256=sha(gc.read_bytes()),othello_rlib_sha256=sha(ot.read_bytes()),rustc=subprocess.check_output([str(rustc),"--version"],text=True).strip())
def build(src,cache,rustc,d):
    s,g,o,v=provenance(src,cache,rustc)
    # No stock tree edit. Both arms use the SAME executable. No CPU timing is compared.
    import re
    s,c=re.subn(r'SC_THRESHOLD\[(empties(?: as usize)?)\]',r'crate::threshold(\1, SC_THRESHOLD[\1])',s)
    assert c==4,c
    s,n=re.subn(r'\*nodes \+= 1;',r'crate::tick(); *nodes += 1;',s);assert n==28,n
    s+='\npub(crate) fn query_nws(me:u64,opp:u64,a:i32)->Option<i32>{sc_cutoff_nws(me,opp,(!(me|opp)).count_ones() as usize,a)}\n'
    (d/"endgame.rs").write_text(s)
    (d/"fixture.rs").write_bytes((P/"fixture.rs").read_bytes());exe=d/"probe"
    cmd=[str(rustc),"--edition=2024","-C","target-cpu=x86-64-v3","-C","opt-level=1","-C","panic=abort","-Awarnings",str(d/"fixture.rs"),"-o",str(exe),"--extern","gamecore="+str(g),"--extern","othello="+str(o)]
    for p in sorted({x.parent for x in cache.glob("*/*/out/lib*")}):cmd+=["-L","dependency="+str(p)]
    subprocess.run(cmd,check=True,timeout=40)
    v.update(instrumented_endgame_sha256=sha(s.encode()),fixture_sha256=sha((P/"fixture.rs").read_bytes()),binary_sha256=sha(exe.read_bytes()),threshold_reads=c,budgeted_stock_increment_sites=n)
    return exe,v
def run(exe):
    roots=[]
    for seed,e in L["generated_roots_seed_empties"]:
        b,p,s=generated(seed,e);roots.append((f"reachable-{seed}-E{e}",b,p,s,True))
    for name,b in L["synthetic_roots"].items():roots.append((name,b.replace("/",""),None,None,True))
    for name,b in L["terminal_extras"].items():roots.append((name,b.replace("/",""),None,None,False))
    raws=[];rr=[];invs=[];pairs=[];strict=[];pass_ex=[];side_turn_counter=None;queries=0
    with subprocess.Popen([str(exe)],stdin=subprocess.PIPE,stdout=subprocess.PIPE,text=True,bufsize=1) as proc:
        def call(mode,b,p,a,z):
            nonlocal queries
            m=bits(b,p);o=bits(b,other(p));cap=CAP-sum(ct.values())
            proc.stdin.write(f"{mode} {m:x} {o:x} {a} {z} {cap}\n");proc.stdin.flush()
            v=proc.stdout.readline().strip().split()
            if mode=="q":
                assert len(v)==7;queries+=1
                return tuple([int(t,16) for t in v[:2]]+[int(t) for t in v[2:]])
            score,n=map(int,v);count("native_"+mode+"_stock_nodes",n);count("native_"+mode+"_root_calls")
            return score,n
        def classify(s,a,z):return "upper" if s<=a else "lower" if s>=z else "exact"
        for name,b,natural,seq,ab in roots:
            assert len(b)==64;xs={}
            rr.append(dict(fixture=name,rows=[b[i:i+8] for i in range(0,64,8)],generated_stm=natural,generated_moves=seq))
            for p in "XO":
                truth,always_x,always_o=exhaust(b,p);xs[p]=truth
                z=call("q",b,p,-65,65);base_masks=z[:2];full=z[2:4]
                side=other(p);leg=children(b,p)
                if not leg and children(b,side):
                    tx=exhaust(b,side)[0];check("forced_pass_keeps_e_and_negates_value",truth==-tx);pass_ex.append([name,p,truth,tx])
                if not leg and not children(b,side):check("double_pass_or_terminal_empty_award",truth==value(b,p))
                invs.append(dict(fixture=name,stm=p,empties=b.count("-"),truth_disc=truth,stable_me=f"{z[0]:016x}",stable_opp=f"{z[1]:016x}",raw_interval_disc=full,legal=len(leg)))
                for k in range(8):
                    bb=trb(b,k);sy,sx,so=exhaust(bb,p)
                    check("d4_oracle_truth",sy==truth)
                    sa=(sx,so) if p=="X" else (so,sx)
                    sm=call("q",bb,p,-65,65)
                    check("d4_stable_masks",sm[:2]==tuple(trm(q,k) for q in base_masks))
                    check("d4_raw_interval",sm[2:4]==full)
                    check("native_stable_never_flips_on_any_continuation",not(sm[0]&~sa[0] or sm[1]&~sa[1]))
                    check("raw_interval_contains_oracle",sm[2]<=truth<=sm[3])
                    check("color_relabel_legal_children",sorted((i,opp_colors(x)) for i,x in children(bb,p))==children(opp_colors(bb),side))
                    rel=call("q",opp_colors(bb),side,-65,65);check("simultaneous_relabel_stm_native_invariant",sm==rel)
                    check("relabelled_exact_value",exhaust(opp_colors(bb),side)[0]==truth)
                    sw=call("q",bb,side,-65,65)
                    check("same_board_other_side_bounds_negate",sw[:4]==(sm[1],sm[0],-sm[3],-sm[2]))
                    for a,up in L["native_ab_queries_disc"]:
                        t=call("q",bb,p,a,up);ts=call("q",bb,side,-up,-a)
                        check("windowed_bounds_negate_with_negated_window",t[4:6]==(-ts[5],-ts[4]))
                        check("windowed_contains_oracle",t[4]<=truth<=t[5])
                        if t[6]!=999:
                            cut=t[6];d=classify(cut,a,up)
                            check("native_nws_stability_cut_is_directional_and_sound",(d=="upper" and truth<=cut<=a) or (d=="lower" and truth>=cut>=up))
                            ev=Evidence(cut,None) if d=="lower" else Evidence(None,cut)
                            check("one_bound_not_exact_and_negation_preserves_type",reject(ev.exact) and reject(ev.neg().exact) and ev.neg().neg()==ev)
                            if k==0 and cut!=truth:strict.append(dict(fixture=name,stm=p,window=[a,up],cut=cut,bound=d,truth=truth,parent_edge_bound="lower" if d=="upper" else "upper",parent_edge_value=-truth))
                if not ab:continue
                for a,up in L["native_ab_queries_disc"]:
                    vals={}
                    for arm in ("off","on"):
                        score,n=call(arm,b,p,a,up);d=classify(score,a,up)
                        check("native_score_kind_agrees_with_oracle",d==classify(truth,a,up) and ((d=="upper" and truth<=score) or (d=="lower" and truth>=score) or (d=="exact" and score==truth)))
                        vals[arm]=dict(score_disc=score,kind=d,stock_nodes=n)
                    check("matched_decision",vals["on"]["kind"]==vals["off"]["kind"])
                    if (a,up)==(-65,65):check("matched_full_exact",vals["on"]["score_disc"]==vals["off"]["score_disc"]==truth)
                    pairs.append(dict(fixture=name,stm=p,window=[a,up],oracle_exact_disc=truth,**vals))
            if xs["X"]!=-xs["O"] and side_turn_counter is None:side_turn_counter=dict(fixture=name,**xs)
        proc.stdin.close();assert proc.wait(timeout=4)==0
    check("side_switch_is_not_per_se_exact_negation",side_turn_counter is not None)
    check("forced_pass_positive_control",len(pass_ex)>0)
    check("strict_native_cut_witness_exists",len(strict)>0)
    for v in (-64,-42,-2,0,2,46,64):
        lo=Evidence(v,None);hi=Evidence(None,v)
        check("single_bound_never_unconditionally_tagged_exact",reject(lo.exact) and reject(hi.exact))
        check("negate_swaps_lower_upper",lo.neg()==Evidence(None,-v) and hi.neg()==Evidence(-v,None))
        check("matching_two_bounds_can_prove_point",lo.meet(hi).exact()==hi.meet(lo).exact()==v)
        check("empty_intersection_fails_closed",reject(lambda:lo.meet(Evidence(None,v-1))))
    check("one_sided_zero_not_proof_of_draw",reject(Evidence(0,None).exact) and reject(Evidence(None,0).exact))
    def agg(rows):
        v={arm:sum(row[arm]["stock_nodes"] for row in rows) for arm in ("off","on")}
        return dict(pairs=len(rows),**v,delta_on_minus_off=v["on"]-v["off"],identical_raw_numeric_returns=sum(i["on"]["score_disc"]==i["off"]["score_disc"] for i in rows),identical_directions=sum(i["on"]["kind"]==i["off"]["kind"] for i in rows))
    return dict(fixtures=rr,invariants=invs,ab_raw=pairs,full_exact=agg([r for r in pairs if r["window"]==[-65,65]]),null_window=agg([r for r in pairs if r["window"]!=[-65,65]]),all=agg(pairs),pass_examples=pass_ex,same_board_side_to_move_counterexample=side_turn_counter,strict_directional_examples=strict,search_node_accounting=dict(ct),total_charged=sum(ct.values()),oracle_unique=len(memo),non_search_native_stability_queries=queries,assertions_by_kind=dict(chk),all_assertions=sum(chk.values()))
if __name__=="__main__":
    pa=argparse.ArgumentParser();pa.add_argument("stock",type=pathlib.Path);pa.add_argument("cache",type=pathlib.Path);pa.add_argument("rustc",type=pathlib.Path);pa.add_argument("--output",type=pathlib.Path);a=pa.parse_args()
    with tempfile.TemporaryDirectory(prefix="a049-bound-") as tmp:
        ex,prov=build(a.stock.resolve(),a.cache.resolve(),a.rustc.resolve(),pathlib.Path(tmp));r=run(ex);r.update(base=L["base"],provenance=prov,lock_sha256=sha((P/"lock.json").read_bytes()),cap=CAP)
    if a.output:
        with a.output.open("x") as f:json.dump(r,f,indent=2);f.write("\n")
    print(json.dumps({k:r[k] for k in ("full_exact","null_window","all","total_charged","assertions_by_kind","search_node_accounting","pass_examples","same_board_side_to_move_counterexample","strict_directional_examples")},indent=2))
