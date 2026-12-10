//! A series between two seats A and B: XOT openings played twice with the colours swapped, and
//! the running score. Pairing and scoring are the kernel's, the same as `verum match`.

use crate::{Match, Seat, VerumError, xot};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
use verum::game::{self, GameScore, Standing, TimeControl};

#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct Series {
    state: Mutex<State>,
}

struct State {
    series: game::Series,
    /// A, then B.
    seats: [Seat; 2],
    control: Option<TimeControl>,
    standing: Standing,
    /// The game being played, the last one once the series is complete.
    current: Arc<Match>,
}

/// The series so far, from A's view.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SeriesView {
    pub a: Seat,
    pub b: Seat,
    pub games: Vec<SeriesGame>,
    pub wins: u32,
    pub draws: u32,
    pub losses: u32,
    /// A's mean disc difference per pair over the pairs played to the end of the board.
    pub disc_margin: Option<f64>,
    /// Index of the game being played; `None` once the series is complete.
    pub current: Option<u32>,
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
    /// `pairs` XOT openings from opening `first` on, each played twice between `a` and `b`,
    /// A taking Black first.
    #[cfg_attr(feature = "uniffi", uniffi::constructor)]
    pub fn new(
        a: Seat,
        b: Seat,
        pairs: u32,
        first: u32,
        control: Option<TimeControl>,
    ) -> Result<Self, VerumError> {
        let (first, pairs) = (first as usize, pairs as usize);
        let openings = (xot().get(first..first + pairs))
            .filter(|o| !o.is_empty())
            .ok_or_else(|| VerumError::new(format!("there are {} XOT openings", xot().len())))?
            .to_vec();
        let series = game::Series {
            openings,
            paired: true,
        };
        let seats = [a, b];
        let current = Arc::new(start(&series, 0, &seats, control));
        Ok(Self {
            state: Mutex::new(State {
                series,
                seats,
                control,
                standing: Standing::default(),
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
    pub fn next_game(&self) -> Result<Option<Arc<Match>>, VerumError> {
        let mut s = self.lock();
        let i = s.standing.games.len();
        if i == s.series.len() {
            return Ok(None);
        }
        let outcome =
            (s.current.outcome()).ok_or_else(|| VerumError::new("the game is not over"))?;
        let (_, a_black) = s.series.game(i);
        s.standing.games.push(outcome.score(a_black));
        if i + 1 == s.series.len() {
            return Ok(None);
        }
        s.current = Arc::new(start(&s.series, i + 1, &s.seats, s.control));
        Ok(Some(Arc::clone(&s.current)))
    }

    pub fn view(&self) -> SeriesView {
        let s = self.lock();
        let played = s.standing.games.len();
        let finished: Vec<f64> = (s.standing.units(s.series.unit()).into_iter())
            .filter_map(|u| u.1)
            .collect();
        SeriesView {
            a: s.seats[0].clone(),
            b: s.seats[1].clone(),
            games: (0..s.series.len())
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
            disc_margin: (!finished.is_empty())
                .then(|| finished.iter().sum::<f64>() / finished.len() as f64),
            current: (played < s.series.len()).then_some(played as u32),
        }
    }
}

impl Series {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Game `i` of `series`, A and B seated by its colours.
fn start(
    series: &game::Series,
    i: usize,
    seats: &[Seat; 2],
    control: Option<TimeControl>,
) -> Match {
    let (opening, a_black) = series.game(i);
    let [a, b] = seats.clone();
    let seats = if a_black { [a, b] } else { [b, a] };
    Match::from_opening(opening.clone(), seats, control)
}
