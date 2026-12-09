# Baseline referee review

Reviewed commit: `e86a3c58b58c1a0fb076f1adf702429f4408b735`. This is a review of the
baseline referee, not acceptance of its replacement or a match result.

| Path at the reviewed commit | Finding | Acceptance check |
| --- | --- | --- |
| `train/xot_gtp_bench.py:116–134` | An EOF is classified as a protocol error without observing whether the child exited. | Launch a real child that exits early with status 0, one that exits nonzero, and one that remains alive past its deadline. Preserve exit status and keep these separate from malformed frames. |
| `train/xot_gtp_bench.py:249` | Finding a legal square at the end of a reply does not validate the whole payload. | Reject a successful frame containing extra text before the square, a wrong command ID, and duplicate replies. Parse first, then validate the move against the referee board. |
| `train/xot_gtp_bench.py:331–350,445–476` | Operational outcomes can enter the WDL aggregate, and an exception before the normal return can leave no recorded attempt. | Record every attempt durably. Keep board WDL, clock expiry, process exit and protocol or move errors distinct. Mark each broken opening pair rather than silently dropping it. |
| `train/xot_gtp_bench.py:229–238`, `crates/cli/src/main.rs:1035` | Whole-second clock advice can send zero for a positive fractional bank; the baseline CLI then applies a 20 ms floor. | Check each actual engine around the subsecond boundary. Use the referee's monotonic bank to decide whether a complete reply arrived in time; engine advice does not extend the deadline. |

Also check two ordering cases at the process boundary. If the second child cannot
start, reap the first. Once an on-time legal move has been applied and the rules
confirm a natural terminal position, persist it before notifying the other
child; a failure in that notification must not erase the completed board result.

The independent reference fixtures passed 14 of 14 through real subprocess
entry points. A separate board replay passed 26 of 26 checks and replayed 96
complete synthetic games against a second board implementation, including forced
passes and draws. These checks validate the reference fixtures and board replay.
The replacement referee must still pass through its own executable entry point
before any scored match. Freeze its exact commit and use paired openings with
colors reversed.
