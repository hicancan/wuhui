# Refuted

Ideas that were built, measured and rejected, with the evidence. Read this before proposing one of
them again; a new attempt needs a reason the old evidence does not apply. Commits are reachable
from tag `archive/research-20261210`.

## Model

- **Color-swap antisymmetry on top of D4** (tie the weights of a pattern and its color-swapped
  twin): −39 Elo. The side to move has a tempo that breaks the symmetry; plain D4 is better.
- **Flat L2 prior shrinking every weight to 0**: −52 Elo against the hierarchical prior that shrinks
  each stage toward a shared mean, with a Laplacian across same-parity stages.
- **Global scalar features** (frontier, quadrant and corner counts) through a small MLP: MAE
  −0.007, close-game MAE +0.015. The 50 patterns plus the mobility table already span them.
- **Two-layer head (V4)**. A CReLU skip version lost 17.4 Elo and 0.74 discs per game to the
  one-layer SCReLU residual. An SCReLU skip plus a 64→16→1 `vpmaddubsw` layer reached parity
  (93–20–87, −0.06 discs) but stayed slower and worse on exact and close positions
  (MAE 4.851 vs 4.677, 2.583 vs 2.548). Joint AdamW fine-tuning of linear and residual weights
  relaxed the prior on rare pattern entries (exact MAE 4.995 vs 4.794).
- **Close-game reweighting** (upweight |y| ≤ 12 in the loss): close-game MAE −0.20 but global
  MAE +0.18, biased toward 0 on sacrifices; −10.4 ± 46.0 Elo over 200 games.
- **Adding depth-8 labels** (1.8 M positions) to depth-12+ data: worse on all six unseen metrics
  (exact MAE 5.046 vs 4.919).
- **Stage- and direction-specific lazy evaluation margins** instead of a fixed 5.5 discs: cut
  wrong-side skips on a fixed tree from 0.238% to 0.041%, but 120 paired public XOT games at
  15 s gave 41–41–38, −0.033 discs per game. The fixed margin stays.

## Search

- **Storing Multi-ProbCut results in the table, or heuristic table cutoffs at PV nodes**:
  reported depth rose by 8 plies while the PV degraded; −0.90 discs per game.
- **Late-move reduction by 2 plies in the midgame**: 96–17–87 over 200 games but −0.24 discs per
  game from tactical misses.
- **Unconditional 8-ply jump to the exact horizon** (`mid_end = h - 8`) with selectivity t = 1.10:
  one-thread searches at 23–31 empties stalled on terminals they could not reach. Gating the jump
  (h ≤ 22 at one thread, h ≤ 26 at twelve) with t = 1.20 gained 203 Elo against Egaroucid.
- **Lazy SMP**: 9× the nodes on exact endgames. Replaced by cooperative YBWC (10.2× speedup on
  12 cores at 20 empties).
- **Deferred interior PV split at four threads** (`cf1e76d`): −6.62% nodes at depth 10, +0.28% at
  depth 12; paired control games did not favor it.
- **Shallow-search fallback as a move choice**: rescued one lost game against Egaroucid
  (−16 → +2 at move 36), but on 192 independent positions it saved none and turned 2 wins into
  losses.

## Exact search

- **Second table move in 10–11-empty narrow windows** (`40070a5`): identical scores and nodes on
  three full-window positions; on a narrow window it skipped the fast path (2 → 4 nodes).
- **Cold-table ordering variant** (`3845c85`): 56 pairs on #53/#54 subtrees gave no new proof; of
  the 7 pairs both finished, 1 used fewer nodes, 1 equal, 5 more.
- **Learned end-ordering model (EO16)**: 12 positions went from 5.668 M to 5.662 M nodes
  (−0.106%), 4 better, 4 equal, 4 worse. Deleted with its weights tail.
- **Ordering by whether the opponent can take a corner**: 0 of 6 new solves.
- **Micro-solver handoff at 10 empties** instead of 12: 14.5–17.8% slower at 18 and 20 empties.
- **Handing each child its legal moves** from the 7–12-empty solver's ordering pass (the opponent's
  moves are computed there anyway): node-identical, but FFO #40–#53 went from 131.8 s to 134.6 s
  (A-B-B-A, one thread), slower on 6 of 14 positions and on every position above 3 s. The queue
  entry grows from 24 to 32 bytes, which costs more than the saved generation.

## Architecture

- **A game-agnostic search kernel** (`gamecore`, Tic-Tac-Toe and Connect-3 as test games). The
  generic evaluator needed 12 Othello-shaped hooks, the exact horizon assumed every move fills a
  square, and side-to-move branches existed for games other than Othello and never ran. The
  Othello-only search visits the same nodes with less code.
- **ResNet policy/value network with PUCT MCTS**: removed in the 2026-12-10 refactor. It had not
  been the playing engine since the pattern model; no head-to-head numbers were kept, so this
  entry records the removal, not a measured refutation.

## Clients

- **Caching the Android board as bitmaps, or deferring the off-screen move list**, to remove the
  dropped frame at each flip. Same run on the x86_64 emulator (human vs human, suggestions off,
  3 x 24 moves): 2.86% janky frames at baseline, 2.83% with the search on a background-priority
  thread, 2.87% with settled discs and board rasterized, 2.75% with the move list composed
  lazily. Perfetto shows one missed deadline per move, spent in the render thread's buffer
  swap and queue; no Compose composition, measure or draw phase exceeds 16 ms, and the emulator
  reports no GPU stages. Only the background-priority search shipped (1.0.1).
