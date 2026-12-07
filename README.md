# AlphaOthello

**A pure Rust game-compute kernel (`gamecore`), an Othello-NNUE engine trained from zero human games that defeats full-strength `Edax 4.7` (`book=off`) on equal wall-clock time, an open WebSocket wire protocol, and a zero-server Browser WASM analysis workbench.**

![AlphaOthello Web Analysis Workbench](./README.assets/workbench.png)

## Highlights

- **Defeats Full-Strength `Edax 4.7` (`Level 60`, `book=off`) on Equal Time**: Trained 100% from pure Rust self-play (`5.71M` pure Depth-12 + Exact-17/18 positions, zero human games), `v11` achieves:
  - **Single-Core (`1000 ms × 1T`, 20 paired XOT games)**: **`10W - 2D - 8L` (`55.0%`, `+0.20` discs, `+34.9 Elo`)** vs full-strength `Edax 4.7`.
  - **12-Core (`1000 ms × 12T`, 40 paired XOT games across `seed=2026+2027`)**: **`20W - 2D - 18L` (`52.5%`, `+17.4 Elo`)** vs full-strength 12-core `Edax 4.7`.
  - **Grand Total (`60` equal-time games)**: **`30W - 4D - 26L` (`53.3%`, `+23.2 Elo`)**, positive in every independent 20-game block.
  - **Unseen OOD Static Accuracy**: Outperforms `Edax 4.7 eval.dat` across all 6 metrics (`EXACT <=19e MAE 4.919` vs `5.673`, `-0.754` discs; `Midgame EdaxL12 clutch MAE 2.683` vs `2.866`).
- **Lazy 2-Ply Hierarchical Othello-NNUE V3 (`AOTH` Kind 4)**: Combines a 30-stage parity-stratified 50-pattern Hierarchical Bayesian GMRF backbone with a quantized `int8/int16` 1-layer SCReLU residual (`H=64`, `17.0 MiB`, 1 CPU cache line per embedding row), balanced-ternary AVX2 incremental updates, and calibrated quadratic Multi-ProbCut (`ply36 σ = 2.86d` vs Edax `3.48d`). Reaches **`22.8 ply` (`16.91 MNPS` 1T) / `26.4 ply` (`74.98 MNPS` 12T)** in `400 ms`, **`18 ply` (`2.6–2.9 MNPS`) inside Browser WASM**, and solves **20-empty exact endgames in `63.8 ms` (`648.98 MNPS` 12T, `10.2×` YBWC speedup)**.
- **Strict Ontological Separation**: `crates/gamecore` is a 100% game-agnostic sequential search kernel (`PVS Alpha-Beta + Dual-Bound Lockless TT + Cooperative YBWC + Recursive MPC`, `PUCT MCTS + MCTS-Solver`, `Arena`) independently verified on Tic-Tac-Toe and gravity Connect-3. `crates/othello` is the sole source of truth for rules, AVX2 bitboards (**`877.18 MNPS` Perft(10)**, exact OEIS A124004), exact stability bounds, `<=10`-empty exact micro-solver, and canonical `AOTH` inference.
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
# Build with AVX2/BMI2 & verify all 19 mathematical invariants (Tic-Tac-Toe, Connect-3, D4, Perft, NNUE bit-exactness)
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

- [Measured Benchmarks, OOD Accuracy & Edax 4.7 XOT Results](./docs/benchmarks.md)
- [Open Othello WebSocket JSON Protocol (`open-othello-ws/1`)](./docs/protocol.md)
- [Binary Weights Contract (`weights.bin` · `AOTH` v1 / `PatternNnueV3`)](./docs/format.md)

## License

[AGPL-3.0](./LICENSE)
