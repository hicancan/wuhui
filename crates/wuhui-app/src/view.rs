//! What clients draw: a game, its positions, its result and clocks, and per-move regret.

use crate::{Position, Seat};
use serde::{Deserialize, Serialize};
use wuhui::audit::MoveAudit;
use wuhui::game::{Forfeit, GameRecord, Ply, Referee};
use wuhui::{Interval, Move, Score, Side};

/// A game for rendering: `positions[i]` is the position before `plies[i]`, then the position
/// after the last ply.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct GameView {
    pub positions: Vec<PositionView>,
    pub plies: Vec<Ply>,
    pub black: Seat,
    pub white: Seat,
    /// The game clocks, when the time control has them.
    pub clocks: Option<ClockView>,
    pub undo_at: Option<u32>,
    /// How the game ended, once it has.
    pub result: Option<GameResult>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Placement {
    pub mv: Move,
    /// Number of opposing discs turned by this legal placement.
    pub flips: u8,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PositionView {
    /// The position itself, to hand back to `Engine::think`.
    pub position: Position,
    /// 64 cells row by row from a1 (index `row * 8 + col`, a move's square): 1 black, -1 white,
    /// 0 empty.
    pub cells: Vec<i8>,
    pub turn: Side,
    pub black_count: u32,
    pub white_count: u32,
    pub empties: u32,
    /// The squares the mover may play; none when it must pass or the game is over.
    pub legal: Vec<Placement>,
    /// Last disc placed on the board. A forced pass leaves that disc in place.
    pub last: Option<Move>,
    pub terminal: bool,
}

/// Remaining game time per side, as of the view; `running` is the side whose clock runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ClockView {
    pub black_ms: u64,
    pub white_ms: u64,
    pub running: Option<Side>,
    pub limit_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct GameResult {
    pub forfeit: Option<Forfeit>,
    /// 1 when Black won, 1/2 for a draw, 0 when White won; whoever broke a rule lost.
    pub black_points: f64,
    /// The final disc difference from Black's view, when the board reached its end.
    pub black_discs: Option<i32>,
}

/// The regret of one move: what it gave away against the best move, mover's view, centi-discs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct AuditView {
    /// Index of the ply in the game.
    pub ply: u32,
    pub side: Side,
    pub empties: u32,
    pub played: Move,
    pub best: Option<Move>,
    pub best_proved: bool,
    pub lost_lead: bool,
    pub best_value: Score,
    pub played_value: Score,
    pub regret: Score,
    pub before: Interval,
    pub after: Interval,
    pub loss: Interval,
}

impl From<MoveAudit> for AuditView {
    fn from(a: MoveAudit) -> Self {
        let assessment = a.assess();
        Self {
            ply: a.ply as u32,
            side: a.side,
            empties: a.empties,
            played: a.played,
            best: assessment.best,
            best_proved: assessment.best_proved,
            lost_lead: a.before.lower > 0 && a.after.upper < 0,
            best_value: assessment.value,
            played_value: assessment.played_value,
            regret: a.regret(),
            before: a.before,
            after: a.after,
            loss: a.loss,
        }
    }
}

pub(crate) fn positions(record: &GameRecord) -> Vec<PositionView> {
    let mut last = None;
    record
        .positions()
        .into_iter()
        .enumerate()
        .map(|(i, s)| {
            if i > 0 && record.plies[i - 1].mv != Move::PASS {
                last = Some(record.plies[i - 1].mv);
            }
            let (me, opp) = s.me_opp();
            let (black_count, white_count) = s.disc_counts();
            let legal = s.legal_mask();
            PositionView {
                position: s,
                cells: s.to_grid().into_iter().flatten().collect(),
                turn: s.turn,
                black_count,
                white_count,
                empties: s.empty_count(),
                legal: (0..64u8)
                    .filter(|&sq| legal >> sq & 1 != 0)
                    .map(|sq| Placement {
                        mv: Move(sq),
                        flips: wuhui::board::flips_bb_legal(me, opp, sq).count_ones() as u8,
                    })
                    .collect(),
                last,
                terminal: s.is_terminal(),
            }
        })
        .collect()
}

pub(crate) fn result(referee: &Referee) -> Option<GameResult> {
    referee.outcome().map(|out| GameResult {
        black_points: out.black_points(),
        black_discs: out.record.black_discs(),
        forfeit: out.record.forfeit().cloned(),
    })
}
