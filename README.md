# AlphaOthello

**A pure Rust game-compute kernel (`gamecore`), an Edax-L10-class self-play Othello engine, an open WebSocket wire protocol, and a zero-server WASM analysis workbench.**

![AlphaOthello Web Analysis Workbench](./README.assets/workbench.png)

## Highlights

- **Strict Ontological Separation**: `crates/gamecore` is a 100% game-agnostic sequential search kernel (`PVS Alpha-Beta + TT + MPC`, `PUCT MCTS + MCTS-Solver`, `Arena`) verified independently on Tic-Tac-Toe and gravity Connect-3. `crates/othello` is the sole source of truth for rules, 64-bit Kogge-Stone bitboards (**294 MNPS Perft(11)**, exact match to OEIS A124004), $D_4$ symmetry, and compact `weights.bin` inference.
- **No Hardcoded Endgame Phase Threshold**: Search is strictly budget-driven (`time_ms` / `nodes`) over a unified expected disc-difference scale (`[-6400, +6400]` centi-discs). Exact endgame solving (`EXACT ±k`) emerges automatically the instant iterative deepening or MCTS-Solver proves all determining branches to terminal leaves.
- **Trained from Zero Human Games**: 3-generation parallel Rust self-play (`44,000` games / `2.3M` positions) trained on RTX 5060 produces two pure-Rust weight packs:
  - `weights/pattern.bin` (`3.83 MiB`): 12-stage × 11-family $D_4$-symmetric Pattern Network + 45 statistically calibrated Multi-ProbCut rules — **`5.05 MNPS` native / `3.0–3.7 MNPS` in Browser WASM**, scoring **73.3% vs Edax 4.7 Level 8** and **50.0% (14W-2D-14L) vs Edax 4.7 Level 10** (`book=off`, `300 ms/move`).
  - `weights/resnet.bin` (`723.5 KiB`): BatchNorm-folded compact SE-ResNet (`4×48`, 185k params) achieving **53.39% Top-1 move accuracy** and **5.32-disc value MAE** for PUCT MCTS & empirical $Q \times N \times \eta$ ablation.
- **One Seat Mechanism & Open WebSocket Protocol**: Black and White each bind symmetrically to `Human`, `LocalEngine` (WASM Worker), or `RemoteWs` (`open-othello-ws/1` JSON over WebSocket). Any external language implementation can plug in with ~50 lines of code (see [`examples/external_ws_player.py`](./examples/external_ws_player.py)).

## Repository Structure

```text
alpha-othello/
├── crates/
│   ├── gamecore/     # Game-agnostic search kernel (PVS+TT+MPC, PUCT MCTS, Arena, invariants)
│   ├── othello/      # Single source of truth: Bitboard, Perft(1..11), D4 symmetry, Pattern & SE-ResNet inference
│   ├── protocol/     # Immutable-history MatchSession + open-othello-ws/1 wire protocol
│   ├── cli/          # Native CLI: perft, bench, selfplay, mpc-data, arena, edax-match, serve (WS)
│   └── wasm/         # Zero-server Browser WASM bindings (119.8 KiB gzipped)
├── weights/          # Compiled binary packs (pattern.bin, resnet.bin) consumed directly by Rust
├── train/            # Isolated offline GPU training workshop (PyTorch cu130 + Edax XOT bench)
├── web/              # Vite + React + TS analysis workbench (Web Worker WASM + remote WS client)
├── examples/         # Standalone cross-language external WebSocket opponent demo
└── docs/             # Normative protocol, weights.bin format, and full benchmark report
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
# Build & verify mathematical invariants (Tic-Tac-Toe, Connect-3, D4, Perft)
cargo test --workspace --release
cargo build --release --bin alpha-othello

# Exact Perft(1..10)
.\target\release\alpha-othello.exe perft --depth 10

# Native search throughput benchmark
.\target\release\alpha-othello.exe bench --engine pattern --weights .\weights\pattern.bin --time-ms 400

# Expose native engine over Open Othello WebSocket JSON (connect from Web UI or external script)
.\target\release\alpha-othello.exe serve --bind 127.0.0.1:9001 --engine pattern --weights .\weights\pattern.bin

# Optional: run standalone 50-line Python cross-language opponent on port 9002
uv run --with websockets python .\examples\external_ws_player.py --port 9002
```

### 3. Re-Run Offline GPU Training & Edax Benchmarks

```powershell
cd train
uv sync
.\.venv\Scripts\python.exe pipeline.py
```

## Documentation

- [Measured Benchmarks & Edax 4.7 XOT Results](./docs/benchmarks.md)
- [Open Othello WebSocket JSON Protocol (`open-othello-ws/1`)](./docs/protocol.md)
- [Binary Weights Contract (`weights.bin` · `AOTH` v1)](./docs/format.md)

## License

[AGPL-3.0](./LICENSE)
