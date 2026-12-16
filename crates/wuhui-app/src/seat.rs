//! Who sits in a colour's seat.

use serde::{Deserialize, Serialize};
use wuhui::{Side, engine::Pace};

/// A new practice table before this device has chosen its own seats.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn practice_seat(side: Side) -> Seat {
    match side {
        Side::Black => Seat::Human,
        Side::White => Seat::Wuhui {
            level: Level::Expert,
        },
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Seat {
    /// A person playing on this device.
    Human,
    /// The engine on this device at a named strength.
    Wuhui { level: Level },
    /// Anything that speaks `docs/protocol.md` at `url`; the client owns the WebSocket.
    Remote { url: String },
}

/// The on-device engine's strengths, each a kernel `Pace::Level`: a fixed midgame depth and an
/// exact (or selective) solve near the end, so a level plays the same moves on every device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// Level 1: one ply ahead, exact at 2 empties.
    Novice,
    /// Level 4: 4 plies, exact at 8 empties.
    Casual,
    /// Level 8: 8 plies, exact at 16 empties.
    Club,
    /// Level 14: 14 plies with Multi-ProbCut, exact at 21 empties.
    Expert,
    /// Level 21: 21 plies with Multi-ProbCut, exact at 24 empties.
    Master,
}

impl Level {
    pub const fn pace(self) -> Pace {
        Pace::Level(match self {
            Self::Novice => 1,
            Self::Casual => 4,
            Self::Club => 8,
            Self::Expert => 14,
            Self::Master => 21,
        })
    }
}

/// A historical credit cannot reconnect a remote seat or leak its URL.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Player {
    Human,
    Wuhui { level: Level },
    Remote,
}

impl Seat {
    pub(crate) fn player(&self) -> Player {
        match self {
            Self::Human => Player::Human,
            Self::Wuhui { level } => Player::Wuhui { level: *level },
            Self::Remote { .. } => Player::Remote,
        }
    }
}
