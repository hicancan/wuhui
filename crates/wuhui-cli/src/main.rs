mod child;
mod gtp;
mod r#match;
mod report;
mod search;
mod seat;
mod serve;

use clap::{Parser, Subcommand};
use std::time::Duration;

/// Game files record the thinking time of a turn in unsigned milliseconds.
fn seconds(s: &str) -> Result<Duration, String> {
    let value = s
        .trim()
        .parse::<f64>()
        .ok()
        .and_then(|s| Duration::try_from_secs_f64(s).ok());
    value
        .filter(|v| v.as_millis() <= u128::from(u32::MAX))
        .ok_or_else(|| "invalid duration".into())
}

#[derive(Parser)]
#[command(
    name = "wuhui",
    version,
    about = "Wuhui Othello engine: match, search, gtp, serve"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Play games between two seats under one time control and summarize the result.
    ///
    /// A seat is `engine[key=value,...]` (in-process; keys: threads, tt (MB), level, depth,
    /// exact (empties solved exactly with `depth`), nodes, eps (exploration above 12 empties)),
    /// `gtp:<command line>` (a GTP v2 child process) or `egaroucid:<command line>` (Egaroucid
    /// for Console driven through its console, whose GTP mode ignores clocks). Child processes
    /// are started fresh for every game in their own directory. Self-play is a match of two
    /// engine seats with exploration writing a `--record`.
    Match(r#match::MatchArgs),
    /// Search positions under one budget: an `.obf` suite (`--file`) or every move of a
    /// `.games` record (`--games`: per-move regret, or Multi-ProbCut calibration with `--calibrate`).
    /// Without a budget every position is solved exactly.
    Search(search::SearchArgs),
    /// Go Text Protocol (GTP v2) engine on stdin/stdout.
    Gtp {
        #[arg(short = 't', long, default_value_t = 1)]
        threads: usize,
        /// Strength ceiling. Unset uses the clock's share, or level 21 without a clock.
        #[arg(short = 'l', long,value_parser=clap::value_parser!(u8).range(..=60))]
        level: Option<u8>,
        /// Fixed time per move.
        #[arg(long, value_parser=clap::value_parser!(u64).range(1..=4294967295))]
        time_ms: Option<u64>,
        /// Game time per side.
        #[arg(long,value_parser=seconds)]
        game_time_sec: Option<Duration>,
        #[arg(long, default_value_t = 128)]
        tt_mb: usize,
    },
    /// Open Othello WebSocket JSON server: one seat per client, any seat spec of `match`
    /// (`--seat "gtp:edax.exe -gtp"` serves Edax).
    Serve {
        #[arg(long, default_value = "127.0.0.1:9001")]
        bind: String,
        #[arg(long, default_value = "engine")]
        seat: String,
    },
}

#[tokio::main]
async fn main() {
    match Cli::parse().cmd {
        Cmd::Match(args) => r#match::run(args),
        Cmd::Search(args) => {
            if let Err(e) = search::run(args) {
                eprintln!("search: {e}");
                std::process::exit(2);
            }
        }
        Cmd::Gtp {
            threads,
            level,
            time_ms,
            game_time_sec,
            tt_mb,
        } => {
            if threads == 0 || tt_mb == 0 || game_time_sec.is_some_and(|v| v.is_zero()) {
                eprintln!("gtp: threads, table size and clock must be positive");
                std::process::exit(2);
            }
            gtp::run(threads, level, time_ms, game_time_sec, tt_mb)
        }
        Cmd::Serve { bind, seat } => {
            let spec = seat::SeatSpec::parse(&seat).unwrap_or_else(|e| {
                eprintln!("serve: {e}");
                std::process::exit(2);
            });
            if let Err(e) = serve::run(&bind, spec).await {
                eprintln!("serve: {e}");
                std::process::exit(2);
            }
        }
    }
}
