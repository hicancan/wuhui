use futures_util::{SinkExt, StreamExt};
use std::sync::Arc;
use tokio::net::TcpListener;
use tokio_tungstenite::accept_async;
use tokio_tungstenite::tungstenite::Message;
use verum::search::AlphaBetaEngine;
use verum::{Othello, OthelloState, PatternEval, SearchBudget};
use verum_protocol::{ClientMessage, EngineMessage, PROTOCOL_VERSION};

pub async fn run_ws_server(
    bind: &str,
    eval: Arc<PatternEval>,
    tt_mb: usize,
    threads: usize,
) -> Result<(), Box<dyn std::error::Error>> {
    let listener = TcpListener::bind(bind).await?;
    println!(
        "Open Othello WebSocket engine listening on ws://{bind} (protocol={PROTOCOL_VERSION}, threads={threads})"
    );

    loop {
        let (stream, peer) = listener.accept().await?;
        let eval = Arc::clone(&eval);
        tokio::spawn(async move {
            let Ok(ws_stream) = accept_async(stream).await else {
                eprintln!("[ws] handshake failed from {peer}");
                return;
            };
            println!("[ws] client connected: {peer}");
            let (mut write, mut read) = ws_stream.split();
            let mut ab = AlphaBetaEngine::<Othello>::new(tt_mb);

            while let Some(Ok(msg)) = read.next().await {
                if !msg.is_text() {
                    if msg.is_close() {
                        break;
                    }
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
                        budget,
                        ..
                    }) => match OthelloState::from_grid(&board, turn) {
                        None => EngineMessage::Error {
                            id,
                            message: "invalid board grid".to_string(),
                        },
                        Some(state) if state.is_terminal() => EngineMessage::Error {
                            id,
                            message: "position is already terminal".to_string(),
                        },
                        Some(state) => {
                            let sb = budget
                                .as_ref()
                                .map(SearchBudget::from)
                                .unwrap_or_else(|| SearchBudget::time_ms(800).with_analysis());
                            let res = ab.search_parallel(&state, sb, eval.as_ref(), threads);
                            EngineMessage::from_search_result(id, &res)
                        }
                    },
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
