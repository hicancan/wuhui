//! Wuhui kernel: rules, evaluation and search for one Othello game. No IO.

pub mod audit;
pub mod board;
pub mod engine;
pub mod evidence;
pub mod game;
pub mod model;
mod search;

pub use board::{Move, OthelloState, Score, Side, final_score_centi};
pub use engine::Engine;
pub use evidence::{Certainty, Interval, MoveEval};
pub use model::MpcEntry;
pub use model::weights::Weights;
pub use search::proof::Proof;
pub use search::{Limit, Pruning, SearchBudget, SearchResult, Stopwatch};
