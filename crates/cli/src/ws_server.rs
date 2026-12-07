use futures_util::{SinkExt, StreamExt};
use gamecore::{AlphaBetaEngine, MctsEngine, SearchBudget};
use othello::{HeuristicEval, Othello, OthelloState, PatternEval, ResNetEval};
use protocol::{ClientMessage, EngineMessage, PROTOCOL_VERSION};
use std::sync::Arc;
use tokio::net::TcpListener;
use tokio_tungstenite::accept_async;
use tokio_tungstenite::tungstenite::Message;

pub enum LoadedEval {
    Heuristic(HeuristicEval),
    Pattern(Arc<PatternEval>),
    ResNet(Arc<ResNetEval>),
}

impl LoadedEval {
    pub fn name(&self) -> &'static str {
        match self {
            LoadedEval::Heuristic(_) => "heuristic",
            LoadedEval::Pattern(_) => "pattern",
            LoadedEval::ResNet(_) => "resnet",
        }
    }

    pub fn clone_ref(&self) -> Self {
        match self {
            LoadedEval::Heuristic(h) => LoadedEval::Heuristic(*h),
            LoadedEval::Pattern(p) => LoadedEval::Pattern(Arc::clone(p)),
            LoadedEval::ResNet(r) => LoadedEval::ResNet(Arc::clone(r)),
        }
    }
}

pub async fn run_ws_server(
    bind: &str,
    eval: LoadedEval,
    default_search: String,
    tt_mb: usize,
    threads: usize,
) -> Result<(), Box<dyn std::error::Error>> {
    let listener = TcpListener::bind(bind).await?;
    println!(
        "Open Othello WebSocket engine listening on ws://{bind} (protocol={PROTOCOL_VERSION}, engine={}, search={default_search}, threads={threads})",
        eval.name()
    );

    loop {
        let (stream, peer) = listener.accept().await?;
        let eval_clone = eval.clone_ref();
        let search_clone = default_search.clone();
        tokio::spawn(async move {
            let Ok(ws_stream) = accept_async(stream).await else {
                eprintln!("[ws] handshake failed from {peer}");
                return;
            };
            println!("[ws] client connected: {peer}");
            let (mut write, mut read) = ws_stream.split();
            let mut ab = AlphaBetaEngine::<Othello>::new(tt_mb);
            let mcts = MctsEngine::<Othello>::new();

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
                        engine: eval_clone.name().to_string(),
                        search: search_clone.clone(),
                    },
                    Ok(ClientMessage::Think {
                        id,
                        board,
                        turn,
                        search,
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
                            let mode = search.as_deref().unwrap_or(&search_clone);
                            let res = match (&eval_clone, mode) {
                                (LoadedEval::Heuristic(h), "mcts") => mcts.search(&state, sb, h),
                                (LoadedEval::Heuristic(h), _) => ab.search_parallel(&state, sb, h, threads),
                                (LoadedEval::Pattern(p), "mcts") => {
                                    mcts.search(&state, sb, p.as_ref())
                                }
                                (LoadedEval::Pattern(p), _) => ab.search_parallel(&state, sb, p.as_ref(), threads),
                                (LoadedEval::ResNet(r), "pvs") => ab.search(&state, sb, r.as_ref()),
                                (LoadedEval::ResNet(r), _) => mcts.search(&state, sb, r.as_ref()),
                            };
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
