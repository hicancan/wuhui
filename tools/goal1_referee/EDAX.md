# Stock Edax receipt and referee adapter

This is the latest **published upstream stable release** verified on 2026-12-09,
not a proof of maximal strength among forks, configurations or opening books.
The chosen opponent is stock x86-64-v3 Edax 4.7, host CPU only, level 60,
one or four native search tasks, book and pondering disabled. No modified
observer, fixed-depth substitute, timed process restart, sandbox binary or
downloaded engine goes in this repository. Hold the same CPU/affinity and
memory policy for both contestants; B owns leases, preregistration and final
independent qualification.

| Item | Provenance | SHA-256 (unless Git object) |
|---|---|---|
| Source | [Edax v4.7](https://github.com/abulmo/edax-reversi/releases/tag/v4.7), upstream release 2026-10-13. Native Git tag `v4.7`. | Git commit `6c6991bee9a3d31d04f87934b04a7fd23c279f2b`, tree `5a649c117e80baef06e053a2424a2afb57d07964` |
| Linux | [official Linux archive](https://github.com/abulmo/edax-reversi/releases/download/v4.7/edax-4.7-linux.7z) | archive `cd39410a7418e6bd18271959e5c71defc9a8e683fa6848f0e14093f2e90888c9`; member `lEdax-x86-64-v3` `0e15669070553eae3bdb7e785e4408419ee7bd3227416e47dc94813cec64da1c` |
| Windows | [official Windows archive](https://github.com/abulmo/edax-reversi/releases/download/v4.7/edax-4.7-windows.7z) | archive `8f8be5480cb03c1dd681d8610ce759bf43684a26c4a23d97f471f54d69783629`; member `wEdax-x86-64-v3.exe` `4fed41049af795126acdaa1c99b1d6b03e11de546db12273449ee4739637ca41` |
| Evaluation | [upstream eval.7z](https://github.com/abulmo/edax-reversi/releases/download/v4.4/eval.7z), per the [pinned README](https://github.com/abulmo/edax-reversi/blob/6c6991bee9a3d31d04f87934b04a7fd23c279f2b/README.md) | archive `31a9fede7ae9a62bd3a78b2ba457d276d2421b15d3d85b6f8b9a9ba7beddf395`; `data/eval.dat` (13,952,436 bytes) `f8b2299612d9fa4414157e70e932636e33111c2602d0c2fc382a7d90ef21b792` |

The v4.7 archives match the published release digests. The older weight asset
has no upstream digest field; the hash here identifies bytes actually downloaded
from the official release. Windows was inspected as an archive, **not executed**.
No fallback to another architecture or binary.

## Reproduce (fresh output directory per call)

From repository root, after extracting the pinned assets:

```sh
python3 tools/goal1_referee/edax_preflight.py --bin /absolute/lEdax-x86-64-v3 --eval /absolute/data/eval.dat --out /tmp/edax-preflight-first --case black --threads 1
```

Use `--case white` for the other colour and `--case pass` for a forced pass; use
`--threads 4` to exercise that configuration. This exchanges **one** move on a
synthetic board obtained by first-legal play, not a game, not a timing
benchmark. The result file records the exact argv, opening length, side, legal
moves, reply, resulting board, exit code, and null WDL. Native bytes and
commands live in a fresh per-seat subdirectory; store raw files **outside Git**.

The referee command is
`python3 tools/goal1_referee/edax_adapter.py --bin … --eval …`. Supply
`GOAL1_AUDIT_DIR` (or `--audit`). The adapter creates a fresh per-seat directory
and rejects prior evidence there. It runs the engine in that private cwd,
not in the supplied binary's install directory. The deterministic 42-byte
zero-position initialisation book is not a playing book; Edax opens a book
at startup even when book use is disabled. Default hash-table setting is 22
(log2 entries), not 22 MiB, no accelerator, no reuse across games.

## Clock and terminal boundary

1. Start a persistent stock process per seat/game. Verify native name, version,
   GTP protocol, board size and colour orientation. Uncharged `hello.opening`
   is replayed once, and native `showboard` must exactly match rules and side
   before ready. Forced passes are faithfully forwarded; subsequent turns
   replay only newly committed plies and preserve native search state.
2. Number all GTP requests and match complete numbered replies. Init
   `time_settings G 0 0` selects game-time, not per-move or byo-yomi. On a
   charged turn, accept a nonincreasing remaining bank; subtract processing
   since receipt, floor to whole milliseconds, send
   `time_left black|white s.mmm 0` then `genmove black|white`. No extra second,
   minimum allowance, increment, depth limit or engine-reported score is
   added by the adapter. The seat retains Edax's own time manager.
   [GTP source](https://github.com/abulmo/edax-reversi/blob/6c6991bee9a3d31d04f87934b04a7fd23c279f2b/src/gtp.c#L260-L287)
   and [play_go](https://github.com/abulmo/edax-reversi/blob/6c6991bee9a3d31d04f87934b04a7fd23c279f2b/src/play.c#L323-L328).
3. The external referee owns the hard monotonic bank, transport charges,
   cutoff and classification. The adapter's timestamp is after its receive,
   not an observation of when Edax scheduled a thread. Edax uses an integer
   millisecond field and a 100 ms internal minimum in its per-game time
   manager. Native rounding/IPC and that minimum never enlarge the **external**
   bank. A subsecond positive bank can legitimately floor to 0 ms. A local
   smoke cannot prove hardware equivalence, controller job containment,
   scheduler latency, adequate Windows enforcement or formal strength.
4. Adapter keeps separate raw stdin/stdout/stderr and events, reports native
   EOF/exit as an error (even while idle), validates legal output, and never
   awards WDL. After adjudicator's immutable terminal commit the final frame
   is advisory: sync recorded history, check both sides cannot move, then
   quit without a wire reply. No adapter may veto or mint a formal result.
