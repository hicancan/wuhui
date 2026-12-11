# Results

Measured on an Intel Core Ultra 9 275HX (24 cores), 32 GB DDR5, Windows 11, release build with
`-C target-cpu=x86-64-v3`. One thread unless a row says otherwise. Every number names the build
that produced it; numbers from older builds are kept only where the current build has not been
measured yet.

## Rules

Perft 1–9 from the initial position equals OEIS A124004 (3,005,288 leaves at depth 9); the
test runs in `cargo test`.

## Search on the frozen suites (`bench/`)

`verum search` with one thread and a depth budget is deterministic: equal output, node counts
included, means equal search. These totals are the equivalence gate of every refactor.

| Suite | Budget | Positions | Nodes |
| --- | --- | ---: | ---: |
| `mid.obf` (52 and 36 empties) | depth 20 | 24 | 78,982,867 |
| `ffo.obf` #1–#39 | exact | 39 | 133,906,094 |
| `ffo.obf` #40–#53 | exact | 14 | 4,843,561,679 |

FFO #40–#53 takes 129.0 s on the current build (mean of two runs, 64 MiB table). In the same
A-B-B-A session the build before the single-kernel refactor (`e80afe3`) visited the same nodes in
137.7 s; the build before the endgame merge needed 6,190,682,243 nodes and 140.8 s / 156.2 s.

FFO #59 (34 empties, Black wipes White out) is answered `g8 +64` in 2,883 nodes with
`--wipeout-nodes 8192`. The exported certificate (210 positions, 106 attacker choices, 42 defense
edges, 11 terminals with zero White discs) is checked by `bench/verify_certificate.py`, which
shares no code with the engine.

All 59 FFO positions have exact values. FFO #55, the last open one, is a draw with `g6` optimal:
it was split by White's 14 replies and every branch was searched to the end (the heaviest, `b7`,
took 6.626 G nodes).

Exact coverage against the reference engines, 180 s per position, book off:

| Engine | Solved | Wrong | Note |
| --- | ---: | ---: | --- |
| Edax 4.7 `-l 60` | 58/59 | 0 | #55 in 264.9 s; #59 in 1,881,623 nodes |
| Egaroucid 7.8.2 SIMD `-l 60` | 58/59 | 0 | #55 in 323.9 s; #59 in 8,845,005 nodes |
| v13 (`111a191`) | 51/59 | 0 | #39, #50, #53–#58 timed out |

At 24–30 empties v13 visited 2.2–6.4× the nodes of Edax. Closing that gap moves the exact frontier
earlier, which is the measurable part of the second goal.

## Evaluation

The current weights are the v13 model: 30 parity-stratified stages, 50 pattern instances under
D4 symmetry, a mobility table and a 64-wide SCReLU residual, fitted on 11.43 M positions labelled
by depth-12+ search or exact solving at 19 empties or fewer (`train/data/gen6a`…`gen13b`; all
self-play data is 297,956 games, 15.53 M positions). Mean absolute error in discs on 800
unseen positions (202 exact at ≤19 empties, 598 midgame labelled by Edax level 12):

| Model | Exact MAE | Exact RMSE | Mid MAE | Mid MAE, \|y\| ≤ 10 |
| --- | ---: | ---: | ---: | ---: |
| Edax 4.7 `eval.dat` | 5.673 | 7.277 | 3.410 | 2.862 |
| Verum (v13 weights) | **4.677** | **6.117** | **3.081** | **2.548** |

Multi-ProbCut error (σ of the deep score given the shallow one, in discs): 1.66 at ply 16 and
2.07 at ply 24 (depth 20 from 10), 2.71 at ply 36 (24 from 12); Edax: 1.98, 2.48, 3.48.

## Matches

The current build has played no scored match. The last scored results are for v13 (`111a191`),
whose evaluation is the current one but whose search predates the endgame merge.

Public XOT openings (`openingssmall.txt`), 30 color-swapped pairs, one thread each, 15 s per
game sudden death, book off, every game played to the end:

| Opponent | W–D–L | Score (95% CI) | Disc margin (95% CI) |
| --- | :---: | ---: | ---: |
| Egaroucid 7.8.2 SIMD | 41–13–6 | 79.2% [70.8, 87.5] | +5.37 [+3.47, +7.37] |
| Edax 4.7 | 31–14–15 | 63.3% [55.0, 71.7] | +1.17 [+0.30, +2.00] |

Both reference engines solved all 226 distinct positions these games reached at 14 empties. The
exact margin there was already +5.37 against Egaroucid and +1.30 against Edax; after 14 empties
both sides lost almost nothing (0.27 / 0.27 and 0.13 / 0.00 discs per game). Every lead came from
the midgame, so the first goal is decided before the exact zone.

Development games with the current search (book off, not scored): one thread at 4 min + 1 s
went 10–2–4 against each of Edax and Egaroucid over 16 games; four threads went 3–8–5 against
Edax and 9–2–5 against Egaroucid.

## Regret audit

`verum search --games` and the workbench report each move's regret. Exact regrets are true
values. Heuristic ones compare two separate searches, of the position and of the position after
the played move, whose leaves need not end on the same ply, and carry about one disc of noise:
at 150 ms the workbench charged the first move f5 one disc against d3, although the four first
moves are symmetric. Measure the goals with exact regrets, or with an audit whose two searches
end on the same ply.

## Browser

Current build, portable WASM in one worker of headless Chromium, initial position, 400 ms
budget: depth 20, 1,280,001 nodes in 410 ms (3.1 M nodes/s).

## Android frames

`dumpsys gfxinfo` janky frames on release builds 1.0.2–1.0.3, suggestions off unless stated.

| Device | Game | Frames | Janky |
| --- | --- | ---: | ---: |
| Phone, Kirin 8000, touch-driven 120 Hz | human vs human, 24 moves | 2,365 | 1.27% |
| Phone, Kirin 8000 | human vs Verum Expert, 24 human moves | 1,967 | 2.08% |
| Phone, Kirin 8000, no touch (60 Hz) | Verum Novice vs Verum Novice, 60 s | 1,665 | 36.5% |
| Tablet, Huawei BKY-W20 | Verum Novice vs Verum Novice, 60 s | 1,477 | 4.47% |
| x86_64 emulator | human vs human, 72 moves | 3,639 | 2.86% |

Every device drops about one frame per move on the UI thread, the frame that composes the new
position. The phone's untouched engine game is slower everywhere else as well: issue-draw-commands
waits about 11 ms per frame for a buffer and the GPU takes about 9 ms, so most frames span two
vsyncs.
