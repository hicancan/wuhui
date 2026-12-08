# AlphaOthello

**A pure Rust game-compute kernel (`gamecore`), an Othello-NNUE engine trained from zero human games that decisively defeats BOTH reigning world-#1 `Egaroucid 7.8.2 SIMD` and classic gold-standard `Edax 4.7 Level 60` (`book=off`) on equal time, an open WebSocket wire protocol, and a zero-server Browser WASM analysis workbench.**

![AlphaOthello Web Analysis Workbench](./README.assets/workbench.png)

## Highlights

- **Decisively Defeats BOTH World-Class SOTAs (`book=off`, Equal Time, 100 Paired XOT Games — 5/5 Blocks Won)**: Trained 100% from pure Rust self-play (`11.43M` pure Depth-12 + Exact-18/19 positions, zero human games), `v13` achieves **`55W - 8D - 37L` (`59.0%`, `+1.98` discs/game, `+63.2 Elo`)** combined across both benchmarks:
  - **vs Reigning World-#1 `Egaroucid 7.8.2 SIMD` (`-nobook`, `15s/game` native ms sudden-death, 60 games)**:
    - **12-Core (`seed=2026+2027`, 40 games)**: **`22W - 1D - 17L` (`56.25%`, `+1.45` discs, `+43.7 Elo`)** (`12.5s` vs `14.5s` avg clock).
    - **Single-Core (`seed=2026`, 20 games)**: **`13W - 3D - 4L` (`72.5%`, `+5.90 ± 4.68` discs, `+168.4 Elo`)** (`14.0s` vs `15.0s` avg clock).
    - **60-Game Total**: **`35W - 4D - 21L` (`61.67%`, `+2.93` discs/game, `+82.7 Elo`)**.
  - **vs Classic Gold Standard `Edax 4.7 Level 60` (`book=off`, `1000 ms/move`, 40 games)**:
    - **12-Core (`seed=2026`, 20 games)**: **`10W - 1D - 9L` (`52.5%`, `+0.60 ± 0.84` discs, `+17.4 Elo`)**.
    - **Single-Core (`seed=2026`, 20 games)**: **`10W - 3D - 7L` (`57.5%`, `+0.50 ± 0.94` discs, `+52.5 Elo`)**.
    - **40-Game Total**: **`20W - 4D - 16L` (`55.0%`, `+0.55` discs/game, `+34.9 Elo`)**.
  - **Unseen OOD Static Accuracy (`N=800`)**: Beats `Edax 4.7 eval.dat` across all 6 metrics (`EXACT <=19e MAE 4.677` vs `5.673`, **`-0.996` discs**; `Midgame EdaxL12 clutch MAE 2.548` vs `2.862`, `-0.314` discs; `Mid d14 MAE 2.925` vs `3.560`, `-0.635` discs).
- **L3-Resident Lazy 2-Ply Hierarchical Othello-NNUE (`AOTH` Kind 4 & 5)**: Combines a 30-stage parity-stratified 50-pattern Hierarchical Bayesian GMRF backbone with a quantized `int8/int16` SCReLU residual (`H=64`, `17.0 MiB`, `33.8 MiB` active L3-resident working set), balanced-ternary AVX2 incremental updates, linear MPC pre-gating, and calibrated quadratic Multi-ProbCut (`ply36 σ = 2.71d` vs Edax `3.48d`). Reaches **`77.30 MNPS` (`12T` 400 ms)**, **`18 ply` (`2.6–2.9 MNPS`) inside Browser WASM**, and solves **20-empty exact endgames in `55.7 ms` (`12T`) / `475.8 ms` (`1T`, `-26.9%` faster via AVX2 Kogge-Stone flips + `e <= 12` 32K-slot L2 solver)**.
- **Strict Ontological Separation**: `crates/gamecore` is a 100% game-agnostic sequential search kernel (`PVS Alpha-Beta + 64B Single-Cache-Line Dual-Bound Lockless TT + Cooperative YBWC + Recursive MPC`, `PUCT MCTS + MCTS-Solver`, `Arena`) independently verified on Tic-Tac-Toe and gravity Connect-3. `crates/othello` is the sole source of truth for rules, AVX2 bitboards (**`869.44 MNPS` Perft(10)**, exact OEIS A124004), exact stability bounds, `<=12`-empty exact micro-solver, and canonical `AOTH` inference (`23/23` tests, 0 warnings).
- **No Hardcoded Endgame Phase Threshold**: Search is strictly budget-driven (`time_ms` / `nodes`) over a unified expected disc-difference scale (`[-6400, +6400]` centi-discs). Exact endgame solving (`EXACT ±k`) emerges automatically once search reaches terminal leaves.
- **One Seat Mechanism & Open WebSocket Protocol**: Black and White each bind symmetrically to `Human`, `LocalEngine` (WASM Worker), or `RemoteWs` (`open-othello-ws/1` JSON over WebSocket). Any external language implementation plugs in with ~50 lines of code (see [`examples/external_ws_player.py`](./examples/external_ws_player.py)).

## Repository Structure

```text
alpha-othello/
├── crates/
│   ├── gamecore/     # Game-agnostic search kernel (PVS+TT+YBWC+MPC, PUCT MCTS, Arena, invariants)
│   ├── othello/      # Single source of truth: AVX2 Bitboard, Perft, D4 symmetry, Othello-NNUE V3 & SE-ResNet
│   ├── protocol/     # Immutable-history MatchSession + open-othello-ws/1 wire protocol
│   ├── cli/          # Native CLI: perft, bench, endgame-bench, selfplay, mpc-data, arena, edax-match, serve (WS)
│   └── wasm/         # Zero-server Browser WASM bindings (165.6 KiB gzipped)
├── weights/          # Compiled binary packs (pattern.bin [Othello-NNUE V3], resnet.bin) consumed directly by Rust
├── train/            # Isolated offline GPU training workshop (PyTorch cu130 GMRF+NNUE + Edax XOT bench)
├── web/              # Vite + React + TS analysis workbench (Web Worker WASM + remote WS client)
├── examples/         # Standalone cross-language external WebSocket opponent demo
└── docs/             # Normative protocol, AOTH binary weights spec, and full benchmark report
```

## Quick Start

### 1. Run Zero-Server Web Workbench (WASM Worker)

```powershell
cd web
npm install
npm run dev
# Open http://127.0.0.1:5173
```

### 2. Run Native CLI, Perft, Benchmarks, or WebSocket Engine Server

```powershell
# Build with AVX2/BMI2 & verify all 23 mathematical invariants (Tic-Tac-Toe, Connect-3, 64B TT, D4, Perft, NNUE V3/V4 bit-exactness)
$env:RUSTFLAGS = '-C target-cpu=x86-64-v3'
cargo test --workspace --release
cargo build --release --bin alpha-othello

# Exact Perft(1..10) (~877 MNPS single-core)
.\target\release\alpha-othello.exe perft --depth 10

# Native midgame & exact endgame throughput benchmarks
.\target\release\alpha-othello.exe bench --engine pattern --weights .\weights\pattern.bin --time-ms 400 --threads 12
.\target\release\alpha-othello.exe endgame-bench --weights .\weights\pattern.bin --empties 20 --positions 10 --threads 12

# Expose native 12-core engine over Open Othello WebSocket JSON (connect from Web UI or external script)
.\target\release\alpha-othello.exe serve --bind 127.0.0.1:9001 --engine pattern --weights .\weights\pattern.bin --threads 12

# Optional: run standalone 50-line Python cross-language opponent on port 9002
uv run --with websockets python .\examples\external_ws_player.py --port 9002
```

### 3. Re-Run Offline GPU Training & Edax Benchmarks

```powershell
cd train
uv sync
.\.venv\Scripts\python.exe train_pattern.py --data data\gen6a_d12_pv.bin data\gen6b_d12_div.bin data\gen7a_d12_pv.bin data\gen7b_d12_div.bin data\gen11a_d12_pv.bin data\gen11b_d12_div.bin --out ..\weights\pattern.bin --stages 30 --iters 150 --nnue-hidden 64 --nnue-epochs 10 --mpc-csv data\mpc_v11_h64.csv
```

## Documentation

- [Measured Benchmarks, OOD Accuracy & Dual-SOTA Championship Results (`Egaroucid 7.8.2` + `Edax 4.7`)](./docs/benchmarks.md)
- [Open Othello WebSocket JSON Protocol (`open-othello-ws/1`)](./docs/protocol.md)
- [Binary Weights Contract (`weights.bin` · `AOTH` v1 / `PatternNnueV3` & `V4`)](./docs/format.md)

## License

[AGPL-3.0](./LICENSE)
