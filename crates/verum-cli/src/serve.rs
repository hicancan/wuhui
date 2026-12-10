//! `serve`: one seat per WebSocket client, answering Open Othello JSON requests. Any seat spec
//! can be served, so a GTP engine such as Edax becomes a remote seat of every client.

use crate::seat::SeatSpec;
use futures_util::{SinkExt, StreamExt};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio_tungstenite::accept_async;
use tokio_tungstenite::tungstenite::Message;
use verum::game::{Clocks, GameRecord, Reply, Seat, TimeControl};
use verum::{Engine, Move, OthelloState, SearchBudget, engine};
use verum_protocol::{ClientMessage, EngineMessage, PROTOCOL_VERSION, WireBudget};

pub async fn run(bind: &str, spec: SeatSpec) -> Result<(), Box<dyn std::error::Error>> {
    let listener = TcpListener::bind(bind).await?;
    println!(
        "Open Othello WebSocket engine listening on ws://{bind} (protocol={PROTOCOL_VERSION})"
    );

    loop {
        let (stream, peer) = listener.accept().await?;
        let spec = spec.clone();
        tokio::spawn(async move {
            let Ok(ws_stream) = accept_async(stream).await else {
                eprintln!("[ws] handshake failed from {peer}");
                return;
            };
            println!("[ws] client connected: {peer}");
            let (mut write, mut read) = ws_stream.split();
            let mut served = Served {
                spec,
                engine: None,
                child: None,
            };

            while let Some(Ok(msg)) = read.next().await {
                // The library queues its own Close and Pong answers on the shared socket; the
                // read half cannot send them, so the write half flushes them here.
                if !msg.is_text() {
                    if msg.is_close() {
                        let _ = write.close().await;
                        break;
                    }
                    let _ = write.flush().await;
                    continue;
                }
                let text = msg.to_text().unwrap_or("");
                let reply = match serde_json::from_str::<ClientMessage>(text) {
                    Ok(ClientMessage::Ping) => EngineMessage::Pong {
                        protocol: PROTOCOL_VERSION.to_string(),
                    },
                    Ok(ClientMessage::Think {
                        id,
                        board,
                        turn,
                        moves,
                        budget,
                        ..
                    }) => tokio::task::block_in_place(|| {
                        served
                            .answer(&board, turn, moves.as_deref(), budget.as_ref())
                            .map_or_else(
                                |message| EngineMessage::Error {
                                    id: id.clone(),
                                    message,
                                },
                                |answer| answer.into_message(id.clone()),
                            )
                    }),
                    Err(e) => EngineMessage::Error {
                        id: String::new(),
                        message: format!("invalid JSON request: {e}"),
                    },
                };

                if let Ok(payload) = serde_json::to_string(&reply)
                    && write.send(Message::Text(payload.into())).await.is_err()
                {
                    break;
                }
            }
            println!("[ws] client disconnected: {peer}");
        });
    }
}

/// The seat behind one connection: the engine searches any position; a child process plays
/// games from the initial position, continued while the requests follow one game.
struct Served {
    spec: SeatSpec,
    engine: Option<Engine>,
    /// The child and the game it has seen, its own last move included.
    child: Option<(Box<dyn Seat + Send>, GameRecord)>,
}

enum Answer {
    Search(verum::SearchResult<Move>),
    Reply(Reply),
}

impl Answer {
    fn into_message(self, id: String) -> EngineMessage {
        match self {
            Self::Search(result) => EngineMessage::from_search_result(id, &result),
            Self::Reply(reply) => EngineMessage::from_reply(id, &reply),
        }
    }
}

impl Served {
    fn answer(
        &mut self,
        board: &[[i8; 8]; 8],
        turn: verum::Side,
        moves: Option<&[String]>,
        budget: Option<&WireBudget>,
    ) -> Result<Answer, String> {
        let state = OthelloState::from_grid(board, turn).ok_or("invalid board grid")?;
        if state.is_terminal() {
            return Err("position is already terminal".into());
        }
        let game = moves.map(|m| game_of(m, &state)).transpose()?;
        match &self.spec {
            SeatSpec::Engine {
                threads,
                tt_mb,
                pace,
                ..
            } => {
                let engine = self
                    .engine
                    .get_or_insert_with(|| Engine::new(*tt_mb, *threads));
                // Without a budget the seat plays at its own pace.
                let budget = budget.map(SearchBudget::from).unwrap_or_else(|| {
                    let game = game.unwrap_or(GameRecord::new(state));
                    engine::budget(*pace, &game, &state, &Clocks::new(TimeControl::default()))
                });
                Ok(Answer::Search(engine.think(&state, budget)))
            }
            spec => {
                let game = game.ok_or(
                    "this seat plays only games given with their moves from the initial position",
                )?;
                let control = TimeControl {
                    per_move: budget
                        .and_then(|b| b.max_time_ms)
                        .map(Duration::from_millis),
                    ..TimeControl::default()
                };
                let continues = self.child.as_ref().is_some_and(|(_, seen)| {
                    seen.plies.len() <= game.plies.len()
                        && (seen.plies.iter().zip(&game.plies)).all(|(a, b)| a.mv == b.mv)
                });
                if !continues {
                    self.child = Some((spec.build(control, 0)?, GameRecord::new(game.start)));
                }
                let (seat, seen) = self.child.as_mut().expect("child started");
                match seat.play(&game, &state, &Clocks::new(control)) {
                    Ok(reply) => {
                        *seen = game;
                        seen.plies.push(verum::game::Ply::bare(reply.mv));
                        Ok(Answer::Reply(reply))
                    }
                    Err(e) => {
                        // A child that failed is not asked again.
                        self.child = None;
                        Err(e)
                    }
                }
            }
        }
    }
}

/// The game of `moves` from the initial position, which must lead to `state`.
fn game_of(moves: &[String], state: &OthelloState) -> Result<GameRecord, String> {
    let moves: Option<Vec<Move>> = moves.iter().map(|m| Move::parse(m)).collect();
    moves
        .and_then(|m| GameRecord::from_moves(OthelloState::INITIAL, &m))
        .filter(|g| g.last_position() == *state)
        .ok_or_else(|| "the moves do not lead to the board".to_string())
}
