//! The WebSocket JSON wire types (`docs/protocol.md`), shared by every client and server.

use serde::{Deserialize, Serialize};
use wuhui::game::{GameRecord, Reply};
use wuhui::{Certainty, Interval, Move, OthelloState, Score, SearchBudget, SearchResult, Side};

pub const PROTOCOL_VERSION: &str = "open-othello-ws/2";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WireBudget {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_time_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_nodes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_depth: Option<u8>,
    #[serde(default = "default_true")]
    pub analyze_all_moves: bool,
}

fn default_true() -> bool {
    true
}

impl TryFrom<&WireBudget> for SearchBudget {
    type Error = &'static str;

    fn try_from(b: &WireBudget) -> Result<Self, Self::Error> {
        let mut budget = match (b.max_time_ms, b.max_nodes, b.max_depth) {
            (Some(t), None, None) if (1..=u64::from(u32::MAX)).contains(&t) => Self::time_ms(t),
            (None, Some(n), None) if n > 0 => Self::nodes(n),
            (None, None, Some(d @ 1..=64)) => Self::depth(d),
            _ => return Err("specify one positive budget: time in milliseconds, nodes or depth"),
        };
        budget.analyze_all_moves = b.analyze_all_moves;
        Ok(budget)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ClientMessage {
    Ping,
    Think {
        id: String,
        board: [[i8; 8]; 8],
        turn: Side,
        legal_moves: Vec<String>,
        /// The moves from the initial position that led to `board`, when the game began there.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        moves: Option<Vec<String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        budget: Option<WireBudget>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WireMoveEval {
    #[serde(rename = "move")]
    pub mv: String,
    pub score: Option<Score>,
    pub depth: Option<u8>,
    pub interval: Interval,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum EngineMessage {
    Pong {
        protocol: String,
    },
    Move {
        id: String,
        #[serde(rename = "move")]
        mv: String,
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
        EngineMessage::Move {
            id,
            mv: reply.mv.to_algebraic(),
            score: reply.value,
            certainty: Certainty::point(reply.exact),
            depth: 0,
            nodes: 0,
            elapsed_ms: 0.0,
            pv: Vec::new(),
            move_evals: Vec::new(),
        }
    }

    pub fn from_search_result(id: String, res: &SearchResult) -> Self {
        let pv = res.pv.iter().map(|m| m.to_algebraic()).collect();
        let move_evals = res
            .move_evals
            .iter()
            .map(|e| WireMoveEval {
                mv: e.action.to_algebraic(),
                score: e.score,
                depth: e.depth,
                interval: e.interval,
            })
            .collect();
        EngineMessage::Move {
            id,
            mv: res.best_action.to_algebraic(),
            score: Some(res.score),
            certainty: res.certainty(),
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
    fn fixed_work_does_not_acquire_a_time_limit() {
        let depth: WireBudget = serde_json::from_str(r#"{"max_depth":8}"#).unwrap();
        assert_eq!(
            SearchBudget::try_from(&depth).unwrap().limit.time_ms(),
            None
        );
        let nodes: WireBudget = serde_json::from_str(r#"{"max_nodes":200}"#).unwrap();
        assert_eq!(
            SearchBudget::try_from(&nodes).unwrap().limit.time_ms(),
            None
        );
    }

    #[test]
    fn no_implicit_or_ambiguous_budget() {
        for bad in [
            r#"{}"#,
            r#"{"max_time_ms":0}"#,
            r#"{"max_depth":65}"#,
            r#"{"max_nodes":1,"max_depth":12}"#,
        ] {
            let b: WireBudget = serde_json::from_str(bad).unwrap();
            assert!(SearchBudget::try_from(&b).is_err());
        }
        assert!(serde_json::from_str::<WireBudget>(r#"{"depth":3}"#).is_err());
    }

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
        let minimal = r#"{"type":"move","id":"1","move":"d3"}"#;
        assert!(serde_json::from_str::<EngineMessage>(r#"{"type":"move","move":"d3"}"#).is_err());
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
