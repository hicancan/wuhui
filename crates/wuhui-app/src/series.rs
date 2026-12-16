//! A series between two seats A and B: XOT openings played twice with the colours swapped, and
//! the running score. Pairing and scoring are the kernel's, the same as `wuhui match`.

use crate::archive::{Archive, Chapter};
use crate::{Level, Match, PositionView, Seat, WuhuiError, xot};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use wuhui::game::{self, GameScore, Standing, TimeControl};

/// A numbered draw of openings and the two seats who will play them, once in each colour.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SeriesPlan {
    pub a: Seat,
    pub b: Seat,
    /// Reproduce the same ordered draw for any number of pairs.
    pub seed: u32,
    pub pairs: u32,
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

fn schedule(seed: u32) -> impl Iterator<Item = &'static game::GameRecord> {
    let pool = xot();
    game::opening_order(pool.len(), seed).map(|i| &pool[i])
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn series_options(seed: u32) -> SeriesOptions {
    let plan = SeriesPlan {
        a: Seat::Wuhui {
            level: Level::Novice,
        },
        b: Seat::Wuhui {
            level: Level::Casual,
        },
        seed,
        pairs: 1,
        seconds: 2,
    };
    let first = schedule(seed).next().expect("non-empty XOT pool");
    let preview = crate::view::positions(first)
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
    seed: u32,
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
    pub seed: u32,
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
            seed,
            pairs,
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
        if !(1..=xot().len()).contains(&(pairs as usize)) {
            return Err(WuhuiError::new(format!(
                "there are {} XOT openings",
                xot().len()
            )));
        }
        let openings = schedule(seed).take(pairs as usize).cloned().collect();
        let series = game::Series {
            openings,
            paired: true,
        };
        let seats = [a, b];
        let current = Arc::new(start(&series, 0, &seats, control));
        Ok(Self {
            state: Mutex::new(State {
                seed,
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
        book.source.push_str(&format!(" --schedule {}", s.seed));
        Ok(book.bytes())
    }

    pub fn view(&self) -> SeriesView {
        let s = self.lock();
        let played = s.standing.games.len();
        let sample = s.standing.sample(&s.series);
        SeriesView {
            seed: s.seed,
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
