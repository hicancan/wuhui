//! One game between two seats: the turn state machine every client runs.
//!
//! A client asks `next` what must happen, does it, and reports the move with `play`. Forced
//! passes, and the single legal reply of an engine or remote seat, are played here, so every
//! client sees the same game.

use crate::view::{self, ClockView, GameView};
use crate::{Position, Seat, VerumError, xot};
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use std::time::Duration;
use verum::game::{self, End, GameRecord, Outcome, Referee, Reply, TimeControl};
use verum::{Move, OthelloState, SearchBudget, Side, Stopwatch, engine};
use verum_protocol::{WireBudget, make_think_request};

/// Where a game starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Start {
    /// The initial position.
    Initial,
    /// XOT opening `index` (`0..xot_count()`).
    Xot { index: u32 },
}

/// What must happen now.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Turn {
    /// The person in the mover's seat picks one of `legal`.
    Human {
        position: Position,
        legal: Vec<Move>,
    },
    /// `Engine::think(position, budget)` on a background thread, then `play` its reply.
    Engine {
        position: Position,
        budget: SearchBudget,
    },
    /// Send `request` over the client's WebSocket to `url`, then `play` what `read_reply` makes
    /// of the answer.
    Remote {
        position: Position,
        url: String,
        request: String,
    },
    Over {
        result: view::GameResult,
    },
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct Match {
    state: Mutex<State>,
}

struct State {
    referee: Referee,
    /// Indexed by `Side`.
    seats: [Seat; 2],
    /// Running since the current position arose: the mover's thinking time.
    since: Stopwatch,
}

impl State {
    fn spent(&self) -> Duration {
        Duration::from_secs_f64(self.since.elapsed_ms() / 1000.0)
    }

    fn moved(&mut self) {
        self.since = Stopwatch::start_new();
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Match {
    /// A game from `start` between `black` and `white`, untimed without `control`.
    #[cfg_attr(feature = "uniffi", uniffi::constructor)]
    pub fn new(
        start: Start,
        black: Seat,
        white: Seat,
        control: Option<TimeControl>,
    ) -> Result<Self, VerumError> {
        let opening = match start {
            Start::Initial => GameRecord::new(OthelloState::INITIAL),
            Start::Xot { index } => (xot().get(index as usize).cloned())
                .ok_or_else(|| VerumError::new(format!("there is no XOT opening {index}")))?,
        };
        Ok(Self::from_opening(opening, [black, white], control))
    }

    /// Game `index` of the `.games` file `bytes`, to review or to play on from its end.
    #[cfg_attr(feature = "uniffi", uniffi::constructor)]
    pub fn import(
        bytes: Vec<u8>,
        index: u32,
        black: Seat,
        white: Seat,
        control: Option<TimeControl>,
    ) -> Result<Self, VerumError> {
        let (_, mut games) = game::read(&bytes).map_err(VerumError::new)?;
        if index as usize >= games.len() {
            return Err(VerumError::new(format!(
                "the file holds {} games",
                games.len()
            )));
        }
        let opening = games.swap_remove(index as usize);
        Ok(Self::from_opening(opening, [black, white], control))
    }

    /// What must happen now; asking again changes nothing.
    pub fn next(&self) -> Turn {
        let mut s = self.lock();
        loop {
            let Some(side) = s.referee.mover() else {
                return Turn::Over {
                    result: view::result(&s.referee).expect("an ended game has a result"),
                };
            };
            let spent = s.spent();
            if s.referee.clocks().limit(side).is_some_and(|l| spent > l) {
                s.referee.fail(spent, |side| End::TimeForfeit { side });
                continue;
            }
            let position = s.referee.position();
            let legal = position.legal_mask();
            let seat = s.seats[side as usize].clone();
            if seat != Seat::Human && legal.count_ones() == 1 {
                let only = Reply::bare(Move(legal.trailing_zeros() as u8));
                s.referee.play(only, spent);
                s.moved();
                continue;
            }
            let (record, clocks) = (s.referee.record(), s.referee.clocks());
            return match seat {
                Seat::Human => Turn::Human {
                    position,
                    legal: (0..64u8)
                        .filter(|&sq| legal >> sq & 1 != 0)
                        .map(Move)
                        .collect(),
                },
                Seat::Verum { level } => Turn::Engine {
                    position,
                    budget: engine::budget(level.pace(), record, &position, clocks),
                },
                Seat::Remote { url } => {
                    // A remote seat gets the clock's share of time, or plays at its own pace.
                    let budget =
                        engine::clock_budget(record, &position, clocks).map(|b| WireBudget {
                            max_time_ms: b.max_time_ms,
                            max_nodes: None,
                            max_depth: None,
                            analyze_all_moves: false,
                        });
                    let id = format!("ply-{}", record.plies.len());
                    let request = make_think_request(id, record, budget);
                    Turn::Remote {
                        position,
                        url,
                        request: serde_json::to_string(&request).expect("requests serialize"),
                    }
                }
            };
        }
    }

    /// Play `reply` at `position`, the position the turn was asked at. The mover's thinking time
    /// is what passed since that position arose. Refused, leaving the game as it was, when the
    /// game has moved on, is over, or the move is illegal.
    pub fn play(&self, position: Position, reply: Reply) -> Result<(), VerumError> {
        let mut s = self.lock();
        if s.referee.mover().is_none() {
            return Err(VerumError::new("the game is over"));
        }
        if s.referee.position() != position {
            return Err(VerumError::new("the game has moved on from that position"));
        }
        let spent = s.spent();
        if !s.referee.play(reply, spent) {
            return Err(VerumError::new(format!("illegal move {}", reply.mv)));
        }
        s.moved();
        Ok(())
    }

    /// Cut the game back to its position `at` (the start is 0) and play on from there.
    pub fn branch(&self, at: u32) -> Result<(), VerumError> {
        let mut s = self.lock();
        if !s.referee.branch(at as usize) {
            return Err(VerumError::new(format!("the game has no position {at}")));
        }
        s.moved();
        Ok(())
    }

    /// Seat `seat` for `side` from the next turn on.
    pub fn set_seat(&self, side: Side, seat: Seat) {
        self.lock().seats[side as usize] = seat;
    }

    pub fn view(&self) -> GameView {
        let s = self.lock();
        let record = s.referee.record();
        let clocks = s.referee.clocks();
        let running = s.referee.mover();
        GameView {
            positions: view::positions(record),
            plies: record.plies.clone(),
            black: s.seats[0].clone(),
            white: s.seats[1].clone(),
            clocks: clocks.control.game.map(|_| {
                let left = |side: Side| {
                    let mut rem = clocks.remaining[side as usize];
                    if running == Some(side) {
                        rem = rem.saturating_sub(s.spent());
                    }
                    rem.as_millis() as u64
                };
                ClockView {
                    black_ms: left(Side::Black),
                    white_ms: left(Side::White),
                    running,
                }
            }),
            result: view::result(&s.referee),
        }
    }

    /// The game as a `.games` file.
    pub fn export(&self) -> Vec<u8> {
        let mut out = Vec::new();
        game::write_header(&mut out, concat!("verum-app ", env!("CARGO_PKG_VERSION")));
        game::write_game(&mut out, self.lock().referee.record());
        out
    }
}

impl Match {
    pub(crate) fn from_opening(
        opening: GameRecord,
        seats: [Seat; 2],
        control: Option<TimeControl>,
    ) -> Self {
        Self {
            state: Mutex::new(State {
                referee: Referee::new(opening, control.unwrap_or_default()),
                seats,
                since: Stopwatch::start_new(),
            }),
        }
    }

    pub(crate) fn record(&self) -> GameRecord {
        self.lock().referee.record().clone()
    }

    pub(crate) fn outcome(&self) -> Option<Outcome> {
        self.lock().referee.outcome()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}
