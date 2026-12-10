//! What a search is asked (budget) and what it answers (result), plus the clock both share.

use crate::board::Score;
use serde::{Deserialize, Serialize};

/// Whether a score is a proved game-theoretic bound or a heuristic estimate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Certainty {
    Heuristic,
    Exact,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SearchBudget {
    /// Wall-clock time budget in milliseconds.
    pub max_time_ms: Option<u64>,
    /// Maximum node count.
    pub max_nodes: Option<u64>,
    /// Maximum iterative deepening depth.
    pub max_depth: Option<u8>,
    /// When true, also compute accurate scores for every legal root action.
    pub analyze_all_moves: bool,
    /// Optional upper cap on MPC selectivity `t_sigma` for fixed-level selective endgame solving
    /// (when `Some(t)`, the endgame ladder stops at `t` instead of appending a full-width exact pass).
    #[serde(default)]
    pub max_selectivity_t: Option<f32>,
    /// Multi-ProbCut forward pruning; off, every search is full width.
    #[serde(default = "enabled")]
    pub mpc: bool,
}

fn enabled() -> bool {
    true
}

impl Default for SearchBudget {
    fn default() -> Self {
        Self {
            max_time_ms: Some(1000),
            max_nodes: None,
            max_depth: None,
            analyze_all_moves: true,
            max_selectivity_t: None,
            mpc: true,
        }
    }
}

impl SearchBudget {
    pub fn time_ms(ms: u64) -> Self {
        Self {
            max_time_ms: Some(ms),
            max_nodes: None,
            max_depth: None,
            analyze_all_moves: false,
            max_selectivity_t: None,
            mpc: true,
        }
    }

    pub fn nodes(n: u64) -> Self {
        Self {
            max_time_ms: None,
            max_nodes: Some(n),
            max_depth: None,
            analyze_all_moves: false,
            max_selectivity_t: None,
            mpc: true,
        }
    }

    pub fn depth(d: u8) -> Self {
        Self {
            max_time_ms: None,
            max_nodes: None,
            max_depth: Some(d),
            analyze_all_moves: false,
            max_selectivity_t: None,
            mpc: true,
        }
    }

    pub fn with_analysis(mut self) -> Self {
        self.analyze_all_moves = true;
        self
    }

    pub fn with_max_selectivity_t(mut self, t: f32) -> Self {
        self.max_selectivity_t = Some(t);
        self
    }

    pub fn without_mpc(mut self) -> Self {
        self.mpc = false;
        self
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MoveEval<A> {
    pub action: A,
    pub score: Score,
    pub certainty: Certainty,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchResult<A> {
    pub best_action: A,
    pub score: Score,
    pub certainty: Certainty,
    pub depth: u8,
    pub nodes: u64,
    pub elapsed_ms: f64,
    pub pv: Vec<A>,
    pub move_evals: Vec<MoveEval<A>>,
}

/// Cross-platform monotonic-ish clock in milliseconds (safe on native & wasm32).
#[derive(Debug, Clone, Copy)]
pub struct Stopwatch {
    #[cfg(not(target_arch = "wasm32"))]
    start: std::time::Instant,
    #[cfg(target_arch = "wasm32")]
    start_ms: f64,
}

impl Stopwatch {
    #[inline]
    pub fn start_new() -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        {
            Self {
                start: std::time::Instant::now(),
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            Self {
                start_ms: js_sys::Date::now(),
            }
        }
    }

    #[inline]
    pub fn elapsed_ms(&self) -> f64 {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.start.elapsed().as_secs_f64() * 1000.0
        }
        #[cfg(target_arch = "wasm32")]
        {
            (js_sys::Date::now() - self.start_ms).max(0.0)
        }
    }
}
