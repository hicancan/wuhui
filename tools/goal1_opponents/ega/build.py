"""Build only the pinned upstream source closure and package its exact weights (Linux GNU C++)."""
import argparse
import hashlib
import json
import pathlib
import shutil
import subprocess
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
TAG_SHA = "0c1b84ef12829b68b6d178deb35e2630e7ab5a18"


def digest(data):
    return hashlib.sha256(data).hexdigest()


def build(source: pathlib.Path, out: pathlib.Path, compiler: str):
    out.mkdir(parents=True, exist_ok=False)
    lock = (HERE / "sources.sha256").read_text("ascii")
    argv = [compiler, "-std=c++20", "-DNDEBUG", "-O2", "-mtune=native", "-march=native", "-pthread"]
    with tempfile.TemporaryDirectory(prefix="ega-pinned-") as tmp:
        stage = pathlib.Path(tmp)
        for line in lock.splitlines():
            expected, rel = line.split("  ", 1)
            data = (source / rel).read_bytes()
            if digest(data) != expected:
                raise ValueError(f"pinned file mismatch: {rel}")
            dest = (out / rel[4:] if rel.startswith("bin/") else stage / rel)
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.write_bytes(data)
        exe = out / "egaroucid-clocked"
        subprocess.run([*argv, "-I", str(stage / "src"), str(HERE / "clock_driver.cpp"), "-o", str(exe)], check=True)
    receipt = dict(tag="console_v7.8.2", commit=TAG_SHA, flags=argv[1:],
                   compiler=subprocess.check_output([compiler, "--version"], text=True).splitlines()[0],
                   source_lock_sha256=digest(lock.encode("ascii")),
                   driver_sha256=digest((HERE / "clock_driver.cpp").read_bytes()),
                   binary_sha256=digest(exe.read_bytes()))
    (out / "build.json").write_text(json.dumps(receipt, indent=2) + "\n")
    print(json.dumps(receipt))


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--source", required=True, type=pathlib.Path)
    p.add_argument("--out", required=True, type=pathlib.Path)
    p.add_argument("--compiler", default="g++")
    args = p.parse_args()
    build(args.source.resolve(), args.out.resolve(), args.compiler)
