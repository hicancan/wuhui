//! The on-device engine, used from a background thread, and the replies of remote engines.

use crate::view::AuditView;
use crate::{Match, MoveEval, Position, VerumError};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
use verum::audit;
use verum::engine::Stop;
use verum::game::Reply;
use verum::{Certainty, Move, SearchBudget, SearchResult};
use verum_protocol::EngineMessage;

/// An engine's answer for a position (the protocol's move reply): the reply to play, and what
/// the search saw.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Analysis {
    pub reply: Reply,
    pub depth: u8,
    pub nodes: u64,
    pub elapsed_ms: f64,
    pub pv: Vec<Move>,
    /// Every legal move's value when the budget asked for all of them, best first.
    pub move_evals: Vec<MoveEval>,
}

impl From<SearchResult<Move>> for Analysis {
    fn from(r: SearchResult<Move>) -> Self {
        Self {
            reply: Reply {
                mv: r.best_action,
                value: Some(r.score.clamp(-6400, 6400)),
                best: Some(r.best_action),
                exact: r.certainty == Certainty::Exact,
            },
            depth: r.depth,
            nodes: r.nodes,
            elapsed_ms: r.elapsed_ms,
            pv: r.pv,
            move_evals: r.move_evals,
        }
    }
}

/// A remote engine's answer, `text` as it came over the WebSocket, read by the protocol (absent
/// fields take their defaults); an error reply, or anything but a move, is refused.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn read_reply(text: String) -> Result<Analysis, VerumError> {
    let message = serde_json::from_str::<EngineMessage>(&text)
        .map_err(|e| VerumError::new(format!("invalid engine reply: {e}")))?;
    let EngineMessage::Move {
        mv,
        score,
        certainty,
        depth,
        nodes,
        elapsed_ms,
        pv,
        move_evals,
        ..
    } = message
    else {
        return Err(VerumError::new(match message {
            EngineMessage::Error { message, .. } => message,
            _ => "expected a move, got pong".into(),
        }));
    };
    let parse = |m: &str| Move::parse(m).ok_or_else(|| VerumError::new(format!("bad move {m:?}")));
    let mv = parse(&mv)?;
    Ok(Analysis {
        reply: Reply {
            mv,
            value: score,
            best: Some(mv),
            exact: score.is_some() && certainty == Certainty::Exact,
        },
        depth,
        nodes,
        elapsed_ms,
        pv: pv.iter().map(|m| parse(m)).collect::<Result<_, _>>()?,
        move_evals: (move_evals.iter())
            .map(|e| {
                Ok(MoveEval {
                    action: parse(&e.mv)?,
                    score: e.score,
                    certainty: e.certainty,
                })
            })
            .collect::<Result<_, VerumError>>()?,
    })
}

/// The engine on this device. `think` and `audit` block for the length of a search, so a client
/// calls them off its UI thread; `stop` may come from any thread.
#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct Engine {
    engine: Mutex<verum::Engine>,
    stop: Stop,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Engine {
    /// An engine with a `tt_mb` megabyte transposition table searching on `threads` threads
    /// (the browser always searches on one). One thread searches identically on every device.
    #[cfg_attr(feature = "uniffi", uniffi::constructor)]
    pub fn new(tt_mb: u32, threads: u32) -> Self {
        let engine = verum::Engine::new(tt_mb as usize, threads.max(1) as usize);
        Self {
            stop: engine.stopper(),
            engine: Mutex::new(engine),
        }
    }

    /// Search `position` within `budget`. The table carries over from search to search until
    /// `clear`, which a client calls when a new game starts.
    pub fn think(&self, position: Position, budget: SearchBudget) -> Result<Analysis, VerumError> {
        if position.is_terminal() {
            return Err(VerumError::new("the game is over"));
        }
        Ok(self.lock().think(&position, budget).into())
    }

    /// End the running search now; it answers with the best move found so far.
    pub fn stop(&self) {
        self.stop.stop();
    }

    /// Forget every position searched so far.
    pub fn clear(&self) {
        self.lock().clear();
    }

    /// The regret of ply `ply` of `game` within `budget`; `None` when the mover had no choice.
    pub fn audit(
        &self,
        game: Arc<Match>,
        ply: u32,
        budget: SearchBudget,
    ) -> Result<Option<AuditView>, VerumError> {
        let record = game.record();
        if ply as usize >= record.plies.len() {
            return Err(VerumError::new(format!("the game has no ply {ply}")));
        }
        Ok(audit::audit_ply(&mut self.lock(), &record, ply as usize, budget).map(AuditView::from))
    }
}

impl Engine {
    fn lock(&self) -> std::sync::MutexGuard<'_, verum::Engine> {
        self.engine.lock().unwrap_or_else(|e| e.into_inner())
    }
}
