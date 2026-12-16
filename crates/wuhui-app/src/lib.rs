//! The app contract: what every Wuhui client (web, Android, Windows) calls. Every rule and every
//! decision of a game lives here or in the kernel; a client renders what it is given and does the
//! IO it is asked for (a background thread for `Engine::think`, a WebSocket for remote seats,
//! files for `.games`).
//!
//! Written once in Rust: the web reaches it through `wuhui-wasm`, Kotlin and C# through UniFFI
//! (the `uniffi` feature).

mod archive;
mod engine;
#[cfg(feature = "uniffi")]
mod ffi;
mod r#match;
mod seat;
mod series;
mod study;
#[cfg(test)]
mod tests;
mod view;

pub use engine::{Analysis, Engine, HigherEstimate, accepts_pong, ping, read_reply};
pub use r#match::{Match, Start, Turn};
pub use seat::{Level, Player, Seat, practice_seat};
pub use series::{
    PairScore, Series, SeriesGame, SeriesOptions, SeriesPlan, SeriesView, series_options,
};
pub use study::{Comparison, LineView, SavedLine, Study, StudyAction, StudyView};
pub use view::{AuditView, ClockView, GameResult, GameView, Placement, PositionView};

/// A position, written as its board text wherever it leaves Rust.
pub type Position = wuhui::OthelloState;
pub use wuhui::MoveEval;
pub use wuhui::audit::LossSummary;

#[cfg(feature = "uniffi")]
uniffi::setup_scaffolding!();

/// Why the app refused a call; the game or engine is left as it was.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Error), uniffi(flat_error))]
pub enum WuhuiError {
    Rejected { reason: String },
}

impl WuhuiError {
    pub(crate) fn new(reason: impl Into<String>) -> Self {
        Self::Rejected {
            reason: reason.into(),
        }
    }
}

impl std::fmt::Display for WuhuiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Rejected { reason } => f.write_str(reason),
        }
    }
}

impl std::error::Error for WuhuiError {}

/// The public XOT openings (`bench/xot.txt`), every series and XOT start plays from them.
pub(crate) fn xot() -> &'static [wuhui::game::GameRecord] {
    static XOT: std::sync::LazyLock<Vec<wuhui::game::GameRecord>> =
        std::sync::LazyLock::new(|| {
            wuhui::game::openings(include_str!("../../../bench/xot.txt"))
                .expect("bench/xot.txt is legal")
        });
    &XOT
}

/// A move as players write it: `f5`, or `pass`.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn move_name(mv: wuhui::Move) -> String {
    mv.to_algebraic()
}
