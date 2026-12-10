//! What clients draw: a game, its positions, its result and clocks, and per-move regret.

use crate::{Position, Seat, VerumError};
use serde::{Deserialize, Serialize};
use verum::audit::MoveAudit;
use verum::game::{End, GameRecord, Ply, Referee};
use verum::{Move, Score, Side};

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
    /// How the game ended, once it has.
    pub result: Option<GameResult>,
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
    pub legal: Vec<Move>,
    /// The move that led here.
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
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct GameResult {
    pub end: End,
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
    pub best: Move,
    pub best_value: Score,
    pub played_value: Score,
    pub regret: Score,
    /// Both values are exact, so the regret is the true one.
    pub exact: bool,
}

impl From<MoveAudit> for AuditView {
    fn from(a: MoveAudit) -> Self {
        Self {
            ply: a.ply as u32,
            side: a.side,
            empties: a.empties,
            played: a.played,
            best: a.best,
            best_value: a.best_value,
            played_value: a.played_value,
            regret: a.regret(),
            exact: a.exact,
        }
    }
}

/// What a `.games` file holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct GamesInfo {
    pub count: u32,
    pub provenance: String,
}

/// The count and provenance of the games in a `.games` file.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn games_info(bytes: Vec<u8>) -> Result<GamesInfo, VerumError> {
    let (provenance, games) = verum::game::read(&bytes).map_err(VerumError::new)?;
    Ok(GamesInfo {
        count: games.len() as u32,
        provenance,
    })
}

pub(crate) fn positions(record: &GameRecord) -> Vec<PositionView> {
    let last = std::iter::once(None).chain(record.plies.iter().map(|p| Some(p.mv)));
    (record.positions().into_iter().zip(last))
        .map(|(s, last)| {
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
                    .map(Move)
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
        black_discs: (out.end == End::Finished)
            .then(|| out.record.black_discs())
            .flatten(),
        end: out.end,
    })
}
