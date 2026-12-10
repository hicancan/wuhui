//! Engine seat: the single entry from every host into search.

use crate::board::{Move, Othello, OthelloState};
use crate::model::PatternEval;
use crate::search::proof::{self, Proof};
use crate::search::{AlphaBetaEngine, SearchBudget, SearchResult};
use std::sync::Arc;

pub struct Engine {
    search: AlphaBetaEngine<Othello>,
    eval: Arc<PatternEval>,
    /// Worker threads; the browser build always searches on one.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    threads: usize,
}

impl Engine {
    /// A fresh engine with a `tt_mb` transposition table and Multi-ProbCut enabled.
    pub fn new(eval: Arc<PatternEval>, tt_mb: usize, threads: usize) -> Self {
        Self {
            search: AlphaBetaEngine::new(tt_mb),
            eval,
            threads,
        }
    }

    /// Search `state` within `budget`; the table persists across calls until `clear`.
    pub fn think(&mut self, state: &OthelloState, budget: SearchBudget) -> SearchResult<Move> {
        #[cfg(not(target_arch = "wasm32"))]
        let result = self
            .search
            .search_parallel(state, budget, self.eval.as_ref(), self.threads);
        #[cfg(target_arch = "wasm32")]
        let result = self.search.search(state, budget, self.eval.as_ref());
        result
    }

    /// Forget every transposition-table entry.
    pub fn clear(&mut self) {
        self.search.clear_tt();
    }

    /// Enable or disable Multi-ProbCut forward pruning for subsequent searches.
    pub fn set_mpc(&mut self, enabled: bool) {
        self.search.set_mpc(enabled);
    }

    /// Bounded probe for a certified `+64` wipeout strategy; returns the proof and nodes spent.
    pub fn prove_wipeout(&self, state: &OthelloState, node_cap: u64) -> (Option<Proof>, u64) {
        proof::prove(state, self.eval.as_ref(), node_cap)
    }
}

impl Engine {
    /// Static evaluation of `state` (search depth 0) and the model stage it falls in: the anchors
    /// of Multi-ProbCut calibration.
    pub fn evaluate(&self, state: &OthelloState) -> (usize, crate::Score) {
        let (me, opp) = state.me_opp();
        (
            self.eval.stage_for_ply(state.ply()),
            self.eval.evaluate_planes(me, opp, state.ply()),
        )
    }
}

/// How an engine seat sizes its search when the match gives it no clock.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Pace {
    /// Strength level `0..=60`: a fixed depth, solved exactly (or selectively) near the end.
    Level(u8),
    /// Fixed depth, solved exactly at `exact` empties or fewer.
    Depth { depth: u8, exact: u32 },
    /// Fixed node budget.
    Nodes(u64),
}

/// The engine as a seat: clocks and pace become a budget, the budget becomes a search.
pub struct EngineSeat {
    pub engine: Engine,
    pub pace: Pace,
    /// Per side: the clocked search has already solved the game exactly.
    solved: [bool; 2],
}

impl EngineSeat {
    pub fn new(engine: Engine, pace: Pace) -> Self {
        Self {
            engine,
            pace,
            solved: [false; 2],
        }
    }

    /// Forget the previous game: table and clock memory.
    pub fn reset(&mut self) {
        self.engine.clear();
        self.solved = [false; 2];
    }
}

impl crate::game::Seat for EngineSeat {
    fn play(
        &mut self,
        _game: &crate::game::GameRecord,
        state: &OthelloState,
        clocks: &crate::game::Clocks,
    ) -> Result<crate::game::Reply, String> {
        let side = state.turn as usize;
        let legal = state.legal_mask();
        let empties = state.empty_count();
        let (mpc, budget) = if clocks.control.game.is_some() {
            if legal.count_ones() == 1 {
                return Ok(crate::game::Reply::bare(Move(legal.trailing_zeros() as u8)));
            }
            let rem_ms = clocks.remaining[side].as_secs_f64() * 1000.0;
            let ms = clock_budget_ms(rem_ms, empties, legal.count_ones(), self.solved[side]);
            (true, SearchBudget::time_ms(ms))
        } else if let Some(limit) = clocks.control.per_move {
            (
                true,
                SearchBudget::time_ms((limit.as_millis() as u64 * 9 / 10).max(1)),
            )
        } else {
            match self.pace {
                Pace::Level(level) => level_budget(level, empties),
                Pace::Depth { depth, exact } => {
                    let d = if empties <= exact {
                        (exact as u8).saturating_add(6)
                    } else {
                        depth
                    };
                    (true, SearchBudget::depth(d))
                }
                Pace::Nodes(n) => (true, SearchBudget::nodes(n)),
            }
        };
        self.engine.set_mpc(mpc);
        let res = self.engine.think(state, budget);
        let exact = res.certainty == crate::Certainty::Exact;
        if clocks.control.game.is_some() && exact {
            self.solved[side] = true;
        }
        Ok(crate::game::Reply {
            mv: res.best_action,
            value: Some(res.score.clamp(-6400, 6400)),
            best: Some(res.best_action),
            exact,
        })
    }
}

/// Time for one move from `rem_ms` left on the mover's game clock.
fn clock_budget_ms(rem_ms: f64, empties: u32, n_legal: u32, solved_exact: bool) -> u64 {
    if n_legal <= 1 {
        return 15;
    }
    let avail = (rem_ms - 120.0).max(25.0);
    if solved_exact {
        return (avail * 0.25).clamp(25.0, 400.0) as u64;
    }
    if (21..=27).contains(&empties) {
        return (avail * 0.46).clamp(30.0, 3400.0) as u64;
    }
    let rem_my_moves = ((empties as f64 - 21.0).max(0.0) / 2.0 + 1.5).max(2.2);
    (avail / rem_my_moves).min(avail * 0.30).max(25.0) as u64
}

/// Multi-ProbCut switch and budget of strength `level` at `empties` empty squares.
fn level_budget(level: u8, empties: u32) -> (bool, SearchBudget) {
    if level == 0 {
        return (false, SearchBudget::depth(1));
    }
    if level <= 10 {
        let d = if empties <= 2 * (level as u32) {
            empties as u8
        } else {
            level
        };
        return (false, SearchBudget::depth(d));
    }
    if level >= 60 {
        return (true, SearchBudget::depth((empties as u8).saturating_add(2)));
    }
    let exact_e: u32 = match level {
        11..=18 => 21,
        19..=24 => 24,
        25..=29 => 27,
        30..=35 => 30,
        _ => (level as u32).saturating_sub(3).min(60),
    };
    if empties <= exact_e {
        (true, SearchBudget::depth(empties as u8))
    } else if empties <= exact_e + 3 {
        (
            true,
            SearchBudget::depth(empties as u8).with_max_selectivity_t(2.60),
        )
    } else if level >= 13 && empties <= exact_e + 6 {
        (
            true,
            SearchBudget::depth(empties as u8).with_max_selectivity_t(1.60),
        )
    } else {
        (true, SearchBudget::depth(level))
    }
}
