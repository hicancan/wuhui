# Measured Benchmarks & Verification Report (v13 · Dual-SOTA Breakthrough)

All numbers below were measured directly on the target development workstation:
**Intel Core Ultra 9 275HX · 32 GB DDR5 · NVIDIA GeForce RTX 5060 Laptop GPU (8 GB)** · Windows 11 · Rust `1.96.0` (`-C target-cpu=x86-64-v3` for native x86-64; portable WASM scalar for browser).

---

## 1. Mathematical Soundness & Perft (OEIS A124004)

All **25 workspace unit tests** pass with zero warnings (`cargo test --workspace --release`):

- **`gamecore` invariants (`5/5` tests, 100% game-agnostic)**:
  - Tic-Tac-Toe solved from empty board to `Exact(0)` across all 9 opening moves.
  - Tic-Tac-Toe forced mate-in-1 and MCTS-Solver forced loss-block verified.
  - 4×4 gravity Connect-3 solved from empty board to `Exact(+100)` first-player win.
  - **64-byte single-cache-line 4-way lock-free `AtomicBucket`** (`size_of::<AtomicBucket>() == 64`, 16B `AtomicSlot`, 32-bit XOR torn-read check) dual-bound tightening & dual-move tracking verified.
- **`othello` invariants (`19/19` tests)**:
  - Bitboard `legal_moves_bb` and **4-lane branchless AVX2 Kogge-Stone `flips_bb`** verified bit-for-bit against portable scalar on 50,000 random boards; `count_last_flip` verified on 20,000 boards.
  - All 8 $D_4$ dihedral symmetries verified bijective and move-equivariant.
  - 50 pattern instances verified to cover all 64 squares under exact $D_4$ symmetry; 30 parity-stratified stages verified never to mix even and odd plies.
  - Balanced-ternary incremental AVX2 linear, **L3-resident `weights_bt` / `emb_bt` evaluation**, **Othello-NNUE V3 (`H=32` and `H=64`)**, and **Othello-NNUE V4 (`SCReLU-Skip + 2L vpmaddubsw 64->16->1`)** verified **bit-for-bit identical** against reference scalar evaluation across random boards, extreme saturating values, binary format roundtrips, and full games at depth 0, 1, and 2.
  - Exact stability bounds, fast `<=12`-empty exact endgame micro-solver (with 32,768-slot L2-resident thread-local TT), and bounded extremal `+64` wipeout certificate prover (`wipeout.rs`, verified across all 8 $D_4$ symmetries and corner-refutation invariants).
- **`protocol` invariants (`1/1` test)**: wire JSON roundtrip and minimal external reply contract.

### Perft(1..10) Single-Core Throughput (AVX2 Legal Moves + AVX2 Kogge-Stone Flips)

| Depth | Measured Leaf Nodes | OEIS A124004 Exact | Time (ms) | Single-Core Throughput |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 4 | 4 | < 0.01 | 1.48 MNPS |
| 4 | 244 | 244 | < 0.01 | 348.57 MNPS |
| 6 | 8,200 | 8,200 | 0.01 | 561.64 MNPS |
| 8 | 390,216 | 390,216 | 0.53 | 732.52 MNPS |
| 9 | 3,005,288 | 3,005,288 | 3.72 | 808.44 MNPS |
| 10 | **24,571,284** | **24,571,284** | **28.26** | **869.44 MNPS** (`+1.8%` vs scalar flips) |

---

## 2. Silicon & Endgame Speedups (`v11` → `v13`)

Key low-level architectural upgrades introduced in `v12`/`v13`:
- **64-Byte Single-Cache-Line TT (`16B` `AtomicSlot`)**: doubled 128 MiB capacity from `4.19M` to `8.39M` slots with zero cache-line straddling.
- **4-Lane Branchless AVX2 Kogge-Stone `flips_bb_avx2`**: single-variable A/B beat scalar flips across every metric (`+8.3%` midgame 1T, `+7.7%` 18e 1T, `+19.0%` 20e 1T).
- **L3-Resident Working Set (`67.6 MiB → 33.8 MiB < 36 MiB` L3) + Fast Linear MPC Pre-Gate**: eliminated all search-path reads of legacy `self.weights` and `emb_old` (`33.8 MiB` cold memory) and skipped 52-row NNUE gathers on non-PV MPC pre-gates (`+4.9%` 12T midgame throughput to **`77.30 MNPS`** in `400 ms`).
- **Endgame Solver (`e <= 12` + `LOCAL_TT = 32,768` + 12-Pattern Corner/Edge Ordering)**: single-variable A/B confirmed `e <= 12` beats `e <= 10` by `14.5%–17.8%` across 18e and 20e.

### Exact Endgame Speedup (`v11` vs `v12/v13` Architecture on Identical Test Suite)

| Remaining Empties | Threads | `v11` Avg Solve Time | `v12/v13` Avg Solve Time | Speedup |
| ---: | ---: | ---: | ---: | ---: |
| 18 empties | 1T | 105.9 ms (`83.05 MNPS`) | **88.3 ms** (`85.67 MNPS`) | **-16.6%** (`1.20×`) |
| 20 empties | 1T | 651.2 ms (`61.66 MNPS`) | **475.8 ms** (`71.74 MNPS`) | **-26.9%** (`1.37×`) |
| **20 empties** | **12T** | 63.8 ms (`648.98 MNPS`) | **55.7 ms** (`585.69 MNPS`, `32.6M` nodes) | **-12.7%** (`1.15×`) |

*(On `v13`'s own `weights/pattern.bin` `endgame-bench`: `16e 1T = 8.2 ms`, `18e 1T = 83.5 ms`, `20e 12T` searched `32.34M` nodes vs `1T` `34.17M` nodes — `-5.3%` negative parallel search overhead.)*

---

## 3. 100% Unseen Out-of-Distribution Static Accuracy (`N = 800`)

Evaluated on an independent unseen test suite (`N = 800`, `seed = 9999`, never seen in training: `202` exact `<=19e` positions + `598` midgame positions), comparing against both **Edax 4.7 Level-12** oracle (`EdaxL12`) and **Depth-14** oracle (`d14`):

| Model (`weights.bin`) | Training Corpus | EXACT (`<=19e`) MAE | EXACT RMSE | Mid (`EdaxL12`) MAE | Mid Clutch (`\|y\|<=10`) | Mid (`EdaxL12`) RMSE | Mid (`d14`) MAE |
| :--- | :--- | ---: | ---: | ---: | ---: | ---: | ---: |
| **`Edax 4.7 eval.dat`** | Classic reference | 5.673 | 7.277 | 3.410 | 2.862 | 5.140 | 3.560 |
| `v10b` Linear (30st) | 4.94M d12+ | 5.449 | 7.222 | 3.858 | 2.903 | 5.443 | 3.576 |
| `v11` NNUE V3 `H=64` | 5.71M pure d12+ | 5.159 | 6.578 | 3.361 | 2.701 | 4.908 | 3.103 |
| `v12` NNUE V3 `H=64` | 8.28M pure d12+/e19 | 4.682 | 6.139 | 3.180 | 2.585 | 4.757 | 3.009 |
| `v13` NNUE V4 (`SCReLU+2L`) | 11.43M pure d12+/e19 | 4.851 | 6.336 | **3.065** | 2.583 | **4.531** | 2.943 |
| **`v13` NNUE V3 `H=64` (`weights/pattern.bin`)** | **11.43M pure d12+/e19** | **4.677** (`-0.996`) | **6.117** (`-1.160`) | **3.081** (`-0.329`) | **2.548** (`-0.314`) | **4.549** (`-0.591`) | **2.925** (`-0.635`) |

`AlphaOthello v13` crushes `Edax 4.7 eval.dat` across **all 6 unseen OOD metrics** by **`-0.31` to `-1.16` discs** — nearly a full disc better on exact endgame evaluation (`-0.996` MAE / `-1.160` RMSE)!

### Calibrated Multi-ProbCut (MPC) Error Surface Comparison

| Depth Pair / Stage | Linear `v10b` | `Edax 4.7` | `v11` NNUE | **`v12/v13` NNUE (`mpc_v12.csv`)** |
| :--- | ---: | ---: | ---: | ---: |
| `ply=16` (`20 -> 10`) | 2.18 discs | 1.98 discs | 1.73 discs | **1.66 discs** (`-0.32d` vs Edax) |
| `ply=24` (`20 -> 10`) | 2.65 discs | 2.48 discs | 2.15 discs | **2.07 discs** (`-0.41d` vs Edax) |
| `ply=36` (`24 -> 12`) | 3.63 discs | 3.48 discs | 2.86 discs | **2.71 discs** (`-0.77d` vs Edax) |

---

## 4. Dual-SOTA Championship Results (100 Equal-Clock Paired Games, `book=off`)

All championship matches were played sequentially with **zero concurrent CPU/GPU load**, **zero opening books** (`-nobook` / `-book-usage off`), identical CPU thread counts, and paired color-swapped 8-ply balanced XOT openings.

### A. `AlphaOthello v13` vs Reigning World-#1 `Egaroucid 7.8.2 SIMD` (`15s/game` Native Millisecond Sudden-Death, Symmetric Per-Game Fresh TT)

| Match Block | Threads | Games | Score (W-D-L) | Win Rate | Avg Disc Diff (95% CI) | Elo Diff | Avg Clock (Ours vs Egaroucid) |
| :--- | ---: | ---: | :---: | ---: | ---: | ---: | :---: |
| `15s/game × 12T` · `seed=2026` | 12T vs 12T | 20 | **10 - 1 - 9** | **52.5%** | **+1.00 ± 0.88** | **+17.4** | `12.4s` vs `14.4s` |
| `15s/game × 12T` · `seed=2027` | 12T vs 12T | 20 | **12 - 0 - 8** | **60.0%** | **+1.90 ± 1.97** | **+70.4** | `12.5s` vs `14.6s` |
| **12-Core Subtotal (`seed=2026+2027`)** | **12T vs 12T** | **40** | **22 - 1 - 17** | **56.25%** | **+1.45** | **+43.7** | `12.5s` vs `14.5s` |
| **Single-Core (`seed=2026`)** | **1T vs 1T** | **20** | **13 - 3 - 4** | **72.5%** | **+5.90 ± 4.68** | **+168.4** | `14.0s` vs `15.0s` |
| **60-Game Total vs `Egaroucid 7.8.2 SIMD`** | **Equal** | **60** | **35 - 4 - 21** | **61.67%** | **+2.93** | **+82.7** | **`13.0s` vs `14.7s`** |

### B. `AlphaOthello v13` vs Classic Gold Standard `Edax 4.7` (`Level 60`, `1000 ms/move` Equal Wall-Clock)

| Match Block | Threads | Games | Score (W-D-L) | Win Rate | Avg Disc Diff (95% CI) | Elo Diff |
| :--- | ---: | ---: | :---: | ---: | ---: | ---: |
| `1000 ms × 12T` · `seed=2026` | 12T vs 12T | 20 | **10 - 1 - 9** | **52.5%** | **+0.60 ± 0.84** | **+17.4** |
| `1000 ms × 1T` · `seed=2026` | 1T vs 1T | 20 | **10 - 3 - 7** | **57.5%** | **+0.50 ± 0.94** | **+52.5** |
| **40-Game Total vs `Edax 4.7 L60`** | **Equal** | **40** | **20 - 4 - 16** | **55.0%** | **+0.55** | **+34.9** |

### C. Combined 100-Game Workstation Dual-SOTA Grand Total

- **5/5 independent blocks won** across both `1T` and `12T` against both `Egaroucid 7.8.2 SIMD` and `Edax 4.7 L60`:
  **`55W - 8D - 37L` (`59.0%`, `+1.98` discs/game, `+63.2 Elo`)**.

### D. Independent Public-XOT Strict-Referee Replication (220 Games + 14-Empty Exact Autopsy)

To eliminate any possibility of opening-selection or referee bias, frozen `v13` (`weights/pattern.bin`) was independently replicated on Linux x86-64-v3 using published balanced Matthias Berg XOT corpora (`openingssmall.txt` & `openingslarge.txt`, canonicalized under $D_4$ to be strictly disjoint from all prior openings), fresh cold processes per game, `book=off`, `ponder=off`, nanosecond monotonic hard clocks, and independent bitboard move-by-move replay verification (`100%` board completions, `0` flags, `0` illegal moves). Each protocol track is reported separately and never pooled:

1. **Primary Strict Equal-Clock Track (`1T`, `15.000s/game` hard cumulative referee clock, `30` public XOT pairs = `60` games each)**:

| Opponent (Linux x86-64-v3, `1T`, `book=off`) | Score (`W-D-L`) | Win Rate (Paired-Bootstrap 95% CI) | Board Avg Disc Diff (95% CI) | Board Completions | Avg Clock (Ours / Opp) |
| :--- | :---: | ---: | ---: | ---: | :---: |
| **`Egaroucid 7.8.2 SIMD`** | **41 - 13 - 6** | **79.17%** `[70.83%, 87.50%]` | **+5.37** `[+3.47, +7.37]` | `60/60` | `12.79s / 13.59s` |
| **`Edax 4.7`** | **31 - 14 - 15** | **63.33%** `[55.00%, 71.67%]` | **+1.17** `[+0.30, +2.00]` | `60/60` | `12.69s / 13.02s` |

*(Secondary clock-sensitivity check on 6 disjoint pairs = 12 games vs `Egaroucid 7.8.2` using native `14s` countdown without per-turn integer updates: **`10W - 0D - 2L` (`83.3%`, `+2.83` discs, `12/12` board completions)**.)*

2. **Cross-Check in Egaroucid Author's Public `battle_gtp.py` Referee (`Level 8`, `25` disjoint `openingslarge.txt` pairs = `50` games each, `book=off`)**:

| Opponent (`Level 8`, no clock) | Score (`W-D-L`) | Win Rate (Paired 95% CI) | Avg Disc Diff | Author Pair-Disc Metric (`W-D-L`) |
| :--- | :---: | ---: | ---: | :---: |
| **`Egaroucid 7.8.2 SIMD`** | **27 - 2 - 21** | **56.0%** `[42.0%, 70.0%]` | **+2.04** | **15 - 1 - 9** |
| **`Edax 4.7`** | **29 - 2 - 19** | **60.0%** `[47.0%, 73.0%]` | **+2.92** | **14 - 5 - 6** |

3. **Post-Hoc 14-Empty Exact Autopsy (Cross-Verified by Both `Edax 4.7 L60` & `Egaroucid 7.8.2 14@100%` Across All 226 Unique 14-Empty Positions)**:

| Track | Reached `14e` | Exact Theoretical Net Discs at `14e` | Post-`14e` Loss (Ours / Opp) | Final Net Discs |
| :--- | ---: | ---: | :---: | ---: |
| Equal-Clock `15s` · `Egaroucid` | `60/60` | **+5.37** | `0.27 / 0.27` | **+5.37** |
| Equal-Clock `15s` · `Edax` | `60/60` | **+1.30** | `0.13 / 0.00` | **+1.17** |
| Native-Clock `14s` · `Egaroucid` | `12/12` | **+2.33** | `0.00 / 0.50` | **+2.83** |
| Public `battle_gtp` L8 · `Egaroucid` | `50/50` | **+2.04** | `0.00 / 0.00` | **+2.04** |
| Public `battle_gtp` L8 · `Edax` | `50/50` | **+2.92** | `0.00 / 0.00` | **+2.92** |

Every single lead is already fully established **before 14 empties** (pure midgame + early-endgame valuation/search strength), NOT from opponent endgame blunders or clock flags.

### E. Canonical FFO #1–#59 Exact Endgame Audit (`1T`, `180s` Cap) & `#59` Independent Wipeout Certificate

Auditing exact endgame proving speed separately from XOT match play (`1T`, `book=off`, blind board-only input, exact BEST move + exact disc diff, uniformly censored at `180s`/position):

| Engine (`1T`, `book=off`, `180s` cap) | Solved within `180s` | Wrong Answers | FFO `#59` (`34e`, `+64` forced wipeout) |
| :--- | ---: | ---: | :--- |
| **`AlphaOthello v13`** (`--wipeout-nodes 8192`) | **51 / 59** (`#39, #50, #53–#58` timed out) | **0** | **`G8 +64`** in **`2,883` proof nodes (`0.8 ms` search)**; independently verified by `train/verify_wipeout_certificate.py` (`210` states, `106` attacker choices, `42` defense edges, `11` zero-opponent terminals) |
| `Edax 4.7` (`-l 60`) | **58 / 59** (`#55` took `264.9s`) | 0 | `G8 +64`, `1,881,623` nodes (`161 ms`) |
| `Egaroucid 7.8.2 SIMD` (`-l 60`) | **58 / 59** (`#55` took `323.9s`) | 0 | `H4 +64`, `8,845,005` nodes (`707 ms`) |

*Engineering takeaway for `v14`*: While `v13` dominates midgame/early-endgame play (`79.2%` vs Egaroucid, `63.3%` vs Edax on `1T` `15s/game`) and certifies extremal `+64` wipeouts (`#59` in `0.8 ms`), its general `1T` exact endgame solver at `24–30` empties still visits **`2.2×–6.4×` more nodes** (`3×–9×` slower wall-clock) than `Edax 4.7` and `Egaroucid 7.8.2`, making endgame kernel upgrades (`tt_move`-first cutoff before sibling scoring, 2-way `LocalTt`, deeper fast exact micro-solver) the clearest high-leverage target for `v14`.

### Internal Pareto Gate Progression (`150 ms/move`, 200-Game Paired XOT Arenas)

| Match | Games | Score (W-D-L) | Win Rate | Avg Disc Diff | Elo Diff (95% CI) |
| :--- | ---: | :---: | ---: | ---: | ---: |
| `v11` (`H=64`, 5.71M) vs `v10b` Linear | 200 | 104 - 15 - 81 | 55.8% | +1.81 | +40.1 ± 46.9 |
| `v12` (`H=64`, 8.28M) vs `v11` (`H=64`, 5.71M) | 200 | 97 - 19 - 84 | 53.2% | +0.94 | +22.6 ± 46.2 |
| **`v13` (`H=64`, 11.43M) vs `v12` (`H=64`, 8.28M)** | **200** | **102 - 16 - 82** | **55.0%** | **+0.58** | **+34.9 ± 46.7** |

---

### v14 convergence (2026-12-10)

`main` now carries the seven-file endgame snapshot (`ab7e23d`: edge-stable lookup, AVX2 flip kernel, one-empty node dedup, EO-capable endgame ordering in `solve_global_nws`) together with attacker-only wipeout ordering (`537f869`). The defender keeps the ordinary `order_move_score`; only OR nodes of the opt-in proof probe use the cold-path ranking. 40 release tests pass and the `wasm32` crate builds.

**Ordinary exact endgames, FFO #40–#53.** Same Windows host (Core Ultra 9 275HX), `x86-64-v3` build, stock `pattern.bin` (SHA-256 `1d178b1b…`, no EO tail), 1 thread, 64 MiB TT, wipeout probe disabled, one process per run, order A-B-B-A.

| Build | Correct | Total nodes | Total wall time (two runs) |
| --- | ---: | ---: | ---: |
| `e86a3c5` (previous `main`) | 14/14 ×2 | 6,190,682,243 | 140.8 s, 156.2 s |
| converged `main` | 14/14 ×2 | **4,843,561,679 (−21.8%)** | **133.5 s, 128.5 s (−11.8%)** |

Twelve of fourteen positions are faster. #52 is level. #51 regresses (6.10 s → 8.14 s, +14.2% nodes); with no EO tail loaded, the snapshot still applies its fallback pattern ordering at 14–15 empties, and a cloud ablation that disabled only that fallback cut #51 recursion by 32.5% while costing #40 1.68%. That gate is the next single-variable experiment. Midgame `bench` (12 positions, 1 s, 1T, five alternating pairs) showed no loss: 13.43/13.32/16.47/12.59/12.85 MNPS against 12.45/12.50/16.02/12.90/13.06 for the old build.

**#59 certificate restored.** With `--wipeout-nodes 8192` the converged build answers `g8 +64` in 2,883 proof nodes; `train/verify_wipeout_certificate.py` independently verifies the certificate (210 positions, 106 attacker choices, 42 defense edges, 11 wipeout terminals). The regression test also keeps the reachable N17 proof inside 536 nodes.

**Exact coverage.** FFO #55 was split by White's 14 legal first moves and every branch was searched to completion: the position is an exact draw and `g6` is an optimal move (the heaviest branch, `b7`, needed 6.626 G nodes to prove Black draws with `f8`; an independent recheck agreed). All 59 FFO positions now have exact values. Under the single-thread 180 s per-position protocol the best full run (`e70d4ac`) remains **58/59**, failing only #55.

**Match evidence for the current engine (development controls, not scored).** No formal scored game has been played with the current engine; the Linux sampling control and the earlier Windows referee draft were both rejected. Natural-termination control games against Edax 4.7 / Egaroucid 7.8.2 (book off) were mixed: 1T 4+1 increment 10–2–4 vs both (16 games each, `e70d4ac`); 4T 4+1 3–8–5 vs Edax and 9–2–5 vs Egaroucid; 1T 15 s sudden death 1–4–3 vs Edax (Egaroucid lost all eight on time and they do not count); 60 s sudden death 1T/2T/4T roughly even on single opening families. The frozen v13 results in section D remain the only paired public-XOT wins.

**Branch dispositions.** Every commit below is preserved by tag `archive/research-20261210`; the branches themselves were retired.

| Commit | Content | Disposition |
| --- | --- | --- |
| `ab7e23d` | Seven-file endgame snapshot | Merged |
| `537f869` | Attacker-only wipeout ordering | Merged |
| `304ab60` (on `86ebc0c`) | Single-game referee: native exit/timeout separation, monotonic per-seat banks, no-retry natural WDL; 44 Python regressions, independent Windows fault gate 50/50 | Candidate to replace `train/xot_gtp_bench.py` once it carries the opening and pairing layer and has produced a scored match |
| `b428b0e`, `e25796f` | Pinned Edax 4.7 / Egaroucid 7.8.2 build material and clock drivers | Pending qualification with the referee |
| `aae8f8f`, `d7225df`, `2ae1363` | Shared-clock absolute deadline (Linux only), per-move clock audit (max 0.457 ms advice error, 26 of 156 moves), match preflight (both 4T/4+1 cells fail for missing host evidence) | Referee tooling, pending |
| `d8db16a`, `485d05d`, `2543e7a`, `d0457740` | Opt-in root result that never returns a stale root move after an interrupted iteration; its epoch model; legal-reserve budget; stop-trace classifier | Prototypes, no engine-level measurement yet |
| `4c409da`, `d5069f5` | Stable-disc one-sided bound audit (60/60 same side, 1,759→1,693 nodes on narrow windows); single owner per pending batch state (duplicate evaluations 6→0) | Diagnostics |
| `648fc0f` | Review of the baseline referee defects | Absorbed into the referee candidate |
| `12681e3` | Full research ledger (`docs/goal1-ledger.md`) | Archived |

Results reported by the second research sandbox whose code has not been delivered yet: six-empty proof cache (6 FFO positions, 412 M → 387 M nodes, −5.98%, identical answers), four-empty proof reuse (−9.55% / −10.51% on the critical #55 / #54 subtrees), four-empty stable-disc upper bound (completed all 12 replies of a #54 20-empty subproblem inside 9.83 M nodes where the baseline left 3 open at 10 M), a node-batched clock check that skipped the 2,048-node poll (late moves >5 ms 17 → 3 on replay), and a last-four-empties kernel (−3.6% / −6.2% CPU on #38). Each must arrive as a commit and pass the A-B-B-A suite above before merging.

## 5. Refuted & Non-Pareto Hypotheses Archive (Measured & Rejected)

Every rejected design is documented with empirical evidence to prevent repeating dead ends:

- **$D_4 \times \mathbb{Z}_2$ color-swap anti-symmetry (`-39 Elo`)**: Side-to-move tempo breaks color anti-symmetry; exact $D_4$ without $\mathbb{Z}_2$ is strictly superior.
- **Flat L2 GMRF shrinking to 0 (`-52 Elo`)**: Replaced by hierarchical Bayesian GMRF shrinking stage deltas toward a shared global mean plus parity-stratified temporal Laplacian.
- **Lazy SMP (`9×` endgame node blowup)**: Replaced by deadlock-free depth-ordered cooperative YBWC (`10.2×` 12-core speedup on 20-empty exact endgames).
- **Decision-focused `|y|<=12` loss reweighting (`-10.4 ± 46.0 Elo`, 200 games)**: Tightened clutch MAE by `-0.20d` but induced attenuation bias toward `0` on tactical sacrifices (`+0.18d` worse global MAE).
- **Global topology scalar MLP (`Topo-Only`, `-0.007 MAE`, `+0.015` worse clutch MAE)**: Frontier/quadrant/corner scalar counts are already >99% linearly spanned by 50 D4 patterns + nonlinear mobility.
- **Mixing noisy Depth-8 data (`gen4/gen5`, +1.8M) into pure Depth-12+ data**: Strictly Pareto-dominated on 6/6 unseen OOD metrics (`EXACT MAE 4.919` pure vs `5.046` mixed).
- **Storing probabilistic MPC cutoffs in TT / taking heuristic TT cutoffs at PV nodes (`-0.90` discs)**: Inflated reported depth `+8` plies while poisoning PV lines; strictly banned in `v10+`.
- **Same-parity `+2 ply` midgame LMR (`96W-17D-87L`, `52.2%`, `avg_diff = -0.24`, 200 games)**: Negative disc-difference trade-off from occasional tactical oversights; reverted cleanly.
- **2-Layer `CReLU` Skip NNUE (`V4` v1: `-17.4 Elo / -0.74 discs` vs `1L-SCReLU`) & Joint Linear+NNUE AdamW Fine-Tuning (`EXACT MAE 4.995` vs `4.794`)**: Downgrading the 64-channel quadratic `SCReLU` skip lost midgame clutch accuracy, while AdamW relaxed the GMRF prior on rare pattern entries. Upgrading `V4` to `SCReLU-Skip + 2L vpmaddubsw` recovered parity (`93W-20D-87L`, `-0.06` discs vs `1L-SCReLU`), but `1L-SCReLU` remained strictly faster and stronger on exact/clutch OOD (`4.677` vs `4.851`, `2.548` vs `2.583`) and vs `v12` (`+34.9` vs `+5.2 Elo`).
- **Premature 8-ply horizon jump (`mid_end = h - 8` unconditionally) + `t = 1.10` on tighter MPC**: Caused `1T` late-midgame moves (`23..31` empties) to stall on unreachable terminal jumps; gating early jumps to `h <= 22` (`1T`) / `h <= 26` (`12T`) and calibrating `t = 1.20` yielded a **`+203 Elo` single-core jump** vs `Egaroucid 7.8.2`!
- **Phase × Direction Adaptive Lazy-NNUE Margins vs Fixed `5.5` Discs (`41W - 41D - 38L`, `51.25%`, paired 95% CI `[45.83%, 56.67%]`, `-0.033` discs/game, `120` paired public XOT games at `15s/game 1T`)**: Calibrating stage- and direction-specific margins cut counterfactual leaf window-side skip errors on a fixed tree from `127/53,326 (0.238%)` to `20/48,861 (0.041%)` (`+4,465` extra NNUE invocations), but failed to produce a statistically significant or positive disc-diff gain under equal wall-clock play. Fixed `5.5` discs (`550` centi-discs) is retained as the sole clean production rule.

- **Second distinct TT move in 10–11-empty narrow windows (`40070a5`)**: identical scores and nodes on three full-window positions; on a narrow synthetic window it skipped the fast path (2 → 4 nodes).
- **Cold-table ordering variant (`3845c85`)**: 56 pairs on #53/#54 subtrees gave no new proof; of 7 pairs both finished, 1 fewer nodes, 1 equal, 5 more.
- **Deferred interior PV split for 4T midgame (`cf1e76d`)**: −6.62% nodes at depth 10 but +0.28% at depth 12; paired control games did not favour it (2–0–0 → 1–1–0 on one family).
- **EO16 learned ordering as a whole**: 12 completed positions moved from 5.668 M to 5.662 M nodes (−0.106%), 4 better / 4 equal / 4 worse.
- **Ordering by whether the opponent can take a corner**: 0/6 new solves, unchanged from baseline.
- **Shallow-search fallback as a move-selection rule**: rescued a lost Egaroucid game (theoretical −16 → +2 at move 36), but on 192 independent positions it saved none and turned 2 wins into losses.
---

## 6. Browser WASM & Web Workbench Verification

- **Production bundle (`wasm-pack` + Vite, zero Rust/TS warnings)**: pure portable Rust WASM (`alpha_othello_wasm_bg.wasm`), zero-server Web Worker, bundled `weights/pattern.bin` (`17.0 MiB` `v13` `PatternNnueV3`) and `weights/resnet.bin` (`724 KiB`).
- **Live Browser verification (`1440×900`, 0 console errors, 0 page errors)**:
  - Measured **`2.62–2.93 MNPS` (`18 ply` in `403–417 ms`)** inside Browser WASM running the full `H=64` Othello-NNUE model, with Multi-PV per-square disc heatmap, ScoreGraph timeline, interactive move history branching, and automatic Blunder Inspector (`Δ >= 4.0` discs).
