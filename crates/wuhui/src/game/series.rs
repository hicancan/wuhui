//! Openings, pairing, game scores and statistics. A pair is one observation.
use super::GameRecord;
use crate::{Move, OthelloState};
use serde::{Deserialize, Serialize};

/// Opening lines, one move sequence per line (`f5d6c3d3c4f4`), each legal from the initial
/// position.
pub fn openings(text: &str) -> Result<Vec<GameRecord>, String> {
    (text.lines().map(str::trim).filter(|l| !l.is_empty()))
        .map(|line| {
            let moves: Option<Vec<Move>> = (0..line.len())
                .step_by(2)
                .map(|i| line.get(i..i + 2).and_then(Move::parse))
                .collect();
            moves
                .and_then(|m| GameRecord::from_moves(OthelloState::INITIAL, &m))
                .map(GameRecord::into_opening)
                .ok_or_else(|| format!("illegal opening line {line:?}"))
        })
        .collect()
}

/// The games between two seats A and B over `openings`: every opening twice with the colours
/// swapped when `paired` (A takes Black first), otherwise once, A taking Black in the
/// even-numbered games.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Series {
    pub openings: Vec<GameRecord>,
    pub paired: bool,
}

impl Series {
    /// Games per scoring unit: a pair, or a single game.
    pub fn unit(&self) -> usize {
        if self.paired { 2 } else { 1 }
    }

    pub fn len(&self) -> usize {
        self.openings.len() * self.unit()
    }

    pub fn is_empty(&self) -> bool {
        self.openings.is_empty()
    }

    /// Game `i`: its opening, and whether A plays Black in it.
    pub fn game(&self, i: usize) -> (&GameRecord, bool) {
        (&self.openings[i / self.unit()], i.is_multiple_of(2))
    }
}

/// One game seen from one seat: its points (1, 1/2 or 0) and, when the game was played to the
/// end of the board, the seat's final disc difference.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct GameScore {
    pub points: f64,
    pub discs: Option<i32>,
}

/// The running score of a series from A's view, one entry per game played.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Standing {
    pub games: Vec<GameScore>,
}

/// One observation per completed opening. Rulings contribute points, but no margin.
/// Only a complete colour swap cancels the opening and identifies a difference in loss.
#[derive(Debug, Default, PartialEq)]
pub struct Sample {
    pub points: Vec<f64>,
    pub margins: Vec<f64>,
    /// Lower bounds on total regret in whole discs, in seat order [A, B].
    pub loss_lower: Option<[u64; 2]>,
}

impl Standing {
    fn count(&self, points: f64) -> usize {
        self.games.iter().filter(|g| g.points == points).count()
    }

    pub fn wins(&self) -> usize {
        self.count(1.0)
    }

    pub fn draws(&self) -> usize {
        self.count(0.5)
    }

    pub fn losses(&self) -> usize {
        self.count(0.0)
    }

    pub fn sample(&self, series: &Series) -> Sample {
        let mut sample = Sample::default();
        for games in self.games.chunks_exact(series.unit()) {
            let n = games.len() as f64;
            sample
                .points
                .push(games.iter().map(|g| g.points).sum::<f64>() / n);
            let Some(net) = games.iter().map(|g| g.discs).sum::<Option<i32>>() else {
                continue;
            };
            sample.margins.push(f64::from(net) / n);
            if series.paired {
                // net = R_B - R_A. Each loss is nonnegative. Take the
                // positive parts *before* summing across different openings.
                let [a, b] = sample.loss_lower.get_or_insert([0, 0]);
                *a += (-net).max(0) as u64;
                *b += net.max(0) as u64;
            }
        }
        sample
    }
}
