//! The recorded line, the rules for accepting a turn, and colour-swapped games.

mod record;
mod referee;
mod series;
#[cfg(test)]
mod tests;

pub use record::{Fault, Forfeit, GameRecord, Ply, read, write_game, write_header};
pub use referee::{Clocks, Outcome, Referee, Reply, Seat, TimeControl, play};
pub use series::{
    Assessment, GameScore, Sample, ScoreRange, Series, Standing, draw, opening_order, openings,
    standard, xot,
};
