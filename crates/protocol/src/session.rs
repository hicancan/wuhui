use gamecore::{Certainty, Score};
use othello::{Move, OthelloState, Side};
use serde::{Deserialize, Serialize};

/// Unified seat abstraction: one mechanism covers PvP, PvE, AI-vs-AI, and external WebSocket engines.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Seat {
    Human,
    LocalEngine { engine: String, search: String },
    RemoteWs { url: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub state: OthelloState,
    pub last_move: Option<Move>,
    /// Evaluation from Black's perspective (centi-discs in [-6400, +6400]) for timeline graphing.
    pub eval_black: Option<Score>,
    pub certainty: Option<Certainty>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Blunder {
    pub ply: usize,
    pub side: Side,
    pub played: String,
    pub swing_centi: Score,
    pub eval_before_black: Score,
    pub eval_after_black: Score,
}

/// Immutable-history match controller supporting undo, time-travel, live branching, and blunder detection.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MatchSession {
    pub history: Vec<HistoryEntry>,
    pub cursor: usize,
    pub black: Seat,
    pub white: Seat,
}

impl MatchSession {
    pub fn new(black: Seat, white: Seat) -> Self {
        Self::from_start(OthelloState::INITIAL, black, white)
    }

    pub fn from_start(start: OthelloState, black: Seat, white: Seat) -> Self {
        Self {
            history: vec![HistoryEntry {
                state: start,
                last_move: None,
                eval_black: Some(0),
                certainty: Some(Certainty::Heuristic),
            }],
            cursor: 0,
            black,
            white,
        }
    }

    pub fn current(&self) -> &HistoryEntry {
        &self.history[self.cursor]
    }

    pub fn state(&self) -> OthelloState {
        self.history[self.cursor].state
    }

    pub fn active_seat(&self) -> &Seat {
        match self.state().turn {
            Side::Black => &self.black,
            Side::White => &self.white,
        }
    }

    /// Play a legal move at the current cursor. If viewing a historical ply, cleanly forks a new branch.
    pub fn play(&mut self, m: Move) -> Result<OthelloState, String> {
        let cur = self.state();
        if cur.is_terminal() {
            return Err("game is already over".to_string());
        }
        if !cur.is_legal(m) {
            return Err(format!("illegal move: {m}"));
        }
        let next = cur.apply_move(m);
        self.history.truncate(self.cursor + 1);
        self.history.push(HistoryEntry {
            state: next,
            last_move: Some(m),
            eval_black: None,
            certainty: None,
        });
        self.cursor = self.history.len() - 1;
        Ok(next)
    }

    pub fn set_eval(&mut self, idx: usize, score_for_mover: Score, certainty: Certainty) {
        if let Some(entry) = self.history.get_mut(idx) {
            let black_score = match entry.state.turn {
                Side::Black => score_for_mover,
                Side::White => -score_for_mover,
            };
            entry.eval_black = Some(black_score);
            entry.certainty = Some(certainty);
        }
    }

    pub fn jump_to(&mut self, idx: usize) {
        if idx < self.history.len() {
            self.cursor = idx;
        }
    }

    pub fn undo(&mut self) -> bool {
        if self.cursor > 0 {
            self.cursor -= 1;
            true
        } else {
            false
        }
    }

    pub fn redo(&mut self) -> bool {
        if self.cursor + 1 < self.history.len() {
            self.cursor += 1;
            true
        } else {
            false
        }
    }

    /// Detect largest mistakes where the mover's expected disc advantage dropped by >= `threshold_centi`.
    pub fn detect_blunders(&self, threshold_centi: Score) -> Vec<Blunder> {
        let mut out = Vec::new();
        for i in 1..self.history.len() {
            let prev = &self.history[i - 1];
            let curr = &self.history[i];
            let (Some(eb), Some(ea), Some(mv)) = (prev.eval_black, curr.eval_black, curr.last_move)
            else {
                continue;
            };
            if mv.is_pass() {
                continue;
            }
            let mover = prev.state.turn;
            // Swing from mover's viewpoint (negative = mistake)
            let delta = match mover {
                Side::Black => ea - eb,
                Side::White => eb - ea,
            };
            if delta <= -threshold_centi {
                out.push(Blunder {
                    ply: i,
                    side: mover,
                    played: mv.to_algebraic(),
                    swing_centi: delta,
                    eval_before_black: eb,
                    eval_after_black: ea,
                });
            }
        }
        out.sort_by_key(|b| b.swing_centi);
        out
    }
}
