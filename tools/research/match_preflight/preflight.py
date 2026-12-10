#!/usr/bin/env python3
"""Offline evidence checker. No engines, subprocesses, network or tournament launcher."""
import argparse
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import re
import sys

SOURCE = {"alpha": "e86a3c58b58c1a0fb076f1adf702429f4408b735",
          "edax": "6c6991bee9a3d31d04f87934b04a7fd23c279f2b",
          "ega": "0c1b84ef12829b68b6d178deb35e2630e7ab5a18"}
VERSION = {"edax": "4.7", "ega": "console_v7.8.2"}
WEIGHT = {"alpha_pattern": "1d178b1be134778b73976222788e4ff6f185672c726ef5770389d4a5cdc0d1a1",
          "edax_eval": "f8b2299612d9fa4414157e70e932636e33111c2602d0c2fc382a7d90ef21b792",
          "ega_eval": "0a8acbcbc23067933627f1bcc83c3f7ae6b7ff3e603d174a3364271fcaeeef2f",
          "ega_endorder": "bd908885e8bb85e72a9be2b0399f8ca52ed40a138bcaaecca3d13710945b9a93",
          "ega_hash25": "66f2a6828037b27aff883ed45ce3b499aa653727789d1d2ef65f1bd3f42fda3c"}
# Distinct protocols; no implicit cross-cell substitutions. Unit is ms.
CLOCKS = {"4+1": (4000,1000,0), "15+0": (15000,0,0), "60+0": (60000,0,0),
          "15+0-R1": (15000,0,1000)}
# Actual Linux outputs are never admissible as Windows executable bytes.
CLOUD_ELF = {"64c17e91bb0da77b991ea13e8d886df8aec7fa5b27f870cdeadf446dffadfb6b",
             "12a951d31c1a842d915d484f3ecc365bac610fd850736179168b3b9766b83853",
             "04299a0e330b85389c34d2c006ecce9baad901ff2af8d5510e805b8281d3223a",
             "462bb964faff1574914dc5b4526e0880892dd699c5e65a875be003b5c6169171"}
H = lambda b: hashlib.sha256(b).hexdigest()
def digest(s):
    return isinstance(s,str) and re.fullmatch(r"[0-9a-f]{64}",s) is not None and len(set(s)) > 1
def canonical(x):
    return json.dumps(x,sort_keys=True,separators=(',',':'),ensure_ascii=True,allow_nan=False).encode()
def no_duplicate(pairs):
    out = {}
    for k,v in pairs:
        if k in out: raise ValueError("duplicate manifest key")
        out[k] = v
    return out
def utc(s):
    if not isinstance(s,str) or not s.endswith("Z"): raise ValueError("UTC ending in Z required")
    return datetime.fromisoformat(s[:-1]+"+00:00")
def concrete_int(n):
    return type(n) is int
def kinds(xs):
    return isinstance(xs,list) and all(isinstance(x,str) and x.strip() for x in xs)
def cell(op,regime,threads):
    return {"opponent":op,"regime":regime,"threads_each":threads,"book":"off"}
def receipt_check(raw,pin,want,now):
    """Independent B channel digest required; does not identify/authenticate that channel itself."""
    errors=[]
    def require(pred, name):
        if not pred: errors.append(name)
    if not digest(pin) or H(raw) != pin: return ["external-B-dossier-digest-missing-or-mismatch"]
    if len(raw) > 262144: return ["dossier-too-large"]
    try:
        d=json.loads(raw,object_pairs_hook=no_duplicate,parse_constant=lambda _: (_ for _ in ()).throw(ValueError()))
        op,reg,t=want["opponent"],want["regime"],want["threads_each"]
        if reg not in CLOCKS: return ["no-verified-symmetric-hard-per-move-interface"]
        base,inc,reserve=CLOCKS[reg]
        require(d["schema"]=="a049.review.v1" and d["scope"]=="B-reviewed-target-preflight", "not-reviewed-target-receipt")
        p,r,lease=d["plan"],d["observations"],d["lease"]
        require(p["cell"]==want and concrete_int(p["cell"]["threads_each"]), "wrong-cell")
        bound=H(canonical(p))
        require(r["plan_sha256"]==lease["plan_sha256"]==bound, "plan-not-bound-to-observation-and-lease")
        require(p["target"]=="Windows-x86_64" and r["target"]==p["target"], "different-platform")
        require(r["seat_id"]==lease["seat_id"] and bool(re.fullmatch(r"[a-zA-Z0-9_.-]{1,64}",r["seat_id"])), "seat-mismatch")
        require(lease["issued_by"]=="B" and lease["exclusive"] is True, "no-B-exclusive-lease")
        require(utc(lease["from_utc"]) <= now < utc(lease["until_utc"]), "lease-not-current")
        require(utc(lease["from_utc"]) <= utc(r["observed_utc"]) <= now, "probe-not-in-current-lease")
        require(p["source"]=={"alpha":SOURCE["alpha"],op:SOURCE[op]} and p["opponent_version"]==VERSION[op], "source-or-version")
        expected={k:v for k,v in WEIGHT.items() if k.startswith("alpha_") or k.startswith(op+"_")}
        require(p["assets"]==expected and r["assets"]==expected,"weights-or-required-resources")
        pins=p["runtime_pins"]
        require(set(pins)=={"alpha_exe","opponent_exe","referee_tree","alpha_adapter_tree","opponent_adapter_tree","dual_argv"}
                and all(digest(v) for v in pins.values()) and r["runtime_pins"]==pins, "actual-argv-binaries-and-full-harness-not-pinned")
        require(pins["alpha_exe"] != pins["opponent_exe"] and not ({pins["alpha_exe"],pins["opponent_exe"]}&CLOUD_ELF), "linux-or-same-binary-on-windows")
        require(p["alpha_tt_mib"]==64 and r["alpha_tt_mib"]==64, "alpha-TT")
        require(all(isinstance(r[k],list) and len(r[k])==2 and all(v is True for v in r[k]) for k in ("book_off","ponder_off")), "book-or-ponder")
        engine_contract="strict-gtp-diagnostic-stderr" if op=="edax" else "native-ms-v2-remaining-game"
        require(r["opponent_transport"]==engine_contract and r["alpha_transport"]=="gtp-remaining-ms", "wrong-native-transport")
        require(r["actual_threads_each"]==[t,t] and all(concrete_int(n) for n in r["actual_threads_each"]), "effective-native-threads")
        for physical in r["physical_core_ids_each"]:
            require(kinds(physical) and len(set(physical))==len(physical)==t, "physical-seat-capacity")
        require(len(r["physical_core_ids_each"])==2 and r["no_concurrent_competitor"] is True and r["affinity_applied_both"] is True and r["resource_receipt_sha256"] and digest(r["resource_receipt_sha256"]), "seat-observation")
        # Same cores are admissible sequentially only with no inactive-seat search (ponder off).
        require(p["clock_ms"]==[base,inc,reserve] and r["clock_ms"]==p["clock_ms"] and all(concrete_int(v) for v in p["clock_ms"]+r["clock_ms"]) and r["quantum_ns"]==1000000, "wrong-clock-or-reserve")
        require(r["clock_impl"]=="QueryPerformanceCounter" and r["span_same_clock_domain"] is True, "clock-platform-or-domain")
        require(r["hard_deadline"]=="complete-frame-inclusive" and 0 < r["clock_resolution_ns"] < 1000000
                and concrete_int(r["clock_resolution_ns"]), "no-monotone-high-resolution-capture")
        # Wire observations, not predicted clock values. In 'R1' subtract the reserve symmetrically.
        probes=r["wire_samples"]
        for role in ("alpha","opponent"):
            samples=probes[role]
            require(isinstance(samples,list) and 3<=len(samples)<=64,"wire-boundary-samples")
            normalized=[]
            for s in samples:
                ns=s["deadline_ns"]-s["sample_ns"]-reserve*1000000
                require(concrete_int(s["sample_ns"]) and concrete_int(s["deadline_ns"]), "wire-unit")
                sent=s["sent_ms"]
                require(sent is None if ns<1000000 else concrete_int(sent) and sent==ns//1000000, "wire-not-floored-or-oversent")
                normalized.append(ns)
            require(999999 in normalized and 1000000 in normalized and any(v>1000000 and v%1000000!=0 for v in normalized), "missing-subms-equal-or-positive-probe")
        events=r["boundary_and_faults"]
        require(events=={"at_deadline":"accepted","after_deadline":"timeout","zero_bank_nonforced":"timeout-without-request",
                          "forced_pass":"no-request-no-charge-no-increment","forced_placement_credit_ms":0,
                          "ordinary_legal_credit_ms":inc,"pre_freeze_duplicate":"protocol_error-no-wdl",
                          "post_freeze_notify_failure":"preserve-natural","technical_timeout":"no-wdl",
                          "setup_or_idle_fault":"typed-no-wdl"}, "referee-boundary-credit-or-score")
        require(set(r["public_nonscoring_smoke"])=={"alpha_black","alpha_white"} and
                all(digest(v) for v in r["public_nonscoring_smoke"].values()) and
                len(set(r["public_nonscoring_smoke"].values()))==2, "missing-distinct-color-swapped-public-smoke-receipts")
        for field in ("wire_transcript_sha256","fault_receipt_sha256","independent_oracle_receipt_sha256","preregistered_test_sha256","custodian_aggregate_receipt_sha256"):
            require(digest(r[field]), "missing-"+field)
    except (ValueError,TypeError,KeyError,OverflowError,AttributeError): errors.append("missing-or-malformed-required-field")
    return sorted(set(errors))

def supporting_objects(d,loader):
    """Only eight fixed filenames of PUBLIC, redacted receipt projections, never raw holdout data."""
    r=d["observations"]; bound=H(canonical(d["plan"]))
    fields={"resource":"resource_receipt_sha256","wire":"wire_transcript_sha256","faults":"fault_receipt_sha256",
            "oracle":"independent_oracle_receipt_sha256","prereg":"preregistered_test_sha256",
            "custodian-aggregate":"custodian_aggregate_receipt_sha256"}
    expected={name:r[key] for name,key in fields.items()}
    expected.update({"smoke-"+c:h for c,h in r["public_nonscoring_smoke"].items()})
    failures=[]; public_full_games=0
    for name,fingerprint in expected.items():
        try:
            raw=loader(name+".json")
            if not isinstance(raw,bytes) or len(raw)>65536 or H(raw)!=fingerprint: raise ValueError()
            doc=json.loads(raw,object_pairs_hook=no_duplicate)
            if not (doc["kind"]==name and doc["plan_sha256"]==bound and doc["projection"]=="public-redacted-v1"): raise ValueError()
            if name not in ("prereg","custodian-aggregate") and doc["seat_id"]!=r["seat_id"]: raise ValueError()
            if name=="wire" and doc["samples"]!=r["wire_samples"]: raise ValueError()
            if name=="resource" and (doc["actual_threads_each"]!=r["actual_threads_each"] or doc["physical_core_ids_each"]!=r["physical_core_ids_each"]): raise ValueError()
            if name=="faults" and doc["observed"]!=r["boundary_and_faults"]: raise ValueError()
            if name=="oracle" and (doc["independent"] is not True or doc["public_legal_replay"] is not True): raise ValueError()
            if name=="prereg" and (not digest(doc["plan_of_analysis_sha256"]) or doc["fixed_before_outcomes"] is not True or doc["paired_colors"] is not True): raise ValueError()
            if name=="custodian-aggregate" and (not digest(doc["opaque_batch_commitment"]) or doc["eligibility_attested"] is not True): raise ValueError()
            if name.startswith("smoke-"):
                if doc["alpha_color"]!=name[6:].split("_")[1] or doc["normal_native_exits"]!=[0,0] or not digest(doc["original_public_receipt_sha256"]): raise ValueError()
                if doc["outcome"]=="natural-public-unscored" and doc["independent_legal_replay"] is True: public_full_games+=1
                elif not (doc["outcome"]=="mirrored-ready-and-wire-unscored" and doc["mirrored_setup_and_wire_checked"] is True): raise ValueError()
        except (KeyError,ValueError,OSError,AttributeError,TypeError,IndexError):
            failures.append("missing-unbound-or-mismatched-public-projection:"+name)
    if public_full_games<1 and not failures: failures.append("no-existing-public-full-game-on-exact-target-contract")
    return failures

def from_directory(folder,name):
    path=folder/name
    if folder.is_symlink() or path.is_symlink() or not path.is_file(): raise ValueError()
    with path.open("rb") as f: return f.read(65537)

def label(err):
    return {"state":"BLOCKED" if err else "EVIDENCE_CONSISTENT_FOR_B_REVIEW_ONLY",
            "blockers":err, "starts_engines":False,"launch_authorized_by_this_tool":False,"solver_nodes":0}
def main():
    ap=argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--opponent",choices=VERSION,required=True)
    ap.add_argument("--regime",choices=[*CLOCKS,"1s-hard"],required=True)
    ap.add_argument("--threads",choices=[1,2,4],type=int,required=True)
    ap.add_argument("--dossier",type=Path)
    ap.add_argument("--public-projections",type=Path,help="dedicated directory with eight sanitized public receipt files only")
    ap.add_argument("--b-issued-sha256",help="independently authenticated B channel, NOT self-hash of a supplied file")
    a=ap.parse_args();want=cell(a.opponent,a.regime,a.threads)
    if not a.dossier or not a.b_issued_sha256: errors=["missing-B-pinned-target-receipt-and-current-exclusive-lease"]
    else:
        try:
            with a.dossier.open("rb") as f: raw=f.read(262145)
            errors=receipt_check(raw,a.b_issued_sha256,want,datetime.now(timezone.utc))
            if not errors:
                errors=(supporting_objects(json.loads(raw),lambda name: from_directory(a.public_projections,name)) if a.public_projections else ["public-projections-not-provided"])
        except OSError: errors=["target-receipt-unreadable"]
    if a.regime=="1s-hard" and "no-verified-symmetric-hard-per-move-interface" not in errors:
        errors.append("no-verified-symmetric-hard-per-move-interface")
    print(json.dumps(dict(cell=want,**label(errors)),separators=(',',':'),sort_keys=True))
    return 2 if errors else 0
if __name__=="__main__": sys.exit(main())
