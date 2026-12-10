//! Per-move regret: the value each played move gave away against the best move, under a budget.
//!
//! The value of the played move is the negated value of the position it leads to; the best value
//! is the larger of the root search value and the played move's value, so regret is never
//! negative and is exactly zero for a move the budget cannot tell apart from the best. When the
//! budget reaches the end of the game both values are exact and the regret is the true one.

use crate::Score;
use crate::board::{Move, OthelloState, Side, final_score_centi};
use crate::engine::Engine;
use crate::game::GameRecord;
use crate::search::SearchBudget;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MoveAudit {
    /// Index of the ply in the record.
    pub ply: usize,
    pub side: Side,
    pub empties: u32,
    pub played: Move,
    pub best: Move,
    /// Mover's view, centi-discs.
    pub best_value: Score,
    pub played_value: Score,
    /// Both values are exact.
    pub exact: bool,
}

impl MoveAudit {
    /// Centi-discs given away by the played move.
    pub const fn regret(&self) -> Score {
        self.best_value - self.played_value
    }
}

/// Audit every move of `game` that had a choice (passes and forced moves cannot lose value).
pub fn audit(engine: &mut Engine, game: &GameRecord, budget: SearchBudget) -> Vec<MoveAudit> {
    (0..game.plies.len())
        .filter_map(|ply| audit_ply(engine, game, ply, budget))
        .collect()
}

/// Audit ply `ply` of `game` alone, `None` when its mover had no choice: a host can audit a game
/// one move at a time.
pub fn audit_ply(
    engine: &mut Engine,
    game: &GameRecord,
    ply: usize,
    budget: SearchBudget,
) -> Option<MoveAudit> {
    let pos = game.positions()[ply];
    (pos.legal_mask().count_ones() > 1)
        .then(|| audit_move(engine, ply, &pos, game.plies[ply].mv, budget))
}

fn audit_move(
    engine: &mut Engine,
    ply: usize,
    pos: &OthelloState,
    played: Move,
    budget: SearchBudget,
) -> MoveAudit {
    let root = engine.think(pos, budget);
    let root_exact = root.certainty == crate::Certainty::Exact;
    let (played_value, played_exact) = if played == root.best_action {
        (root.score, root_exact)
    } else {
        value_after(engine, pos, played, budget)
    };
    let (best, best_value) = if played_value > root.score {
        (played, played_value)
    } else {
        (root.best_action, root.score)
    };
    MoveAudit {
        ply,
        side: pos.turn,
        empties: pos.empty_count(),
        played,
        best,
        best_value,
        played_value,
        exact: root_exact && played_exact,
    }
}

/// Value of playing `mv` at `pos`, from the mover's view.
fn value_after(
    engine: &mut Engine,
    pos: &OthelloState,
    mv: Move,
    budget: SearchBudget,
) -> (Score, bool) {
    let next = pos.apply_move(mv);
    if next.is_terminal() {
        let (me, opp) = next.me_opp();
        return (-final_score_centi(me, opp), true);
    }
    // The opponent passes when it has no move: the mover moves again.
    let (state, sign) = if next.legal_mask() == 0 {
        (next.apply_move(Move::PASS), 1)
    } else {
        (next, -1)
    };
    let r = engine.think(&state, budget);
    (sign * r.score, r.certainty == crate::Certainty::Exact)
}

/// Regret totals per side, split into the exact zone and the rest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Totals {
    /// Centi-discs, indexed by `[side][exact]`.
    pub regret: [[i64; 2]; 2],
    /// Audited moves, indexed by `[side][exact]`.
    pub moves: [[u32; 2]; 2],
}

impl Totals {
    pub fn add(&mut self, audits: &[MoveAudit]) {
        for a in audits {
            let (s, e) = (a.side as usize, usize::from(a.exact));
            self.regret[s][e] += i64::from(a.regret());
            self.moves[s][e] += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::Ply;

    #[test]
    fn exact_regret_is_zero_for_best_moves_and_positive_for_a_blunder() {
        let mut e = Engine::new(16, 1);
        // A 14-empty start reached by shallow self-play, then played out exactly.
        let mut pos = OthelloState::INITIAL;
        while pos.empty_count() > 14 || pos.legal_mask().count_ones() < 2 {
            let mv = if pos.legal_mask() == 0 {
                Move::PASS
            } else {
                e.think(&pos, SearchBudget::depth(2)).best_action
            };
            pos = pos.apply_move(mv);
        }
        let start = pos;
        let exact = SearchBudget::depth(64);
        let mut game = GameRecord::new(start);
        while !pos.is_terminal() {
            let mv = if pos.legal_mask() == 0 {
                Move::PASS
            } else {
                e.think(&pos, exact).best_action
            };
            game.plies.push(Ply::bare(mv));
            pos = pos.apply_move(mv);
        }

        let audits = audit(&mut e, &game, SearchBudget::depth(16));
        assert!(!audits.is_empty());
        for a in &audits {
            assert!(a.exact, "{a:?}");
            assert_eq!(a.regret(), 0, "{a:?}");
        }

        // The first move replaced by the worst legal alternative.
        let worst = (0..64u8)
            .map(Move)
            .filter(|&m| start.is_legal(m))
            .min_by_key(|&m| value_after(&mut e, &start, m, exact).0)
            .unwrap();
        let blunder = GameRecord::from_moves(start, &[worst]).unwrap();
        let a = audit(&mut e, &blunder, SearchBudget::depth(16));
        assert_eq!(a.len(), 1);
        assert!(a[0].exact);
        assert!(a[0].regret() > 0, "{:?}", a[0]);
        assert_eq!(a[0].best_value, audits[0].best_value);
        assert_eq!(
            audit_ply(&mut e, &blunder, 0, SearchBudget::depth(16)),
            Some(a[0])
        );

        let mut totals = Totals::default();
        totals.add(&a);
        totals.add(&audits);
        let s = start.turn as usize;
        assert_eq!(totals.regret[s][1], i64::from(a[0].regret()));
        assert_eq!(totals.regret[s][0] + totals.regret[1 - s][0], 0);
    }
}
