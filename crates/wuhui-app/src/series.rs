//! A series between two seats A and B: one or more openings played twice with the colours swapped, and
//! the running score. Pairing and scoring are the kernel's, the same as `wuhui match`.

use crate::archive::{Archive, Chapter};
use crate::{Level, Match, PositionView, Seat, WuhuiError, xot};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use wuhui::game::{self, Assessment, GameScore, ScoreRange, Standing, TimeControl};

/// One initial position, or a prefix of a numbered draw. A standard
/// start cannot carry a stale seed or be counted as several distinct openings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Opening {
    Standard {},
    Xot { seed: u32, pairs: u32 },
}

impl Opening {
    fn seed(self) -> Option<u32> {
        match self {
            Self::Standard {} => None,
            Self::Xot { seed, .. } => Some(seed),
        }
    }

    fn pairs(self) -> usize {
        match self {
            Self::Standard {} => 1,
            Self::Xot { pairs, .. } => pairs as usize,
        }
    }

    fn draw(self) -> Result<Vec<game::GameRecord>, WuhuiError> {
        match self {
            Self::Standard {} => Ok(vec![game::standard()]),
            Self::Xot { seed, pairs } => {
                game::draw(xot(), seed, 0, pairs as usize).map_err(WuhuiError::new)
            }
        }
    }
}

/// The seats and clock apply to both colours of every opening.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
#[serde(deny_unknown_fields)]
pub struct SeriesPlan {
    pub a: Seat,
    pub b: Seat,
    pub opening: Opening,
    /// Whole seconds per move.
    pub seconds: u32,
}

#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SeriesOptions {
    pub plan: SeriesPlan,
    /// The first opening, without a live game or a running clock.
    pub preview: PositionView,
    pub openings: u32,
    pub max_seconds: u32,
}

const MAX_SECONDS: u32 = 60;

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn series_options(seed: Option<u32>) -> SeriesOptions {
    let plan = SeriesPlan {
        a: Seat::Wuhui {
            level: Level::Novice,
        },
        b: Seat::Wuhui {
            level: Level::Casual,
        },
        opening: seed.map_or(Opening::Standard {}, |seed| Opening::Xot { seed, pairs: 1 }),
        seconds: 2,
    };
    let first = plan.opening.draw().expect("valid default opening");
    let preview = crate::view::positions(&first[0])
        .pop()
        .expect("a record includes its initial position");
    SeriesOptions {
        plan,
        preview,
        openings: xot().len() as u32,
        max_seconds: MAX_SECONDS,
    }
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct Series {
    state: Mutex<State>,
}

struct State {
    opening: Opening,
    series: game::Series,
    /// A, then B.
    seats: [Seat; 2],
    control: TimeControl,
    standing: Standing,
    records: Vec<Chapter>,
    /// The game being played, the last one once the series is complete.
    current: Arc<Match>,
}

/// The series so far, from A's view.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SeriesView {
    /// None for a standard match, including during a return game.
    pub seed: Option<u32>,
    pub rate: Option<f64>,
    pub forfeits: u32,
    pub assessment: Assessment,
    pub score95: Option<ScoreRange>,
    pub a: Seat,
    pub b: Seat,
    /// The full schedule counts games. The score sheet extends to the current pair only.
    pub total: u32,
    pub games: Vec<SeriesGame>,
    pub wins: u32,
    pub draws: u32,
    pub losses: u32,
    /// Available only after a pair has reached both terminal boards.
    pub paired: Option<PairScore>,
    /// Index of the game being played; `None` once the series is complete.
    pub current: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PairScore {
    pub count: u32,
    /// Mean disc margin per game for A, over the counted pairs.
    pub margin: f64,
    /// Lower bounds on the two players' total losses, in discs.
    pub a_min: u64,
    pub b_min: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SeriesGame {
    /// The opening's moves, `f5d6c3...`.
    pub opening: String,
    pub a_black: bool,
    /// A's score, once the game is over.
    pub score: Option<GameScore>,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Series {
    /// Start the first pair with A playing Black.
    #[cfg_attr(feature = "uniffi", uniffi::constructor)]
    pub fn new(plan: SeriesPlan) -> Result<Self, WuhuiError> {
        let SeriesPlan {
            a,
            b,
            opening,
            seconds,
        } = plan;
        if !(1..=MAX_SECONDS).contains(&seconds) {
            return Err(WuhuiError::new(format!(
                "each move must allow 1 to {MAX_SECONDS} seconds"
            )));
        }
        let control = TimeControl {
            per_move: Some(Duration::from_secs(seconds.into())),
            ..TimeControl::default()
        };
        let series = game::Series {
            openings: opening.draw()?,
            paired: true,
        };
        let seats = [a, b];
        let current = Arc::new(start(&series, 0, &seats, control));
        Ok(Self {
            state: Mutex::new(State {
                opening,
                series,
                seats,
                control,
                standing: Standing::default(),
                records: Vec::new(),
                current,
            }),
        })
    }

    /// The game being played.
    pub fn game(&self) -> Arc<Match> {
        Arc::clone(&self.lock().current)
    }

    /// Score the game being played, which must be over, and start the next one; `None` when that
    /// was the last.
    pub fn next_game(&self) -> Result<Option<Arc<Match>>, WuhuiError> {
        let mut s = self.lock();
        let i = s.standing.games.len();
        if i == s.series.len() {
            return Ok(None);
        }
        let outcome =
            (s.current.outcome()).ok_or_else(|| WuhuiError::new("the game is not over"))?;
        let (_, a_black) = s.series.game(i);
        let chapter = s.current.chapter();
        s.records.push(chapter);
        s.standing.games.push(outcome.score(a_black));
        if i + 1 == s.series.len() {
            return Ok(None);
        }
        s.current = Arc::new(start(&s.series, i + 1, &s.seats, s.control));
        Ok(Some(Arc::clone(&s.current)))
    }

    /// Discard only unstarted pairs. This cannot affect a ticket, a clock or a recorded game.
    pub fn finish_pair(&self) {
        let mut s = self.lock();
        let end = s.through_pair();
        s.series.openings.truncate(end);
    }

    /// Only completed games belong to the exported record, in pairing order.
    pub fn export(&self) -> Result<Vec<u8>, WuhuiError> {
        let s = self.lock();
        if s.records.is_empty() {
            return Err(WuhuiError::new("no completed games"));
        }
        let mut book = Archive::new(s.records.clone());
        match s.opening {
            Opening::Standard {} => book.source.push_str(" --standard"),
            Opening::Xot { seed, pairs } => book
                .source
                .push_str(&format!(" --pairs {pairs} --schedule {seed}")),
        }
        Ok(book.bytes())
    }

    pub fn view(&self) -> SeriesView {
        let s = self.lock();
        let played = s.standing.games.len();
        let sample = s.standing.sample(&s.series);
        let (assessment, score95) = sample.assess(s.opening.pairs(), played == s.series.len());
        SeriesView {
            seed: s.opening.seed(),
            rate: s.standing.rate(),
            forfeits: s
                .standing
                .games
                .iter()
                .filter(|g| g.discs.is_none())
                .count() as u32,
            assessment,
            score95,
            a: s.seats[0].clone(),
            b: s.seats[1].clone(),
            total: s.series.len() as u32,
            games: (0..s.through_pair() * s.series.unit())
                .map(|i| {
                    let (opening, a_black) = s.series.game(i);
                    SeriesGame {
                        opening: opening.plies.iter().map(|p| p.mv.to_algebraic()).collect(),
                        a_black,
                        score: s.standing.games.get(i).copied(),
                    }
                })
                .collect(),
            wins: s.standing.wins() as u32,
            draws: s.standing.draws() as u32,
            losses: s.standing.losses() as u32,
            paired: sample.loss_lower.map(|[a_min, b_min]| PairScore {
                count: sample.margins.len() as u32,
                margin: sample.margins.iter().sum::<f64>() / sample.margins.len() as f64,
                a_min,
                b_min,
            }),
            current: (played < s.series.len()).then_some(played as u32),
        }
    }
}

impl State {
    fn through_pair(&self) -> usize {
        (self.standing.games.len() / self.series.unit() + 1).min(self.series.openings.len())
    }
}

impl Series {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Game `i` of `series`, A and B seated by its colours.
fn start(series: &game::Series, i: usize, seats: &[Seat; 2], control: TimeControl) -> Match {
    let (opening, a_black) = series.game(i);
    let [a, b] = seats.clone();
    let seats = if a_black { [a, b] } else { [b, a] };
    Match::contest(opening.clone(), seats, control)
}
