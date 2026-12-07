# AlphaOthello

A pure Rust game-compute kernel (`gamecore`) and an end-to-end Othello engine,
open WebSocket protocol, offline GPU trainer, and zero-server Web analysis workbench.

## Architecture invariants

- **Directory tree is the model.** `gamecore` contains zero Othello code; the compiler enforces
  this boundary. `othello` is the single source of truth for board rules, $D_4$ symmetry,
  and compact `weights.bin` inference.
- **One mechanism, scale is a special case.** Search is strictly budget-driven (time or nodes)
  over a unified score scale (`centi-discs` in `[-6400, +6400]`). Endgame exact solving emerges
  naturally when iterative deepening or MCTS-Solver hits terminal leaves within budget — never
  hardcode an empty-count threshold to switch search phases.
- **One match mechanism.** Every match is an immutable state sequence `[S_0 .. S_t]` paired with
  two symmetric seats (`Black`, `White`), each being `Human`, `LocalEngine`, or `RemoteWs`.
- **Offline training is isolated from runtime.** `train/` runs on GPU and exports compact
  `weights.bin` artifacts. Runtime (WASM, CLI, WebSocket server) runs pure Rust with zero Python
  or external ML runtime dependencies.
- **Verify with mathematics and live benchmarks.** `gamecore` proves search soundness via exact
  Tic-Tac-Toe / Connect-4 invariants; `othello` proves rule exactness via Perft(1..10); engine
  strength is measured via XOT balanced-opening arenas and external Edax matches.
