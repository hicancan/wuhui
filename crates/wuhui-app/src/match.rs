//! One game between two seats: the turn state machine every client runs.
//!
//! A client asks `turn` what must happen, does it, and reports the move with `play`. Forced
//! passes, and the single legal reply of an engine or remote seat, are played here, so every
//! client sees the same game.

use crate::archive::{Archive, Chapter, History};
use crate::view::{self, ClockView, GameView};
use crate::{Position, Seat, WuhuiError, xot};
use serde::{Deserialize, Serialize};
use std::sync::{
    Mutex,
    atomic::{AtomicU32, Ordering},
};
use std::time::Duration;
use wuhui::game::{GameRecord, Outcome, Referee, Reply, TimeControl};
use wuhui::{Move, OthelloState, SearchBudget, Side, Stopwatch, engine};
use wuhui_protocol::{WireBudget, make_think_request};

/// Where a game starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Start {
    /// The initial position.
    Initial,
    /// XOT opening `index` (`0..series_options(seed).openings`).
    Xot { index: u32 },
    /// A diagram, with no invented opening moves.
    Diagram { position: Position },
}

/// What must happen now.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Turn {
    /// The person in the mover's seat picks one of `legal`.
    Human {
        ticket: u32,
        position: Position,
        legal: Vec<Move>,
    },
    /// `Engine::think(position, budget)` on a background thread, then `play` its reply.
    Engine {
        ticket: u32,
        position: Position,
        budget: SearchBudget,
    },
    /// Send `request` over the client's WebSocket to `url`, then `play` what `read_reply` makes
    /// of the answer.
    Remote {
        ticket: u32,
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
    /// A request starts the clock. Revocation withdraws authority, never elapsed time.
    since: Option<Stopwatch>,
    ticket: Option<u32>,
    history: History,
    fixed: bool,
}

// Unique across matches in this process, even when undo recreates the same board.
fn ticket() -> u32 {
    static NEXT: AtomicU32 = AtomicU32::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

impl State {
    fn spent(&self) -> Duration {
        self.since.as_ref().map_or(Duration::ZERO, |watch| {
            Duration::from_secs_f64(watch.elapsed_ms() / 1000.0)
        })
    }

    /// The last actual choice by a human. A pass and an only move cannot
    /// stand in for a decision. For imported uncredited moves no author is assumed.
    fn undo_at(&self) -> Option<u32> {
        let s = self;
        if s.fixed {
            return None;
        }
        let game = s.referee.record();
        game.decisions()
            .rev()
            .find(|(i, p)| s.history.player(*i as u32, p.turn) == Some(crate::Player::Human))
            .map(|(i, _)| i as u32)
    }

    fn check(&self, ticket: u32) -> Result<Side, WuhuiError> {
        if self.ticket != Some(ticket) {
            return Err(WuhuiError::new("turn is no longer active"));
        }
        self.referee
            .mover()
            .ok_or_else(|| WuhuiError::new("the game is over"))
    }

    fn accept(&mut self, side: Side, reply: Reply, spent: Duration) -> Result<(), WuhuiError> {
        let at = self.referee.record().plies.len();
        if self.seats[side as usize] == Seat::Human {
            if !self.referee.play(reply, spent) {
                return Err(WuhuiError::new("illegal move"));
            }
        } else {
            self.referee.submit(Ok(reply), spent);
        }
        if self.referee.record().plies.len() > at {
            self.history
                .credit(at as u32, side, self.seats[side as usize].player());
        }
        self.moved();
        Ok(())
    }

    fn moved(&mut self) {
        self.since = None;
        self.ticket = None;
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
    ) -> Result<Self, WuhuiError> {
        let opening = match start {
            Start::Diagram { position } => GameRecord::new(position),
            Start::Initial => GameRecord::new(OthelloState::INITIAL),
            Start::Xot { index } => (xot().get(index as usize).cloned())
                .ok_or_else(|| WuhuiError::new(format!("there is no XOT opening {index}")))?,
        };
        Ok(Self::from_opening(opening, [black, white], control))
    }

    /// Restore private practice. The caller supplies the current seats. Historical
    /// credits never grant control of a seat or reconnect an imported address.
    #[cfg_attr(feature = "uniffi", uniffi::constructor)]
    pub fn restore(bytes: Vec<u8>, black: Seat, white: Seat) -> Result<Self, WuhuiError> {
        let mut book = Archive::read(&bytes)?;
        if book.chapters.len() != 1 {
            return Err(WuhuiError::new("expected a single practice game"));
        }
        let ch = book.chapters.pop().unwrap();
        if ch.notes.history.control.is_some() {
            return Err(WuhuiError::new("timed games open for study only"));
        }
        Ok(Self::from_referee(
            ch.referee(),
            [black, white],
            ch.notes.history,
            false,
        ))
    }

    /// What must happen now; asking again changes nothing.
    pub fn turn(&self) -> Turn {
        let mut s = self.lock();
        loop {
            let Some(side) = s.referee.mover() else {
                return Turn::Over {
                    result: view::result(&s.referee).expect("an ended game has a result"),
                };
            };
            let spent = s.spent();
            if s.referee.expire(spent) {
                s.moved();
                continue;
            }
            let position = s.referee.position();
            let seat = s.seats[side as usize].clone();
            if seat != Seat::Human
                && let Some(only) = s.referee.forced_reply()
            {
                s.accept(side, only, Duration::ZERO)
                    .expect("the sole move is legal");
                continue;
            }
            let ticket = *s.ticket.get_or_insert_with(ticket);
            let record = s.referee.record();
            let clocks = &s.referee.clocks().during(side, spent);
            let turn = match seat {
                Seat::Human => Turn::Human {
                    ticket,
                    position,
                    legal: {
                        let mask = position.legal_mask();
                        (0..64u8)
                            .filter(|&sq| mask >> sq & 1 != 0)
                            .map(Move)
                            .collect()
                    },
                },
                Seat::Wuhui { level } => Turn::Engine {
                    ticket,
                    position,
                    budget: engine::budget(level.pace(), record, &position, clocks),
                },
                Seat::Remote { url } => {
                    // A remote seat gets the clock's share of time, or plays at its own pace.
                    let budget =
                        engine::time_share_ms(record, &position, clocks).map(|ms| WireBudget {
                            max_time_ms: Some(ms),
                            max_nodes: None,
                            max_depth: None,
                            analyze_all_moves: false,
                        });
                    let id = format!("turn-{ticket}");
                    let request = make_think_request(id, record, budget);
                    Turn::Remote {
                        ticket,
                        position,
                        url,
                        request: serde_json::to_string(&request).expect("requests serialize"),
                    }
                }
            };
            s.since.get_or_insert_with(Stopwatch::start_new);
            return turn;
        }
    }

    /// A search result can be useful later, but its right to commit a move cannot.
    pub fn play(&self, ticket: u32, reply: Reply) -> Result<(), WuhuiError> {
        let mut s = self.lock();
        let side = s.check(ticket)?;
        let spent = s.spent();
        s.accept(side, reply, spent)
    }

    /// Revoke pending input without restarting the clock.
    pub fn cancel(&self) {
        self.lock().ticket = None;
    }

    /// A missing reply in a competition is a ruling, never a fabricated score.
    pub fn fail(&self, ticket: u32) -> Result<(), WuhuiError> {
        let mut s = self.lock();
        s.check(ticket)?;
        let spent = s.spent();
        s.referee.submit(Err("no reply".into()), spent);
        s.moved();
        Ok(())
    }

    /// Only a human decision in untimed practice can be taken back. Viewing
    /// an earlier position or starting a new line belongs to a Study.
    pub fn undo(&self) -> Result<(), WuhuiError> {
        let mut s = self.lock();
        let at = s
            .undo_at()
            .ok_or_else(|| WuhuiError::new("no human choice to undo"))?;
        if !s.referee.branch(at as usize) {
            return Err(WuhuiError::new("cannot undo this decision"));
        }
        s.history.truncate(at);
        s.moved();
        Ok(())
    }

    /// Changing a seat retires the old request, including on an identical board.
    pub fn set_seat(&self, side: Side, seat: Seat) -> Result<(), WuhuiError> {
        let mut s = self.lock();
        if s.fixed {
            return Err(WuhuiError::new("the seats are fixed for this match"));
        }
        if s.seats[side as usize] != seat {
            s.seats[side as usize] = seat;
            s.ticket = None;
        }
        Ok(())
    }

    pub fn view(&self) -> GameView {
        let s = self.lock();
        let record = s.referee.record();
        let clocks = s.referee.clocks();
        let running = s.since.as_ref().and_then(|_| s.referee.mover());
        GameView {
            positions: view::positions(record),
            undo_at: s.undo_at(),
            plies: record.plies.clone(),
            black: s.seats[0].clone(),
            white: s.seats[1].clone(),
            clocks: clocks.limit(Side::Black).map(|_| {
                let spent = s.spent();
                let left = |side: Side| {
                    let mut rem = clocks.control.game.map_or_else(
                        || clocks.limit(side).unwrap(),
                        |_| clocks.remaining[side as usize],
                    );
                    if running == Some(side) {
                        rem = rem.saturating_sub(spent);
                    }
                    rem.as_millis() as u64
                };
                ClockView {
                    black_ms: left(Side::Black),
                    white_ms: left(Side::White),
                    limit_ms: running
                        .and_then(|side| clocks.limit(side))
                        .map(|limit| limit.saturating_sub(spent).as_millis() as u64),
                    running,
                }
            }),
            result: view::result(&s.referee),
        }
    }

    /// The game as a `.games` file.
    pub fn export(&self) -> Vec<u8> {
        Archive::new(vec![self.chapter()]).bytes()
    }
}

impl Match {
    pub(crate) fn from_opening(
        opening: GameRecord,
        seats: [Seat; 2],
        control: Option<TimeControl>,
    ) -> Self {
        Self::from_referee(
            Referee::new(opening, control.unwrap_or_default()),
            seats,
            History {
                control,
                ..Default::default()
            },
            control.is_some(),
        )
    }

    pub(crate) fn contest(opening: GameRecord, seats: [Seat; 2], control: TimeControl) -> Self {
        Self::from_referee(
            Referee::new(opening, control),
            seats,
            History {
                control: Some(control),
                ..Default::default()
            },
            true,
        )
    }

    fn from_referee(referee: Referee, seats: [Seat; 2], history: History, fixed: bool) -> Self {
        Self {
            state: Mutex::new(State {
                referee,
                seats,
                since: None,
                ticket: None,
                history,
                fixed,
            }),
        }
    }

    pub(crate) fn chapter(&self) -> Chapter {
        let s = self.lock();
        Chapter::new(s.referee.record().clone(), s.history.clone())
    }

    pub(crate) fn outcome(&self) -> Option<Outcome> {
        self.lock().referee.outcome()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}
