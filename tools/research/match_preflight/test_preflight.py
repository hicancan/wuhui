"""Synthetic metadata only; does not start native processes, open private data or claim a lease."""
from copy import deepcopy
from datetime import datetime,timezone
from pathlib import Path
from preflight import CLOCKS,CLOUD_ELF,H,SOURCE,VERSION,WEIGHT,canonical,cell,label,receipt_check
import json,sys
NOW=datetime(2030,1,1,12,tzinfo=timezone.utc)
S=lambda s:H(("synthetic fixture only: "+s).encode())
def specimen(op,reg,t):
    want=cell(op,reg,t);base,inc,res=CLOCKS[reg]
    pins={k:S(k) for k in ("alpha_exe","opponent_exe","referee_tree","alpha_adapter_tree","opponent_adapter_tree","dual_argv")}
    assets={k:v for k,v in WEIGHT.items() if k.startswith("alpha_") or k.startswith(op+"_")}
    p=dict(cell=want,source={"alpha":SOURCE['alpha'],op:SOURCE[op]},opponent_version=VERSION[op],
           target="Windows-x86_64",alpha_tt_mib=64,runtime_pins=pins,assets=assets,clock_ms=[base,inc,res])
    bound=H(canonical(p)); stamp="2030-01-01T11:30:00Z"; cores=["SYNTHETIC-%s"%i for i in range(t)]
    samples=[dict(sample_ns=101,deadline_ns=101+res*1000000+ns,sent_ms=bor) for ns,bor in [(999999,None),(1000000,1),(2123456,2)]]
    events={"at_deadline":"accepted","after_deadline":"timeout","zero_bank_nonforced":"timeout-without-request",
            "forced_pass":"no-request-no-charge-no-increment","forced_placement_credit_ms":0,
            "ordinary_legal_credit_ms":inc,"pre_freeze_duplicate":"protocol_error-no-wdl",
            "post_freeze_notify_failure":"preserve-natural","technical_timeout":"no-wdl","setup_or_idle_fault":"typed-no-wdl"}
    r=dict(plan_sha256=bound,target=p['target'],seat_id="synthetic",observed_utc=stamp,assets=deepcopy(assets),runtime_pins=deepcopy(pins),
           alpha_tt_mib=64,book_off=[True,True],ponder_off=[True,True],opponent_transport="native-ms-v2-remaining-game" if op=="ega" else "strict-gtp-diagnostic-stderr",
           alpha_transport="gtp-remaining-ms",actual_threads_each=[t,t],physical_core_ids_each=[cores,cores],
           no_concurrent_competitor=True,affinity_applied_both=True,resource_receipt_sha256=S("affinity"),
           clock_ms=p["clock_ms"].copy(),quantum_ns=1000000,clock_impl="QueryPerformanceCounter",span_same_clock_domain=True,
           hard_deadline="complete-frame-inclusive",clock_resolution_ns=100,wire_samples=dict(alpha=deepcopy(samples),opponent=deepcopy(samples)),
           boundary_and_faults=events,public_nonscoring_smoke={"alpha_black":S("black"),"alpha_white":S("white")})
    for field in ("wire_transcript_sha256","fault_receipt_sha256","independent_oracle_receipt_sha256","preregistered_test_sha256","custodian_aggregate_receipt_sha256"):
        r[field]=S(field)
    d=dict(schema="a049.review.v1",scope="B-reviewed-target-preflight",plan=p,observations=r,lease=dict(issued_by="B",plan_sha256=bound,seat_id="synthetic",exclusive=True,from_utc="2030-01-01T11:00:00Z",until_utc="2030-01-01T13:00:00Z"))
    return want,d
def result(want,d,digest=None,now=NOW):
    b=canonical(d)
    return receipt_check(b,H(b) if digest is None else digest,want,now)
def mutate(d,path,v):
    cur=d
    for k in path[:-1]: cur=cur[k]
    cur[path[-1]]=v
def test():
    pos=[];neg=[]
    for op,reg,t in [('edax','4+1',4),('ega','4+1',4),('ega','15+0',1),('edax','15+0-R1',1),('ega','60+0',2),('edax','60+0',1)]:
        want,d=specimen(op,reg,t); assert result(want,d)==[]
        pos.append({"cell":want,"result":label([])["state"]})
    want,d=specimen('ega','4+1',4)
    cases=[
      ('4T/60s receipt in 4T/4+1 cell', None, None,'wrong-cell'),
      ('No externally anchored digest',[],None,'external-B-dossier-digest-missing-or-mismatch'),
      ('No exclusive lease',['lease','exclusive'],False,'no-B-exclusive-lease'),
      ('Expired lease',['lease','until_utc'],"2030-01-01T11:59:59Z",'lease-not-current'),
      ('Control made before lease',['observations','observed_utc'],"2029-12-31T23:59:59Z",'probe-not-in-current-lease'),
      ('Shared Linux observations',['observations','target'],"linux",'different-platform'),
      ('Evidence from other seat',['observations','seat_id'],"elsewhere",'seat-mismatch'),
      ('Different argv / executable watch',['observations','runtime_pins','dual_argv'],S('unexpected argv'),'actual-argv-binaries-and-full-harness-not-pinned'),
      ('Stock integer Ega console',['observations','opponent_transport'],"settime-seconds",'wrong-native-transport'),
      ('Missing Ega hash25',['observations','assets','ega_hash25'],None,'weights-or-required-resources'),
      ('Thread knobs requested but not realized',['observations','actual_threads_each'],[4,1],'effective-native-threads'),
      ('Two logical threads per same physical core',['observations','physical_core_ids_each'],[['c1']*4,['c1']*4],'physical-seat-capacity'),
      ('Zero increment treated as 4+1',['observations','clock_ms'],[4000,0,0],'wrong-clock-or-reserve'),
      ('Coarse Windows tick clock',['observations','clock_impl'],"GetTickCount64",'clock-platform-or-domain'),
      ('Cross-process epochs differ',['observations','span_same_clock_domain'],False,'clock-platform-or-domain'),
      ('Native issued 1ms at 999999 ns',['observations','wire_samples','opponent',0,'sent_ms'],1,'wire-not-floored-or-oversent'),
      ('Native sent 3ms although only 2.123456ms remained',['observations','wire_samples','alpha',2,'sent_ms'],3,'wire-not-floored-or-oversent'),
      ('Forced placement credited',['observations','boundary_and_faults','forced_placement_credit_ms'],1000,'referee-boundary-credit-or-score'),
      ('Technical timeout awarded WDL',['observations','boundary_and_faults','technical_timeout'],"W",'referee-boundary-credit-or-score'),
      ('Same evidence reused for both colors',['observations','public_nonscoring_smoke','alpha_white'],S('black'),'missing-distinct-color-swapped-public-smoke-receipts'),
      ('No custodian aggregate receipt',['observations','custodian_aggregate_receipt_sha256'],None,'missing-custodian_aggregate_receipt_sha256'),
    ]
    for name,path,v,expected in cases:
        x=deepcopy(d)
        if path is None:
            _,x=specimen('ega','60+0',4);err=result(want,x)
        elif not path: err=result(want,x,digest='')
        else: mutate(x,path,v);err=result(want,x)
        assert expected in err,(name,err);neg.append(dict(test=name,blocked_by=expected))
    # Same hardcoded Linux ELF in both the presigned plan and projections still must be rejected.
    x=deepcopy(d);bad=sorted(CLOUD_ELF)[0];x['plan']['runtime_pins']['alpha_exe']=bad;x['observations']['runtime_pins']['alpha_exe']=bad
    x['lease']['plan_sha256']=x['observations']['plan_sha256']=H(canonical(x['plan']))
    err=result(want,x);assert 'linux-or-same-binary-on-windows' in err
    neg.append(dict(test='Exact Linux ELF cannot be designated a Windows PE',blocked_by='linux-or-same-binary-on-windows'))
    for op in ['ega','edax']:
        x,y=specimen(op,'15+0',1);x=cell(op,'1s-hard',1)
        err=result(x,y);assert 'no-verified-symmetric-hard-per-move-interface' in err
        neg.append(dict(test=f'{op} 1-second hard using soft/bank evidence',blocked_by=err[0]))
    return {"synthetic":True,"synthetic_consistent":len(pos),"required_rejections":len(neg),"negative":neg,"positive":pos,"solver_nodes":0,"matches_started":0}
if __name__=="__main__":print(json.dumps(test(),indent=2,sort_keys=True))
