//! The app contract: what every Verum client (web, Android, Windows) calls. Every rule and every
//! decision of a game lives here or in the kernel; a client renders what it is given and does the
//! IO it is asked for (a background thread for `Engine::think`, a WebSocket for remote seats,
//! files for `.games`).
//!
//! Written once in Rust: the web reaches it through `verum-wasm`, Kotlin and C# through UniFFI
//! (the `uniffi` feature).

mod engine;
#[cfg(feature = "uniffi")]
mod ffi;
mod r#match;
mod seat;
mod series;
#[cfg(test)]
mod tests;
mod view;

pub use engine::{Analysis, Engine, read_reply};
pub use r#match::{Match, Start, Turn};
pub use seat::{Level, Seat};
pub use series::{Series, SeriesGame, SeriesView};
pub use view::{AuditView, ClockView, GameResult, GameView, GamesInfo, PositionView, games_info};

/// A position, written as its board text wherever it leaves Rust.
pub type Position = verum::OthelloState;
/// A move's evaluation in an engine's analysis.
pub type MoveEval = verum::MoveEval<verum::Move>;

#[cfg(feature = "uniffi")]
uniffi::setup_scaffolding!();

/// Why the app refused a call; the game or engine is left as it was.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Error), uniffi(flat_error))]
pub enum VerumError {
    Rejected { reason: String },
}

impl VerumError {
    pub(crate) fn new(reason: impl Into<String>) -> Self {
        Self::Rejected {
            reason: reason.into(),
        }
    }
}

impl std::fmt::Display for VerumError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Rejected { reason } => f.write_str(reason),
        }
    }
}

impl std::error::Error for VerumError {}

/// The public XOT openings (`bench/xot.txt`), every series and XOT start plays from them.
pub(crate) fn xot() -> &'static [verum::game::GameRecord] {
    static XOT: std::sync::LazyLock<Vec<verum::game::GameRecord>> =
        std::sync::LazyLock::new(|| {
            verum::game::openings(include_str!("../../../bench/xot.txt"))
                .expect("bench/xot.txt is legal")
        });
    &XOT
}

/// How many XOT openings there are.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn xot_count() -> u32 {
    xot().len() as u32
}

/// A move as players write it: `f5`, or `pass`.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn move_name(mv: verum::Move) -> String {
    mv.to_algebraic()
}
