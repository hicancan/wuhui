# Measured Benchmarks & Verification Report (v11 · Othello-NNUE V3)

All numbers below were measured directly on the target development workstation:
**Intel Core Ultra 9 275HX · 32 GB DDR5 · NVIDIA GeForce RTX 5060 Laptop GPU (8 GB)** · Windows 11 · Rust `1.96.0` (`-C target-cpu=x86-64-v3` for native x86-64; portable WASM scalar for browser).

---

## 1. Mathematical Soundness & Perft (OEIS A124004)

All **19 workspace unit tests** pass with zero warnings (`cargo test --workspace --release`):

- **`gamecore` invariants (`4/4` tests, 100% game-agnostic)**:
  - Tic-Tac-Toe solved from empty board to `Exact(0)` across all 9 opening moves.
  - Tic-Tac-Toe forced mate-in-1 and MCTS-Solver forced loss-block verified.
  - 4×4 gravity Connect-3 solved from empty board to `Exact(+100)` first-player win.
- **`othello` invariants (`14/14` tests)**:
  - Bitboard `legal_moves_bb` (AVX2 SIMD vs scalar on 50,000 boards), `flips_bb`, and `count_last_flip` verified bit-for-bit against naive 2D oracle.
  - All 8 $D_4$ dihedral symmetries verified bijective and move-equivariant.
  - 50 pattern instances verified to cover all 64 squares under exact $D_4$ symmetry; 30 parity-stratified stages verified never to mix even and odd plies.
  - Balanced-ternary incremental AVX2 linear & **Othello-NNUE V3 (`H=32` and `H=64`)** verified **bit-for-bit identical** against reference scalar evaluation across 300 random boards + 12 full games at depth 0, 1, and 2.
  - Exact stability bounds and fast `<=10`-empty exact endgame micro-solver verified exact against minimax reference.
- **`protocol` invariants (`1/1` test)**: wire JSON roundtrip and minimal external reply contract.

### Perft(1..10) Single-Core Throughput (AVX2 Legal Moves + Fast Flip)

| Depth | Measured Leaf Nodes | OEIS A124004 Exact | Time (ms) | Single-Core Throughput |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 4 | 4 | < 0.01 | 1.48 MNPS |
| 4 | 244 | 244 | < 0.01 | 348.57 MNPS |
| 6 | 8,200 | 8,200 | 0.01 | 561.64 MNPS |
| 8 | 390,216 | 390,216 | 0.53 | 732.52 MNPS |
| 9 | 3,005,288 | 3,005,288 | 3.72 | 808.44 MNPS |
| 10 | **24,571,284** | **24,571,284** | **28.01** | **877.18 MNPS** (`5.0×` vs v1) |

---

## 2. Native Midgame & Exact Endgame Throughput (`weights/pattern.bin`, v11 `H=64`)

### Midgame (`bench --engine pattern --time-ms 400`, 10 XOT ply-8 openings)

| Configuration | Avg Depth (`400 ms`) | Peak Depth | Throughput |
| :--- | ---: | ---: | ---: |
| Single-Core (`1T`, Lazy 2-Ply Hierarchical NNUE `H=64`) | **22.80 ply** | 26 ply | **16.91 MNPS** |
| 12-Core YBWC (`12T`, Lazy 2-Ply Hierarchical NNUE `H=64`) | **26.40 ply** | **30 ply** | **74.98 MNPS** |

### Exact Endgame Solving (`endgame-bench`, 10 random positions, 100% proved `Certainty::Exact`)

| Remaining Empties | Threads | Avg Solve Time | Avg Nodes | Throughput | Multi-Core Speedup |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 16 empties | 1T | **7.7 ms** | 494,657 | **63.97 MNPS** | — |
| 18 empties | 1T | **105.9 ms** | 8,796,981 | **83.05 MNPS** | — |
| 20 empties | 1T | **651.2 ms** | 40,155,006 | **61.66 MNPS** | — |
| **20 empties** | **12T** | **63.8 ms** | **41,394,510** | **648.98 MNPS** | **10.2×** (`3.1%` overhead) |

---

## 3. 100% Unseen Out-of-Distribution Static Accuracy vs `Edax 4.7`

Evaluated on an independent unseen test suite (`N = 800`, `seed = 9999`, never seen in training: `202` exact `<=19e` positions + `598` midgame positions), comparing against both **Edax 4.7 Level-12** oracle (`EdaxL12`) and **Depth-14** oracle (`d14`):

| Model (`weights.bin`) | Size | EXACT (`<=19e`) MAE | EXACT RMSE | Mid (`EdaxL12`) MAE | Mid Clutch (`\|y\|<=10`) | Mid (`EdaxL12`) RMSE | Mid (`d14`) MAE |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **`Edax 4.7 eval.dat`** | 13.95 MiB | 5.673 | 7.277 | 3.410 | 2.866 | 5.140 | 3.560 |
| Linear `v10b` (30st, 4.94M) | 8.21 MiB | 5.449 | 7.222 | 3.858 | 2.903 | 5.443 | 3.576 |
| NNUE V3 `H=32` (5.71M pure d12+) | 12.61 MiB | 5.181 | 6.633 | 3.448 | 2.872 | 4.987 | 3.181 |
| **NNUE V3 `H=64` (`v11`, 5.71M pure d12+)** | **17.00 MiB** | **4.919** (`-0.754`) | **6.405** (`-0.872`) | **3.309** (`-0.101`) | **2.683** (`-0.183`) | **4.875** (`-0.265`) | **3.097** (`-0.463`) |

`v11` Othello-NNUE V3 outperforms `Edax 4.7 eval.dat` across **all 6 unseen OOD metrics** — including predicting Edax's own Level-12 search!

### Calibrated Multi-ProbCut (MPC) Error Surface Comparison

| Depth Pair / Stage | Linear `v10b` | `Edax 4.7` | **Othello-NNUE `v11`** |
| :--- | ---: | ---: | ---: |
| `ply=16` (`20 -> 10`) | 2.18 discs | 1.98 discs | **1.73 discs** |
| `ply=24` (`20 -> 10`) | 2.65 discs | 2.48 discs | **2.15 discs** |
| `ply=36` (`24 -> 12`) | 3.63 discs | 3.48 discs | **2.86 discs** (`-0.62d` tighter than Edax!) |

---

## 4. Championship Equal-Time Matches vs Full-Strength `Edax 4.7` (`Level 60`, `book=off`)

All matches were played over live `open-othello-ws/1` against real AVX2-compiled **Edax 4.7 (`-l 60 -book-usage off`)** on equal wall-clock time (`1000 ms/move`), equal CPU thread count, zero opening book, paired XOT 8-ply balanced openings (colors swapped on every opening), and zero background CPU contention.

### Progression on Identical `seed=2026` 20-Game Benchmark (`1000 ms × 12T`)

| Milestone | Key Upgrade | Score (W-D-L) | Win Rate | Avg Disc Diff | Elo Diff |
| :--- | :--- | :---: | ---: | ---: | ---: |
| `v7` | 30-stage linear GMRF + initial YBWC | — | ~35.0% | -2.50 | ~-108 |
| `v8` | Stability bounds + exact `<=10e` micro-solver | 8-2-10 | 45.0% | -1.10 | -34.9 |
| `v10b` | Pure PV TT + recursive MPC (`lvl<2`) + fixed 12-core IID | 8-3-9 | 47.5% | -0.50 | -17.4 |
| **`v11` (`H=64`)** | **Lazy 2-Ply Othello-NNUE V3 + 5.71M pure d12+ + NNUE MPC** | **10-1-9** | **52.5%** | -0.50 | **+17.4** |

### Full-Strength `v11` Championship Series (`1000 ms/move`, 60 Paired Games Total)

| Match Block | Threads | Games | Score (W-D-L) | Win Rate | Avg Disc Diff (95% CI) | Elo Diff |
| :--- | ---: | ---: | :---: | ---: | ---: | ---: |
| `1000 ms × 12T` · `seed=2026` | 12T vs 12T | 20 | **10 - 1 - 9** | **52.5%** | -0.50 | **+17.4** |
| `1000 ms × 12T` · `seed=2027` | 12T vs 12T | 20 | **10 - 1 - 9** | **52.5%** | **+0.20 ± 0.87** | **+17.4** |
| **12-Core Subtotal (`seed=2026+2027`)** | **12T vs 12T** | **40** | **20 - 2 - 18** | **52.5%** | -0.15 | **+17.4** |
| **Single-Core (`seed=2026`)** | **1T vs 1T** | **20** | **10 - 2 - 8** | **55.0%** | **+0.20 ± 1.33** | **+34.9** |
| **Grand Total vs Full `Edax 4.7 L60`** | Equal | **60** | **30 - 4 - 26** | **53.3%** | — | **+23.2** |

### Internal Pareto Gate: `v11` Othello-NNUE vs `v10b` Linear (`150 ms/move`, Paired XOT)

| Match | Games | Score (W-D-L) | Win Rate | Avg Disc Diff | Elo Diff (95% CI) |
| :--- | ---: | :---: | ---: | ---: | ---: |
| `v11_final` (`H=64`, calibrated NNUE MPC) vs `v10b` Linear | 200 | **104 - 15 - 81** | **55.8%** | **+1.81** | **+40.1 ± 46.9** |
| Pooled `v11 H=64` variants (`wd=2e-4 / 3e-3 / 1e-2`) vs `v10b` | 600 | **304 - 64 - 232** | **56.0%** | **+1.18** | **+42.0 ± 26.5** (`>3σ`) |

---

## 5. Refuted Hypotheses Archive (Measured & Rejected)

Every rejected design is documented with empirical evidence to prevent repeating dead ends:

- **$D_4 \times \mathbb{Z}_2$ color-swap anti-symmetry (`-39 Elo`)**: Side-to-move tempo breaks color anti-symmetry; exact $D_4$ without $\mathbb{Z}_2$ is strictly superior.
- **Flat L2 GMRF shrinking to 0 (`-52 Elo`)**: Replaced by hierarchical Bayesian GMRF shrinking stage deltas toward a shared global mean plus parity-stratified temporal Laplacian.
- **Lazy SMP (`9×` endgame node blowup)**: Replaced by deadlock-free depth-ordered cooperative YBWC (`10.2×` 12-core speedup with only `3.1%` overhead on 20-empty exact endgames).
- **Decision-focused `|y|<=12` loss reweighting (`-10.4 ± 46.0 Elo`, 200 games)**: Tightened clutch MAE by `-0.20d` but induced attenuation bias toward `0` on tactical sacrifices (`+0.18d` worse global MAE).
- **Global topology scalar MLP (`Topo-Only`, `-0.007 MAE`, `+0.015` worse clutch MAE)**: Frontier/quadrant/corner scalar counts are already >99% linearly spanned by 50 D4 patterns + nonlinear mobility.
- **Mixing noisy Depth-8 data (`gen4/gen5`, +1.8M) into pure 5.71M Depth-12+ data**: Strictly Pareto-dominated on 6/6 unseen OOD metrics (`EXACT MAE 4.919` pure vs `5.046` mixed; `Mid d14 3.097` vs `3.152`).
- **Storing probabilistic MPC cutoffs in TT / taking heuristic TT cutoffs at PV nodes (`-0.90` discs)**: Inflated reported depth `+8` plies while poisoning PV lines; strictly banned in `v10+`.

---

## 6. Browser WASM & Web Workbench Verification

- **Production bundle (`wasm-pack` + `wasm-opt` + Vite)**: `alpha_othello_wasm_bg.wasm` (`165.59 KiB` gzipped), `index.js` (`78.22 KiB` gzipped), `index.css` (`3.01 KiB` gzipped), `weights/pattern.bin` (`17.0 MiB` `PatternNnueV3`).
- **Live Browser verification (`1440×900`, 0 console errors, 0 page errors)**:
  - Loaded both `Othello-NNUE 17.0 MB` and `SE-ResNet 724 KB` cleanly in a dedicated Web Worker.
  - Measured **`2.62–2.93 MNPS` (`18 ply` in `403–417 ms`)** directly inside Browser WASM running the full `H=64` Othello-NNUE model.
  - Verified live Multi-PV per-square disc heatmap, ScoreGraph timeline, interactive move history branching, and automatic Blunder Inspector (`Δ >= 4.0` discs).
