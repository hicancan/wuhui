# Egaroucid: a pinned timed-search transport, not a strength result

Opponent: the [official console distribution](https://www.egaroucid.nyanyan.dev/en/console/),
release [console_v7.8.2](https://github.com/Nyanyan/Egaroucid/releases/tag/console_v7.8.2),
commit `0c1b84ef12829b68b6d178deb35e2630e7ab5a18`, published 2026-10-30.
This was the latest stable *Console* listed on 2026-12-09; the separately
numbered [GUI 7.8.4](https://www.egaroucid.nyanyan.dev/en/download/) is not
the opponent's executable. A release tag cannot prove that no other fork or
development build is stronger.

## Native clock contract

Stock [GTP genmove](https://github.com/Nyanyan/Egaroucid/blob/0c1b84ef12829b68b6d178deb35e2630e7ab5a18/src/console/gtp_command.hpp#L198-L236)
calls `ai_with_settings`, not the bank-driven search. Ordinary console
[settime](https://github.com/Nyanyan/Egaroucid/blob/0c1b84ef12829b68b6d178deb35e2630e7ab5a18/src/console/command.hpp#L494-L524)
parses whole seconds. Neither is advertised here as an exact external millisecond clock.

The **adapted** native build uses the pinned stock initialization, board parser
and [go_noprint](https://github.com/Nyanyan/Egaroucid/blob/0c1b84ef12829b68b6d178deb35e2630e7ab5a18/src/console/command.hpp#L199-L263).
An external translation unit replaces only the console's transport entry point.
It sets the exact acting seat's *whole-game remaining* milliseconds after each
board update (stock setboard resets banks), and uses stock `ai_time_limit`,
evaluation, time allocation, search, ordering, and TT. The opponent's unused
internal bank is zero, not a second allocation. No fixed-level searches, invented
fallback moves, external adjudication, move deadline monitor binaries, ponder
or book. One process and one TT per game; all games start fresh. Worker count is
native `-thread 1` or `-thread 4`, including the main search thread. Initialization,
weight hashing and applying/verifying the declared opening precede ready.

The referee supplies the authoritative hard wall-time bank (not CPU time). The
adapter deducts its measured local processing before dispatch, floors ns to ms,
and records both values. It has no authority to extend a deadline, retry a move,
or award a result. A returned move crossing the referee deadline is for the referee
to classify; the upstream engine's own timer is not proof of deadline compliance.
Raw native stdout/stderr/stdin (including partial native output already observed),
configuration, bank echo and native status are recorded in a new
`GOAL1_AUDIT_DIR/egaroucid-{X,O}` directory. An early native exit or native
output EOF, even status 0, cannot produce a legal replacement response. A post-terminal `final` frame is validated against the same replay, delivered
to the native process as a position-only update and echoed privately for audit;
no wire reply is emitted. Cleanup cannot amend the referee's immutable result. A hard
OS kill can prevent final counters/exit lines from being flushed: record this
separately in the enclosing supervisor, never treat a missing record as zero.

Unmodified official runtime assets:
- eval.egev2: `0a8acbcbc23067933627f1bcc83c3f7ae6b7ff3e603d174a3364271fcaeeef2f`.
- eval_move_ordering_end.egev: `bd908885e8bb85e72a9be2b0399f8ca52ed40a138bcaaecca3d13710945b9a93`.
- hash25.eghs (stock TT level 25): `66f2a6828037b27aff883ed45ce3b499aa653727789d1d2ef65f1bd3f42fda3c`.
  Pinning this [upstream hash table](https://github.com/Nyanyan/Egaroucid/blob/0c1b84ef12829b68b6d178deb35e2630e7ab5a18/bin/resources/hash/hash25.eghs)
  avoids silently substituting the fallback random hash table when a partial
  source extraction omits it.

## Reproduction (Linux x86-64, Python 3.10+, GNU C++20)

From the integrated AlphaOthello candidate root; choose new output directories.
No secrets, blind openings, weights, binary or large logs belong in this repo.

```sh
git clone --depth 1 --branch console_v7.8.2 https://github.com/Nyanyan/Egaroucid.git /tmp/ega-upstream
test "$(git -C /tmp/ega-upstream rev-parse HEAD)" = 0c1b84ef12829b68b6d178deb35e2630e7ab5a18 || exit 1
python3 tools/goal1_referee/egaroucid/build.py --source /tmp/ega-upstream --out /tmp/ega-clocked
python3 -m tools.goal1_referee.egaroucid.preflight --native /tmp/ega-clocked/egaroucid-clocked --native-sha256 "$(sha256sum /tmp/ega-clocked/egaroucid-clocked | cut -d' ' -f1)" --out /tmp/ega-preflight
```

The helper builds from a stage containing only the SHA-256-pinned source files.
`-march=native` is machine-specific: record exact source, compiler, flags, host,
binary SHA and thread policy for each approved bench. For an actual run pass the
**preregistered** binary SHA, not a hash computed from an untrusted file at run time.
The preflight uses only deterministic public synthetic positions (healthy timed
decision, forced pass, sole move and idle native-process failure); no formal games.

Referee seat command:

```text
python3 -m tools.goal1_referee.egaroucid_adapter --native /tmp/ega-clocked/egaroucid-clocked --native-sha256 <preregistered 64-hex SHA>
```

This is a source-level adapter, *not* the downloaded stock GUI or console binary.
Linux preflight is not Windows validation, process-tree containment certification,
a hardware lease, adjudicator approval or permission to score. B must independently
replay tests, pre-register identical clock/affinity/book/thread/resource policies
and accept the adapted opponent. If untouched official executable bytes are mandatory,
stock GTP and whole-second settime do not meet this exact-bank contract: mark blocked.
