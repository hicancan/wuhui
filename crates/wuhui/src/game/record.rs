//! A line of play and its binary representation. Positions are derived from the moves.
use crate::{Certainty, Move, OthelloState, Score, Side, final_score_centi};
use serde::{Deserialize, Serialize};

/// One move of a game and what the mover's seat reported about the position it was played from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ply {
    pub mv: Move,
    /// Value of the position before the move, mover's view, centi-discs.
    pub value: Option<Score>,
    /// The seat's preferred move, when it differs from or confirms `mv`.
    pub best: Option<Move>,
    /// The seat reports `value` as exact. This is part of the record, not an audit proof.
    pub exact: bool,
    /// Thinking time charged to the mover.
    pub time_ms: Option<u32>,
}

impl Ply {
    pub fn valid_for(&self, state: &OthelloState) -> bool {
        Certainty::point(self.exact).accepts(self.value)
            && self.best.is_none_or(|b| state.is_legal(b))
    }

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

/// The one way a game can end without a final board. No move was played.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Forfeit {
    pub side: Side,
    pub cause: Fault,
    /// Time spent on the unanswered turn. Not part of any legal ply.
    pub time_ms: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Fault {
    Illegal { mv: Move },
    Timeout,
    SeatFailure { reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameRecord {
    pub start: OthelloState,
    pub plies: Vec<Ply>,
    /// The first `opening_len` plies were prescribed before the seats took over.
    opening_len: usize,
    /// Exactly the non-board evidence. A natural end follows from the moves.
    pub(super) forfeit: Option<Forfeit>,
}

impl GameRecord {
    pub const fn new(start: OthelloState) -> Self {
        Self {
            start,
            plies: Vec::new(),
            opening_len: 0,
            forfeit: None,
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

    /// The corresponding prefix. Never edits the source line.
    pub fn prefix(&self, at: usize) -> Option<Self> {
        Some(Self {
            start: self.start,
            plies: self.plies.get(..at)?.to_vec(),
            opening_len: self.opening_len.min(at),
            forfeit: None,
        })
    }

    /// Supply the whole line as the starting point for a new game.
    pub fn into_opening(mut self) -> Self {
        for p in &mut self.plies {
            *p = Ply::bare(p.mv);
        }
        self.opening_len = self.plies.len();
        self.forfeit = None;
        self
    }

    pub fn opening_len(&self) -> usize {
        self.opening_len
    }

    /// An unannotated game can have choices. A supplied opening never does.
    pub fn decisions(&self) -> impl DoubleEndedIterator<Item = (usize, OthelloState)> {
        self.positions()
            .into_iter()
            .take(self.plies.len())
            .enumerate()
            .skip(self.opening_len)
            .filter(|(_, p)| p.legal_mask().count_ones() > 1)
    }

    /// Append `ply` when its move is legal after the last ply; `false` leaves the game unchanged.
    pub fn push(&mut self, ply: Ply) -> bool {
        let state = self.last_position();
        let legal = self.forfeit.is_none() && state.is_legal(ply.mv) && ply.valid_for(&state);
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

    pub fn forfeit(&self) -> Option<&Forfeit> {
        self.forfeit.as_ref()
    }

    /// Final disc difference from Black's view, once the game has reached its end.
    pub fn black_discs(&self) -> Option<i32> {
        if self.forfeit.is_some() {
            return None;
        }
        let end = self.last_position();
        end.is_terminal()
            .then(|| final_score_centi(end.black, end.white) / 100)
    }
}

const MAGIC: &[u8; 4] = b"WHGM";
const VERSION: u16 = 1;
const PASS_CODE: u8 = 64;
const HAS_VALUE: u8 = 1;
const HAS_BEST: u8 = 2;
const IS_EXACT: u8 = 4;
const HAS_TIME: u8 = 8;
const PRESCRIBED: u8 = 16;

/// Start a `.games` file: magic, version and the provenance text (versions, command line, seed).
pub fn write_header(out: &mut Vec<u8>, provenance: &str) {
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&(provenance.len() as u32).to_le_bytes());
    out.extend_from_slice(provenance.as_bytes());
}

/// One independently appendable game. The low bit of the start byte is the
/// colour. The remaining bits describe a ruling following the legal plies.
/// Natural games have no tail, including the training corpus.
pub fn write_game(out: &mut Vec<u8>, game: &GameRecord) {
    out.extend_from_slice(&game.start.black.to_le_bytes());
    out.extend_from_slice(&game.start.white.to_le_bytes());
    let tag = match game.forfeit().map(|loss| &loss.cause) {
        None => 0,
        Some(Fault::Illegal { .. }) => 1,
        Some(Fault::Timeout) => 2,
        Some(Fault::SeatFailure { .. }) => 3,
    };
    out.push(game.start.turn as u8 | tag << 1);
    out.push(u8::try_from(game.plies.len()).expect("a game has at most 255 plies"));
    for (i, ply) in game.plies.iter().enumerate() {
        out.push(ply.mv.0);
        let flags = (u8::from(ply.value.is_some()) * HAS_VALUE)
            | (u8::from(ply.best.is_some()) * HAS_BEST)
            | (u8::from(ply.exact) * IS_EXACT)
            | (u8::from(ply.time_ms.is_some()) * HAS_TIME)
            | (u8::from(i < game.opening_len) * PRESCRIBED);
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
    if let Some(loss) = game.forfeit() {
        out.push(loss.side as u8);
        out.extend_from_slice(&loss.time_ms.to_le_bytes());
        match &loss.cause {
            Fault::Illegal { mv } => out.push(mv.0),
            Fault::Timeout => {}
            Fault::SeatFailure { reason } => {
                out.extend_from_slice(&(reason.len() as u32).to_le_bytes());
                out.extend_from_slice(reason.as_bytes());
            }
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
        let tag = r.byte()?;
        let turn = if tag & 1 == 0 {
            Side::Black
        } else {
            Side::White
        };
        let tag = tag >> 1;
        if tag > 3 {
            return Err(format!("game {}: unknown ruling", games.len() + 1));
        }
        let start = OthelloState { black, white, turn };
        if black & white != 0 {
            return Err(format!("game {}: overlapping discs", games.len() + 1));
        }
        let n = r.byte()? as usize;
        let mut plies = Vec::with_capacity(n);
        let mut opening_len = 0;
        let mut state = start;
        for i in 0..n {
            let code = r.byte()?;
            let flags = r.byte()?;
            if flags == PRESCRIBED && i == opening_len {
                opening_len += 1;
            } else if flags & !(HAS_VALUE | HAS_BEST | IS_EXACT | HAS_TIME) != 0 {
                return Err(format!(
                    "game {}: invalid flags at ply {}",
                    games.len() + 1,
                    i + 1
                ));
            }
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
            let ply = Ply {
                mv,
                value,
                best,
                exact: flags & IS_EXACT != 0,
                time_ms,
            };
            if !ply.valid_for(&state) {
                return Err(format!(
                    "game {}: invalid observation at ply {}",
                    games.len() + 1,
                    i + 1
                ));
            }
            plies.push(ply);
            state = state.apply_move(mv);
        }
        let forfeit = if tag == 0 {
            None
        } else {
            let side = match r.byte()? {
                0 => Side::Black,
                1 => Side::White,
                _ => return Err("invalid offender".into()),
            };
            // A seat may fail to start before the very first turn, including
            // the second seat. Time and illegal moves require a running turn.
            if state.is_terminal() || (tag != 3 && (state.turn != side || state.legal_mask() == 0))
            {
                return Err(format!(
                    "game {}: ruling disagrees with board",
                    games.len() + 1
                ));
            }
            let time_ms = u32::from_le_bytes(r.array()?);
            let cause = match tag {
                1 => {
                    let mv = Move(r.byte()?);
                    if mv.0 > PASS_CODE || state.is_legal(mv) {
                        return Err(format!(
                            "game {}: invalid illegal-move ruling",
                            games.len() + 1
                        ));
                    }
                    Fault::Illegal { mv }
                }
                2 => Fault::Timeout,
                3 => {
                    let len = u32::from_le_bytes(r.array()?) as usize;
                    let reason = String::from_utf8(r.take(len)?.to_vec())
                        .map_err(|_| "invalid seat failure message")?;
                    Fault::SeatFailure { reason }
                }
                _ => unreachable!(),
            };
            Some(Forfeit {
                side,
                cause,
                time_ms,
            })
        };
        games.push(GameRecord {
            start,
            plies,
            opening_len,
            forfeit,
        });
    }
    Ok((provenance, games))
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self.at.checked_add(n).ok_or("truncated .games file")?;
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
