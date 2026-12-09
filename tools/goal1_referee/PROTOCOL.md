# Goal 1 referee: local adapter wire (version 1)

This is the internal supervisor → adapter interface, **not** a claim that an engine speaks it,
that a clock adapter is faithful, or that an engine is match-ready. Native transcripts and
independent black-box qualification are separate. A registerable match starts from a legal
sequence of moves from the standard board, with both seats using the same declared wall-clock
budget and thread policy. This offline oracle is not imported by the Rust engine.

Exactly one UTF-8 JSON object per line (LF; CRLF accepted), maximum **4,096 bytes including
the terminator**. Enforce this bound during reads, not just after receiving a line.
No duplicate keys, unknown/missing keys, banner, progress, unframed/unsolicited stdout,
null values, fractional/boolean numbers, or additional frames disguised as one. Use stderr
and separately retained raw native traffic for diagnostics. Positive integer time fields are
nanoseconds; integers are bounded by 2^63−1. The per-match `game` token is 32 lowercase hex
characters and binds a reply to its request together with the nonnegative `seq`; it is not
authentication or a signature.

Both seats get `hello`; each adapter applies the supplied opening to its engine and checks
readiness before its matching `ready`. A premature or malformed frame, broken pipe,
preterminal abnormal exit, illegal move, startup error or elapsed deadline is an unscored attempt, not
a win by forfeit. The supervisor owns monotonic timing; adapters must not reset the clock
each turn. Logged requests show **the same ref-determined active remaining allowance**
before translation to a native protocol. Readiness, timeliness and natural completion are
different predicates.

Example exchange for Black in a no-opening, one-thread, 15 s game (one JSON line each):

```jsonl
{"v":1,"op":"hello","game":"0123456789abcdef0123456789abcdef","side":"X","clock_ns":15000000000,"threads":1,"opening":[]}
{"v":1,"op":"ready","game":"0123456789abcdef0123456789abcdef"}
{"v":1,"op":"turn","game":"0123456789abcdef0123456789abcdef","seq":0,"obf":"---------------------------OX------XO--------------------------- X","history":[],"remaining_ns":15000000000}
{"v":1,"op":"move","game":"0123456789abcdef0123456789abcdef","seq":0,"move":"d3"}
```

`threads` is exactly 1 or 4; side is X (Black) or O (White). OBF is precisely 64
characters (`X`, `O`, `-`) in a1…h1, a2…h2, …, a8…h8 order, a single ASCII space
and the side to move. Opening and history are arrays of at most 122 canonical tokens;
history includes the opening plus all intervening plays and forced passes. In a
match, replay the history from the standard initial board and require the exact OBF,
not board counts alone. A game's two seats need not receive consecutive sequence
numbers; verify an issued turn's exact token and sequence. Sample frames above
use a published dummy identifier; generate a fresh one per real attempt.

`move` is an unpadded, lowercase ASCII square (`a1` through `h8`) or `pass`.
A move must outflank at least one ray; reverse all bracketed rays. A single pass
is legal iff the mover has no placement but the opponent does. When **both** have
no placement, the game is naturally over even with empty cells. Test both colours,
do not solicit two artificial pass responses or turn a resign/timeout into a pass.
Terminal score counts raw black and white discs; unoccupied cells remain empty.
Only a complete legal replay through this boundary, without any preterminal lifecycle/clock
fault and satisfying the run's external preconditions, is eligible for formal WDL.

The codec returns syntax-checked objects; it does not perform clock enforcement,
history provenance, duplicate/unsolicited-frame detection across separate reads, or
board legality on its own. Supervisors/adapters own state and use `rules.replay`
and `Board.play` rather than trusting engine claims.


## Post-terminal notice

After independently verifying the full legal history and **exclusively committing the
natural terminal result**, the referee may send both adapters one best-effort, uncharged
JSON line with exactly the keys `v:1`, `op:"final"`, `game`, `obf`, and `history`, then
close their input. No reply is required or permitted. The final OBF must exactly match
replay from the standard initial state and neither side may have a legal placement.
This is an advisory, not an extra move, a new proof of gate eligibility, or a commit
acknowledgement. Record final-write failures, extra bytes, and cleanup faults separately;
a death, timeout or broken pipe first occurring **after** the committed terminal boundary
cannot undo the frozen WDL. An unresolved preterminal fault must not be relabeled postterminal.
