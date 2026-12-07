# Measured Benchmarks & Verification Report

All numbers below were measured directly on the target development workstation:
**Intel Core Ultra 9 275HX · 32 GB DDR5 · NVIDIA GeForce RTX 5060 Laptop GPU (8 GB)** · Windows 11 · Rust `1.96.0`.

---

## 1. Mathematical Soundness & Perft (OEIS A124004)

- **`gamecore` invariants (`cargo test -p gamecore --release`)**:
  - Tic-Tac-Toe solved from empty board to `Exact(0)` across all 9 opening moves.
  - Tic-Tac-Toe forced mate-in-1 and MCTS-Solver forced loss-block verified.
  - 4×4 gravity Connect-3 solved from empty board to `Exact(+100)` first-player win.
- **`othello` invariants (`cargo test -p othello --release`)**:
  - Bitboard `legal_moves_bb` and `flips_bb` matched a naive 2D-array oracle across 300 full random games with 0 mismatches.
  - All 8 $D_4$ dihedral symmetries verified bijective and move-equivariant.

### Perft(1..11) Single-Core Throughput

| Depth | Measured Leaf Nodes | OEIS A124004 Exact | Time (ms) | Single-Core Throughput |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 4 | 4 | 0.01 | 0.43 MNPS |
| 4 | 244 | 244 | < 0.01 | 51.91 MNPS |
| 6 | 8,200 | 8,200 | 0.10 | 84.36 MNPS |
| 8 | 390,216 | 390,216 | 2.67 | 145.97 MNPS |
| 9 | 3,005,288 | 3,005,288 | 18.75 | 160.27 MNPS |
| 10 | **24,571,284** | **24,571,284** | **140.46** | **174.94 MNPS** |
| 11 | **212,258,800** | **212,258,800** | **721.42** | **294.22 MNPS** |

---

## 2. Iterative Self-Play & Pareto Ablation (Zero Human Games)

All training data was generated purely via Rust Bitboard self-play (`44,000` games, `2,304,685` total positions across 3 generations) and trained on RTX 5060 with $D_4$ symmetry enforcement. Every match below is a **paired XOT balanced 8-ply opening arena** (colors swapped on every opening, no opening book).

| Progression / Pareto Gate | Games | Budget | Score (W-D-L) | Win Rate | Avg Disc Diff | Elo Diff (95% CI) |
| :--- | ---: | ---: | :---: | ---: | ---: | ---: |
| Pattern Gen 1 vs Heuristic PVS | 60 | 150 ms | 48-1-11 | 80.8% | +11.37 | **+250.0 ± 119.6** |
| Pattern Gen 2 vs Pattern Gen 1 | 60 | 150 ms | 41-1-18 | 69.2% | +6.70 | **+140.4 ± 97.9** |
| Pattern Gen 3 vs Pattern Gen 2 | 80 | 150 ms | 42-6-32 | 56.2% | +2.05 | **+43.7 ± 75.0** |
| **Pattern Gen 3 + MPC (45 rules)** vs Pattern Gen 3 (no MPC) | 80 | 200 ms | 49-7-24 | **65.6%** | **+6.08** | **+112.3 ± 77.8** |
| **Final Pattern+MPC PVS** vs Heuristic PVS | 80 | 200 ms | 68-2-10 | **86.2%** | **+19.55** | **+319.0 ± 118.4** |

### Empirical Validation of Strength $\propto Q \times N \times \eta$

Comparing two paradigms trained on the exact same Gen 2 deep-searched dataset (`1,162,986` positions):

| Model (`weights.bin`) | Artifact Size | Val Top-1 Move Acc | Val Value MAE ($Q$) | Single-Thread Search NPS ($N$) | 400 ms Avg Depth | vs Heuristic @ 200 ms |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: |
| `weights/resnet.bin` (SE-ResNet 4×48, 185k params) | **723.5 KiB** | **53.39%** | **5.32 discs** | 157 NPS (scalar CPU) | 7.2 ply (MCTS) | 15.0% (-301 Elo) |
| `weights/pattern.bin` (12×11 $D_4$ Pattern + 45 MPC) | **3.83 MiB** | — | 5.49 discs | **5,047,133 NPS** (Native) / **3.03–3.70 MNPS** (Browser WASM) | **14.6 ply** (PVS) | **86.2% (+319 Elo)** |

Even though compact SE-ResNet achieves slightly better single-position intuition ($Q$: `5.32` vs `5.49` disc MAE), the 32,000× throughput advantage ($N$) of multi-stage symmetric patterns paired with Multi-ProbCut PVS dominates equal-time CPU/WASM play by > 600 Elo.

---

## 3. Third-Party Benchmark: Real `Edax 4.7` (AVX2, `book=off`)

Played over the live **Open Othello WebSocket JSON (`open-othello-ws/1`)** protocol against real compiled **Edax 4.7** (with its 13.95 MB `eval.dat` and opening book disabled) across 15 paired 8-ply balanced XOT openings (30 games per level, `300 ms/move` for AlphaOthello):

| Opponent (`Edax 4.7`, `book=off`) | Games | AlphaOthello W-D-L | Win Rate | Avg Disc Diff | Elo Diff |
| :--- | ---: | :---: | ---: | ---: | ---: |
| Edax 4.7 · Level 2 | 30 | **30 - 0 - 0** | **100.0%** | **+41.13** | **+1199.8** |
| Edax 4.7 · Level 4 | 30 | **29 - 0 - 1** | **96.7%** | **+28.40** | **+585.0** |
| Edax 4.7 · Level 6 | 30 | **27 - 0 - 3** | **90.0%** | **+14.27** | **+381.7** |
| Edax 4.7 · Level 8 | 30 | **22 - 0 - 8** | **73.3%** | **+5.87** | **+175.7** |
| Edax 4.7 · Level 10 | 30 | **14 - 2 - 14** | **50.0%** | **-0.93** | **0.0** |

---

## 4. Browser WASM & WebSocket Verification

- **Production bundle**: `alpha_othello_wasm_bg.wasm` (`119.8 KiB` gzipped), `index.js` (`78.2 KiB` gzipped), `index.css` (`3.0 KiB` gzipped).
- **Live Chrome verification (`1440×900`, 0 console errors)**:
  - Loaded both `Pattern 3.8 MB` and `SE-ResNet 724 KB` in a dedicated Web Worker with zero main-thread stutter.
  - Measured **`3.03–3.70 MNPS`** (`14–15 ply` in `336–400 ms`) directly inside Browser WASM.
  - Verified live Multi-PV distinct per-square expected disc differences (`-7.6`, `-7.9`, `-9.1`, `-10.3`, `-11.9`, `-13.3`) and automatic Blunder Inspector (`Δ >= 4.0` discs).
  - Verified live WebSocket `ping/pong` against both the native Rust server (`ws://127.0.0.1:9001`, `17 ms`) and the standalone Python external player (`ws://127.0.0.1:9002`, `7 ms`).
