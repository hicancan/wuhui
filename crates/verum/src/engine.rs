//! Engine seat: the single entry from every host into search.

use crate::board::{Move, OthelloState};
use crate::game::{Clocks, GameRecord, Reply, Seat};
use crate::model::{self, MODEL};
use crate::search::proof::{self, Proof};
use crate::search::{Search, SearchBudget, SearchResult};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};

pub struct Engine {
    search: Search,
    /// Worker threads; the browser build always searches on one.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    threads: usize,
}

impl Engine {
    /// A fresh engine with a `tt_mb` transposition table; the first engine of the process builds
    /// the compiled-in model.
    pub fn new(tt_mb: usize, threads: usize) -> Self {
        LazyLock::force(&MODEL);
        Self {
            search: Search::new(tt_mb),
            threads,
        }
    }

    /// Search `state` within `budget`; the table persists across calls until `clear`. A `Stop`
    /// raised during the search ends it with the best move found so far.
    pub fn think(&mut self, state: &OthelloState, budget: SearchBudget) -> SearchResult<Move> {
        self.search.cancel_flag().store(false, Ordering::Relaxed);
        self.search.set_mpc(budget.mpc);
        #[cfg(not(target_arch = "wasm32"))]
        let result = self
            .search
            .search_parallel(state, budget, &MODEL, self.threads);
        #[cfg(target_arch = "wasm32")]
        let result = self.search.search(state, budget, &MODEL);
        result
    }

    /// Forget every transposition-table entry.
    pub fn clear(&mut self) {
        self.search.clear_tt();
    }

    /// The handle that stops this engine's running search from another thread.
    pub fn stopper(&self) -> Stop {
        Stop(Arc::clone(self.search.cancel_flag()))
    }

    /// Bounded probe for a certified `+64` wipeout strategy; returns the proof and nodes spent.
    pub fn prove_wipeout(&self, state: &OthelloState, node_cap: u64) -> (Option<Proof>, u64) {
        proof::prove(state, &MODEL, node_cap)
    }
}

impl Engine {
    /// Static evaluation of `state` (search depth 0) and the model stage it falls in: the anchors
    /// of Multi-ProbCut calibration.
    pub fn evaluate(&self, state: &OthelloState) -> (usize, crate::Score) {
        let (me, opp) = state.me_opp();
        (
            model::stage(state.ply()),
            MODEL.evaluate_planes(me, opp, state.ply()),
        )
    }
}

/// Ends the running search of one engine from any thread; the search answers with the best move
/// it has found. A search started later is not affected.
#[derive(Debug, Clone)]
pub struct Stop(Arc<AtomicBool>);

impl Stop {
    pub fn stop(&self) {
        self.0.store(true, Ordering::Relaxed);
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

impl Pace {
    /// The search at `empties` empty squares.
    pub fn budget(self, empties: u32) -> SearchBudget {
        match self {
            Pace::Level(level) => level_budget(level, empties),
            Pace::Depth { depth, exact } => SearchBudget::depth(if empties <= exact {
                (exact as u8).saturating_add(6)
            } else {
                depth
            }),
            Pace::Nodes(n) => SearchBudget::nodes(n),
        }
    }
}

/// The time the mover of `state`, the position after `game`, takes under `clocks`, or `None`
/// when the match has no clock: a game clock is shared out over the moves left and a per-move
/// limit is used almost whole.
pub fn clock_budget(
    game: &GameRecord,
    state: &OthelloState,
    clocks: &Clocks,
) -> Option<SearchBudget> {
    let side = state.turn;
    if clocks.control.game.is_some() {
        // The mover has solved the game once it has reported an exact value.
        let solved = (game.plies.iter().zip(game.positions()))
            .any(|(ply, pos)| pos.turn == side && ply.exact);
        let rem_ms = clocks.remaining[side as usize].as_secs_f64() * 1000.0;
        let n_legal = state.legal_mask().count_ones();
        let ms = clock_budget_ms(rem_ms, state.empty_count(), n_legal, solved);
        Some(SearchBudget::time_ms(ms))
    } else {
        (clocks.control.per_move)
            .map(|limit| SearchBudget::time_ms((limit.as_millis() as u64 * 9 / 10).max(1)))
    }
}

/// The search an engine seat at `pace` makes at `state`, the position after `game`: the clock's
/// share when there is one, otherwise the pace's.
pub fn budget(
    pace: Pace,
    game: &GameRecord,
    state: &OthelloState,
    clocks: &Clocks,
) -> SearchBudget {
    clock_budget(game, state, clocks).unwrap_or_else(|| pace.budget(state.empty_count()))
}

/// The engine as a seat: clocks and pace become a budget, the budget becomes a search.
pub struct EngineSeat {
    pub engine: Engine,
    pub pace: Pace,
}

impl EngineSeat {
    pub fn new(engine: Engine, pace: Pace) -> Self {
        Self { engine, pace }
    }

    /// Forget the previous game.
    pub fn reset(&mut self) {
        self.engine.clear();
    }
}

impl Seat for EngineSeat {
    fn play(
        &mut self,
        game: &GameRecord,
        state: &OthelloState,
        clocks: &Clocks,
    ) -> Result<Reply, String> {
        let legal = state.legal_mask();
        if clocks.control.game.is_some() && legal.count_ones() == 1 {
            return Ok(Reply::bare(Move(legal.trailing_zeros() as u8)));
        }
        let res = self
            .engine
            .think(state, budget(self.pace, game, state, clocks));
        Ok(Reply {
            mv: res.best_action,
            value: Some(res.score.clamp(-6400, 6400)),
            best: Some(res.best_action),
            exact: res.certainty == crate::Certainty::Exact,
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

/// The search of strength `level` at `empties` empty squares.
fn level_budget(level: u8, empties: u32) -> SearchBudget {
    if level == 0 {
        return SearchBudget::depth(1).without_mpc();
    }
    if level <= 10 {
        let d = if empties <= 2 * (level as u32) {
            empties as u8
        } else {
            level
        };
        return SearchBudget::depth(d).without_mpc();
    }
    if level >= 60 {
        return SearchBudget::depth((empties as u8).saturating_add(2));
    }
    let exact_e: u32 = match level {
        11..=18 => 21,
        19..=24 => 24,
        25..=29 => 27,
        30..=35 => 30,
        _ => (level as u32).saturating_sub(3).min(60),
    };
    if empties <= exact_e {
        SearchBudget::depth(empties as u8)
    } else if empties <= exact_e + 3 {
        SearchBudget::depth(empties as u8).with_max_selectivity_t(2.60)
    } else if level >= 13 && empties <= exact_e + 6 {
        SearchBudget::depth(empties as u8).with_max_selectivity_t(1.60)
    } else {
        SearchBudget::depth(level)
    }
}
