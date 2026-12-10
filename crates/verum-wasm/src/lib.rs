//! Browser bridge: one game record and one engine behind JSON, owned by the web worker.
//!
//! Every position, legal move, result and regret the page shows comes from here; the page keeps
//! nothing but the index of the position it displays.

use serde::{Deserialize, Serialize};
use verum::audit::{MoveAudit, audit_ply};
use verum::game::{self, GameRecord, Ply};
use verum::{Engine, Move, OthelloState, Score, SearchBudget, Side};
use verum_protocol::{EngineMessage, WireBudget, legal_moves, make_think_request};
use wasm_bindgen::prelude::*;

/// A position as the board draws it.
#[derive(Serialize)]
struct PositionView {
    board: [[i8; 8]; 8],
    turn: Side,
    black_count: u32,
    white_count: u32,
    empties: u32,
    legal_moves: Vec<String>,
    terminal: bool,
}

#[derive(Serialize)]
struct PlyView {
    #[serde(rename = "move")]
    mv: String,
    side: Side,
    value: Option<Score>,
    best: Option<String>,
    exact: bool,
    time_ms: Option<u32>,
}

#[derive(Serialize)]
struct AuditView {
    ply: usize,
    side: Side,
    empties: u32,
    played: String,
    best: String,
    best_value: Score,
    played_value: Score,
    regret: Score,
    exact: bool,
}

/// The game for rendering: `positions[i]` is the position before `plies[i]`, then the last one.
#[derive(Serialize)]
struct View {
    positions: Vec<PositionView>,
    plies: Vec<PlyView>,
    audits: Vec<AuditView>,
    /// The audit has examined the first `audited` plies.
    audited: usize,
    /// Final disc difference from Black's view, once the game is over.
    black_discs: Option<i32>,
}

#[derive(Serialize)]
struct Imported {
    count: usize,
    provenance: String,
    view: View,
}

/// What a seat reports with its move.
#[derive(Deserialize)]
struct PlyInput {
    #[serde(rename = "move")]
    mv: String,
    value: Option<Score>,
    best: Option<String>,
    #[serde(default)]
    exact: bool,
    time_ms: Option<u32>,
}

fn js_err(message: impl std::fmt::Display) -> JsValue {
    JsValue::from_str(&message.to_string())
}

fn parse_move(text: &str) -> Result<Move, JsValue> {
    Move::parse(text).ok_or_else(|| js_err(format!("invalid move: {text}")))
}

fn parse_budget(json: &str) -> Result<WireBudget, JsValue> {
    serde_json::from_str(json).map_err(|e| js_err(format!("invalid budget: {e}")))
}

fn to_json(value: &impl Serialize) -> String {
    serde_json::to_string(value).expect("views serialize")
}

#[wasm_bindgen]
pub struct Verum {
    engine: Engine,
    game: GameRecord,
    /// Audits of the plies before `audited` that had a choice.
    audits: Vec<MoveAudit>,
    audited: usize,
}

#[wasm_bindgen]
impl Verum {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self {
            engine: Engine::new(16, 1),
            game: GameRecord::new(OthelloState::INITIAL),
            audits: Vec::new(),
            audited: 0,
        }
    }

    /// The game as `View` JSON.
    pub fn view(&self) -> String {
        to_json(&self.render())
    }

    /// Start a new game from the initial position, or from position `from` of the current game.
    pub fn new_game(&mut self, from: Option<u32>) -> Result<String, JsValue> {
        let start = match from {
            None => OthelloState::INITIAL,
            Some(at) => self.position(at)?,
        };
        self.replace(GameRecord::new(start));
        Ok(self.view())
    }

    /// Play `ply_json` (`{move, value?, best?, exact?, time_ms?}`) at position `at`, dropping the
    /// plies after it. The kernel rejects an illegal move and the game stays as it was.
    pub fn play(&mut self, at: u32, ply_json: &str) -> Result<String, JsValue> {
        let input: PlyInput =
            serde_json::from_str(ply_json).map_err(|e| js_err(format!("invalid ply: {e}")))?;
        let ply = Ply {
            mv: parse_move(&input.mv)?,
            value: input.value,
            best: input.best.as_deref().map(parse_move).transpose()?,
            // Only a reported value can be exact.
            exact: input.exact && input.value.is_some(),
            time_ms: input.time_ms,
        };
        let at = self.position(at).map(|_| at as usize)?;
        let mut game = self.game.clone();
        game.plies.truncate(at);
        if !game.push(ply) {
            return Err(js_err(format!("illegal move: {}", input.mv)));
        }
        self.game = game;
        self.audits.retain(|a| a.ply < at);
        self.audited = self.audited.min(at);
        Ok(self.view())
    }

    /// Search position `at` within the protocol budget `budget_json`: the protocol move reply.
    pub fn think(&mut self, at: u32, budget_json: &str) -> Result<String, JsValue> {
        let state = self.position(at)?;
        if state.is_terminal() {
            return Err(js_err("the game is over"));
        }
        let budget = SearchBudget::from(&parse_budget(budget_json)?);
        let result = self.engine.think(&state, budget);
        Ok(to_json(&EngineMessage::from_search_result(
            format!("ply-{at}"),
            &result,
        )))
    }

    /// The protocol request asking a remote engine to move at position `at`.
    pub fn think_request(&self, at: u32, budget_json: &str) -> Result<String, JsValue> {
        self.position(at)?;
        let game = GameRecord {
            start: self.game.start,
            plies: self.game.plies[..at as usize].to_vec(),
        };
        let request =
            make_think_request(format!("ply-{at}"), &game, Some(parse_budget(budget_json)?));
        Ok(to_json(&request))
    }

    /// A remote engine's reply read by the protocol (absent fields take their defaults); an error
    /// reply or anything but a move becomes an error.
    pub fn read_reply(reply_json: &str) -> Result<String, JsValue> {
        match serde_json::from_str::<EngineMessage>(reply_json) {
            Ok(reply @ EngineMessage::Move { .. }) => Ok(to_json(&reply)),
            Ok(EngineMessage::Error { message, .. }) => Err(js_err(message)),
            Ok(EngineMessage::Pong { .. }) => Err(js_err("expected a move, got pong")),
            Err(e) => Err(js_err(format!("invalid engine reply: {e}"))),
        }
    }

    /// Audit the next ply the audit has not examined, within the protocol budget `budget_json`.
    pub fn audit_step(&mut self, budget_json: &str) -> Result<String, JsValue> {
        if self.audited < self.game.plies.len() {
            let budget = SearchBudget::from(&parse_budget(budget_json)?);
            self.audits.extend(audit_ply(
                &mut self.engine,
                &self.game,
                self.audited,
                budget,
            ));
            self.audited += 1;
        }
        Ok(self.view())
    }

    /// The game as a `.games` file.
    pub fn export_games(&self) -> Vec<u8> {
        let mut out = Vec::new();
        game::write_header(
            &mut out,
            concat!("verum-wasm ", env!("CARGO_PKG_VERSION"), " web workbench"),
        );
        game::write_game(&mut out, &self.game);
        out
    }

    /// Replace the game with game `index` of the `.games` file `bytes`:
    /// `{count, provenance, view}`.
    pub fn import_games(&mut self, bytes: &[u8], index: u32) -> Result<String, JsValue> {
        let (provenance, mut games) = game::read(bytes).map_err(js_err)?;
        let count = games.len();
        if index as usize >= count {
            return Err(js_err(format!("the file holds {count} games")));
        }
        self.replace(games.swap_remove(index as usize));
        Ok(to_json(&Imported {
            count,
            provenance,
            view: self.render(),
        }))
    }
}

impl Verum {
    fn render(&self) -> View {
        let positions = self.game.positions();
        View {
            positions: positions
                .iter()
                .map(|s| {
                    let (black_count, white_count) = s.disc_counts();
                    PositionView {
                        board: s.to_grid(),
                        turn: s.turn,
                        black_count,
                        white_count,
                        empties: s.empty_count(),
                        legal_moves: legal_moves(s),
                        terminal: s.is_terminal(),
                    }
                })
                .collect(),
            plies: (self.game.plies.iter().zip(&positions))
                .map(|(p, s)| PlyView {
                    mv: p.mv.to_algebraic(),
                    side: s.turn,
                    value: p.value,
                    best: p.best.map(Move::to_algebraic),
                    exact: p.exact,
                    time_ms: p.time_ms,
                })
                .collect(),
            audits: (self.audits.iter())
                .map(|a| AuditView {
                    ply: a.ply,
                    side: a.side,
                    empties: a.empties,
                    played: a.played.to_algebraic(),
                    best: a.best.to_algebraic(),
                    best_value: a.best_value,
                    played_value: a.played_value,
                    regret: a.regret(),
                    exact: a.exact,
                })
                .collect(),
            audited: self.audited,
            black_discs: self.game.black_discs(),
        }
    }

    fn position(&self, at: u32) -> Result<OthelloState, JsValue> {
        (self.game.positions().get(at as usize).copied())
            .ok_or_else(|| js_err(format!("no position {at} in this game")))
    }

    /// Switch to another game: its audit starts over and the table forgets the old one.
    fn replace(&mut self, game: GameRecord) {
        self.game = game;
        self.audits.clear();
        self.audited = 0;
        self.engine.clear();
    }
}

impl Default for Verum {
    fn default() -> Self {
        Self::new()
    }
}
