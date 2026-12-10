#!/usr/bin/env python3
"""Stage pinned Edax sources without modifying upstream. No build or game."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess

HERE = Path(__file__).resolve().parent
PINS = json.loads((HERE / "source-pins.json").read_text())
PIN = PINS["source_commit"]
PATCH = HERE / "diagnostic-stream.patch"
TREE = "5a649c117e80baef06e053a2424a2afb57d07964"

def run(cwd, *args):
    return subprocess.check_output(["git", "-C", str(cwd), *args])

def blob(data):
    return hashlib.sha1(f"blob {len(data)}\0".encode() + data).hexdigest()

def verify_patch_file(source, apply_reverse=False):
    expected = PINS["stock_search.c_git_blob"]
    patched = PINS["candidate_search.c_git_blob"]
    if apply_reverse:
        expected, patched = patched, expected
    path = source / "src/search.c"
    if blob(path.read_bytes()) != expected:
        raise ValueError("src/search.c does not match expected input blob")
    if hashlib.sha256(PATCH.read_bytes()).hexdigest() != PINS["patch_sha256"]:
        raise ValueError("unexpected patch digest")
    flags = ["--reverse"] if apply_reverse else []
    run(source, "apply", "--check", *flags, str(PATCH))
    run(source, "apply", *flags, str(PATCH))
    if blob(path.read_bytes()) != patched:
        raise ValueError("src/search.c does not match expected output blob")
    return {"before_git_blob": expected, "after_git_blob": patched}

def stage(source, output, apply_patch):
    if run(source, "rev-parse", "HEAD").decode().strip() != PIN:
        raise ValueError("upstream checkout must be at the pinned commit")
    if run(source, "rev-parse", f"{PIN}^{{tree}}").decode().strip() != TREE:
        raise ValueError("unexpected pinned tree")
    blobs = []
    for ent in run(source, "ls-tree", "-r", "-z", PIN, "--", "src", "LICENSE").split(b"\0"):
        if not ent:
            continue
        header, rel = ent.decode("ascii").split("\t", 1)
        mode, kind, oid = header.split()
        p = Path(rel)
        if kind != "blob" or mode not in {"100644", "100755"} or p.is_absolute() or ".." in p.parts:
            raise ValueError(f"unexpected object in source closure: {rel}")
        content = run(source, "cat-file", "blob", oid)
        if blob(content) != oid:
            raise ValueError(f"unexpected blob digest: {rel}")
        blobs.append((p, content, mode))
    count = sum(str(p).startswith("src/") for p, _, _ in blobs)
    if count != PINS["verified_src_blob_count"] or not any(str(p) == "LICENSE" for p, _, _ in blobs):
        raise ValueError(f"unexpected closure: {count} source files")
    output.mkdir(parents=True, exist_ok=False)
    for p, content, mode in blobs:
        target = output / p
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(content)
        target.chmod(int(mode, 8) & 0o777)
    (output / "bin").mkdir()
    result = {"upstream_sha": PIN, "upstream_tree": TREE, "verified_files_in_src": count, "routing_patch": apply_patch}
    if apply_patch:
        result.update(verify_patch_file(output))
    else:
        if blob((output / "src/search.c").read_bytes()) != PINS["stock_search.c_git_blob"]:
            raise ValueError("search file mismatch")
    return result

if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--source", required=True, type=Path)
    p.add_argument("--out", required=True, type=Path)
    p.add_argument("--variant", required=True, choices=["stock", "stderr"])
    a = p.parse_args()
    print(json.dumps(stage(a.source.resolve(), a.out.resolve(), a.variant == "stderr"), indent=2))
