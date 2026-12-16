//! `gtp`: the engine seat behind the Go Text Protocol (v2) on stdin/stdout.

use crate::seconds;
use std::io::{BufRead, BufWriter, Write};
use std::time::{Duration, Instant};
use wuhui::engine::{Engine, EngineSeat, Pace};
use wuhui::game::{Clocks, GameRecord, Ply, Seat, TimeControl};
use wuhui::{Move, OthelloState, Side};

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

/// The GTP controller owns the clock and sends passes as explicit moves.
pub fn run(
    threads: usize,
    level: Option<u8>,
    time_ms: Option<u64>,
    game_time_sec: Option<Duration>,
    tt_mb: usize,
) {
    let mut seat = EngineSeat::new(
        Engine::new(tt_mb, threads),
        level.map_or(Pace::Auto, Pace::Level),
    );
    let mut game = GameRecord::new(OthelloState::INITIAL);
    let mut initial = TimeControl {
        game: game_time_sec,
        increment: Duration::ZERO,
        per_move: time_ms.map(Duration::from_millis),
    };
    // A controller can place just one side in overtime.
    let mut sides = [initial; 2];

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
            "name" => reply(id, Ok("Wuhui")),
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
                game = GameRecord::new(OthelloState::INITIAL);
                seat.reset();
                sides = [initial; 2];
                reply(id, Ok(""));
            }
            "komi" => reply(id, Ok("")),
            "undo" => {
                if game.plies.pop().is_some() {
                    reply(id, Ok(""));
                } else {
                    reply(id, Err("cannot undo"));
                }
            }
            "time_settings" => {
                let parsed = (args.len() == 3)
                    .then(|| (seconds(args[0]), seconds(args[1]), args[2].parse::<u32>()));
                let Some((Ok(main), Ok(period), Ok(stones))) = parsed else {
                    reply(id, Err("invalid time_settings"));
                    continue;
                };
                initial = match (main.is_zero(), period.is_zero()) {
                    (false, true) => TimeControl {
                        game: Some(main),
                        ..Default::default()
                    },
                    (true, false) => TimeControl {
                        per_move: Some(period / stones.max(1)),
                        ..Default::default()
                    },
                    (true, true) => TimeControl::default(),
                    (false, false) => {
                        reply(id, Err("mixed overtime is unsupported"));
                        continue;
                    }
                };
                sides = [initial; 2];
                reply(id, Ok(""));
            }
            "time_left" => {
                let parsed = (args.len() == 3).then(|| {
                    (
                        parse_color(args[0]),
                        seconds(args[1]),
                        args[2].parse::<u32>(),
                    )
                });
                let Some((Some(side), Ok(rem), Ok(stones))) = parsed else {
                    reply(id, Err("invalid time_left"));
                    continue;
                };
                sides[side as usize] = match stones {
                    0 => TimeControl {
                        game: Some(rem),
                        ..initial
                    },
                    n => TimeControl {
                        per_move: Some(rem / n),
                        ..Default::default()
                    },
                };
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
                if game.last_position().turn == side && game.push(Ply::bare(mv)) {
                    reply(id, Ok(""));
                } else {
                    reply(id, Err("illegal move"));
                }
            }
            "genmove" | "reg_genmove" => {
                let commit = cmd == "genmove";
                let state = game.last_position();
                if args.first().and_then(|c| parse_color(c)) != Some(state.turn) {
                    reply(id, Err("not this player's turn"));
                    continue;
                }
                if state.is_terminal() {
                    reply(id, Err("game is over"));
                    continue;
                }
                if state.legal_mask() == 0 {
                    if commit {
                        game.push(Ply::bare(Move::PASS));
                    }
                    reply(id, Ok("pass"));
                    continue;
                }
                let control = &mut sides[state.turn as usize];
                let mut clocks = Clocks::new(*control);
                let t0 = Instant::now();
                let chosen = seat
                    .play(&game, &state, &clocks)
                    .expect("the engine seat always answers")
                    .mv;
                if commit {
                    clocks.spend(state.turn, t0.elapsed());
                    if let Some(rem) = &mut control.game {
                        *rem = clocks.remaining[state.turn as usize];
                    }
                    game.push(Ply::bare(chosen));
                }
                reply(id, Ok(&chosen.to_string()));
            }
            "final_score" => {
                let Some(diff) = game.black_discs() else {
                    reply(id, Err("game is not over"));
                    continue;
                };
                let s = match diff {
                    d if d > 0 => format!("B+{d}"),
                    d if d < 0 => format!("W+{}", -d),
                    _ => "0".to_string(),
                };
                reply(id, Ok(&s));
            }
            "showboard" => reply(id, Ok(&game.last_position().to_edax_string())),
            "quit" => {
                reply(id, Ok(""));
                break;
            }
            _ => reply(id, Err("unknown command")),
        }
    }
}
