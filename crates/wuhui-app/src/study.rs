//! Study an immutable recorded game. The cursor, hypothetical moves, retained
//! lines and analysis each have a separate lifetime. Only a new practice match
//! can commit moves. No action here mutates the contest the record came from.

use crate::archive::{Archive, Chapter, History, Variation};
use crate::view::{self, AuditView, GameResult, PositionView};
use crate::{Engine, Match, Player, Position, Seat, WuhuiError};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex, MutexGuard};
use wuhui::audit::{self, Audit, LossSummary};
use wuhui::game::{GameRecord, Ply, Referee};
use wuhui::{Move, Side};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StudyAction {
    Select { index: u32 },
    Seek { at: u32 },
    Begin,
    Place { mv: Move },
    Undo,
    Return,
    Keep,
    Revisit { index: u32 },
    Remove { index: u32 },
}

#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct LineView {
    pub positions: Vec<PositionView>,
    pub plies: Vec<Ply>,
    pub result: Option<GameResult>,
}

impl LineView {
    fn of(record: &GameRecord, referee: &Referee) -> Self {
        Self {
            positions: view::positions(record),
            plies: record.plies.clone(),
            result: view::result(referee),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SavedLine {
    pub at: u32,
    pub moves: Vec<Move>,
}

/// Quantities on the selected alternatives that follow from the rules alone.
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Comparison {
    pub played_flips: u32,
    pub best_flips: u32,
    pub forces_pass: bool,
    pub next_only: Option<Move>,
}

#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct StudyView {
    pub index: u32,
    pub count: u32,
    pub original: LineView,
    pub opening_len: u32,
    pub black: Option<Player>,
    pub white: Option<Player>,
    /// Index in original.positions, before original.plies[at].
    pub at: u32,
    pub draft: Option<LineView>,
    pub saved: Vec<SavedLine>,
    /// Decisions only. Missing plies and exact zeroes are different.
    pub rows: Vec<AuditView>,
    pub decisions: u32,
    pub losses: Vec<LossSummary>,
    pub last_chance: Option<u32>,
    /// An earlier confirmed reversal for that same player, not the opponent's reply.
    pub previous_loss: Option<u32>,
    /// A maximum over the entire game, certified even if individual values are ranges.
    pub largest: Option<u32>,
    /// A different question: the largest loss among the exact observations so far.
    pub largest_known: Option<u32>,
    pub comparison: Option<Comparison>,
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct Study {
    state: Mutex<State>,
}

struct State {
    book: Archive,
    audit: Audit,
    decisions: Vec<usize>,
}

impl State {
    fn chapter(&self) -> &Chapter {
        &self.book.chapters[self.book.index]
    }
    fn chapter_mut(&mut self) -> &mut Chapter {
        &mut self.book.chapters[self.book.index]
    }
    fn reset(&mut self) {
        self.audit = Audit::default();
        let game = &self.chapter().game;
        self.decisions = game.decisions().map(|(i, _)| i).collect();
    }

    fn next(&self) -> Option<usize> {
        let pending = |i: &usize| !self.audit.rows().iter().any(|r| r.ply == *i);
        let focus = self.chapter().notes.focus.map(|i| i as usize);
        focus
            .filter(|i| self.decisions.contains(i) && pending(i))
            .or_else(|| self.decisions.iter().rev().copied().find(pending))
    }

    fn last_chance(&self) -> Option<u32> {
        audit::last_chance(&self.chapter().game, self.audit.rows()).map(|p| p as u32)
    }

    fn at(&self) -> u32 {
        self.chapter()
            .notes
            .focus
            .or_else(|| self.last_chance())
            .unwrap_or(self.chapter().game.plies.len() as u32)
    }

    fn apply(&mut self, action: StudyAction) -> Result<(), WuhuiError> {
        use StudyAction::*;
        let at = self.at();
        let ch = self.chapter_mut();
        let notes = &mut ch.notes;
        let missing = || WuhuiError::new("unknown variation");
        match action {
            Select { index } => {
                if index as usize >= self.book.chapters.len() {
                    return Err(WuhuiError::new("unknown game"));
                }
                self.book.index = index as usize;
                self.reset();
            }
            Seek { at } => {
                if at as usize > ch.game.plies.len() {
                    return Err(WuhuiError::new("unknown position"));
                }
                notes.keep();
                notes.focus = Some(at);
            }
            Begin | Place { .. } => {
                let mut v = notes.draft.clone().unwrap_or(Variation {
                    at,
                    moves: Vec::new(),
                });
                if let Place { mv } = action {
                    v.moves.push(mv);
                }
                v.replay(&ch.game)?;
                notes.focus = Some(at);
                notes.draft = Some(v);
            }
            Undo => {
                let v = notes.draft.as_mut().ok_or_else(missing)?;
                v.moves
                    .pop()
                    .ok_or_else(|| WuhuiError::new("already at the fork"))?;
            }
            Return => {
                notes.draft = None;
            }
            Keep => {
                if notes.draft.as_ref().is_none_or(|v| v.moves.is_empty()) {
                    return Err(missing());
                }
                notes.keep();
            }
            Revisit { index } => {
                if notes.draft.is_some() {
                    return Err(WuhuiError::new(
                        "keep or leave this variation before revisiting another",
                    ));
                }
                let v = notes.lines.get(index as usize).ok_or_else(missing)?;
                notes.focus = Some(v.at);
                notes.draft = Some(v.clone());
            }
            Remove { index } => {
                if index as usize >= notes.lines.len() {
                    return Err(missing());
                }
                notes.lines.remove(index as usize);
            }
        }
        Ok(())
    }
}

impl Study {
    fn new(book: Archive) -> Self {
        let mut s = State {
            book,
            audit: Audit::default(),
            decisions: vec![],
        };
        s.reset();
        Self {
            state: Mutex::new(s),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Study {
    #[cfg_attr(feature = "uniffi", uniffi::constructor)]
    pub fn open(bytes: Vec<u8>) -> Result<Self, WuhuiError> {
        Ok(Self::new(Archive::read(&bytes)?))
    }

    #[cfg_attr(feature = "uniffi", uniffi::constructor)]
    pub fn from_match(game: Arc<Match>) -> Self {
        Self::new(Archive::new(vec![game.chapter()]))
    }

    /// A standalone diagram has no historical players or fabricated opening.
    #[cfg_attr(feature = "uniffi", uniffi::constructor)]
    pub fn diagram(position: Position) -> Self {
        let referee = Referee::new(GameRecord::new(position), Default::default());
        Self::new(Archive::new(vec![Chapter::new(
            referee.record().clone(),
            History::default(),
        )]))
    }

    pub fn act(&self, action: StudyAction) -> Result<StudyView, WuhuiError> {
        self.lock().apply(action)?;
        Ok(self.view())
    }

    pub fn export(&self) -> Vec<u8> {
        self.lock().book.bytes()
    }

    /// Start a separate practice game with explicitly chosen seats and fresh clocks.
    pub fn practice(&self, black: Seat, white: Seat) -> Result<Match, WuhuiError> {
        let s = self.lock();
        let chapter = s.chapter();
        let mut prefix = chapter
            .game
            .prefix(s.at() as usize)
            .ok_or_else(|| WuhuiError::new("unknown position"))?;
        if let Some(line) = &chapter.notes.draft {
            prefix
                .plies
                .extend_from_slice(&line.replay(&chapter.game)?.record().plies);
        }
        Ok(Match::from_opening(
            prefix.into_opening(),
            [black, white],
            None,
        ))
    }

    /// Wait for no lock while solving a decision. A late answer belongs to
    /// its original chapter and can never change the user's explicit focus.
    pub fn audit_step(&self, engine: Arc<Engine>) -> bool {
        let (index, game, at, known) = {
            let s = self.lock();
            let Some(at) = s.next() else {
                return false;
            };
            (
                s.book.index,
                s.chapter().game.clone(),
                at,
                s.audit.rows().to_vec(),
            )
        };
        let Some(row) = engine.audit_record(&game, at, &known) else {
            return false;
        };
        let mut s = self.lock();
        if s.book.index != index || s.audit.rows().iter().any(|m| m.ply == at) {
            return false;
        }
        s.audit.include(&game, row);
        s.next().is_some()
    }

    pub fn view(&self) -> StudyView {
        let s = self.lock();
        let ch = s.chapter();
        let at = s.at();
        let notes = &ch.notes;
        let original = LineView::of(&ch.game, &ch.referee());
        let draft = notes.draft.as_ref().map(|v| {
            let r = v.replay(&ch.game).expect("validated variation");
            LineView::of(r.record(), &r)
        });
        let saved = notes
            .lines
            .iter()
            .map(|v| SavedLine {
                at: v.at,
                moves: v.moves.clone(),
            })
            .collect();
        let mut rows: Vec<AuditView> = s
            .audit
            .rows()
            .iter()
            .copied()
            .map(AuditView::from)
            .collect();
        rows.sort_by_key(|a| (std::cmp::Reverse(a.regret), a.ply));
        let last_chance = s.last_chance();
        let previous_loss = last_chance.and_then(|at| {
            let side = original.positions[at as usize].turn;
            rows.iter()
                .filter(|r| r.side == side && r.ply < at && r.lost_lead)
                .map(|r| r.ply)
                .max()
        });
        let losses = s.audit.losses().to_vec();
        let largest = rows
            .first()
            .filter(|a| {
                rows.len() == s.decisions.len()
                    && a.loss.lower > 0
                    && rows.iter().skip(1).all(|b| a.loss.lower >= b.loss.upper)
            })
            .map(|a| a.ply);
        let largest_known = rows
            .iter()
            .find(|r| r.loss.exact() && r.regret > 0)
            .map(|r| r.ply);
        let comparison = rows
            .iter()
            .find(|a| a.ply == at)
            .and_then(|a| a.best.filter(|&mv| mv != a.played).map(|mv| (a.played, mv)))
            .map(|(played, best)| {
                let pos = original.positions[at as usize].position;
                let flips = |mv: Move| {
                    original.positions[at as usize]
                        .legal
                        .iter()
                        .find(|p| p.mv == mv)
                        .expect("audited move is legal")
                        .flips as u32
                };
                let next = pos.apply_move(best);
                let forces_pass = next.legal_mask() == 0 && !next.is_terminal();
                let again = if forces_pass {
                    next.apply_move(Move::PASS).legal_mask()
                } else {
                    0
                };
                Comparison {
                    played_flips: flips(played),
                    best_flips: flips(best),
                    forces_pass,
                    next_only: again
                        .is_power_of_two()
                        .then(|| Move(again.trailing_zeros() as u8)),
                }
            });
        StudyView {
            index: s.book.index as u32,
            count: s.book.chapters.len() as u32,
            original,
            opening_len: s.chapter().game.opening_len() as u32,
            black: notes.history.player(at, Side::Black),
            white: notes.history.player(at, Side::White),
            at,
            draft,
            saved,
            rows,
            decisions: s.decisions.len() as u32,
            losses,
            last_chance,
            previous_loss,
            largest,
            largest_known,
            comparison,
        }
    }
}
