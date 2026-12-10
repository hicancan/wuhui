mod arena;
mod child;
mod gtp;
mod search;
mod ws_server;

use clap::{Parser, Subcommand};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use verum::{PatternEval, decode_pattern};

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
    Match(arena::MatchArgs),
    /// Search positions under one budget: an `.obf` suite (`--file`) or every move of a
    /// `.games` record (`--games`: per-move regret, or Multi-ProbCut calibration with `--calibrate`).
    /// Without `--depth` every position is solved exactly.
    Search(search::SearchArgs),
    /// Go Text Protocol (GTP v2) engine on stdin/stdout.
    Gtp {
        #[arg(long, default_value = "weights/pattern.bin")]
        weights: PathBuf,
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
    /// Open Othello WebSocket JSON engine server.
    Serve {
        #[arg(long, default_value = "127.0.0.1:9001")]
        bind: String,
        #[arg(long, default_value = "weights/pattern.bin")]
        weights: PathBuf,
        #[arg(long, default_value_t = 64)]
        tt_mb: usize,
        #[arg(long, default_value_t = 1)]
        threads: usize,
    },
}

fn load_eval(path: &Path) -> Arc<PatternEval> {
    let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    Arc::new(decode_pattern(&bytes).unwrap_or_else(|e| panic!("decode {}: {e}", path.display())))
}

#[tokio::main]
async fn main() {
    match Cli::parse().cmd {
        Cmd::Match(args) => arena::run(args),
        Cmd::Search(args) => search::run(args),
        Cmd::Gtp {
            weights,
            threads,
            level,
            time_ms,
            game_time_sec,
            tt_mb,
        } => gtp::run(
            load_eval(&weights),
            threads,
            level,
            time_ms,
            game_time_sec,
            tt_mb,
        ),
        Cmd::Serve {
            bind,
            weights,
            tt_mb,
            threads,
        } => run_serve(&bind, load_eval(&weights), tt_mb, threads).await,
    }
}

async fn run_serve(bind: &str, eval: Arc<PatternEval>, tt_mb: usize, threads: usize) {
    ws_server::run_ws_server(bind, eval, tt_mb, threads)
        .await
        .expect("ws server error");
}
