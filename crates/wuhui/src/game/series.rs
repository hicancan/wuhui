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

/// The standard four discs have no prescribed plies. All clients and experiments
/// draw from the same ordered eight-ply pool when a schedule is requested.
pub fn standard() -> GameRecord {
    GameRecord::new(OthelloState::INITIAL)
}

pub fn xot() -> &'static [GameRecord] {
    static XOT: std::sync::LazyLock<Vec<GameRecord>> = std::sync::LazyLock::new(|| {
        openings(include_str!("../../../../bench/xot.txt")).expect("legal XOT openings")
    });
    &XOT
}

/// A slice of a numbered schedule. The same draw is used for previews,
/// matches and resumed experiments, independently of the working directory.
pub fn draw(
    pool: &[GameRecord],
    seed: u32,
    start: usize,
    count: usize,
) -> Result<Vec<GameRecord>, String> {
    if count == 0 || count > pool.len().saturating_sub(start) {
        return Err(format!(
            "cannot draw {count} openings from offset {start} in a pool of {}",
            pool.len()
        ));
    }
    Ok(opening_order(pool.len(), seed)
        .skip(start)
        .take(count)
        .map(|i| pool[i].clone())
        .collect())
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

/// Evidence about the *score rate* for a preselected draw, distinct from
/// observed match points and from the relative regret of completed boards.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Assessment {
    Playing,
    OnePair,
    Stopped,
    Forfeits,
    Uncertain,
    First,
    Second,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ScoreRange {
    pub low: f64,
    pub high: f64,
}

impl Sample {
    /// Both colours form ONE bounded observation in [0,1]. A two-sided
    /// Hoeffding bound remains nondegenerate even for a clean sweep.
    /// Call only for a preassigned random schedule with a fixed sample size.
    pub fn assess(&self, planned: usize, finished: bool) -> (Assessment, Option<ScoreRange>) {
        use Assessment::*;
        let n = self.points.len();
        if !finished {
            return (Playing, None);
        }
        if self.margins.len() != n {
            return (Forfeits, None);
        }
        if n != planned {
            return (Stopped, None);
        }
        if n <= 1 {
            return (OnePair, None);
        }
        let mean = self.points.iter().sum::<f64>() / n as f64;
        let radius = (40_f64.ln() / (2.0 * n as f64)).sqrt();
        // Report outward to 0.1 percentage point. Never declare a lead when
        // the interval displayed to the player still touches 50%.
        let low = ((mean - radius).max(0.) * 1000.).floor() / 1000.;
        let high = ((mean + radius).min(1.) * 1000.).ceil() / 1000.;
        let result = if low > 0.5 {
            First
        } else if high < 0.5 {
            Second
        } else {
            Uncertain
        };
        (result, Some(ScoreRange { low, high }))
    }
}

impl Standing {
    /// Includes a finished first leg even while its return game is in progress.
    pub fn rate(&self) -> Option<f64> {
        let n = self.games.len();
        (n != 0).then(|| self.games.iter().map(|g| g.points).sum::<f64>() / n as f64)
    }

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
