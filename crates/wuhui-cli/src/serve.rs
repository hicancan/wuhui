//! `serve`: one seat per WebSocket client, answering Open Othello JSON requests. Any seat spec
//! can be served, so a GTP engine such as Edax becomes a remote seat of every client.

use crate::seat::SeatSpec;
use futures_util::{SinkExt, StreamExt};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio_tungstenite::accept_async;
use tokio_tungstenite::tungstenite::Message;
use wuhui::game::{Clocks, GameRecord, Reply, Seat, TimeControl};
use wuhui::{Engine, Move, OthelloState, SearchBudget, engine};
use wuhui_protocol::{ClientMessage, EngineMessage, PROTOCOL_VERSION, WireBudget};

pub async fn run(bind: &str, spec: SeatSpec) -> Result<(), Box<dyn std::error::Error>> {
    if matches!(spec, SeatSpec::Engine { eps, .. } if eps != 0.0) {
        return Err("exploration belongs to self-play matches".into());
    }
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
            let stop = engine::Stop::default();
            let mut seat = SeatState::Ready(Box::new(Served {
                spec,
                stop: stop.clone(),
                seen: None,
                engine: None,
                child: None,
            }));

            // Search never blocks the transport. A closing connection cancels
            // the same work, whether it is queued, in search or waiting on GTP.
            loop {
                let msg = tokio::select! {
                    answer = seat.answer() => {
                        let Ok(reply) = answer else { break };
                        if write.send(reply).await.is_err() { break; }
                        continue;
                    }
                    incoming = read.next() => incoming,
                };
                let Some(Ok(msg)) = msg else { break };
                if !msg.is_text() {
                    if write.flush().await.is_err() || msg.is_close() {
                        break;
                    }
                    continue;
                }
                let reply = match serde_json::from_str::<ClientMessage>(msg.to_text().unwrap_or(""))
                {
                    Ok(ClientMessage::Ping) => EngineMessage::Pong {
                        protocol: PROTOCOL_VERSION.into(),
                    },
                    Ok(ClientMessage::Think {
                        id,
                        board,
                        turn,
                        moves,
                        budget,
                        legal_moves,
                    }) => {
                        if id.trim().is_empty() {
                            EngineMessage::Error {
                                id,
                                message: "expected a nonempty request id".into(),
                            }
                        } else if let SeatState::Ready(mut ready) = seat {
                            seat = SeatState::Thinking(tokio::task::spawn_blocking(move || {
                                let answer = match ready.play(
                                    &board,
                                    turn,
                                    &legal_moves,
                                    moves.as_deref(),
                                    budget.as_ref(),
                                ) {
                                    Ok(result) => result.into_message(id),
                                    Err(message) => EngineMessage::Error { id, message },
                                };
                                (ready, message(answer))
                            }));
                            continue;
                        } else {
                            EngineMessage::Error {
                                id,
                                message: "seat is busy".into(),
                            }
                        }
                    }
                    Err(e) => EngineMessage::Error {
                        id: String::new(),
                        message: format!("invalid request: {e}"),
                    },
                };
                if write.send(message(reply)).await.is_err() {
                    break;
                }
            }
            stop.stop();
            if let SeatState::Thinking(job) = seat {
                let _ = job.await;
            }
            println!("[ws] client disconnected: {peer}");
        });
    }
}

fn message(reply: EngineMessage) -> Message {
    Message::Text(
        serde_json::to_string(&reply)
            .expect("wire messages serialize")
            .into(),
    )
}

enum SeatState {
    Ready(Box<Served>),
    Thinking(tokio::task::JoinHandle<(Box<Served>, Message)>),
}

impl SeatState {
    async fn answer(&mut self) -> Result<Message, tokio::task::JoinError> {
        let Self::Thinking(job) = self else {
            return std::future::pending().await;
        };
        let (ready, answer) = job.await?;
        *self = Self::Ready(ready);
        Ok(answer)
    }
}

/// The seat behind one connection: the engine searches any position; a child process plays
/// games from the initial position, continued while the requests follow one game.
struct Served {
    spec: SeatSpec,
    stop: engine::Stop,
    engine: Option<Engine>,
    /// Only a continuation through the previous answer can reuse a seat.
    seen: Option<(wuhui::Side, GameRecord)>,
    child: Option<(TimeControl, Box<dyn Seat + Send>)>,
}

enum Answer {
    Search(wuhui::SearchResult),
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
    fn play(
        &mut self,
        board: &[[i8; 8]; 8],
        turn: wuhui::Side,
        legal_moves: &[String],
        moves: Option<&[String]>,
        budget: Option<&WireBudget>,
    ) -> Result<Answer, String> {
        let state = OthelloState::from_grid(board, turn).ok_or("invalid board grid")?;
        if state.is_terminal() {
            return Err("position is already terminal".into());
        }
        let expected = wuhui_protocol::legal_moves(&state);
        if expected.len() != legal_moves.len() || expected.iter().any(|m| !legal_moves.contains(m))
        {
            return Err("legal moves do not match board and turn".into());
        }
        let budget = budget.map(SearchBudget::try_from).transpose()?;
        let game = moves.map(|m| game_of(m, &state)).transpose()?;
        let continues = self
            .seen
            .as_ref()
            .zip(game.as_ref())
            .is_some_and(|((side, seen), now)| {
                *side == turn
                    && seen.plies.len() <= now.plies.len()
                    && seen.plies.iter().zip(&now.plies).all(|(a, b)| a.mv == b.mv)
            });
        let answer = match &self.spec {
            SeatSpec::Engine {
                threads,
                tt_mb,
                pace,
                ..
            } => {
                if !continues && let Some(engine) = self.engine.as_mut() {
                    engine.clear();
                }
                let engine = self
                    .engine
                    .get_or_insert_with(|| Engine::new(*tt_mb, *threads).with_stop(&self.stop));
                let budget = match budget {
                    Some(b) if b.limit.time_ms().is_some() => {
                        let mut timed = pace.budget(state.empty_count(), b.limit.time_ms());
                        timed.analyze_all_moves = b.analyze_all_moves;
                        timed
                    }
                    Some(b) => b,
                    None => pace.budget(state.empty_count(), None),
                };
                Answer::Search(engine.think(&state, budget))
            }
            spec => {
                let game = game.as_ref().ok_or(
                    "this seat plays only games given with their moves from the initial position",
                )?;
                if budget.is_some_and(|b| b.limit.time_ms().is_none()) {
                    return Err("an external seat accepts a time limit only".into());
                }
                let control = TimeControl {
                    per_move: budget
                        .and_then(|b| b.limit.time_ms())
                        .map(Duration::from_millis),
                    ..TimeControl::default()
                };
                // Child engines establish time settings at startup.
                if !continues || self.child.as_ref().is_none_or(|(c, _)| *c != control) {
                    self.child = None;
                    self.child = Some((control, spec.build(control, 0, self.stop.clone())?));
                }
                let (_, seat) = self.child.as_mut().expect("child started");
                match seat.play(game, &state, &Clocks::new(control)) {
                    Ok(reply) if state.is_legal(reply.mv) => Answer::Reply(reply),
                    result => {
                        self.child = None;
                        return Err(result
                            .err()
                            .unwrap_or_else(|| "external seat returned an illegal move".into()));
                    }
                }
            }
        };
        self.seen = game.map(|mut game| {
            let mv = match &answer {
                Answer::Reply(r) => r.mv,
                Answer::Search(r) => r.best_action,
            };
            game.plies.push(wuhui::game::Ply::bare(mv));
            (turn, game)
        });
        Ok(answer)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_socket_cannot_lend_the_previous_movers_table_to_its_opponent() {
        let mut seat = Served {
            spec: SeatSpec::parse("engine[depth=8,tt=1]").unwrap(),
            stop: engine::Stop::default(),
            seen: None,
            engine: None,
            child: None,
        };
        let p = OthelloState::INITIAL;
        let mut legal = wuhui_protocol::legal_moves(&p);
        legal.reverse();
        let mut repeated = legal.clone();
        repeated[0] = repeated[1].clone();
        assert!(
            seat.play(&p.to_grid(), p.turn, &repeated, Some(&[]), None)
                .is_err()
        );
        let Answer::Search(first) = seat
            .play(&p.to_grid(), p.turn, &legal, Some(&[]), None)
            .unwrap()
        else {
            unreachable!()
        };
        let child = p.apply_move(first.best_action);
        let budget = WireBudget {
            max_nodes: Some(1),
            max_depth: None,
            max_time_ms: None,
            analyze_all_moves: false,
        };
        let moves = [first.best_action.to_algebraic()];
        let Answer::Search(second) = seat
            .play(
                &child.to_grid(),
                child.turn,
                &wuhui_protocol::legal_moves(&child),
                Some(&moves),
                Some(&budget),
            )
            .unwrap()
        else {
            unreachable!()
        };
        assert_eq!((second.depth, second.nodes), (0, 1));
    }
}
