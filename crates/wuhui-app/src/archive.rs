//! A .games file always contains just the recorded games. Its optional provenance
//! can carry credits and notes. A variation is anchored to a real prefix
//! and never becomes another result or a training game.

use crate::{Player, WuhuiError};
use serde::{Deserialize, Serialize};
use wuhui::game::{self, GameRecord, Referee, Reply, TimeControl};
use wuhui::{Move, Side};

/// The first move of a stretch played by one player. Unknown authors are absent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Credit {
    pub at: u32,
    pub side: Side,
    pub player: Player,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct History {
    pub credits: Vec<Credit>,
    pub control: Option<TimeControl>,
}

impl History {
    pub fn credit(&mut self, at: u32, side: Side, player: Player) {
        if self.player(at, side) != Some(player) {
            self.credits.push(Credit { at, side, player });
        }
    }

    pub fn player(&self, at: u32, side: Side) -> Option<Player> {
        self.credits
            .iter()
            .rev()
            .find(|c| c.side == side && c.at <= at)
            .map(|c| c.player)
    }

    pub fn truncate(&mut self, at: u32) {
        self.credits.retain(|c| c.at < at);
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Variation {
    pub at: u32,
    /// Choices only. The referee reconstructs forced passes.
    pub moves: Vec<Move>,
}

impl Variation {
    pub fn replay(&self, game: &GameRecord) -> Result<Referee, WuhuiError> {
        let start = game
            .positions()
            .get(self.at as usize)
            .copied()
            .filter(|p| p.legal_mask() != 0)
            .ok_or_else(|| WuhuiError::new("a variation must start at a playable position"))?;
        let mut branch = Referee::new(GameRecord::new(start), TimeControl::default());
        for &mv in &self.moves {
            if !branch.play(Reply::bare(mv), std::time::Duration::ZERO) {
                return Err(WuhuiError::new("illegal move in variation"));
            }
        }
        Ok(branch)
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct Notes {
    pub history: History,
    pub focus: Option<u32>,
    pub lines: Vec<Variation>,
    pub draft: Option<Variation>,
}

impl Notes {
    /// Changing focus preserves a nonempty draft. Only an explicit return discards it.
    pub fn keep(&mut self) {
        if let Some(v) = self.draft.take()
            && !v.moves.is_empty()
            && !self.lines.contains(&v)
        {
            self.lines.push(v);
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Chapter {
    pub game: GameRecord,
    pub notes: Notes,
}

impl Chapter {
    pub fn new(game: GameRecord, history: History) -> Self {
        Self {
            game,
            notes: Notes {
                history,
                ..Default::default()
            },
        }
    }

    pub fn referee(&self) -> Referee {
        Referee::new(
            self.game.clone(),
            self.notes.history.control.unwrap_or_default(),
        )
    }

    fn validate(&self) -> Result<(), WuhuiError> {
        let n = self.game.plies.len();
        let notes = &self.notes;
        if notes.focus.is_some_and(|i| i as usize > n)
            || notes
                .draft
                .as_ref()
                .is_some_and(|v| Some(v.at) != notes.focus)
        {
            return Err(WuhuiError::new("unknown position in notes"));
        }
        let positions = self.game.positions();
        let mut previous = None;
        for c in &notes.history.credits {
            if previous.is_some_and(|i| i >= c.at)
                || !(self.game.opening_len()..n).contains(&(c.at as usize))
                || positions[c.at as usize].turn != c.side
                || self.game.plies[c.at as usize].mv.is_pass()
            {
                return Err(WuhuiError::new("credit does not match a move"));
            }
            previous = Some(c.at);
        }
        for line in notes.lines.iter().chain(&notes.draft) {
            line.replay(&self.game)?;
        }
        Ok(())
    }
}

pub(crate) struct Archive {
    pub source: String,
    pub index: usize,
    pub chapters: Vec<Chapter>,
}

const MARKER: &str = "Wuhui study\n";

#[derive(Serialize, Deserialize)]
struct Annotations<N> {
    source: String,
    index: usize,
    notes: Vec<N>,
}

impl Archive {
    pub fn new(chapters: Vec<Chapter>) -> Self {
        Self {
            source: concat!("wuhui-app ", env!("CARGO_PKG_VERSION")).into(),
            index: 0,
            chapters,
        }
    }

    pub fn read(bytes: &[u8]) -> Result<Self, WuhuiError> {
        let (source, games) = game::read(bytes).map_err(WuhuiError::new)?;
        if games.is_empty() {
            return Err(WuhuiError::new("empty game collection"));
        }
        let Some(json) = source.strip_prefix(MARKER) else {
            return Ok(Self {
                source,
                index: 0,
                chapters: games
                    .into_iter()
                    .map(|game| Chapter::new(game, History::default()))
                    .collect(),
            });
        };
        let data: Annotations<Notes> =
            serde_json::from_str(json).map_err(|_| WuhuiError::new("invalid notes"))?;
        if data.index >= games.len() || games.len() != data.notes.len() {
            return Err(WuhuiError::new("notes do not match the game collection"));
        }
        let chapters = games
            .into_iter()
            .zip(data.notes)
            .map(|(game, notes)| {
                let chapter = Chapter { game, notes };
                chapter.validate()?;
                Ok(chapter)
            })
            .collect::<Result<_, WuhuiError>>()?;
        Ok(Self {
            source: data.source,
            index: data.index,
            chapters,
        })
    }

    pub fn bytes(&self) -> Vec<u8> {
        let data = Annotations {
            source: self.source.clone(),
            index: self.index,
            notes: self.chapters.iter().map(|c| &c.notes).collect(),
        };
        let mut bytes = Vec::new();
        game::write_header(
            &mut bytes,
            &format!(
                "{MARKER}{}",
                serde_json::to_string(&data).expect("notes serialize")
            ),
        );
        for chapter in &self.chapters {
            game::write_game(&mut bytes, &chapter.game);
        }
        bytes
    }
}
