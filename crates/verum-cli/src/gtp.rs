//! `gtp`: the engine seat behind the Go Text Protocol (v2) on stdin/stdout.

use std::io::{BufRead, BufWriter, Write};
use std::sync::Arc;
use std::time::{Duration, Instant};
use verum::engine::{Engine, EngineSeat, Pace};
use verum::game::{Clocks, GameRecord, Ply, Seat, TimeControl};
use verum::{Move, OthelloState, PatternEval, Side};

const COMMANDS: &[&str] = &[
    "protocol_version",
    "name",
    "version",
    "known_command",
    "list_commands",
    "boardsize",
    "clear_board",
    "komi",
    "play",
    "genmove",
    "reg_genmove",
    "undo",
    "time_settings",
    "time_left",
    "final_score",
    "showboard",
    "quit",
];

fn parse_color(tok: &str) -> Option<Side> {
    match tok.to_ascii_lowercase().as_str() {
        "b" | "black" | "x" => Some(Side::Black),
        "w" | "white" | "o" => Some(Side::White),
        _ => None,
    }
}

/// The game the referee has told us about.
struct Board {
    game: GameRecord,
    state: OthelloState,
}

impl Board {
    fn new() -> Self {
        Self {
            game: GameRecord::new(OthelloState::INITIAL),
            state: OthelloState::INITIAL,
        }
    }

    fn push(&mut self, mv: Move) {
        self.game.plies.push(Ply::bare(mv));
        self.state = self.state.apply_move(mv);
    }

    /// Play the forced pass of the side to move when `side` is about to move instead.
    fn pass_for(&mut self, side: Side) {
        if self.state.turn != side && self.must_pass() {
            self.push(Move::PASS);
        }
    }

    fn must_pass(&self) -> bool {
        self.state.legal_mask() == 0 && !self.state.is_terminal()
    }
}

pub fn run(
    eval: Arc<PatternEval>,
    threads: usize,
    level: u8,
    time_ms: Option<u64>,
    game_time_sec: Option<f64>,
    tt_mb: usize,
) {
    let mut seat = EngineSeat::new(Engine::new(eval, tt_mb, threads), Pace::Level(level));
    let mut board = Board::new();
    let mut clocks = Clocks::new(TimeControl {
        game: game_time_sec.map(Duration::from_secs_f64),
        increment: Duration::ZERO,
        per_move: time_ms.map(Duration::from_millis),
    });

    let stdout = std::io::stdout();
    let mut out = BufWriter::new(stdout.lock());
    let mut reply = |id: &str, result: Result<&str, &str>| {
        let _ = match result {
            Ok("") => write!(out, "={id}\n\n"),
            Ok(body) => write!(out, "={id} {body}\n\n"),
            Err(msg) => write!(out, "?{id} {msg}\n\n"),
        };
        let _ = out.flush();
    };

    for raw in std::io::stdin().lock().lines().map_while(Result::ok) {
        let line = raw.split('#').next().unwrap_or("").trim();
        let mut parts = line.split_whitespace();
        let Some(first) = parts.next() else {
            continue;
        };
        let (id, cmd) = if first.chars().all(|c| c.is_ascii_digit()) {
            match parts.next() {
                Some(c) => (first, c.to_ascii_lowercase()),
                None => continue,
            }
        } else {
            ("", first.to_ascii_lowercase())
        };
        let args: Vec<&str> = parts.collect();

        match cmd.as_str() {
            "protocol_version" => reply(id, Ok("2")),
            "name" => reply(id, Ok("Verum")),
            "version" => reply(id, Ok(env!("CARGO_PKG_VERSION"))),
            "list_commands" => reply(id, Ok(&COMMANDS.join("\n"))),
            "known_command" => {
                let known = args
                    .first()
                    .is_some_and(|c| COMMANDS.contains(&c.to_ascii_lowercase().as_str()));
                reply(id, Ok(if known { "true" } else { "false" }));
            }
            "boardsize" if args.first().and_then(|s| s.parse::<u32>().ok()) != Some(8) => {
                reply(id, Err("unacceptable size"));
            }
            "boardsize" | "clear_board" => {
                board = Board::new();
                seat.reset();
                clocks = Clocks::new(clocks.control);
                reply(id, Ok(""));
            }
            "komi" => reply(id, Ok("")),
            "undo" => {
                if board.game.plies.pop().is_some() {
                    board.state = board.game.last_position();
                    reply(id, Ok(""));
                } else {
                    reply(id, Err("cannot undo"));
                }
            }
            "time_settings" => {
                let parsed = (args.len() >= 3).then(|| {
                    (
                        args[0].parse::<f64>(),
                        args[1].parse::<f64>(),
                        args[2].parse::<u32>(),
                    )
                });
                let Some((Ok(main_s), Ok(byo_s), Ok(stones))) = parsed else {
                    reply(id, Err("invalid time_settings"));
                    continue;
                };
                if main_s > 0.0 && byo_s == 0.0 {
                    clocks = Clocks::new(TimeControl {
                        game: Some(Duration::from_secs_f64(main_s)),
                        ..TimeControl::default()
                    });
                } else if main_s == 0.0 && byo_s > 0.0 {
                    let ms = ((byo_s * 1000.0) / f64::from(stones.max(1))).max(10.0);
                    clocks = Clocks::new(TimeControl {
                        per_move: Some(Duration::from_millis(ms as u64)),
                        ..TimeControl::default()
                    });
                }
                reply(id, Ok(""));
            }
            "time_left" => {
                let parsed = (args.len() >= 2)
                    .then(|| (parse_color(args[0]), args[1].parse::<f64>()))
                    .and_then(|(side, sec)| Some((side?, sec.ok()?)));
                let Some((side, sec)) = parsed else {
                    reply(id, Err("invalid time_left"));
                    continue;
                };
                let rem = Duration::from_secs_f64(sec.max(0.02));
                clocks.control.game.get_or_insert(rem);
                clocks.remaining[side as usize] = rem;
                reply(id, Ok(""));
            }
            "play" => {
                if args.len() < 2 {
                    reply(id, Err("missing arguments"));
                    continue;
                }
                let Some(side) = parse_color(args[0]) else {
                    reply(id, Err("invalid color"));
                    continue;
                };
                let Some(mv) = Move::parse(args[1]) else {
                    reply(id, Err("invalid move"));
                    continue;
                };
                board.pass_for(side);
                if mv.is_pass() {
                    if board.state.turn == side && board.must_pass() {
                        board.push(Move::PASS);
                    }
                    reply(id, Ok(""));
                } else if board.state.turn == side && board.state.is_legal(mv) {
                    board.push(mv);
                    reply(id, Ok(""));
                } else {
                    reply(id, Err("illegal move"));
                }
            }
            "genmove" | "reg_genmove" => {
                let commit = cmd == "genmove";
                let side = args
                    .first()
                    .and_then(|t| parse_color(t))
                    .unwrap_or(board.state.turn);
                let before = board.game.plies.len();
                board.pass_for(side);
                if board.state.legal_mask() == 0 {
                    if commit && board.must_pass() {
                        board.push(Move::PASS);
                    }
                    if !commit {
                        board.game.plies.truncate(before);
                        board.state = board.game.last_position();
                    }
                    reply(id, Ok("pass"));
                    continue;
                }
                let t0 = Instant::now();
                let chosen = seat
                    .play(&board.game, &board.state, &clocks)
                    .expect("the engine seat always answers")
                    .mv;
                clocks.spend(side, t0.elapsed());
                if commit {
                    board.push(chosen);
                } else {
                    board.game.plies.truncate(before);
                    board.state = board.game.last_position();
                }
                reply(id, Ok(&chosen.to_string()));
            }
            "final_score" => {
                let diff = verum::final_score_centi(board.state.black, board.state.white) / 100;
                let s = match diff {
                    d if d > 0 => format!("B+{d}"),
                    d if d < 0 => format!("W+{}", -d),
                    _ => "0".to_string(),
                };
                reply(id, Ok(&s));
            }
            "showboard" => reply(id, Ok(&board.state.to_edax_string())),
            "quit" => {
                reply(id, Ok(""));
                break;
            }
            _ => reply(id, Err("unknown command")),
        }
    }
}
