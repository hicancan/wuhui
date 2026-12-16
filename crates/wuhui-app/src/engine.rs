//! The on-device engine, used from a background thread, and the replies of remote engines.

use crate::{MoveEval, Position, WuhuiError};
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use wuhui::audit;
use wuhui::engine::Stop;
use wuhui::game::Reply;
use wuhui::{Certainty, Move, Pruning, SearchBudget, SearchResult, Side};
use wuhui_protocol::EngineMessage;

/// The strongest individual prediction can exceed the recommendation's
/// prediction. Tell the player when the two were studied to different depths.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct HigherEstimate {
    pub mv: Move,
    pub fewer: u8,
}

impl HigherEstimate {
    fn find(best: Move, moves: &[MoveEval]) -> Option<Self> {
        let chosen = moves.iter().find(|m| m.action == best)?;
        let top = moves.iter().max_by_key(|m| m.score)?;
        (top.score? > chosen.score?).then(|| Self {
            mv: top.action,
            fewer: chosen
                .depth
                .zip(top.depth)
                .map_or(0, |(a, b)| a.saturating_sub(b)),
        })
    }
}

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
    /// Estimates are individual observations. Only the reply selects a move.
    pub higher_estimate: Option<HigherEstimate>,
    pub move_evals: Vec<MoveEval>,
}

impl From<SearchResult> for Analysis {
    fn from(r: SearchResult) -> Self {
        Self {
            reply: Reply {
                mv: r.best_action,
                value: Some(r.score.clamp(-6400, 6400)),
                best: Some(r.best_action),
                exact: r.interval.exact(),
            },
            depth: r.depth,
            nodes: r.nodes,
            elapsed_ms: r.elapsed_ms,
            pv: r.pv,
            higher_estimate: HigherEstimate::find(r.best_action, &r.move_evals),
            move_evals: r.move_evals,
        }
    }
}

/// Probe a proposed opponent before assigning it a seat. A successful
/// WebSocket connection alone says nothing about the protocol it speaks.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn ping() -> String {
    serde_json::to_string(&wuhui_protocol::ClientMessage::Ping).unwrap()
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn accepts_pong(text: String) -> bool {
    matches!(
        serde_json::from_str::<EngineMessage>(&text),
        Ok(EngineMessage::Pong { protocol }) if protocol == wuhui_protocol::PROTOCOL_VERSION
    )
}

/// A remote engine's answer, `text` as it came over the WebSocket, read by the protocol (absent
/// fields take their defaults); an error reply, or anything but a move, is refused.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn read_reply(text: String, ticket: u32) -> Result<Analysis, WuhuiError> {
    let message = serde_json::from_str::<EngineMessage>(&text)
        .map_err(|e| WuhuiError::new(format!("invalid engine reply: {e}")))?;
    let EngineMessage::Move {
        id,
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
        return Err(WuhuiError::new(match message {
            EngineMessage::Error { message, .. } => message,
            _ => "expected a move, got pong".into(),
        }));
    };
    if id != format!("turn-{ticket}") {
        return Err(WuhuiError::new("reply belongs to a different turn"));
    }
    if depth > 64 || !certainty.is_point() || !certainty.accepts(score) || elapsed_ms < 0.0 {
        return Err(WuhuiError::new("invalid game score"));
    }
    let parse = |m: &str| Move::parse(m).ok_or_else(|| WuhuiError::new(format!("bad move {m:?}")));
    let mv = parse(&mv)?;
    let mut seen = 0u128;
    let move_evals = move_evals
        .iter()
        .map(|e| {
            let observed = MoveEval {
                action: parse(&e.mv)?,
                score: e.score,
                depth: e.depth,
                interval: e.interval,
            };
            if observed.action.is_pass() != mv.is_pass() || seen & (1 << observed.action.0) != 0 {
                return Err(WuhuiError::new("inconsistent or repeated candidate"));
            }
            seen |= 1 << observed.action.0;
            if !observed.valid() {
                return Err(WuhuiError::new("invalid candidate score"));
            }
            Ok(observed)
        })
        .collect::<Result<Vec<_>, WuhuiError>>()?;
    Ok(Analysis {
        reply: Reply {
            mv,
            value: score,
            best: Some(mv),
            exact: certainty == Certainty::Exact,
        },
        depth,
        nodes,
        elapsed_ms,
        pv: pv.iter().map(|m| parse(m)).collect::<Result<_, _>>()?,
        higher_estimate: HigherEstimate::find(mv, &move_evals),
        move_evals,
    })
}

// A seat can reuse its own work across turns. Reviewing a position is a
// separate question, even when a client reuses the same worker.
#[derive(Default)]
struct Memory {
    seats: [Option<wuhui::Engine>; 2],
    review: Option<wuhui::Engine>,
}

/// The engine on this device. `think` and `Study::audit_step` block for the length of a search, so a client
/// calls them off its UI thread; `stop` may come from any thread.
#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct Engine {
    memory: Mutex<Memory>,
    tt_mb: usize,
    threads: usize,
    stop: Stop,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Engine {
    /// Allocate a `tt_mb` megabyte table on first use per seat. Search on `threads` threads
    /// (the browser always searches on one). One thread searches identically on every device.
    #[cfg_attr(feature = "uniffi", uniffi::constructor)]
    pub fn new(tt_mb: u32, threads: u32) -> Self {
        Self {
            memory: Mutex::default(),
            tt_mb: tt_mb as usize,
            threads: threads.max(1) as usize,
            stop: Stop::default(),
        }
    }

    /// Search `position` within `budget`. The mover keeps its own table until
    /// `reset`, which a client calls when a new game starts.
    pub fn think(&self, position: Position, budget: SearchBudget) -> Result<Analysis, WuhuiError> {
        if budget.limit.exhausted()
            || budget.limit.depth().is_some_and(|d| d > 64)
            || matches!(budget.pruning, Pruning::Capped { sigma } if !sigma.is_finite() || sigma <= 0.0)
        {
            return Err(WuhuiError::new("invalid search budget"));
        }
        if position.is_terminal() {
            return Err(WuhuiError::new("the game is over"));
        }
        Ok(self.run(Some(position.turn), |e| e.think(&position, budget).into()))
    }

    /// A short suggestion for a human, or a comparison across the board.
    pub fn hint(&self, position: Position, alternatives: bool) -> Result<Analysis, WuhuiError> {
        let budget = if alternatives {
            SearchBudget::time_ms(260).with_analysis()
        } else {
            SearchBudget::time_ms(95)
        };
        self.think(position, budget)
    }

    /// End the running search now; it answers with the best move found so far.
    pub fn stop(&self) {
        self.stop.stop();
    }

    /// Start clean and prepare each local seat before the referee issues a turn.
    pub fn reset(&self, black: bool, white: bool) {
        let mut memory = self.lock();
        memory.review = None;
        for (slot, local) in memory.seats.iter_mut().zip([black, white]) {
            if local {
                match slot {
                    Some(engine) => engine.clear(),
                    None => *slot = Some(self.fresh()),
                }
            } else {
                *slot = None;
            }
        }
    }
}

impl Engine {
    pub(crate) fn audit_record(
        &self,
        game: &wuhui::game::GameRecord,
        ply: usize,
        known: &[audit::MoveAudit],
    ) -> Option<audit::MoveAudit> {
        self.run(None, |e| {
            audit::audit_ply(e, game, ply, SearchBudget::time_ms(85), known)
        })
    }

    // A single admitted question owns the flag, including an audit's
    // continuation. Never clear it while another request holds the engine.
    fn run<T>(&self, side: Option<Side>, task: impl FnOnce(&mut wuhui::Engine) -> T) -> T {
        let mut memory = self.lock();
        self.stop.reset();
        let slot = match side {
            Some(s) => &mut memory.seats[s as usize],
            None => &mut memory.review,
        };
        task(slot.get_or_insert_with(|| self.fresh()))
    }

    fn fresh(&self) -> wuhui::Engine {
        wuhui::Engine::new(self.tt_mb, self.threads).with_stop(&self.stop)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Memory> {
        self.memory.lock().unwrap_or_else(|e| e.into_inner())
    }
}
