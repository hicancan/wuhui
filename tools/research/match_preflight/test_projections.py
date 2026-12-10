from copy import deepcopy
import json,subprocess,sys,tempfile
from pathlib import Path
from datetime import datetime,timedelta,timezone
from test_preflight import specimen,S
from preflight import H,canonical,supporting_objects

fields={"resource":"resource_receipt_sha256","wire":"wire_transcript_sha256","faults":"fault_receipt_sha256","oracle":"independent_oracle_receipt_sha256","prereg":"preregistered_test_sha256","custodian-aggregate":"custodian_aggregate_receipt_sha256"}
def build(d):
    r=d["observations"]; out={}
    for name in list(fields)+["smoke-alpha_black","smoke-alpha_white"]:
        doc={"kind":name,"plan_sha256":r["plan_sha256"],"projection":"public-redacted-v1"}
        if name not in ("prereg","custodian-aggregate"):doc["seat_id"]=r["seat_id"]
        if name=="wire": doc["samples"]=r["wire_samples"]
        if name=="resource":doc.update({k:r[k] for k in ("actual_threads_each","physical_core_ids_each")})
        if name=="faults":doc["observed"]=r["boundary_and_faults"]
        if name=="oracle":doc.update(independent=True,public_legal_replay=True)
        if name=="prereg":doc.update(plan_of_analysis_sha256=S("public synthetic methods"),fixed_before_outcomes=True,paired_colors=True)
        if name=="custodian-aggregate":doc.update(opaque_batch_commitment=S("not a real private batch"),eligibility_attested=True)
        if name.startswith("smoke-"):doc.update(alpha_color=name.split("_")[1],outcome="natural-public-unscored",independent_legal_replay=True,normal_native_exits=[0,0],original_public_receipt_sha256=S(name+" original"))
        if name=="smoke-alpha_white":
            doc["outcome"]="mirrored-ready-and-wire-unscored";doc["mirrored_setup_and_wire_checked"]=True;doc.pop("independent_legal_replay")
        b=canonical(doc);out[name+".json"]=b
        if name in fields:r[fields[name]]=H(b)
        else:r["public_nonscoring_smoke"][name[6:]]=H(b)
    return out

def test():
    cases=[]
    _,d=specimen("ega","4+1",4); records=build(d)
    assert supporting_objects(d,records.__getitem__)==[];cases.append("all eight public projections pinned and consistent")
    def reject(label,name,kind=None,obj=None):
        x=deepcopy(d);dct=records.copy(); key=name+".json"
        if kind=="change":dct[key]+=b' '
        elif kind=="rebind":
            dct[key]=canonical(obj);x["observations"][fields[name]]=H(dct[key])
        else:del dct[key]
        assert supporting_objects(x,dct.__getitem__)==["missing-unbound-or-mismatched-public-projection:"+name]
        cases.append(label)
    reject("single byte changed after review","wire","change")
    reject("missing public receipt","smoke-alpha_black")
    x=json.loads(records["resource.json"]);x["plan_sha256"]=S("wrong clock cell")
    reject("pinned resource object from a different plan","resource","rebind",x)
    x=json.loads(records["wire.json"]);x["samples"]["alpha"][0]["sent_ms"]=1
    reject("wire projection disagrees with dossier even when rehashed","wire","rebind",x)
    x=json.loads(records["custodian-aggregate.json"]);x["eligibility_attested"]=False
    reject("no aggregate eligibility statement","custodian-aggregate","rebind",x)
    x=deepcopy(d);objs=records.copy();q=json.loads(objs["smoke-alpha_black.json"]);q.update(outcome="mirrored-ready-and-wire-unscored",mirrored_setup_and_wire_checked=True);del q['independent_legal_replay'];objs['smoke-alpha_black.json']=canonical(q);x['observations']['public_nonscoring_smoke']['alpha_black']=H(canonical(q))
    assert supporting_objects(x,objs.__getitem__)==["no-existing-public-full-game-on-exact-target-contract"];cases.append("two ready probes alone cannot stand for even one full public integration game")
    # One true CLI round trip of synthetic files; only our own Python checker is ever executed.
    with tempfile.TemporaryDirectory(prefix="a049-a6-") as tmp:
        p=Path(tmp);now=datetime.now(timezone.utc)
        iso=lambda v:v.isoformat().replace("+00:00","Z")
        d['lease'].update(from_utc=iso(now-timedelta(minutes=3)),until_utc=iso(now+timedelta(minutes=3)))
        d['observations']['observed_utc']=iso(now-timedelta(minutes=1)); raw=canonical(d);(p/'dossier.json').write_bytes(raw)
        for name,obj in records.items():(p/name).write_bytes(obj)
        cmd=[sys.executable,'-B',str(Path(__file__).with_name('preflight.py')),'--opponent','ega','--regime','4+1','--threads','4','--dossier',str(p/'dossier.json'),'--b-issued-sha256',H(raw),'--public-projections',str(p)]
        run=subprocess.run(cmd,check=False,capture_output=True);res=json.loads(run.stdout);assert run.returncode==0 and not res['launch_authorized_by_this_tool'];cases.append("CLI: fully synthetic package consistent, never grants launch")
        (p/'wire.json').write_bytes(records['wire.json']+b' ');run=subprocess.run(cmd,check=False,capture_output=True);assert run.returncode==2;cases.append("CLI: changed receipt exits 2")
    return dict(tests=cases,passed=len(cases),synthetic_only=True,solver_nodes=0,native_engines_started=0)
if __name__=="__main__":print(json.dumps(test(),indent=2,sort_keys=True))
