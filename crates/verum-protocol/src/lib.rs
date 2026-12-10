//! The WebSocket JSON wire types (`docs/protocol.md`), shared by every client and server.

use serde::{Deserialize, Serialize};
use verum::game::{GameRecord, Reply};
use verum::{Certainty, Move, OthelloState, Score, SearchBudget, SearchResult, Side};

pub const PROTOCOL_VERSION: &str = "open-othello-ws/1";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WireBudget {
    #[serde(default)]
    pub max_time_ms: Option<u64>,
    #[serde(default)]
    pub max_nodes: Option<u64>,
    #[serde(default)]
    pub max_depth: Option<u8>,
    #[serde(default = "default_true")]
    pub analyze_all_moves: bool,
}

fn default_true() -> bool {
    true
}

impl From<&WireBudget> for SearchBudget {
    fn from(b: &WireBudget) -> Self {
        SearchBudget {
            max_time_ms: b.max_time_ms.or(Some(800)),
            max_nodes: b.max_nodes,
            max_depth: b.max_depth,
            analyze_all_moves: b.analyze_all_moves,
            max_selectivity_t: None,
            mpc: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMessage {
    Ping,
    Think {
        #[serde(default)]
        id: String,
        board: [[i8; 8]; 8],
        turn: Side,
        #[serde(default)]
        legal_moves: Vec<String>,
        /// The moves from the initial position that led to `board`, when the game began there.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        moves: Option<Vec<String>>,
        #[serde(default)]
        budget: Option<WireBudget>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WireMoveEval {
    #[serde(rename = "move")]
    pub mv: String,
    pub row: Option<u8>,
    pub col: Option<u8>,
    pub score: Score,
    pub certainty: Certainty,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EngineMessage {
    Pong {
        protocol: String,
    },
    Move {
        #[serde(default)]
        id: String,
        #[serde(rename = "move")]
        mv: String,
        #[serde(default)]
        row: Option<u8>,
        #[serde(default)]
        col: Option<u8>,
        /// Value of the position, mover's view; absent when the engine does not report one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        score: Option<Score>,
        #[serde(default = "default_heuristic")]
        certainty: Certainty,
        #[serde(default)]
        depth: u8,
        #[serde(default)]
        nodes: u64,
        #[serde(default)]
        elapsed_ms: f64,
        #[serde(default)]
        pv: Vec<String>,
        #[serde(default)]
        move_evals: Vec<WireMoveEval>,
    },
    Error {
        #[serde(default)]
        id: String,
        message: String,
    },
}

fn default_heuristic() -> Certainty {
    Certainty::Heuristic
}

impl EngineMessage {
    /// A seat's reply: the move and whatever value it reported.
    pub fn from_reply(id: String, reply: &Reply) -> Self {
        let square = (!reply.mv.is_pass()).then_some(reply.mv);
        EngineMessage::Move {
            id,
            mv: reply.mv.to_algebraic(),
            row: square.map(Move::row),
            col: square.map(Move::col),
            score: reply.value,
            certainty: if reply.exact {
                Certainty::Exact
            } else {
                Certainty::Heuristic
            },
            depth: 0,
            nodes: 0,
            elapsed_ms: 0.0,
            pv: Vec::new(),
            move_evals: Vec::new(),
        }
    }

    pub fn from_search_result(id: String, res: &SearchResult<Move>) -> Self {
        let (row, col) = if res.best_action.is_pass() {
            (None, None)
        } else {
            (Some(res.best_action.row()), Some(res.best_action.col()))
        };
        let pv = res.pv.iter().map(|m| m.to_algebraic()).collect();
        let move_evals = res
            .move_evals
            .iter()
            .map(|e| WireMoveEval {
                mv: e.action.to_algebraic(),
                row: (!e.action.is_pass()).then_some(e.action.row()),
                col: (!e.action.is_pass()).then_some(e.action.col()),
                score: e.score,
                certainty: e.certainty,
            })
            .collect();
        EngineMessage::Move {
            id,
            mv: res.best_action.to_algebraic(),
            row,
            col,
            score: Some(res.score),
            certainty: res.certainty,
            depth: res.depth,
            nodes: res.nodes,
            elapsed_ms: res.elapsed_ms,
            pv,
            move_evals,
        }
    }
}

/// The moves the mover may play in wire notation: `["pass"]` when it must pass, none at the end.
pub fn legal_moves(state: &OthelloState) -> Vec<String> {
    let mask = state.legal_mask();
    if mask == 0 && !state.is_terminal() {
        return vec![Move::PASS.to_algebraic()];
    }
    (0..64u8)
        .filter(|&sq| (mask >> sq) & 1 != 0)
        .map(|sq| Move(sq).to_algebraic())
        .collect()
}

/// The request for the move after the last ply of `game`, with the game's moves when it began
/// at the initial position.
pub fn make_think_request(
    id: impl Into<String>,
    game: &GameRecord,
    budget: Option<WireBudget>,
) -> ClientMessage {
    let state = game.last_position();
    ClientMessage::Think {
        id: id.into(),
        board: state.to_grid(),
        turn: state.turn,
        legal_moves: legal_moves(&state),
        moves: (game.start == OthelloState::INITIAL)
            .then(|| game.plies.iter().map(|p| p.mv.to_algebraic()).collect()),
        budget,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_roundtrip_and_minimal_external_reply() {
        let req = make_think_request(
            "1",
            &GameRecord::new(OthelloState::INITIAL),
            Some(WireBudget {
                max_time_ms: Some(500),
                max_nodes: None,
                max_depth: None,
                analyze_all_moves: true,
            }),
        );
        let json = serde_json::to_string(&req).unwrap();
        let parsed: ClientMessage = serde_json::from_str(&json).unwrap();
        match parsed {
            ClientMessage::Think {
                board,
                turn,
                legal_moves,
                moves,
                ..
            } => {
                assert_eq!(turn, Side::Black);
                assert_eq!(legal_moves.len(), 4);
                assert_eq!(moves, Some(Vec::new()));
                let reconstructed = OthelloState::from_grid(&board, turn).unwrap();
                assert_eq!(reconstructed, OthelloState::INITIAL);
            }
            _ => panic!("expected Think"),
        }

        // Minimal response that any 15-line external script can emit
        let minimal = r#"{"type":"move","move":"d3"}"#;
        let reply: EngineMessage = serde_json::from_str(minimal).unwrap();
        match reply {
            EngineMessage::Move {
                mv,
                score,
                certainty,
                ..
            } => {
                assert_eq!(Move::parse(&mv), Some(Move::parse("d3").unwrap()));
                assert_eq!(score, None);
                assert_eq!(certainty, Certainty::Heuristic);
            }
            _ => panic!("expected Move"),
        }
        let json = serde_json::to_string(&serde_json::from_str::<EngineMessage>(minimal).unwrap());
        assert!(!json.unwrap().contains("score"));
    }
}
