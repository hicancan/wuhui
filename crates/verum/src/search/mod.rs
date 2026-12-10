//! One recursion: iterative-deepening alpha-beta with its table, budget, exact tail and proof probe.

pub mod alphabeta;
pub mod budget;
pub mod eval;
pub mod exact;
pub mod generic;
pub mod proof;
pub mod tt;

pub use alphabeta::AlphaBetaEngine;
pub use budget::{SearchBudget, SearchResult, Stopwatch};
pub use eval::Evaluator;
pub use generic::{ActionBuf, Certainty, Game, Score};

#[cfg(test)]
mod toy_game_tests;
