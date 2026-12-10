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
