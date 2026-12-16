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

/// A numbered permutation of the opening pool. Draw forward so truncation and
/// resumption preserve every pair. SplitMix64 and rejection sampling use the same
/// widths on wasm32 and native hosts; the seed never depends on a seat or clock.
pub fn opening_order(len: usize, seed: u32) -> impl Iterator<Item = usize> {
    let mut pool: Vec<_> = (0..len).collect();
    let mut state = u64::from(seed);
    (0..len).map(move |i| {
        let n = (len - i) as u64;
        let threshold = n.wrapping_neg() % n;
        loop {
            state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut x = state;
            x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            x ^= x >> 31;
            if x >= threshold {
                pool.swap(i, i + (x % n) as usize);
                return pool[i];
            }
        }
    })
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
