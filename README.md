# AlphaOthello

**A pure Rust game-compute kernel (`gamecore`), an Othello-NNUE engine trained from zero human games that decisively defeats BOTH reigning world-#1 `Egaroucid 7.8.2 SIMD` and classic gold-standard `Edax 4.7 Level 60` (`book=off`) on equal time, an open WebSocket wire protocol, and a zero-server Browser WASM analysis workbench.**

![AlphaOthello Web Analysis Workbench](./README.assets/workbench.png)

## Highlights

- **Decisively Defeats BOTH World-Class SOTAs Across Independent Public-XOT & Workstation Suites (`book=off`, Equal Time)**: Trained 100% from pure Rust self-play (`11.43M` pure Depth-12 + Exact-18/19 positions, zero human games), `v13` wins every single independent test track:
  - **Independent Public-XOT Strict-Referee Replication (`openingssmall.txt`, `1T`, `15s/game` hard clock, `book=off`, `120/120` board completions)**:
    - **vs `Egaroucid 7.8.2 SIMD` (60 games)**: **`41W - 13D - 6L` (`79.17%`, paired 95% CI `[70.83%, 87.50%]`, `+5.37` discs/game)** (`12.79s` vs `13.59s`).
    - **vs `Edax 4.7` (60 games)**: **`31W - 14D - 15L` (`63.33%`, paired 95% CI `[55.00%, 71.67%]`, `+1.17` discs/game)** (`12.69s` vs `13.02s`).
    - **Egaroucid Author's Public `battle_gtp.py` Cross-Check (`Level 8`, `openingslarge.txt`, 100 games)**: **`27W - 2D - 21L` (`56.0%`, `+2.04` discs)** vs `Egaroucid 7.8.2` and **`29W - 2D - 19L` (`60.0%`, `+2.92` discs)** vs `Edax 4.7`.
    - **14-Empty Exact Autopsy (`226` unique roots cross-verified by both `Edax` & `Egaroucid`)**: Confirms `+5.37` (vs Egaroucid) and `+1.30` (vs Edax) exact disc leads are already established *before* 14 empties.
  - **Workstation 12-Core & Single-Core Suite (100 games, 5/5 blocks won)**: **`55W - 8D - 37L` (`59.0%`, `+1.98` discs/game, `+63.2 Elo`)** — `35W-4D-21L` (`61.67%`, `+2.93d`, `12T` `22W-1D-17L` + `1T` `13W-3D-4L`) vs `Egaroucid 7.8.2 SIMD` and `20W-4D-16L` (`55.0%`, `+0.55d`) vs `Edax 4.7 L60`.
  - **Unseen OOD Static Accuracy (`N=800`)**: Beats `Edax 4.7 eval.dat` across all 6 metrics (`EXACT <=19e MAE 4.677` vs `5.673`, **`-0.996` discs**; `Midgame EdaxL12 clutch MAE 2.548` vs `2.862`, `-0.314` discs; `Mid d14 MAE 2.925` vs `3.560`, `-0.635` discs).
- **L3-Resident Lazy 2-Ply Hierarchical Othello-NNUE (`AOTH` Kind 4 & 5)**: Combines a 30-stage parity-stratified 50-pattern Hierarchical Bayesian GMRF backbone with a quantized `int8/int16` SCReLU residual (`H=64`, `17.0 MiB`, `33.8 MiB` active L3-resident working set), balanced-ternary AVX2 incremental updates, linear MPC pre-gating, and calibrated quadratic Multi-ProbCut (`ply36 σ = 2.71d` vs Edax `3.48d`). Reaches **`77.30 MNPS` (`12T` 400 ms)**, **`18 ply` (`2.6–2.9 MNPS`) inside Browser WASM**, and solves **20-empty exact endgames in `55.7 ms` (`12T`) / `475.8 ms` (`1T`, `-26.9%` faster via AVX2 Kogge-Stone flips + `e <= 12` 32K-slot L2 solver)**.
- **Strict Ontological Separation**: `crates/gamecore` is a 100% game-agnostic sequential search kernel (`PVS Alpha-Beta + 64B Single-Cache-Line Dual-Bound Lockless TT + Cooperative YBWC + Recursive MPC`, `PUCT MCTS + MCTS-Solver`, `Arena`) independently verified on Tic-Tac-Toe and gravity Connect-3. `crates/othello` is the sole source of truth for rules, AVX2 bitboards (**`869.44 MNPS` Perft(10)**, exact OEIS A124004), exact stability bounds, `<=12`-empty exact micro-solver, certifiable `+64` wipeout prover (`wipeout.rs`), and canonical `AOTH` inference (`25/25` tests, 0 warnings).
- **No Hardcoded Endgame Phase Threshold**: Search is strictly budget-driven (`time_ms` / `nodes`) over a unified expected disc-difference scale (`[-6400, +6400]` centi-discs). Exact endgame solving (`EXACT ±k`) emerges automatically once search reaches terminal leaves.
- **One Seat Mechanism & Open WebSocket Protocol**: Black and White each bind symmetrically to `Human`, `LocalEngine` (WASM Worker), or `RemoteWs` (`open-othello-ws/1` JSON over WebSocket). Any external language implementation plugs in with ~50 lines of code (see [`examples/external_ws_player.py`](./examples/external_ws_player.py)).

## Repository Structure

```text
alpha-othello/
├── crates/
│   ├── gamecore/     # Game-agnostic search kernel (PVS+TT+YBWC+MPC, PUCT MCTS, Arena, invariants)
│   ├── othello/      # Single source of truth: AVX2 Bitboard, Perft, D4 symmetry, Othello-NNUE V3/V4, wipeout prover
│   ├── protocol/     # Immutable-history MatchSession + open-othello-ws/1 wire protocol
│   ├── cli/          # Native CLI: perft, bench, endgame-bench, gtp, solve-obf, selfplay, mpc-data, arena, edax-match, serve
│   └── wasm/         # Zero-server Browser WASM bindings (165.6 KiB gzipped)
├── weights/          # Compiled binary packs (pattern.bin [Othello-NNUE V3], resnet.bin) consumed directly by Rust
├── train/            # Offline GPU training (PyTorch cu130 GMRF+NNUE), strict XOT GTP referee & certificate verifier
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
# Build with AVX2/BMI2 & verify all 25 mathematical invariants (Tic-Tac-Toe, Connect-3, 64B TT, D4, Perft, NNUE V3/V4, wipeout prover)
$env:RUSTFLAGS = '-C target-cpu=x86-64-v3'
cargo test --workspace --release
cargo build --release --bin alpha-othello

# Exact Perft(1..10) (~877 MNPS single-core)
.\target\release\alpha-othello.exe perft --depth 10

# Native midgame & exact endgame throughput benchmarks
.\target\release\alpha-othello.exe bench --engine pattern --weights .\weights\pattern.bin --time-ms 400 --threads 12
.\target\release\alpha-othello.exe endgame-bench --weights .\weights\pattern.bin --empties 20 --positions 10 --threads 12

# Standard GTP v2 engine mode (compatible with Egaroucid battle_gtp.py & third-party referees)
.\target\release\alpha-othello.exe gtp --weights .\weights\pattern.bin -l 15 -t 12

# Solve canonical `.obf` endgame suites (optional `--wipeout-nodes 8192 --certificate-dir ...` for verifiable `+64` certificates)
.\target\release\alpha-othello.exe solve-obf --file path\to\fforum.obf --weights .\weights\pattern.bin -t 12 --wipeout-nodes 8192

# Expose native 12-core engine over Open Othello WebSocket JSON (connect from Web UI or external script)
.\target\release\alpha-othello.exe serve --bind 127.0.0.1:9001 --engine pattern --weights .\weights\pattern.bin --threads 12

# Optional: run standalone 50-line Python cross-language opponent on port 9002
uv run --with websockets python .\examples\external_ws_player.py --port 9002
```

### 3. Re-Run Offline GPU Training & Edax Benchmarks

```powershell
cd train
$env:RUSTFLAGS = "-C target-cpu=x86-64-v3"  # uv sync builds the kernel bindings (crates/verum-py)
uv sync
.\.venv\Scripts\python.exe train.py --data data\gen6a_d12_pv.games data\gen6b_d12_div.games data\gen7a_d12_pv.games data\gen7b_d12_div.games data\gen11a_d12_pv.games data\gen11b_d12_div.games --out ..\weights\model.bin --iters 150 --nnue-epochs 10 --mpc-csv data\mpc.csv
```

## Documentation

- [Measured Benchmarks, OOD Accuracy & Dual-SOTA Championship Results (`Egaroucid 7.8.2` + `Edax 4.7`)](./docs/benchmarks.md)
- [Open Othello WebSocket JSON Protocol (`open-othello-ws/1`)](./docs/protocol.md)
- [Binary Weights Contract (`weights.bin` · `AOTH` v1 / `PatternNnueV3` & `V4`)](./docs/format.md)

## License

[AGPL-3.0](./LICENSE)
