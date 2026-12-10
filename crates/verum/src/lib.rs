//! Verum kernel: rules, evaluation and search for one Othello game. No IO.

pub mod audit;
pub mod board;
pub mod engine;
pub mod game;
pub mod model;
pub mod search;

pub use board::{Move, Othello, OthelloState, Side, final_score_centi};
pub use engine::Engine;
pub use model::{PatternEval, decode_pattern};
pub use search::{
    ActionBuf, Certainty, Evaluator, Game, Score, SearchBudget, SearchResult, Stopwatch,
};
