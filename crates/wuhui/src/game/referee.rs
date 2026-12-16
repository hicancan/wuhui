//! Authority to move, clocks, forced passes and rulings for one contest.
use super::{Fault, Forfeit, GameRecord, GameScore, Ply};
use crate::{Move, OthelloState, Score, Side};
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// How much thinking time each side gets; the match owns it and enforces it as a hard limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct TimeControl {
    /// Total time per side for the whole game; `None` leaves the game untimed.
    pub game: Option<Duration>,
    /// Added to the mover's remaining time after each of its moves.
    pub increment: Duration,
    /// Limit for every single move.
    pub per_move: Option<Duration>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Clocks {
    pub control: TimeControl,
    /// Remaining game time per side (meaningful when `control.game` is set), indexed by `Side`.
    pub remaining: [Duration; 2],
}

impl Clocks {
    pub fn new(control: TimeControl) -> Self {
        let total = control.game.unwrap_or_default();
        Self {
            control,
            remaining: [total; 2],
        }
    }

    /// The longest `side` may think on its next move, or `None` when unbounded.
    pub fn limit(&self, side: Side) -> Option<Duration> {
        let game = self.control.game.map(|_| self.remaining[side as usize]);
        match (game, self.control.per_move) {
            (Some(g), Some(m)) => Some(g.min(m)),
            (g, m) => g.or(m),
        }
    }

    /// Remaining time when a player is polled again during the same turn.
    /// This is a view. The referee charges the complete turn exactly once.
    pub fn during(mut self, side: Side, elapsed: Duration) -> Self {
        self.remaining[side as usize] = self.remaining[side as usize].saturating_sub(elapsed);
        self.control.per_move = self.control.per_move.map(|m| m.saturating_sub(elapsed));
        self
    }

    /// Charge `used` to `side`; `false` when it overstepped its limit (a time forfeit).
    pub fn spend(&mut self, side: Side, used: Duration) -> bool {
        let within = self.limit(side).is_none_or(|limit| used <= limit);
        let rem = &mut self.remaining[side as usize];
        *rem = rem.saturating_sub(used);
        if within {
            *rem = rem.saturating_add(self.control.increment);
        }
        within
    }
}

/// A seat's answer: the move, and what it knows about the position it was chosen in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reply {
    pub mv: Move,
    pub value: Option<Score>,
    pub best: Option<Move>,
    pub exact: bool,
}

impl Reply {
    pub fn into_ply(self, spent: Duration) -> Ply {
        Ply {
            mv: self.mv,
            value: self.value,
            best: self.best,
            exact: self.exact,
            time_ms: Some(u32::try_from(spent.as_millis()).unwrap_or(u32::MAX)),
        }
    }

    pub const fn bare(mv: Move) -> Self {
        Self {
            mv,
            value: None,
            best: None,
            exact: false,
        }
    }
}

/// Whoever chooses the moves of one color: an engine, a human, a remote or child process.
pub trait Seat {
    /// Cumulative search work of this seat, when the player can account for it.
    fn nodes(&self) -> Option<u64> {
        None
    }

    /// Choose a move at `position`, the position after the last ply of `game`, where the mover has
    /// at least one legal move. `clocks` say how long the mover may take.
    fn play(
        &mut self,
        game: &GameRecord,
        position: &OthelloState,
        clocks: &Clocks,
    ) -> Result<Reply, String>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub record: GameRecord,
    /// Thinking time charged to each side, indexed by `Side`.
    pub used: [Duration; 2],
}

impl Outcome {
    /// A seat could not sit down, before either player's first turn.
    pub fn seat_failure(record: GameRecord, side: Side, reason: String) -> Self {
        let mut referee = Referee::new(record, TimeControl::default());
        if referee.mover().is_some() {
            referee.forfeit(side, Fault::SeatFailure { reason }, Duration::ZERO);
        }
        referee.outcome().expect("the game has ended")
    }

    pub fn offender(&self) -> Option<Side> {
        self.record.forfeit().map(|loss| loss.side)
    }

    /// Black's points: 1 for a win, 1/2 for a draw, 0 for a loss; an offender loses.
    pub fn black_points(&self) -> f64 {
        match (self.offender(), self.record.black_discs()) {
            (Some(s), _) => f64::from(u8::from(s == Side::White)),
            (None, Some(d)) => f64::from(d.signum() + 1) / 2.0,
            (None, None) => unreachable!("a finished game ends in a terminal position"),
        }
    }

    /// The game seen from the seat that played Black when `black`, otherwise from White's.
    pub fn score(&self, black: bool) -> GameScore {
        let bp = self.black_points();
        let sign = if black { 1 } else { -1 };
        GameScore {
            points: if black { bp } else { 1.0 - bp },
            discs: self.record.black_discs().map(|d| sign * d),
        }
    }
}

/// The referee of one game: it keeps the record and the clocks, plays the forced passes, accepts
/// only legal moves and ends the game when the board does or a seat breaks a rule.
#[derive(Debug, Clone)]
pub struct Referee {
    record: GameRecord,
    /// The position after the last ply.
    position: OthelloState,
    clocks: Clocks,
    used: [Duration; 2],
}

impl Referee {
    /// Referee `opening` to its end under `control`; the time its plies record is already spent.
    pub fn new(opening: GameRecord, control: TimeControl) -> Self {
        let mut referee = Self {
            position: opening.start,
            record: opening,
            clocks: Clocks::new(control),
            used: [Duration::ZERO; 2],
        };
        referee.resume();
        referee
    }

    pub fn record(&self) -> &GameRecord {
        &self.record
    }

    /// The position after the last ply.
    pub fn position(&self) -> OthelloState {
        self.position
    }

    pub fn clocks(&self) -> &Clocks {
        &self.clocks
    }

    /// The side to move, who has a legal move; `None` once the game has ended.
    pub fn mover(&self) -> Option<Side> {
        (self.record.forfeit.is_none() && self.position.legal_mask() != 0)
            .then_some(self.position.turn)
    }

    /// An automatic seat owes no decision when there is just one legal move.
    pub fn forced_reply(&self) -> Option<Reply> {
        let legal = self.position.legal_mask();
        legal
            .is_power_of_two()
            .then(|| Reply::bare(Move(legal.trailing_zeros() as u8)))
    }

    /// The finished game, once it has ended.
    pub fn outcome(&self) -> Option<Outcome> {
        self.mover().is_none().then(|| Outcome {
            record: self.record.clone(),
            used: self.used,
        })
    }

    /// The mover's `reply` after `spent` thinking. An illegal move is refused (`false`) and changes
    /// nothing; a legal one is charged to the mover's clock and recorded, unless it came too late,
    /// which ends the game by time forfeit.
    pub fn play(&mut self, reply: Reply, spent: Duration) -> bool {
        let Some(side) = self.mover() else {
            return false;
        };
        let ply = reply.into_ply(spent);
        if !self.position.is_legal(ply.mv) || !ply.valid_for(&self.position) {
            return false;
        }
        if !self.expire(spent) {
            self.used[side as usize] += spent;
            self.clocks.spend(side, spent);
            self.record.plies.push(ply);
            self.position = self.position.apply_move(reply.mv);
            self.settle();
        }
        true
    }

    /// An attempt by a seat is binding. A tap on the board in the wrong
    /// place is not a submission and can be tried with `play` instead.
    pub fn submit(&mut self, answer: Result<Reply, String>, spent: Duration) {
        let Some(side) = self.mover() else { return };
        let cause = match answer {
            Ok(reply) if self.play(reply, spent) => return,
            Ok(reply) if reply.mv.0 <= Move::PASS.0 && !self.position.is_legal(reply.mv) => {
                Fault::Illegal { mv: reply.mv }
            }
            Ok(_) => Fault::SeatFailure {
                reason: "invalid reply".into(),
            },
            Err(reason) => Fault::SeatFailure { reason },
        };
        if !self.expire(spent) {
            self.forfeit(side, cause, spent);
        }
    }

    /// A deadline can pass without a reply. Do not charge a running clock on polling.
    pub fn expire(&mut self, spent: Duration) -> bool {
        if let Some(side) = self.mover()
            && self.clocks.limit(side).is_some_and(|limit| spent > limit)
        {
            self.forfeit(side, Fault::Timeout, spent);
            return true;
        }
        false
    }

    fn forfeit(&mut self, side: Side, cause: Fault, spent: Duration) {
        self.record.forfeit = Some(Forfeit {
            side,
            cause,
            time_ms: u32::try_from(spent.as_millis()).unwrap_or(u32::MAX),
        });
        self.charge_failure(side, spent);
    }

    fn charge_failure(&mut self, side: Side, spent: Duration) {
        self.used[side as usize] += spent;
        let rem = &mut self.clocks.remaining[side as usize];
        *rem = rem.saturating_sub(spent);
    }

    /// Cut the game back to its position `at` (the start is 0) and play on from there. `false`
    /// when `at` is outside the played portion, including inside a prescribed opening.
    pub fn branch(&mut self, at: usize) -> bool {
        if !(self.record.opening_len()..=self.record.plies.len()).contains(&at) {
            return false;
        }
        self.record.plies.truncate(at);
        self.record.forfeit = None;
        self.resume();
        true
    }

    /// Take the game up after its last ply: the clocks hold what the plies record, then the
    /// forced passes are played.
    fn resume(&mut self) {
        self.clocks = Clocks::new(self.clocks.control);
        self.used = [Duration::ZERO; 2];
        for (ply, pos) in self.record.plies.iter().zip(self.record.positions()) {
            if let Some(ms) = ply.time_ms {
                let spent = Duration::from_millis(ms.into());
                self.used[pos.turn as usize] += spent;
                self.clocks.spend(pos.turn, spent);
            }
        }
        if let Some(loss) = self.record.forfeit() {
            self.charge_failure(loss.side, Duration::from_millis(loss.time_ms.into()));
        }
        self.position = self.record.last_position();
        self.settle();
    }

    /// Play the forced passes and notice the end of the board.
    fn settle(&mut self) {
        if self.record.forfeit.is_none()
            && self.position.legal_mask() == 0
            && !self.position.is_terminal()
        {
            self.record.plies.push(Ply::bare(Move::PASS));
            self.position = self.position.apply_move(Move::PASS);
        }
    }
}

/// Play `opening` to its end between `seats` (indexed by `Side`) under `control`.
/// The referee handles passes and sole moves. Only decisions reach a seat, timed
/// with the monotonic clock `now` and checked for legality and its time limit.
pub fn play(
    opening: GameRecord,
    seats: [&mut dyn Seat; 2],
    control: TimeControl,
    now: &mut dyn FnMut() -> Duration,
) -> Outcome {
    let mut referee = Referee::new(opening, control);
    while let Some(side) = referee.mover() {
        if let Some(only) = referee.forced_reply() {
            referee.submit(Ok(only), Duration::ZERO);
            continue;
        }
        let t0 = now();
        let reply =
            seats[side as usize].play(referee.record(), &referee.position(), referee.clocks());
        let spent = now().saturating_sub(t0);
        referee.submit(reply, spent);
    }
    referee.outcome().expect("the game has ended")
}
