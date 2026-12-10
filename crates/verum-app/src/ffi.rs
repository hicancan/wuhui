//! The kernel types a client holds, as UniFFI sees them. Each mirrors the kernel definition and
//! the compiler checks the mirror; a position crosses as its board text, a move as its square
//! (`row * 8 + col`, 64 for a pass).

use crate::{MoveEval, Position, VerumError};
use std::time::Duration;
use verum::game::{End, GameScore, Ply, Reply, TimeControl};
use verum::{Certainty, Move, SearchBudget, Side};

uniffi::custom_type!(Move, u8, {
    remote,
    lower: |mv| mv.0,
    try_lift: |square| {
        if square <= Move::PASS.0 {
            Ok(Move(square))
        } else {
            Err(VerumError::new(format!("there is no square {square}")).into())
        }
    },
});

uniffi::custom_type!(Position, String, {
    remote,
    lower: |position| position.to_edax_string(),
    try_lift: |text| {
        Position::from_edax_string(&text)
            .ok_or_else(|| VerumError::new(format!("not a board: {text:?}")).into())
    },
});

#[uniffi::remote(Enum)]
pub enum Side {
    Black,
    White,
}

#[uniffi::remote(Enum)]
pub enum Certainty {
    Heuristic,
    Exact,
}

#[uniffi::remote(Record)]
pub struct SearchBudget {
    pub max_time_ms: Option<u64>,
    pub max_nodes: Option<u64>,
    pub max_depth: Option<u8>,
    pub analyze_all_moves: bool,
    pub max_selectivity_t: Option<f32>,
    pub mpc: bool,
}

#[uniffi::remote(Record)]
pub struct MoveEval {
    pub action: Move,
    pub score: i32,
    pub certainty: Certainty,
}

#[uniffi::remote(Record)]
pub struct Reply {
    pub mv: Move,
    pub value: Option<i32>,
    pub best: Option<Move>,
    pub exact: bool,
}

#[uniffi::remote(Record)]
pub struct Ply {
    pub mv: Move,
    pub value: Option<i32>,
    pub best: Option<Move>,
    pub exact: bool,
    pub time_ms: Option<u32>,
}

#[uniffi::remote(Record)]
pub struct TimeControl {
    pub game: Option<Duration>,
    pub increment: Duration,
    pub per_move: Option<Duration>,
}

#[uniffi::remote(Enum)]
pub enum End {
    Finished,
    Illegal { side: Side, mv: Move },
    TimeForfeit { side: Side },
    SeatFailure { side: Side, reason: String },
}

#[uniffi::remote(Record)]
pub struct GameScore {
    pub points: f64,
    pub discs: Option<i32>,
}
