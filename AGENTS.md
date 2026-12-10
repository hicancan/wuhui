# Verum

Othello (Reversi) engine. Every position has a true value V* fixed by the rules; Verum
approximates it under a compute budget. Its two goals are measured as regret against V*: lose
fewer discs than the strongest engines at equal compute, and drive regret toward zero.

## Invariants

- **The directory tree is the model.** `crates/verum` answers what one game needs (rules, game
  record, model, search, engine, audit); `crates/verum-app` is the one contract every client
  (`web/`, `android/`, `windows/`) calls; hosts (`verum-cli`, `verum-wasm`, `verum-py`) only
  translate. Every concept exists once: rules, model definition and weights I/O, search, match,
  audit, game record. The only deliberate second copy is `bench/verify_certificate.py`, whose
  purpose is independence.
- **One search; scale is a special case.** Search is budget-driven (time, nodes or depth) over
  one score scale (centi-discs in `[-6400, +6400]`). A value is exact when the search reaches
  every terminal; there is no endgame mode. The last-few-empties kernels are base cases of the
  same recursion and must agree with it value for value. The wipeout proof is the same question
  asked about `+64`, with its tree exported as a certificate.
- **One engine version is one binary.** Weights are compiled in. Comparing two weight sets or two
  code versions means building two binaries and seating them in `verum match`.
- **Reproducible.** One thread plus a depth or node budget gives bit-identical output, node counts
  included. A refactor must reproduce `verum search` output exactly on `bench/`; an algorithm
  change must be Pareto-better there (nodes and time) and, for evaluation changes, in matches.
- **Training is isolated from runtime.** Runtime is pure Rust. `train/` only optimizes; positions,
  features and weight files come from the kernel through `verum-py`. Training data are game
  records (`.games`); positions are derived from moves, never stored.
- **Record dead ends.** A refuted idea goes to `docs/refuted.md` with its evidence; current
  measured numbers live in `docs/results.md`. History stays in Git.
