mod child;
mod gtp;
mod r#match;
mod search;
mod seat;
mod serve;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(
    name = "verum",
    about = "Verum Othello engine: match, search, gtp, serve"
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
    /// Without `--depth` every position is solved exactly.
    Search(search::SearchArgs),
    /// Go Text Protocol (GTP v2) engine on stdin/stdout.
    Gtp {
        #[arg(short = 't', long, default_value_t = 1)]
        threads: usize,
        /// Strength level used when no clock is set.
        #[arg(short = 'l', long, default_value_t = 21)]
        level: u8,
        /// Fixed time per move.
        #[arg(long)]
        time_ms: Option<u64>,
        /// Game time per side.
        #[arg(long)]
        game_time_sec: Option<f64>,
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
        Cmd::Search(args) => search::run(args),
        Cmd::Gtp {
            threads,
            level,
            time_ms,
            game_time_sec,
            tt_mb,
        } => gtp::run(threads, level, time_ms, game_time_sec, tt_mb),
        Cmd::Serve { bind, seat } => {
            let spec = seat::SeatSpec::parse(&seat).unwrap_or_else(|e| {
                eprintln!("serve: {e}");
                std::process::exit(2);
            });
            serve::run(&bind, spec).await.expect("ws server error")
        }
    }
}
