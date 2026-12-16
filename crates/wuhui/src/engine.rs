//! Engine seat: the single entry from every host into search.

use crate::board::{Move, OthelloState};
use crate::game::{Clocks, GameRecord, Reply, Seat};
use crate::model::{self, MODEL};
use crate::search::proof::{self, Proof};
use crate::search::{Pruning, Search, SearchBudget, SearchResult};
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

    /// Scope this engine's work to a session or a client request.
    pub fn with_stop(mut self, stop: &Stop) -> Self {
        self.search.cancel = Arc::clone(&stop.0);
        self
    }

    /// Search `state` within `budget`; the table persists across calls until `clear`. A `Stop`
    /// raised during the search ends it with the best move found so far.
    pub fn think(&mut self, state: &OthelloState, budget: SearchBudget) -> SearchResult {
        #[cfg(not(target_arch = "wasm32"))]
        let result = self
            .search
            .search_parallel(state, budget, &MODEL, self.threads);
        #[cfg(target_arch = "wasm32")]
        let result = self.search.search(state, budget, &MODEL);
        result
    }

    pub(crate) fn stopped(&self) -> bool {
        self.search.cancel.load(Ordering::Relaxed)
    }

    /// Start a new game with no cached evaluations or move history.
    pub fn clear(&mut self) {
        self.search.clear();
    }

    /// Bounded probe for a certified `+64` wipeout strategy; returns the proof and nodes spent.
    pub fn prove_wipeout(&self, state: &OthelloState, node_cap: u64) -> (Option<Proof>, u64) {
        proof::prove(state, &MODEL, node_cap)
    }

    /// Static evaluation of `state` (search depth 0) and the model stage it falls in: the anchors
    /// of Multi-ProbCut calibration.
    pub fn evaluate(&self, state: &OthelloState) -> (usize, crate::Score) {
        (model::stage(state.ply()), MODEL.evaluate(state))
    }
}

/// A cancellation flag scoped by the caller. A closed connection must cancel
/// queued work as well as the calculation currently on the CPU.
#[derive(Debug, Clone, Default)]
pub struct Stop(Arc<AtomicBool>);

impl Stop {
    pub fn stopped(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }

    pub fn reset(&self) {
        self.0.store(false, Ordering::Relaxed);
    }

    pub fn stop(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// A seat’s intended strength, independent of the referee’s clock.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Pace {
    /// Use the full clock share. In an untimed game use level 21.
    Auto,
    /// Strength level `0..=60`: a fixed depth, solved exactly (or selectively) near the end.
    Level(u8),
    /// Fixed depth, solved exactly at `exact` empties or fewer.
    Depth { depth: u8, exact: u32 },
    /// Fixed node budget.
    Nodes(u64),
}

impl Pace {
    /// The search at `empties` empty squares.
    pub fn budget(self, empties: u32, clock_ms: Option<u64>) -> SearchBudget {
        let target = match self {
            Pace::Auto => {
                return clock_ms.map_or_else(|| level_budget(21, empties), SearchBudget::time_ms);
            }
            Pace::Level(level) => level_budget(level, empties),
            Pace::Depth { depth, exact } => SearchBudget::depth(if empties <= exact {
                empties as u8
            } else {
                depth
            }),
            Pace::Nodes(n) => SearchBudget::nodes(n),
        };
        clock_ms.map_or(target, |ms| target.within(ms))
    }
}

/// The time the mover of `state`, the position after `game`, takes under `clocks`, or `None`
/// when the match has no clock: a game clock is shared out over the moves left and a per-move
/// limit is used almost whole.
pub fn time_share_ms(game: &GameRecord, state: &OthelloState, clocks: &Clocks) -> Option<u64> {
    let side = state.turn;
    let limit = clocks.limit(side)?;
    let cap = u64::try_from(limit.as_millis()).unwrap_or(u64::MAX);
    // The same hard deadline applies when both clocks are present.
    let safe = cap - cap.div_ceil(10);
    let ms = if clocks.control.game.is_some() {
        // A pacing hint for fixed seats, never evidence about this position.
        let solved = game
            .plies
            .iter()
            .zip(game.positions())
            .any(|(ply, pos)| pos.turn == side && ply.exact);
        let rem_ms = clocks.remaining[side as usize].as_secs_f64() * 1000.0;
        clock_budget_ms(
            rem_ms,
            state.empty_count(),
            state.legal_mask().count_ones(),
            solved,
        )
        .min(safe)
    } else {
        safe
    };
    // The referee enforces the precise clock. Requests count whole, positive milliseconds.
    Some(ms.max(1))
}

/// The requested work, subject to the time left on this turn.
pub fn budget(
    pace: Pace,
    game: &GameRecord,
    state: &OthelloState,
    clocks: &Clocks,
) -> SearchBudget {
    pace.budget(state.empty_count(), time_share_ms(game, state, clocks))
}

/// The engine as a seat: clocks and pace become a budget, the budget becomes a search.
pub struct EngineSeat {
    pub engine: Engine,
    pub pace: Pace,
    nodes: u64,
}

impl EngineSeat {
    pub fn new(engine: Engine, pace: Pace) -> Self {
        Self {
            engine,
            pace,
            nodes: 0,
        }
    }

    /// Forget the previous game.
    pub fn reset(&mut self) {
        self.engine.clear();
        self.nodes = 0;
    }
}

impl Seat for EngineSeat {
    fn nodes(&self) -> Option<u64> {
        Some(self.nodes)
    }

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
        self.nodes += res.nodes;
        Ok(Reply {
            mv: res.best_action,
            value: Some(res.score.clamp(-6400, 6400)),
            best: Some(res.best_action),
            exact: res.interval.exact(),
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
        return SearchBudget::depth(1).with_pruning(Pruning::Full);
    }
    if level <= 10 {
        let d = if empties <= 2 * (level as u32) {
            empties as u8
        } else {
            level
        };
        return SearchBudget::depth(d).with_pruning(Pruning::Full);
    }
    if level >= 60 {
        return SearchBudget::depth(empties as u8);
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
        SearchBudget::depth(empties as u8).with_pruning(Pruning::Capped { sigma: 2.60 })
    } else if level >= 13 && empties <= exact_e + 6 {
        SearchBudget::depth(empties as u8).with_pruning(Pruning::Capped { sigma: 1.60 })
    } else {
        SearchBudget::depth(level)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Side, game::TimeControl};
    use std::time::Duration;

    #[test]
    fn a_clock_can_only_reduce_the_seats_work() {
        let p = OthelloState::INITIAL;
        let mut engine = Engine::new(2, 1);
        for level in [1, 4, 8] {
            let pace = Pace::Level(level);
            let timed = pace.budget(60, Some(5000));
            let plain = pace.budget(60, None);
            assert_eq!(timed.limit.depth(), Some(level));
            assert_eq!(timed.pruning, plain.pruning);
            let a = engine.think(&p, plain);
            engine.clear();
            let b = engine.think(&p, timed);
            assert_eq!(
                (a.best_action, a.score, a.nodes, a.depth),
                (b.best_action, b.score, b.nodes, level)
            );
            engine.clear();
        }
        let b = Pace::Nodes(37).budget(60, Some(25)).within(80);
        assert_eq!(b.limit.time_ms(), Some(25));
        assert!(engine.think(&p, b).nodes <= 37);
        assert_eq!(Pace::Auto.budget(60, Some(7)), SearchBudget::time_ms(7));
        assert_eq!(
            Pace::Auto.budget(60, None),
            Pace::Level(21).budget(60, None)
        );
    }

    #[test]
    fn pacing_obeys_both_clocks_and_never_spends_time_twice() {
        let control = TimeControl {
            game: Some(Duration::from_secs(120)),
            per_move: Some(Duration::from_millis(100)),
            increment: Duration::ZERO,
        };
        let clocks = Clocks::new(control);
        let p = OthelloState::INITIAL;
        let g = GameRecord::new(p);
        let later = clocks.during(Side::Black, Duration::from_millis(60));
        assert_eq!(time_share_ms(&g, &p, &later), Some(36));
        assert_eq!(clocks.limit(Side::Black), Some(Duration::from_millis(100)));
        let short = Clocks::new(TimeControl {
            game: Some(Duration::from_millis(9)),
            ..control
        });
        assert_eq!(time_share_ms(&g, &p, &short), Some(8));
    }
}
