//! Exact extremal wipeout prover for Othello.
//!
//! Under the standard winner-gets-empties scoring rule, a winning strategy that eliminates
//! all opposing discs achieves the absolute upper bound `+64`. This module provides a bounded,
//! opt-in OR/AND proof probe that emits an independently replayable strategy certificate.
//! The evaluator is used solely for move ordering and never supplies a score bound.

use super::order::{
    CORNERS, corner_stability, odd_quadrant_mask, order_move_score, potential_mobility,
    static_order_hint, weighted_mobility,
};
use crate::board::{Move, OthelloState, Side};
use crate::model::PatternEval;
use std::collections::{HashMap, HashSet};
use std::fmt::Write;

#[derive(Clone, Copy, PartialEq)]
enum Outcome {
    Yes,
    No,
    Unknown,
}

/// Strategy-tree OR/AND solver: one legal choice at attacker nodes, every legal reply at
/// defender nodes. Unresolved (`Unknown`) states from exhausted node slices are never cached.
struct Solver<'a> {
    eval: &'a PatternEval,
    table: HashMap<OthelloState, (bool, Move)>,
    nodes: u64,
    slice_limit: u64,
    attacker: Side,
}

/// Opt-in attacker-OR ordering only. This is a cost hint, not a bound: every legal
/// edge remains eligible. The defender's original order and root schedule stay unchanged.
#[cold]
#[inline(never)]
fn ranked_attacker_children(
    eval: &PatternEval,
    s: &OthelloState,
    mut mask: u64,
) -> Vec<(i32, Move, OthelloState)> {
    let empty = !(s.black | s.white);
    let odd = odd_quadrant_mask(empty);
    let use_pattern = empty.count_ones() >= 16;
    let mut moves = Vec::new();
    while mask != 0 {
        let mv = Move(mask.trailing_zeros() as u8);
        mask &= mask - 1;
        let next = s.apply_move(mv);
        // A placement hands the move to the other player; passes are handled by the caller.
        let (reply, mover) = next.me_opp();
        let pattern = if use_pattern {
            -2 * eval.evaluate_endgame_order_fast(reply, mover, next.ply())
        } else {
            0
        };
        let key = -32768 * weighted_mobility(reply, mover) + 2048 * corner_stability(mover)
            - 32 * potential_mobility(reply, mover)
            + 128 * ((odd >> mv.square()) & 1) as i32
            + pattern
            + static_order_hint(s, mv);
        moves.push((-key, mv, next));
    }
    moves.sort_by_key(|x| x.0);
    moves
}

impl Solver<'_> {
    fn solve(&mut self, s: OthelloState) -> Outcome {
        if self.nodes >= self.slice_limit {
            return Outcome::Unknown;
        }
        self.nodes += 1;
        let is_attacker = s.turn == self.attacker;
        let foe = if self.attacker == Side::Black {
            s.white
        } else {
            s.black
        };
        if foe == 0 {
            return Outcome::Yes;
        }
        if (foe & CORNERS) != 0 {
            return Outcome::No;
        }
        if let Some(&(ok, _)) = self.table.get(&s) {
            return if ok { Outcome::Yes } else { Outcome::No };
        }
        let mut mask = s.legal_mask();
        if mask == 0 {
            if s.is_terminal() {
                return Outcome::No;
            }
            let res = self.solve(s.apply_move(Move::PASS));
            if res != Outcome::Unknown {
                self.table.insert(s, (res == Outcome::Yes, Move::PASS));
            }
            return res;
        }
        if !is_attacker && (mask & CORNERS) != 0 {
            return Outcome::No;
        }
        let moves = if is_attacker {
            ranked_attacker_children(self.eval, &s, mask)
        } else {
            let mut moves = Vec::new();
            while mask != 0 {
                let mv = Move(mask.trailing_zeros() as u8);
                mask &= mask - 1;
                let nxt = s.apply_move(mv);
                let key = order_move_score(self.eval, &s, mv, &nxt, s.empty_count() as u8);
                moves.push((-key, mv, nxt));
            }
            moves.sort_by_key(|x| x.0);
            moves
        };

        let mut unsure = false;
        for (_, mv, nxt) in moves {
            match self.solve(nxt) {
                Outcome::Yes if is_attacker => {
                    self.table.insert(s, (true, mv));
                    return Outcome::Yes;
                }
                Outcome::No if !is_attacker => {
                    self.table.insert(s, (false, mv));
                    return Outcome::No;
                }
                Outcome::Unknown => {
                    unsure = true;
                    if self.nodes >= self.slice_limit {
                        break;
                    }
                }
                _ => {}
            }
        }
        if unsure {
            return Outcome::Unknown;
        }
        self.table.insert(s, (!is_attacker, Move::PASS));
        if is_attacker {
            Outcome::No
        } else {
            Outcome::Yes
        }
    }

    fn export(
        &self,
        s: OthelloState,
        seen: &mut HashSet<OthelloState>,
        rows: &mut Vec<(OthelloState, Move)>,
    ) {
        if !seen.insert(s) {
            return;
        }
        let foe = if self.attacker == Side::Black {
            s.white
        } else {
            s.black
        };
        if foe == 0 {
            return;
        }
        let mut mask = s.legal_mask();
        if mask == 0 {
            debug_assert!(!s.is_terminal());
            self.export(s.apply_move(Move::PASS), seen, rows);
            return;
        }
        if s.turn == self.attacker {
            let (won, mv) = self.table[&s];
            debug_assert!(won && s.is_legal(mv));
            rows.push((s, mv));
            self.export(s.apply_move(mv), seen, rows);
        } else {
            while mask != 0 {
                let mv = Move(mask.trailing_zeros() as u8);
                mask &= mask - 1;
                self.export(s.apply_move(mv), seen, rows);
            }
        }
    }
}

/// Independently verifiable winning strategy tree certifying a forced `+64` wipeout.
pub struct Proof {
    pub best: Move,
    choices: Vec<(OthelloState, Move)>,
}

impl Proof {
    /// Serialize attacking choices (`black_hex white_hex X|O sq`); an external verifier
    /// enumerates all legal defensive replies and forced passes independently.
    pub fn transcript(&self) -> String {
        let mut result = String::new();
        for (s, mv) in &self.choices {
            writeln!(
                &mut result,
                "{:016x} {:016x} {} {}",
                s.black,
                s.white,
                if s.turn == Side::Black { "X" } else { "O" },
                mv.0
            )
            .unwrap();
        }
        result
    }
}

/// Attempt to construct a complete forced-wipeout (`+64`) proof within `cap` proof nodes.
/// Returns `(Some(proof), nodes)` if certified, or `(None, nodes)` if refuted or budget exhausted.
pub fn prove(s: &OthelloState, ev: &PatternEval, cap: u64) -> (Option<Proof>, u64) {
    let foe = if s.turn == Side::Black {
        s.white
    } else {
        s.black
    };
    // An occupied enemy corner can never be flipped, hence +64 is mathematically impossible.
    if cap == 0 || foe == 0 || (foe & CORNERS) != 0 {
        return (None, 0);
    }
    let mut solver = Solver {
        eval: ev,
        table: HashMap::new(),
        nodes: 0,
        slice_limit: 0,
        attacker: s.turn,
    };
    let mut mask = s.legal_mask();
    if mask == 0 {
        return (None, 0);
    }
    // A solved root refutation stays false across slices, including early returns
    // that intentionally never populate the recursive memo. Unknown is not false.
    let mut pending = mask;
    let mut order = Vec::new();
    while mask != 0 {
        let mv = Move(mask.trailing_zeros() as u8);
        mask &= mask - 1;
        let nxt = s.apply_move(mv);
        order.push((-order_move_score(ev, s, mv, &nxt, 5), mv, nxt));
    }
    order.sort_by_key(|x| x.0);

    // Round-robin iterative budgets prevent spending the entire cap on one deep branch
    // when another root move admits a short forced wipeout.
    let mut budget = 256u64;
    while solver.nodes < cap {
        let before = solver.nodes;
        for &(_, mv, nxt) in &order {
            if solver.nodes >= cap {
                break;
            }
            let bit = 1u64 << mv.square();
            if pending & bit == 0 {
                continue;
            }
            solver.slice_limit = solver.nodes.saturating_add(budget).min(cap);
            let result = solver.solve(nxt);
            if result == Outcome::No {
                pending &= !bit;
            } else if result == Outcome::Yes {
                solver.table.insert(*s, (true, mv));
                let mut proof = Proof {
                    best: mv,
                    choices: Vec::new(),
                };
                solver.export(*s, &mut HashSet::new(), &mut proof.choices);
                return (Some(proof), solver.nodes);
            }
        }
        if before == solver.nodes || pending == 0 {
            break;
        }
        budget = budget.saturating_mul(4).min(cap);
    }
    (None, solver.nodes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::transform_sq;
    use crate::model::features::STAGE_STRIDE;
    use crate::model::nnue::NnueResidual;

    fn dummy_eval() -> PatternEval {
        PatternEval::new(
            vec![0i16; 2 * STAGE_STRIDE],
            vec![],
            NnueResidual::zero(32, 2),
        )
    }

    fn verify_proof_independent(root: OthelloState, proof: &Proof) {
        let att = root.turn;
        let mut choices: HashMap<OthelloState, Move> = HashMap::new();
        for line in proof.transcript().lines() {
            let parts: Vec<&str> = line.split_whitespace().collect();
            assert_eq!(parts.len(), 4);
            let black = u64::from_str_radix(parts[0], 16).unwrap();
            let white = u64::from_str_radix(parts[1], 16).unwrap();
            let turn = match parts[2] {
                "X" => Side::Black,
                "O" => Side::White,
                other => panic!("unexpected side {other}"),
            };
            let mv = Move(parts[3].parse::<u8>().unwrap());
            assert!(
                choices
                    .insert(OthelloState { black, white, turn }, mv)
                    .is_none()
            );
        }
        let mut seen = HashSet::new();
        fn dfs(
            s: OthelloState,
            att: Side,
            choices: &HashMap<OthelloState, Move>,
            seen: &mut HashSet<OthelloState>,
        ) {
            if !seen.insert(s) {
                return;
            }
            let foe = if att == Side::Black { s.white } else { s.black };
            if foe == 0 {
                return;
            }
            let mut m = s.legal_mask();
            if m == 0 {
                assert!(
                    !s.is_terminal(),
                    "terminal with enemy discs cannot prove +64"
                );
                dfs(s.apply_move(Move::PASS), att, choices, seen);
                return;
            }
            if s.turn == att {
                let &mv = choices.get(&s).expect("missing attacker choice in proof");
                assert!(s.is_legal(mv), "illegal attacker choice in proof");
                dfs(s.apply_move(mv), att, choices, seen);
            } else {
                while m != 0 {
                    let mv = Move(m.trailing_zeros() as u8);
                    m &= m - 1;
                    dfs(s.apply_move(mv), att, choices, seen);
                }
            }
        }
        dfs(root, att, &choices, &mut seen);
        assert_eq!(choices[&root], proof.best);
    }

    fn transform_state(s: OthelloState, sym: u8) -> OthelloState {
        let mut nb = 0u64;
        let mut nw = 0u64;
        for sq in 0..64u8 {
            let d = transform_sq(sq, sym);
            if (s.black >> sq) & 1 != 0 {
                nb |= 1u64 << d;
            }
            if (s.white >> sq) & 1 != 0 {
                nw |= 1u64 << d;
            }
        }
        OthelloState {
            black: nb,
            white: nw,
            turn: s.turn,
        }
    }

    #[test]
    fn attacker_only_order_replays_two_disclosed_cap_controls() {
        // Public FFO #59 and historical reachable N17. These are regressions, not a blind cohort.
        let weights =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../weights/pattern.bin");
        let ev = crate::model::weights::decode_pattern(&std::fs::read(weights).unwrap()).unwrap();
        for (s, cap) in [
            (
                OthelloState {
                    black: 0x8ccc_f080_0000_0000,
                    white: 0x2030_0f7c_7c80_0000,
                    turn: Side::Black,
                },
                8192,
            ),
            (
                OthelloState {
                    black: 0x0000_1020_4000_0000,
                    white: 0x2032_241c_38f8_0800,
                    turn: Side::White,
                },
                536,
            ),
        ] {
            let (p, visits) = prove(&s, &ev, cap);
            assert!((1..=cap).contains(&visits));
            verify_proof_independent(s, &p.expect("expected a complete bounded strategy"));
        }
    }

    #[test]
    fn rejects_immediately_when_opponent_holds_corner() {
        let ev = dummy_eval();
        let s = OthelloState {
            black: 1u64 << 28,
            white: (1u64 << 0) | (1u64 << 27),
            turn: Side::Black,
        };
        let (proof, nodes) = prove(&s, &ev, 4096);
        assert!(proof.is_none());
        assert_eq!(nodes, 0);
    }

    #[test]
    fn root_does_not_revisit_decisive_refutations_without_memo_entries() {
        // Reachable histories: a single final non-wipeout and six distinct gifts of a corner.
        let histories: &[&[u8]] = &[
            &[
                26, 20, 21, 34, 42, 43, 19, 13, 37, 45, 44, 18, 17, 9, 54, 11, 10, 41, 33, 63, 40,
                32, 53, 38, 46, 14, 1, 48, 6, 51, 55, 12, 31, 30, 15, 7, 29, 22, 25, 39, 23, 62,
                61, 52, 50, 59, 57, 49, 58, 0, 24, 47, 5, 3, 2, 56, 4, 8, 16,
            ],
            &[
                44, 43, 18, 29, 51, 34, 30, 22, 26, 38, 33, 50, 37, 32, 40, 59, 24, 53, 45, 19, 31,
                10, 52, 20, 46, 61, 25, 17, 12, 39, 41, 21, 47, 54, 42,
            ],
        ];
        let ev = dummy_eval();
        for &history in histories {
            let mut s = OthelloState::INITIAL;
            for &sq in history {
                assert!(s.is_legal(Move(sq)));
                s = s.apply_move(Move(sq));
            }
            let mut mask = s.legal_mask();
            let roots = u64::from(mask.count_ones());
            assert!(roots > 0 && s.me_opp().1 & CORNERS == 0);
            while mask != 0 {
                let mv = Move(mask.trailing_zeros() as u8);
                mask &= mask - 1;
                let child = s.apply_move(mv);
                assert!(child.me_opp().0 != 0);
                assert!(child.is_terminal() || child.legal_mask() & CORNERS != 0);
            }
            for cap in [0, 1, roots - 1, roots, roots + 1, 8192, 32768] {
                let (proof, nodes) = prove(&s, &ev, cap);
                assert!(proof.is_none());
                assert_eq!(nodes, roots.min(cap));
            }
        }
    }

    #[test]
    fn proves_wipeout_and_preserves_d4_symmetry() {
        let ev = dummy_eval();
        // Black on d4 (27), White on e4 (28): f4 (29) is the unique legal move and wipes out White.
        let s1 = OthelloState {
            black: 1u64 << 27,
            white: 1u64 << 28,
            turn: Side::Black,
        };
        for sym in 0..8u8 {
            let ts = transform_state(s1, sym);
            let (proof, nodes) = prove(&ts, &ev, 1024);
            let proof = proof.expect("expected certified wipeout across all D4 symmetries");
            assert!(nodes > 0);
            assert_eq!(proof.best.0, transform_sq(29, sym));
            verify_proof_independent(ts, &proof);
        }

        // Multiple valid wipeout moves (f3=21 diagonal and f4=29 horizontal): either certifies cleanly.
        let s2 = OthelloState {
            black: (1u64 << 27) | (1u64 << 35),
            white: 1u64 << 28,
            turn: Side::Black,
        };
        for sym in 0..8u8 {
            let ts = transform_state(s2, sym);
            let (proof, _) = prove(&ts, &ev, 1024);
            let proof = proof.expect("expected certified wipeout");
            verify_proof_independent(ts, &proof);
        }

        // Budget=0 must never prove and must return 0 nodes.
        let (none_proof, zero_nodes) = prove(&s1, &ev, 0);
        assert!(none_proof.is_none());
        assert_eq!(zero_nodes, 0);

        // Initial board cannot be wiped out in 64 nodes (must cleanly return None).
        let (init_proof, _) = prove(&OthelloState::INITIAL, &ev, 64);
        assert!(init_proof.is_none());
    }
}
