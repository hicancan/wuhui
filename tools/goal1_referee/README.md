# Goal 1 single-game referee candidate

This standard-library tool supervises **two fresh persistent adapters per game**. It is
not a scheduler, opening registry, tournament ranking, lease, or certificate of host
equivalence. It neither runs batches nor publishes scores. A natural board result has
provisional `wdl = B | W | D`; **all** records, including natural ones, initially have
`formal_eligible = false`. B conducts independent black-box verification and owns
the match lease/preregistration; Huihui retains main.

## Reproduce a CLI preflight without a project build, engine, network, or private opening

From the repository root, use Python **3.11+**, fresh output paths, and native argv (no shell
inside the referee). For a synthetic, unscored game:

```sh
python3 - <<'PY'
import json, sys
from pathlib import Path
player = [sys.executable, str(Path("tools/goal1_referee/tests/fixture_player.py").resolve()), "good"]
Path("my-demo-config.json").open("x").write(json.dumps({
  "black": player, "white": player, "opening": [], "clock_ms": 2000,
  "threads": 1, "setup_ms": 2000, "cleanup_ms": 2000
}))
PY
python3 tools/goal1_referee/referee.py --config my-demo-config.json --out my-new-raw-directory
GOAL1_FAULT_EVIDENCE=/tmp/referee-fixture-evidence python3 -m unittest discover -s tools/goal1_referee/tests -v
```

The fixture tests launch actual children and exercise exits, live EOF and deadlines.
Input errors do not start a contest. Existing output directories fail rather than
being overwritten. One-game CLI returns 0 only on natural termination, 2 otherwise.
`opening` is a list of legal `a1`–`h8` / `pass` tokens starting at the standard initial
position. Threads must be exactly 1 or 4. A hard game bank is independent per side:
use `clock_ms: 15000` or `60000` for a *registered* 15- or 60-second track. No
increment, timeout wins, retry, final-score string, or guessed replacement move.

## Actual adapter commands

Use explicit absolute paths for script/binary/weight flags in argv. These are
examples for staging; no default authorizes real matches:

- Alpha: `python3 tools/goal1_referee/alpha_adapter.py --engine /abs/alpha-othello --weights /abs/weights/pattern.bin --tt-mb 64`. Build the exact checked-out CLI with its lockfile, e.g. `CARGO_TARGET_DIR=/new/per-source/target cargo build --locked --release -p alpha-othello-cli`. No source edits to the Rust engine. Preregister SHA-256 of native binary and weights, toolchain, build flags, and TT policy. The adapter records these identities, verifies the GTP protocol/name, synchronizes the untimed legal opening, sends remaining time in decimal seconds, validates each native board against legal history, and forbids analysis/pondering commands. GTP's internal minimum can overrun; only external wall-time governs. Do not use stopwatch estimates as proof of enforcement.
- [Edax 4.7](EDAX.md): stock executable, eval, flags, hash pinning and preflight reproduction.
- [Egaroucid Console 7.8.2](egaroucid/README.md): source lock, patched **clock driver** and stock assets. This is not an unchanged official Console executable. Equivalence, fairness and strength claims require independent review.

## Raw evidence and boundaries

`input.json` is the exact config; `settings.json` includes resolved defaults.
`events.jsonl` records starts, observed receives/exits and per-seat nanosecond banks;
`{black,white}.{stdin,stdout,stderr}.bin` retain exact adapter bytes; `*.native/`
holds separate native transcripts as supplied by the adapter. Keep raw logs, blinded
openings, binaries and private truth data **outside Git**. Every regular non-symlink file retained in
the attempt directory is identified by relative path, length and SHA-256 in
`result.json` (self excluded). Preserve incomplete attempts, do not overwrite them.

- Fresh setup/ready barriers and opening sync do not draw from either decision bank.
  Once a turn is dispatched, that seat bears all canonical-adapter I/O and processing
  until the referee observes the LF completing a valid reply. Clock timestamps are
  monotonic **referee-side observations**, not exact child write or OS exit times.
  When a deadline runs out with the child proven live, its bank is exhausted; an
  already-exited process first observed too late to order is not a certified flag.
  An overdue deadline observer beyond `observer_lag_ms` (default 25 ms) is unscored.
  This check does not prove host isolation, exact scheduler latency, or equal hardware.
- A forced pass is not a result. The board replay is the only source of a terminal:
  neither side has a legal placement. Actual black/white disc counts determine WDL
  even on non-full boards. A terminal decision is written and fsynced to
  `terminal.json` **before** any final advisory to either adapter. A postgame EPIPE,
  nonzero exit or cleanup watchdog is separately recorded; it cannot erase a frozen
  terminal. Conversely, startup/transport/clock/legality faults before terminal have
  null WDL, never win-by-forfeit. There is no formal result matrix in this tool.
- All creation and teardown is owned by this one CLI. POSIX children get dedicated
  process groups; do not select wrappers that deliberately detach descendants. Win64
  children are created suspended, assigned to a kill-on-close Job Object and then
  resumed. Failed custody is a setup error. Windows runtime behavior has **not** been
  qualified in this cloud Linux implementation; it requires B's lease and independent
  black-box checks. A process with external privileges could escape an ordinary Unix
  process group; use separately verified job/cgroup custody for strict formal runs.

See [protocol v1](PROTOCOL.md) for exact bytes. All dummy/native smoke results are
diagnostics, not Elo, strength evidence, or permission to start a game on Windows.
