//! The kernel types a client holds, as UniFFI sees them. Each mirrors the kernel definition and
//! the compiler checks the mirror; a position crosses as its board text, a move as its square
//! (`row * 8 + col`, 64 for a pass).

use crate::{LossSummary, MoveEval, Position, WuhuiError};
use std::time::Duration;
use wuhui::game::{Assessment, Fault, Forfeit, GameScore, Ply, Reply, ScoreRange, TimeControl};
use wuhui::{Interval, Limit, Move, Pruning, SearchBudget, Side};

uniffi::custom_type!(Move, u8, {
    remote,
    lower: |mv| mv.0,
    try_lift: |square| {
        if square <= Move::PASS.0 {
            Ok(Move(square))
        } else {
            Err(WuhuiError::new(format!("there is no square {square}")).into())
        }
    },
});

uniffi::custom_type!(Position, String, {
    remote,
    lower: |position| position.to_edax_string(),
    try_lift: |text| {
        Position::from_edax_string(&text)
            .ok_or_else(|| WuhuiError::new(format!("not a board: {text:?}")).into())
    },
});

#[uniffi::remote(Enum)]
pub enum Side {
    Black,
    White,
}

#[uniffi::remote(Record)]
pub struct LossSummary {
    pub side: Side,
    pub checked: u32,
    pub proved: u32,
    pub mistakes: u32,
    pub cents: i64,
    pub proved_cents: i64,
    pub lower: i64,
    pub upper: i64,
}

#[uniffi::remote(Record)]
pub struct Interval {
    pub lower: i32,
    pub upper: i32,
}

#[uniffi::remote(Enum)]
pub enum Limit {
    Time {
        ms: u64,
    },
    Nodes {
        count: u64,
        clock_ms: Option<u64>,
    },
    Depth {
        placements: u8,
        clock_ms: Option<u64>,
    },
}

#[uniffi::remote(Enum)]
pub enum Pruning {
    Full,
    Adaptive,
    Capped { sigma: f32 },
}

#[uniffi::remote(Record)]
pub struct SearchBudget {
    pub limit: Limit,
    pub pruning: Pruning,
    pub analyze_all_moves: bool,
}

#[uniffi::remote(Record)]
pub struct MoveEval {
    pub action: Move,
    pub score: Option<i32>,
    pub depth: Option<u8>,
    pub interval: Interval,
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
pub enum Fault {
    Illegal { mv: Move },
    Timeout,
    SeatFailure { reason: String },
}

#[uniffi::remote(Record)]
pub struct Forfeit {
    pub side: Side,
    pub cause: Fault,
    pub time_ms: u32,
}

#[uniffi::remote(Enum)]
pub enum Assessment {
    Playing,
    OnePair,
    Stopped,
    Forfeits,
    Uncertain,
    First,
    Second,
}

#[uniffi::remote(Record)]
pub struct ScoreRange {
    pub low: f64,
    pub high: f64,
}

#[uniffi::remote(Record)]
pub struct GameScore {
    pub points: f64,
    pub discs: Option<i32>,
}
