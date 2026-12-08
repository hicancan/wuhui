use gamecore::{AlphaBetaEngine, MctsEngine, SearchBudget};
use othello::{
    HeuristicEval, KIND_PATTERN_NNUE_V3, KIND_PATTERN_NNUE_V4, KIND_PATTERN_V2, KIND_RESNET_V1,
    Move, OthelloState, PatternEval, ResNetEval, Side, decode_pattern, decode_resnet, peek_kind,
};
use protocol::{ClientMessage, EngineMessage, PROTOCOL_VERSION};
use serde::Serialize;
use wasm_bindgen::prelude::*;

#[derive(Serialize)]
struct StateSnapshot {
    board: [[i8; 8]; 8],
    turn: Side,
    black_count: u32,
    white_count: u32,
    ply: u16,
    legal_moves: Vec<String>,
    terminal: bool,
    final_diff_black: Option<i32>,
}

fn snapshot_of(s: &OthelloState) -> StateSnapshot {
    let (bc, wc) = s.disc_counts();
    let mut legal_moves = Vec::new();
    let mut mask = s.legal_mask();
    let term = s.is_terminal();
    if mask == 0 && !term {
        legal_moves.push("pass".to_string());
    } else {
        while mask != 0 {
            let sq = mask.trailing_zeros() as u8;
            mask &= mask - 1;
            legal_moves.push(Move(sq).to_algebraic());
        }
    }
    let final_diff_black = if term {
        let (me, opp) = s.me_opp();
        let diff_me = othello::final_score_centi(me, opp) / 100;
        Some(match s.turn {
            Side::Black => diff_me,
            Side::White => -diff_me,
        })
    } else {
        None
    };
    StateSnapshot {
        board: s.to_grid(),
        turn: s.turn,
        black_count: bc,
        white_count: wc,
        ply: s.ply(),
        legal_moves,
        terminal: term,
        final_diff_black,
    }
}

/// Zero-server browser WASM engine & single source of truth for Othello rules.
#[wasm_bindgen]
pub struct WasmEngine {
    ab: AlphaBetaEngine<othello::Othello>,
    mcts: MctsEngine<othello::Othello>,
    pattern: Option<PatternEval>,
    resnet: Option<ResNetEval>,
}

#[wasm_bindgen]
impl WasmEngine {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self {
            ab: AlphaBetaEngine::new(16),
            mcts: MctsEngine::new(),
            pattern: None,
            resnet: None,
        }
    }

    /// Load a binary `weights.bin` buffer (auto-detects PatternV1 or ResNetV1).
    pub fn load_weights(&mut self, bytes: &[u8]) -> Result<String, JsValue> {
        let kind = peek_kind(bytes).map_err(|e| JsValue::from_str(&format!("bad weights: {e}")))?;
        match kind {
            KIND_PATTERN_V2 | KIND_PATTERN_NNUE_V3 | KIND_PATTERN_NNUE_V4 => {
                let eval = decode_pattern(bytes)
                    .map_err(|e| JsValue::from_str(&format!("decode pattern: {e}")))?;
                self.pattern = Some(eval);
                Ok("pattern".to_string())
            }
            KIND_RESNET_V1 => {
                let eval = decode_resnet(bytes)
                    .map_err(|e| JsValue::from_str(&format!("decode resnet: {e}")))?;
                self.resnet = Some(eval);
                Ok("resnet".to_string())
            }
            other => Err(JsValue::from_str(&format!("unknown weight kind: {other}"))),
        }
    }

    /// Return canonical initial position snapshot as JSON.
    pub fn initial_state_json(&self) -> String {
        serde_json::to_string(&snapshot_of(&OthelloState::INITIAL)).unwrap()
    }

    /// Apply a move using the single Rust rule source of truth; returns new snapshot JSON.
    pub fn apply_move_json(
        &self,
        board_json: &str,
        turn_str: &str,
        move_str: &str,
    ) -> Result<String, JsValue> {
        let grid: [[i8; 8]; 8] = serde_json::from_str(board_json)
            .map_err(|e| JsValue::from_str(&format!("invalid board json: {e}")))?;
        let turn = match turn_str {
            "black" => Side::Black,
            "white" => Side::White,
            _ => return Err(JsValue::from_str("turn must be black or white")),
        };
        let state = OthelloState::from_grid(&grid, turn)
            .ok_or_else(|| JsValue::from_str("invalid board values"))?;
        let mv = Move::parse(move_str)
            .ok_or_else(|| JsValue::from_str(&format!("invalid move: {move_str}")))?;
        if !state.is_legal(mv) {
            return Err(JsValue::from_str(&format!("illegal move: {move_str}")));
        }
        let next = state.apply_move(mv);
        Ok(serde_json::to_string(&snapshot_of(&next)).unwrap())
    }

    /// Handle an Open Othello wire JSON request (`think` or `ping`) and return wire JSON reply.
    pub fn handle_message(&mut self, request_json: &str) -> String {
        let reply = match serde_json::from_str::<ClientMessage>(request_json) {
            Ok(ClientMessage::Ping) => EngineMessage::Pong {
                protocol: PROTOCOL_VERSION.to_string(),
                engine: if self.pattern.is_some() {
                    "pattern".into()
                } else if self.resnet.is_some() {
                    "resnet".into()
                } else {
                    "heuristic".into()
                },
                search: "pvs".into(),
            },
            Ok(ClientMessage::Think {
                id,
                board,
                turn,
                engine,
                search,
                budget,
                ..
            }) => match OthelloState::from_grid(&board, turn) {
                None => EngineMessage::Error {
                    id,
                    message: "invalid board grid".into(),
                },
                Some(state) if state.is_terminal() => EngineMessage::Error {
                    id,
                    message: "position is terminal".into(),
                },
                Some(state) => {
                    let sb = budget
                        .as_ref()
                        .map(SearchBudget::from)
                        .unwrap_or_else(|| SearchBudget::time_ms(600).with_analysis());
                    let eng = engine.as_deref().unwrap_or(if self.pattern.is_some() {
                        "pattern"
                    } else {
                        "heuristic"
                    });
                    let mode = search.as_deref().unwrap_or(if eng == "resnet" {
                        "mcts"
                    } else {
                        "pvs"
                    });

                    let res = match (eng, mode) {
                        ("pattern", "mcts") if self.pattern.is_some() => {
                            self.mcts.search(&state, sb, self.pattern.as_ref().unwrap())
                        }
                        ("pattern", _) if self.pattern.is_some() => {
                            self.ab.search(&state, sb, self.pattern.as_ref().unwrap())
                        }
                        ("resnet", "pvs") if self.resnet.is_some() => {
                            self.ab.search(&state, sb, self.resnet.as_ref().unwrap())
                        }
                        ("resnet", _) if self.resnet.is_some() => {
                            self.mcts.search(&state, sb, self.resnet.as_ref().unwrap())
                        }
                        (_, "mcts") => self.mcts.search(&state, sb, &HeuristicEval),
                        _ => self.ab.search(&state, sb, &HeuristicEval),
                    };
                    EngineMessage::from_search_result(id, &res)
                }
            },
            Err(e) => EngineMessage::Error {
                id: String::new(),
                message: format!("invalid request json: {e}"),
            },
        };
        serde_json::to_string(&reply).unwrap()
    }
}

impl Default for WasmEngine {
    fn default() -> Self {
        Self::new()
    }
}
