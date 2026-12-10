# Edax 4.7 companion: strict GTP and pinned clock inputs

This companion preserves A021's exact two-line upstream diagnostic patch, alongside the official A008 Windows asset byte pins. It does not change the referee, adjudication, search, stop states, evaluator, time allocation, or GTP parser. Use the separately reviewed referee branch for the Python seat adapter. On a ref supporting this adapted ELF, pin the exact rebuilt file and eval; do not replace the official executable's identity silently or relax numbered response parsing. Use unmodified Windows assets and the recorded A008 pins unless separately qualifying a Windows rebuild. This branch makes no authorization claim.

Baseline source: Edax v4.7, `6c6991bee9a3d31d04f87934b04a7fd23c279f2b`; Git tree `5a649c117e80baef06e053a2424a2afb57d07964`. In A021, two original diagnostic forms occurred during stop propagation. After each observed search returned, the pinned original root was in STOP_TIMEOUT(3) with zero children and a legal move. This does not prove global race freedom. The patch redirects only those two existing call sites to stderr, preserving each numeric state, all other output, and both original rejected attempts. No wrapper strips stdout.

## Reproduce source and build (Linux, separate new directories)

```sh
git clone --depth 1 --branch v4.7 https://github.com/abulmo/edax-reversi.git /tmp/edax-upstream
python3 tools/goal1_opponents/edax/prepare_source.py --source /tmp/edax-upstream --out /tmp/edax-stock --variant stock
python3 tools/goal1_opponents/edax/prepare_source.py --source /tmp/edax-upstream --out /tmp/edax-stderr --variant stderr
export TZ=UTC LC_ALL=C SOURCE_DATE_EPOCH=1791890533
make -C /tmp/edax-stock/src build ARCH=x86-64-v3 COMP=gcc OS=linux
make -C /tmp/edax-stderr/src build ARCH=x86-64-v3 COMP=gcc OS=linux
sha256sum /tmp/edax-stock/bin/lEdax-x86-64-v3 /tmp/edax-stderr/bin/lEdax-x86-64-v3
```

Here the tagged Makefile chooses the compiler despite the legacy `COMP` argument; record the resolved `make -n` command and toolchain. The historical matched pair used Debian Clang 19.1.7 with the tagged x86-64-v3 flags; it is not the official Clang 22.1.8 release build and exact bytes are not promised on other systems. Historical adapted ELF SHA-256: `12a951d31c1a842d915d484f3ecc365bac610fd850736179168b3b9766b83853`. Both builds use separately obtained official eval SHA-256 `f8b2299612d9fa4414157e70e932636e33111c2602d0c2fc382a7d90ef21b792`; verify before wiring the adapter. For Windows, `windows-assets.json` records package/member sizes and digests for the official [v4.7 executable archive](https://github.com/abulmo/edax-reversi/releases/download/v4.7/edax-4.7-windows.7z) and [eval archive](https://github.com/abulmo/edax-reversi/releases/download/v4.4/eval.7z). Verify archives before extracting named members, then verify members again. This companion does not run either binary.

A021 shared-cloud result, Alpha view, 4T/4 seconds +1 per eligible move, public swap: 0 W / 1 D / 1 L, two natural games, 30.063 / 29.116 s, 52 clock/numbered frames checked each, zero unframed stdout. No native node counts exposed. Two previous protocol failures remain separate, never rescored. Evidence archive `A021-technical-evidence.zip` SHA-256 `78bf8199c672023a6adcacdeabb3450d014be37087735c6bee5e7675964b0405`. Windows static archive pinning is not a same-seat clock or fairness result.

The separately archived serial 4+1 development bridge is available as
`research-four-plus-one.patch`. It applies to the restored final referee
and reproduces the three modified A021 Python layer files byte for byte.
First fetch this branch and the referee branch. In a fresh checkout of the
referee branch, export the patch from this branch and run
`git apply --check /tmp/edax-research-4plus1.patch` before applying it and
running the referee tests. The bridge commits the increment only on a
non-forced legal decision and is specific to the pinned adapted Edax path.
It is a historical development contract, not a formal qualification or an
Egaroucid increment implementation. Do not apply it on top of the other
absolute clock patch.
