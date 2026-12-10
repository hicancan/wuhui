//! One game: the record of its moves, the seats that choose them and the clocks that bound them.
//!
//! A game is a start position plus a sequence of plies; every position is derived from them by the
//! rules and never stored. The `.games` file (the only training-data and match-output format) is
//! read and written here and nowhere else.

use crate::Score;
use crate::board::{Move, OthelloState, Side, final_score_centi};
use std::time::Duration;

/// One move of a game and what the mover's seat reported about the position it was played from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ply {
    pub mv: Move,
    /// Value of the position before the move, mover's view, centi-discs.
    pub value: Option<Score>,
    /// The seat's preferred move, when it differs from or confirms `mv`.
    pub best: Option<Move>,
    /// `value` is the exact game-theoretic value.
    pub exact: bool,
    /// Thinking time charged to the mover.
    pub time_ms: Option<u32>,
}

impl Ply {
    /// A move with nothing known about it (opening moves, passes).
    pub const fn bare(mv: Move) -> Self {
        Self {
            mv,
            value: None,
            best: None,
            exact: false,
            time_ms: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameRecord {
    pub start: OthelloState,
    pub plies: Vec<Ply>,
}

impl GameRecord {
    pub const fn new(start: OthelloState) -> Self {
        Self {
            start,
            plies: Vec::new(),
        }
    }

    /// The game playing `moves` from `start`, or `None` if one of them is illegal.
    /// Passes are moves like any other and must appear explicitly.
    pub fn from_moves(start: OthelloState, moves: &[Move]) -> Option<Self> {
        let mut game = Self::new(start);
        moves
            .iter()
            .all(|&mv| game.push(Ply::bare(mv)))
            .then_some(game)
    }

    /// Append `ply` when its move is legal after the last ply; `false` leaves the game unchanged.
    pub fn push(&mut self, ply: Ply) -> bool {
        let legal = self.last_position().is_legal(ply.mv);
        if legal {
            self.plies.push(ply);
        }
        legal
    }

    /// The position before every ply, then the position after the last one.
    pub fn positions(&self) -> Vec<OthelloState> {
        let mut out = Vec::with_capacity(self.plies.len() + 1);
        let mut state = self.start;
        out.push(state);
        for ply in &self.plies {
            state = state.apply_move(ply.mv);
            out.push(state);
        }
        out
    }

    /// The position after the last ply.
    pub fn last_position(&self) -> OthelloState {
        self.plies
            .iter()
            .fold(self.start, |state, ply| state.apply_move(ply.mv))
    }

    /// Final disc difference from Black's view, once the game has reached its end.
    pub fn black_discs(&self) -> Option<i32> {
        let end = self.last_position();
        end.is_terminal()
            .then(|| final_score_centi(end.black, end.white) / 100)
    }
}

const MAGIC: &[u8; 4] = b"VRMG";
const VERSION: u16 = 1;
const PASS_CODE: u8 = 64;
const HAS_VALUE: u8 = 1;
const HAS_BEST: u8 = 2;
const IS_EXACT: u8 = 4;
const HAS_TIME: u8 = 8;

/// Start a `.games` file: magic, version and the provenance text (versions, command line, seed).
pub fn write_header(out: &mut Vec<u8>, provenance: &str) {
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&(provenance.len() as u32).to_le_bytes());
    out.extend_from_slice(provenance.as_bytes());
}

/// Append one game to a `.games` file.
pub fn write_game(out: &mut Vec<u8>, game: &GameRecord) {
    out.extend_from_slice(&game.start.black.to_le_bytes());
    out.extend_from_slice(&game.start.white.to_le_bytes());
    out.push(game.start.turn as u8);
    out.push(u8::try_from(game.plies.len()).expect("a game has at most 255 plies"));
    for ply in &game.plies {
        out.push(ply.mv.0);
        let flags = (u8::from(ply.value.is_some()) * HAS_VALUE)
            | (u8::from(ply.best.is_some()) * HAS_BEST)
            | (u8::from(ply.exact) * IS_EXACT)
            | (u8::from(ply.time_ms.is_some()) * HAS_TIME);
        out.push(flags);
        if let Some(v) = ply.value {
            out.extend_from_slice(
                &(v.clamp(i16::MIN.into(), i16::MAX.into()) as i16).to_le_bytes(),
            );
        }
        if let Some(b) = ply.best {
            out.push(b.0);
        }
        if let Some(t) = ply.time_ms {
            out.extend_from_slice(&t.to_le_bytes());
        }
    }
}

/// Read a `.games` file: its provenance text and every game, each checked to be legal by replay.
pub fn read(bytes: &[u8]) -> Result<(String, Vec<GameRecord>), String> {
    let mut r = Reader { bytes, at: 0 };
    if r.take(4)? != MAGIC {
        return Err("not a .games file (bad magic)".into());
    }
    let version = u16::from_le_bytes(r.array()?);
    if version != VERSION {
        return Err(format!("unsupported .games version {version}"));
    }
    let len = u32::from_le_bytes(r.array()?) as usize;
    let provenance = String::from_utf8(r.take(len)?.to_vec())
        .map_err(|_| "provenance is not UTF-8".to_string())?;
    let mut games = Vec::new();
    while r.at < bytes.len() {
        let black = u64::from_le_bytes(r.array()?);
        let white = u64::from_le_bytes(r.array()?);
        let turn = match r.byte()? {
            0 => Side::Black,
            1 => Side::White,
            t => return Err(format!("game {}: bad side to move {t}", games.len() + 1)),
        };
        let start = OthelloState { black, white, turn };
        if black & white != 0 {
            return Err(format!("game {}: overlapping discs", games.len() + 1));
        }
        let n = r.byte()? as usize;
        let mut plies = Vec::with_capacity(n);
        let mut state = start;
        for i in 0..n {
            let code = r.byte()?;
            let flags = r.byte()?;
            let mv = Move(code);
            if code > PASS_CODE || !state.is_legal(mv) {
                return Err(format!("game {}: illegal ply {}", games.len() + 1, i + 1));
            }
            let value = if flags & HAS_VALUE != 0 {
                Some(i16::from_le_bytes(r.array()?).into())
            } else {
                None
            };
            let best = if flags & HAS_BEST != 0 {
                Some(Move(r.byte()?))
            } else {
                None
            };
            let time_ms = if flags & HAS_TIME != 0 {
                Some(u32::from_le_bytes(r.array()?))
            } else {
                None
            };
            plies.push(Ply {
                mv,
                value,
                best,
                exact: flags & IS_EXACT != 0,
                time_ms,
            });
            state = state.apply_move(mv);
        }
        games.push(GameRecord { start, plies });
    }
    Ok((provenance, games))
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self.at + n;
        let slice = self
            .bytes
            .get(self.at..end)
            .ok_or_else(|| "truncated .games file".to_string())?;
        self.at = end;
        Ok(slice)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], String> {
        Ok(self.take(N)?.try_into().expect("slice has length N"))
    }

    fn byte(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }
}

/// How much thinking time each side gets; the match owns it and enforces it as a hard limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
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

    /// Charge `used` to `side`; `false` when it overstepped its limit (a time forfeit).
    pub fn spend(&mut self, side: Side, used: Duration) -> bool {
        let within = self.limit(side).is_none_or(|limit| used <= limit);
        let rem = &mut self.remaining[side as usize];
        *rem = rem.saturating_sub(used) + self.control.increment;
        within
    }
}

/// A seat's answer: the move, and what it knows about the position it was chosen in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reply {
    pub mv: Move,
    pub value: Option<Score>,
    pub best: Option<Move>,
    pub exact: bool,
}

impl Reply {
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
    /// Choose a move at `position`, the position after the last ply of `game`, where the mover has
    /// at least one legal move. `clocks` say how long the mover may take.
    fn play(
        &mut self,
        game: &GameRecord,
        position: &OthelloState,
        clocks: &Clocks,
    ) -> Result<Reply, String>;
}

/// Why a game stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum End {
    /// Neither side can move.
    Finished,
    /// `Side` answered a move that is not legal.
    Illegal(Side, Move),
    /// `Side` overstepped its clock.
    TimeForfeit(Side),
    /// `Side`'s seat could not produce a move.
    SeatFailure(Side, String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub record: GameRecord,
    pub end: End,
    /// Thinking time charged to each side, indexed by `Side`.
    pub used: [Duration; 2],
}

impl Outcome {
    /// The side that lost by breaking a rule of the match, if any.
    pub fn offender(&self) -> Option<Side> {
        match &self.end {
            End::Finished => None,
            End::Illegal(s, _) | End::TimeForfeit(s) | End::SeatFailure(s, _) => Some(*s),
        }
    }

    /// Black's points: 1 for a win, 1/2 for a draw, 0 for a loss; an offender loses.
    pub fn black_points(&self) -> f64 {
        match (self.offender(), self.record.black_discs()) {
            (Some(s), _) => f64::from(u8::from(s == Side::White)),
            (None, Some(d)) => f64::from(d.signum() + 1) / 2.0,
            (None, None) => unreachable!("a finished game ends in a terminal position"),
        }
    }
}

/// Play `opening` to its end between `seats` (indexed by `Side`) under `control`.
/// Forced passes are played by the referee; every other ply is asked of the mover's seat, timed
/// with the monotonic clock `now` and checked for legality and its time limit.
pub fn play(
    opening: GameRecord,
    seats: [&mut dyn Seat; 2],
    control: TimeControl,
    now: &mut dyn FnMut() -> Duration,
) -> Outcome {
    let mut record = opening;
    let mut position = record.last_position();
    let mut clocks = Clocks::new(control);
    let mut used = [Duration::ZERO; 2];
    let end = loop {
        if position.is_terminal() {
            break End::Finished;
        }
        let side = position.turn;
        if position.legal_mask() == 0 {
            record.plies.push(Ply::bare(Move::PASS));
            position = position.apply_move(Move::PASS);
            continue;
        }
        let t0 = now();
        let reply = seats[side as usize].play(&record, &position, &clocks);
        let spent = now().saturating_sub(t0);
        used[side as usize] += spent;
        let within = clocks.spend(side, spent);
        let reply = match reply {
            Ok(r) if within => r,
            Err(e) if within => break End::SeatFailure(side, e),
            _ => break End::TimeForfeit(side),
        };
        if reply.mv.is_pass() || !position.is_legal(reply.mv) {
            break End::Illegal(side, reply.mv);
        }
        record.plies.push(Ply {
            mv: reply.mv,
            value: reply.value,
            best: reply.best,
            exact: reply.exact,
            time_ms: Some(u32::try_from(spent.as_millis()).unwrap_or(u32::MAX)),
        });
        position = position.apply_move(reply.mv);
    };
    Outcome { record, end, used }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Plays the lowest legal square, optionally sleeping on a fake clock first.
    struct Lowest {
        think: Duration,
        clock: std::rc::Rc<std::cell::Cell<Duration>>,
    }

    impl Seat for Lowest {
        fn play(&mut self, _: &GameRecord, p: &OthelloState, _: &Clocks) -> Result<Reply, String> {
            self.clock.set(self.clock.get() + self.think);
            Ok(Reply {
                mv: Move(p.legal_mask().trailing_zeros() as u8),
                value: Some(-37),
                best: None,
                exact: false,
            })
        }
    }

    struct Fixed(Result<Move, String>);

    impl Seat for Fixed {
        fn play(&mut self, _: &GameRecord, _: &OthelloState, _: &Clocks) -> Result<Reply, String> {
            self.0.clone().map(Reply::bare)
        }
    }

    fn fake_clock() -> std::rc::Rc<std::cell::Cell<Duration>> {
        std::rc::Rc::new(std::cell::Cell::new(Duration::ZERO))
    }

    fn lowest(clock: &std::rc::Rc<std::cell::Cell<Duration>>, ms: u64) -> Lowest {
        Lowest {
            think: Duration::from_millis(ms),
            clock: clock.clone(),
        }
    }

    fn run(
        black: &mut dyn Seat,
        white: &mut dyn Seat,
        control: TimeControl,
        clock: &std::rc::Rc<std::cell::Cell<Duration>>,
    ) -> Outcome {
        let c = clock.clone();
        play(
            GameRecord::new(OthelloState::INITIAL),
            [black, white],
            control,
            &mut move || c.get(),
        )
    }

    #[test]
    fn full_game_with_passes_round_trips() {
        let clock = fake_clock();
        let (mut a, mut b) = (lowest(&clock, 3), lowest(&clock, 5));
        let out = run(&mut a, &mut b, TimeControl::default(), &clock);
        assert_eq!(out.end, End::Finished);
        let end = out.record.last_position();
        assert!(end.is_terminal());
        let positions = out.record.positions();
        let asked = |side| {
            (out.record.plies.iter().zip(&positions))
                .filter(|(p, s)| !p.mv.is_pass() && s.turn == side)
                .count() as u32
        };
        assert_eq!(
            out.used,
            [
                Duration::from_millis(3) * asked(Side::Black),
                Duration::from_millis(5) * asked(Side::White)
            ]
        );

        // Every pass is played exactly when the mover has no legal move, and only by the referee.
        for (ply, pos) in out.record.plies.iter().zip(out.record.positions()) {
            assert_eq!(ply.mv.is_pass(), pos.legal_mask() == 0);
            assert_eq!(ply.value.is_some(), !ply.mv.is_pass());
        }

        let mut game = out.record.clone();
        game.plies[0].best = Some(Move(19));
        game.plies[1].exact = true;
        game.plies[2].time_ms = None;
        let mut bytes = Vec::new();
        write_header(&mut bytes, "test provenance ✓");
        write_game(&mut bytes, &game);
        write_game(
            &mut bytes,
            &GameRecord::from_moves(OthelloState::INITIAL, &[Move::parse("f5").unwrap()]).unwrap(),
        );
        let (prov, games) = read(&bytes).unwrap();
        assert_eq!(prov, "test provenance ✓");
        assert_eq!(games.len(), 2);
        assert_eq!(games[0], game);
        assert_eq!(games[0].positions(), game.positions());
        assert_eq!(games[0].black_discs(), out.record.black_discs());
        assert_eq!(games[1].black_discs(), None);
        assert!(read(&bytes[..bytes.len() - 1]).is_err());
    }

    #[test]
    fn pass_positions_are_played_by_the_referee() {
        // Black X at a1, White O at b1 and c1: Black must pass only when nothing flanks.
        // Construct a position where White (to move) has no move but Black does.
        let start = OthelloState {
            black: 1 << 0,
            white: 1 << 1,
            turn: Side::White,
        };
        assert_eq!(start.legal_mask(), 0);
        assert!(!start.is_terminal());
        let clock = fake_clock();
        let (mut a, mut b) = (lowest(&clock, 1), lowest(&clock, 1));
        let c = clock.clone();
        let out = play(
            GameRecord::new(start),
            [&mut a, &mut b],
            TimeControl::default(),
            &mut move || c.get(),
        );
        assert_eq!(out.end, End::Finished);
        assert_eq!(out.record.plies[0], Ply::bare(Move::PASS));
        assert_eq!(out.record.plies[1].mv, Move::parse("c1").unwrap());
        assert_eq!(out.record.black_discs(), Some(64));
        assert_eq!(out.black_points(), 1.0);
    }

    #[test]
    fn push_accepts_exactly_the_legal_moves() {
        let mut game = GameRecord::new(OthelloState::INITIAL);
        assert!(!game.push(Ply::bare(Move::parse("a1").unwrap())));
        assert!(!game.push(Ply::bare(Move::PASS)));
        assert!(game.plies.is_empty());
        assert!(game.push(Ply::bare(Move::parse("f5").unwrap())));
        assert!(!game.push(Ply::bare(Move::parse("f5").unwrap())));
        assert_eq!(game.plies.len(), 1);

        // A pass is legal only when forced, and nothing is legal once the game is over.
        let start = OthelloState {
            black: 1 << 0,
            white: 1 << 1,
            turn: Side::White,
        };
        let mut game = GameRecord::new(start);
        assert!(!game.push(Ply::bare(Move::parse("c1").unwrap())));
        assert!(game.push(Ply::bare(Move::PASS)));
        assert!(!game.push(Ply::bare(Move::PASS)));
        assert!(game.push(Ply::bare(Move::parse("c1").unwrap())));
        assert!(game.last_position().is_terminal());
        assert!(!game.push(Ply::bare(Move::PASS)));
        assert_eq!(game.black_discs(), Some(64));
    }

    #[test]
    fn illegal_moves_and_failures_lose() {
        let clock = fake_clock();
        let mut good = lowest(&clock, 0);
        let mut bad = Fixed(Ok(Move::parse("a1").unwrap()));
        let out = run(&mut good, &mut bad, TimeControl::default(), &clock);
        assert_eq!(out.end, End::Illegal(Side::White, Move(0)));
        assert_eq!(out.record.plies.len(), 1);
        assert_eq!(out.black_points(), 1.0);

        let mut pass = Fixed(Ok(Move::PASS));
        let out = run(&mut pass, &mut good, TimeControl::default(), &clock);
        assert_eq!(out.end, End::Illegal(Side::Black, Move::PASS));
        assert_eq!(out.black_points(), 0.0);

        let mut broken = Fixed(Err("pipe closed".into()));
        let out = run(&mut broken, &mut good, TimeControl::default(), &clock);
        assert_eq!(out.end, End::SeatFailure(Side::Black, "pipe closed".into()));
    }

    #[test]
    fn clocks_forfeit_the_slow_side() {
        // 100 ms each, 10 ms increment: White spends 40 ms a move and falls on its 4th move;
        // Black spends 5 ms a move and never does.
        let control = TimeControl {
            game: Some(Duration::from_millis(100)),
            increment: Duration::from_millis(10),
            per_move: None,
        };
        let clock = fake_clock();
        let (mut fast, mut slow) = (lowest(&clock, 5), lowest(&clock, 40));
        let out = run(&mut fast, &mut slow, control, &clock);
        assert_eq!(out.end, End::TimeForfeit(Side::White));
        assert_eq!(out.black_points(), 1.0);
        let white_moves = out
            .record
            .plies
            .iter()
            .filter(|p| p.time_ms == Some(40))
            .count();
        assert_eq!(white_moves, 3);

        // A per-move limit forfeits on the first move that exceeds it.
        let control = TimeControl {
            per_move: Some(Duration::from_millis(30)),
            ..TimeControl::default()
        };
        let out = run(&mut fast, &mut slow, control, &clock);
        assert_eq!(out.end, End::TimeForfeit(Side::White));
        assert_eq!(out.record.plies.len(), 1);
        assert_eq!(out.used[Side::White as usize], Duration::from_millis(40));
    }
}
