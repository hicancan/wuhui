mod ws_server;

use clap::{Parser, Subcommand};
use gamecore::{
    ActionBuf, AlphaBetaEngine, Certainty, Evaluator, Game, MatchStats, MctsEngine, SearchBudget,
    Stopwatch, play_game,
};
use othello::{
    HeuristicEval, Move, Othello, OthelloState, Side, decode_pattern, decode_resnet,
    generate_xot_openings, perft,
};
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use rayon::prelude::*;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use ws_server::{LoadedEval, run_ws_server};

#[derive(Parser)]
#[command(name = "alpha-othello", about = "AlphaOthello native engine, benchmark, self-play & WS server")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Run exact Perft(1..depth) mathematical rule verification and raw move-gen speed test.
    Perft {
        #[arg(long, default_value_t = 10)]
        depth: u8,
    },
    /// Benchmark search NPS, depth, and natural exact endgame solving.
    Bench {
        #[arg(long, default_value = "heuristic")]
        engine: String,
        #[arg(long, default_value = "pvs")]
        search: String,
        #[arg(long)]
        weights: Option<PathBuf>,
        #[arg(long, default_value_t = 500)]
        time_ms: u64,
        #[arg(long, default_value_t = 10)]
        positions: usize,
        #[arg(long, default_value_t = 1)]
        threads: usize,
    },
    /// Benchmark exact endgame solving speed at a fixed remaining empty count (e.g. 16, 18, 20).
    EndgameBench {
        #[arg(long)]
        weights: PathBuf,
        #[arg(long, default_value_t = 16)]
        empties: u32,
        #[arg(long, default_value_t = 10)]
        positions: usize,
        #[arg(long, default_value_t = 1)]
        threads: usize,
    },
    /// Parallel self-play data generator (outputs packed binary records for GPU training).
    Selfplay {
        #[arg(long)]
        out: PathBuf,
        #[arg(long, default_value_t = 6000)]
        games: usize,
        #[arg(long, default_value_t = 6)]
        depth: u8,
        #[arg(long, default_value_t = 10)]
        random_plies: usize,
        #[arg(long, default_value_t = 0.08)]
        eps: f64,
        #[arg(long)]
        weights: Option<PathBuf>,
        #[arg(long, default_value_t = 18)]
        exact_empties: u32,
        #[arg(long, default_value_t = 42)]
        seed: u64,
    },
    /// Collect shallow vs deep search score pairs for Multi-ProbCut (MPC) statistical regression.
    MpcData {
        #[arg(long)]
        weights: PathBuf,
        #[arg(long)]
        out: PathBuf,
        #[arg(long, default_value_t = 1200)]
        samples: usize,
        #[arg(long, default_value_t = 123)]
        seed: u64,
    },
    /// Paired XOT balanced-opening arena match between two engine specifications.
    /// Spec format: `heuristic:pvs`, `pattern:pvs:path/to/w.bin`, `resnet:mcts:path/to/r.bin`.
    Arena {
        #[arg(long)]
        a: String,
        #[arg(long)]
        b: String,
        #[arg(long, default_value_t = 40)]
        openings: usize,
        #[arg(long, default_value_t = 200)]
        time_ms: u64,
        #[arg(long, default_value_t = 2026)]
        seed: u64,
    },
    /// Play paired XOT tournament against an external Edax executable (fair opening-book-free test).
    EdaxMatch {
        #[arg(long)]
        edax: PathBuf,
        #[arg(long)]
        engine: String,
        #[arg(long, default_value_t = 8)]
        edax_level: u8,
        #[arg(long, default_value_t = 25)]
        openings: usize,
        #[arg(long, default_value_t = 500)]
        time_ms: u64,
        #[arg(long, default_value_t = 2026)]
        seed: u64,
    },
    /// Start Open Othello WebSocket JSON engine server.
    Serve {
        #[arg(long, default_value = "127.0.0.1:9001")]
        bind: String,
        #[arg(long, default_value = "heuristic")]
        engine: String,
        #[arg(long, default_value = "pvs")]
        search: String,
        #[arg(long)]
        weights: Option<PathBuf>,
        #[arg(long, default_value_t = 64)]
        tt_mb: usize,
        #[arg(long, default_value_t = 1)]
        threads: usize,
    },
    /// Standard Go Text Protocol (GTP v2) stdin/stdout engine mode for third-party referees.
    Gtp {
        #[arg(long, default_value = "pattern")]
        engine: String,
        #[arg(long)]
        weights: Option<PathBuf>,
        #[arg(short = 't', long, default_value_t = 1)]
        threads: usize,
        #[arg(short = 'l', long)]
        level: Option<u8>,
        #[arg(long)]
        time_ms: Option<u64>,
        #[arg(long)]
        game_time_sec: Option<f64>,
        #[arg(long, default_value_t = 128)]
        tt_mb: usize,
    },
    /// Search every position of a suite under one budget and report value, move and node count.
    /// Without `--depth` each position is solved exactly and checked against the answers in the file.
    Search {
        #[arg(long)]
        file: PathBuf,
        #[arg(long)]
        weights: PathBuf,
        #[arg(long)]
        depth: Option<u8>,
        #[arg(long, default_value_t = 64)]
        tt_mb: usize,
    },
    /// Solve a canonical `.obf` endgame benchmark suite (e.g. FFO #1-#59) with 100% exact verification.
    SolveObf {
        /// Optional node cap for the generic exact forced-wipeout (`+64`) certificate probe (0 disables).
        #[arg(long, default_value_t = 0)]
        wipeout_nodes: u64,
        /// Optional output directory for independently replayable `+64` wipeout certificates.
        #[arg(long)]
        certificate_dir: Option<PathBuf>,
        #[arg(long)]
        file: PathBuf,
        #[arg(long)]
        weights: PathBuf,
        #[arg(short = 't', long, default_value_t = 12)]
        threads: usize,
        #[arg(long, default_value_t = 256)]
        tt_mb: usize,
    },
}

fn load_eval(kind: &str, weights: Option<&PathBuf>) -> Result<LoadedEval, String> {
    match kind {
        "heuristic" => Ok(LoadedEval::Heuristic(HeuristicEval)),
        "pattern" => {
            let p = weights.ok_or("--weights is required for pattern engine")?;
            let bytes = fs::read(p).map_err(|e| format!("read {}: {e}", p.display()))?;
            let eval = decode_pattern(&bytes).map_err(|e| format!("decode pattern: {e}"))?;
            Ok(LoadedEval::Pattern(Arc::new(eval)))
        }
        "resnet" => {
            let p = weights.ok_or("--weights is required for resnet engine")?;
            let bytes = fs::read(p).map_err(|e| format!("read {}: {e}", p.display()))?;
            let eval = decode_resnet(&bytes).map_err(|e| format!("decode resnet: {e}"))?;
            Ok(LoadedEval::ResNet(Arc::new(eval)))
        }
        other => Err(format!("unknown engine kind: {other}")),
    }
}

struct ParsedSpec {
    eval: LoadedEval,
    search: String,
    label: String,
}

fn parse_spec(spec: &str) -> Result<ParsedSpec, String> {
    // Support Windows paths with `C:\...` by splitting at most twice from left on `:`
    // Format: kind:search[:path]
    let mut parts = spec.splitn(3, ':');
    let kind = parts.next().ok_or("empty spec")?;
    let search = parts.next().unwrap_or("pvs").to_string();
    let weights = parts.next().map(PathBuf::from);
    let eval = load_eval(kind, weights.as_ref())?;
    Ok(ParsedSpec {
        eval,
        search,
        label: spec.to_string(),
    })
}

fn run_search(
    ab: &mut AlphaBetaEngine<Othello>,
    mcts: &MctsEngine<Othello>,
    eval: &LoadedEval,
    search: &str,
    state: &OthelloState,
    budget: SearchBudget,
) -> gamecore::SearchResult<Move> {
    match (eval, search) {
        (LoadedEval::Heuristic(h), "mcts") => mcts.search(state, budget, h),
        (LoadedEval::Heuristic(h), _) => ab.search(state, budget, h),
        (LoadedEval::Pattern(p), "mcts") => mcts.search(state, budget, p.as_ref()),
        (LoadedEval::Pattern(p), _) => ab.search(state, budget, p.as_ref()),
        (LoadedEval::ResNet(r), "pvs") => ab.search(state, budget, r.as_ref()),
        (LoadedEval::ResNet(r), _) => mcts.search(state, budget, r.as_ref()),
    }
}

fn cmd_perft(max_depth: u8) {
    const KNOWN: &[(u8, u64)] = &[
        (1, 4),
        (2, 12),
        (3, 56),
        (4, 244),
        (5, 1_396),
        (6, 8_200),
        (7, 55_092),
        (8, 390_216),
        (9, 3_005_288),
        (10, 24_571_284),
    ];
    let root = OthelloState::INITIAL;
    println!("Depth |        Nodes |   Time (ms) |     MNPS | Check");
    println!("------+--------------+-------------+----------+------");
    for d in 1..=max_depth {
        let sw = Stopwatch::start_new();
        let n = perft(&root, d);
        let ms = sw.elapsed_ms();
        let mnps = if ms > 0.0 {
            (n as f64) / (ms * 1000.0)
        } else {
            0.0
        };
        let status = match KNOWN.iter().find(|&&(kd, _)| kd == d) {
            Some(&(_, exp)) if exp == n => "OK",
            Some(&(_, exp)) => {
                eprintln!("PERFT MISMATCH at depth {d}: got {n}, expected {exp}");
                std::process::exit(1);
            }
            None => "-",
        };
        println!("{d:5} | {n:12} | {ms:11.2} | {mnps:8.2} | {status}");
    }
}

fn cmd_bench(
    engine: &str,
    search: &str,
    weights: Option<&PathBuf>,
    time_ms: u64,
    positions: usize,
    threads: usize,
) {
    let eval = load_eval(engine, weights).expect("load eval");
    let openings = generate_xot_openings(positions, 2026);
    let mut ab = AlphaBetaEngine::<Othello>::new(if threads > 1 { 128 } else { 32 });
    let mcts = MctsEngine::<Othello>::new();
    let mut total_nodes = 0u64;
    let mut total_ms = 0.0f64;
    let mut total_depth = 0u64;
    let mut exact_cnt = 0usize;

    for (i, pos) in openings.iter().enumerate() {
        ab.clear_tt();
        let res = match (&eval, search) {
            (LoadedEval::Pattern(p), "pvs") if threads > 1 => {
                ab.search_parallel(pos, SearchBudget::time_ms(time_ms), p.as_ref(), threads)
            }
            (LoadedEval::Heuristic(h), "pvs") if threads > 1 => {
                ab.search_parallel(pos, SearchBudget::time_ms(time_ms), h, threads)
            }
            _ => run_search(
                &mut ab,
                &mcts,
                &eval,
                search,
                pos,
                SearchBudget::time_ms(time_ms),
            ),
        };
        total_nodes += res.nodes;
        total_ms += res.elapsed_ms;
        total_depth += res.depth as u64;
        if res.certainty == Certainty::Exact {
            exact_cnt += 1;
        }
        println!(
            "pos {:02} (ply {:02}): move={} score={:+6.2} depth={:2} nodes={:10} ms={:6.1} cert={:?}",
            i + 1,
            pos.ply(),
            res.best_action,
            res.score as f64 / 100.0,
            res.depth,
            res.nodes,
            res.elapsed_ms,
            res.certainty
        );
    }
    let nps = if total_ms > 0.0 {
        (total_nodes as f64) / (total_ms / 1000.0)
    } else {
        0.0
    };
    println!(
        "\nSummary ({engine}/{search} x{threads}T): avg_depth={:.2} total_nodes={} nps={:.0} ({:.2} MNPS) exact={}/{}",
        total_depth as f64 / openings.len() as f64,
        total_nodes,
        nps,
        nps / 1e6,
        exact_cnt,
        openings.len()
    );
}

fn cmd_endgame_bench(weights: &PathBuf, empties: u32, positions: usize, threads: usize) {
    let bytes = fs::read(weights).expect("read weights");
    let eval = decode_pattern(&bytes).expect("decode pattern");
    let mut rng = StdRng::seed_from_u64(0xE6D_2026);
    let mut buf = ActionBuf::new();
    let mut ab_gen = AlphaBetaEngine::<Othello>::new(8);
    let mut test_pos = Vec::with_capacity(positions);
    while test_pos.len() < positions {
        let mut s = OthelloState::INITIAL;
        while s.empty_count() > empties && Othello::terminal(&s).is_none() {
            Othello::legal_actions(&s, &mut buf);
            let acts = buf.as_slice();
            if acts.is_empty() {
                break;
            }
            let mv = if s.ply() < 10 || rng.gen_bool(0.15) {
                acts[rng.gen_range(0..acts.len())]
            } else {
                ab_gen.search(&s, SearchBudget::depth(4), &eval).best_action
            };
            s = Othello::apply(&s, mv);
        }
        if s.empty_count() == empties && Othello::terminal(&s).is_none() {
            test_pos.push(s);
        }
    }

    let mut ab = AlphaBetaEngine::<Othello>::new(if threads > 1 { 128 } else { 32 }).with_mpc(false);
    let mut tot_nodes = 0u64;
    let mut tot_ms = 0.0f64;
    for (i, pos) in test_pos.iter().enumerate() {
        ab.clear_tt();
        let res = ab.search_parallel(pos, SearchBudget::depth(empties as u8 + 4), &eval, threads);
        assert_eq!(res.certainty, Certainty::Exact, "expected exact solve");
        tot_nodes += res.nodes;
        tot_ms += res.elapsed_ms;
        println!(
            "endgame {:02} ({empties} empties): move={} exact={:+3} nodes={:10} ms={:7.1}",
            i + 1,
            res.best_action,
            res.score / 100,
            res.nodes,
            res.elapsed_ms
        );
    }
    println!(
        "\nEndgame Summary ({empties} empties, {threads}T): avg_ms={:.1} avg_nodes={:.0} nps={:.2} MNPS",
        tot_ms / test_pos.len() as f64,
        tot_nodes as f64 / test_pos.len() as f64,
        (tot_nodes as f64) / (tot_ms * 1000.0)
    );
}

/// Binary sample record (24 bytes, packed little-endian):
/// `me: u64`, `opp: u64`, `ply: u8`, `best_move: u8`, `exact: u8`, `pad: u8`,
/// `search_score: i16`, `final_outcome: i16`.
fn cmd_selfplay(
    out: &PathBuf,
    games: usize,
    depth: u8,
    random_plies: usize,
    eps: f64,
    weights: Option<&PathBuf>,
    exact_empties: u32,
    seed: u64,
) {
    let eval: Arc<LoadedEval> = Arc::new(
        if let Some(w) = weights {
            load_eval("pattern", Some(w)).expect("load pattern weights")
        } else {
            LoadedEval::Heuristic(HeuristicEval)
        },
    );
    let sw = Stopwatch::start_new();
    let done = Arc::new(AtomicUsize::new(0));

    let records: Vec<[u8; 24]> = (0..games)
        .into_par_iter()
        .flat_map(|g_idx| {
            let mut rng = StdRng::seed_from_u64(seed.wrapping_add((g_idx as u64).wrapping_mul(0x9e37_79b9)));
            let mut ab = AlphaBetaEngine::<Othello>::new(8);
            let mut buf = ActionBuf::new();
            let mut state = OthelloState::INITIAL;
            let mut traj: Vec<(u64, u64, Side, u8, u8, u8, i16)> = Vec::with_capacity(60);

            let rand_steps = rng.gen_range(4..=random_plies.max(4));
            for step in 0..70 {
                if Othello::terminal(&state).is_some() {
                    break;
                }
                Othello::legal_actions(&state, &mut buf);
                let actions = buf.as_slice();
                if actions.is_empty() {
                    break;
                }
                if actions.len() == 1 && actions[0].is_pass() {
                    state = Othello::apply(&state, Move::PASS);
                    continue;
                }

                if step < rand_steps {
                    let act = actions[rng.gen_range(0..actions.len())];
                    state = Othello::apply(&state, act);
                    continue;
                }

                // Naturally solves last `exact_empties` exact with TT warm-start!
                let empties = state.empty_count();
                let target_depth = if empties <= exact_empties {
                    (exact_empties as u8).saturating_add(6)
                } else {
                    depth
                };
                let res = match eval.as_ref() {
                    LoadedEval::Heuristic(h) => ab.search(&state, SearchBudget::depth(target_depth), h),
                    LoadedEval::Pattern(p) => ab.search(&state, SearchBudget::depth(target_depth), p.as_ref()),
                    LoadedEval::ResNet(r) => ab.search(&state, SearchBudget::depth(target_depth), r.as_ref()),
                };

                let (me, opp) = state.me_opp();
                let is_exact = if res.certainty == Certainty::Exact { 1u8 } else { 0u8 };
                traj.push((
                    me,
                    opp,
                    state.turn,
                    state.ply() as u8,
                    res.best_action.0,
                    is_exact,
                    res.score.clamp(-6400, 6400) as i16,
                ));

                // Epsilon-greedy exploration so training covers wide tactical space
                let played = if empties > 12 && rng.gen_bool(eps) && actions.len() > 1 {
                    actions[rng.gen_range(0..actions.len())]
                } else {
                    res.best_action
                };
                state = Othello::apply(&state, played);
            }

            let final_black = match Othello::terminal(&state) {
                Some(s) => match state.turn {
                    Side::Black => s,
                    Side::White => -s,
                },
                None => 0,
            };

            let c = done.fetch_add(1, Ordering::Relaxed) + 1;
            if c % 500 == 0 || c == games {
                eprintln!("[selfplay] {c}/{games} games ({:.1}s)", sw.elapsed_ms() / 1000.0);
            }

            traj.into_iter()
                .map(|(me, opp, turn, ply, best_mv, exact, search_score)| {
                    let outcome = match turn {
                        Side::Black => final_black,
                        Side::White => -final_black,
                    }
                    .clamp(-6400, 6400) as i16;
                    let mut rec = [0u8; 24];
                    rec[0..8].copy_from_slice(&me.to_le_bytes());
                    rec[8..16].copy_from_slice(&opp.to_le_bytes());
                    rec[16] = ply;
                    rec[17] = best_mv;
                    rec[18] = exact;
                    rec[19] = 0;
                    rec[20..22].copy_from_slice(&search_score.to_le_bytes());
                    rec[22..24].copy_from_slice(&outcome.to_le_bytes());
                    rec
                })
                .collect::<Vec<_>>()
        })
        .collect();

    if let Some(parent) = out.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).ok();
    }
    let mut w = BufWriter::new(File::create(out).expect("create selfplay file"));
    for rec in &records {
        w.write_all(rec).expect("write record");
    }
    w.flush().unwrap();
    println!(
        "Generated {} positions from {} games into {} in {:.2}s",
        records.len(),
        games,
        out.display(),
        sw.elapsed_ms() / 1000.0
    );
}

fn cmd_mpc_data(weights: &PathBuf, out: &PathBuf, samples: usize, seed: u64) {
    let bytes = fs::read(weights).expect("read weights");
    let eval = Arc::new(decode_pattern(&bytes).expect("decode pattern"));
    let sw = Stopwatch::start_new();

    // Generate diverse realistic positions across all 12 stages
    let mut rng = StdRng::seed_from_u64(seed);
    let mut positions = Vec::with_capacity(samples);
    let mut buf = ActionBuf::new();
    let mut ab_gen = AlphaBetaEngine::<Othello>::new(2).with_mpc(false);
    while positions.len() < samples {
        let mut s = OthelloState::INITIAL;
        let stop_ply = rng.gen_range(6..=46);
        for step in 0..stop_ply {
            if Othello::terminal(&s).is_some() {
                break;
            }
            Othello::legal_actions(&s, &mut buf);
            let acts = buf.as_slice();
            if acts.is_empty() {
                break;
            }
            let mv = if step < 8 || rng.gen_bool(0.25) {
                acts[rng.gen_range(0..acts.len())]
            } else {
                ab_gen.search(&s, SearchBudget::depth(2), eval.as_ref()).best_action
            };
            s = Othello::apply(&s, mv);
        }
        if Othello::terminal(&s).is_none() && s.empty_count() > 10 {
            positions.push(s);
        }
    }

    // Independent (dd, sd) same-parity grid up to dd=14 so `dd` and `sd` are completely
    // de-correlated for fitting the true physical surface `sigma(empties, dd, sd)`!
    const PAIRS: [(u8, u8); 16] = [
        (4, 0), (5, 1), (6, 2), (7, 3),
        (8, 2), (8, 4), (9, 3), (9, 5),
        (10, 2), (10, 4), (11, 3), (11, 5),
        (12, 4), (12, 6), (13, 5), (14, 6),
    ];

    let rows: Vec<String> = positions
        .into_par_iter()
        .enumerate()
        .flat_map(|(pos_idx, s)| {
            let mut ab = AlphaBetaEngine::<Othello>::new(8).with_mpc(false);
            let stage = eval.stage_for_ply(s.ply());
            let mut local = Vec::new();
            let mut cache = [0i32; 15];
            let mut computed = [false; 15];
            // CRITICAL: compute depths in STRICT ASCENDING order `0..=max_d` so Root TT
            // warm-start NEVER returns a deeper cached result for a shallower depth!
            let max_d: u8 = if pos_idx < 160 { 14 } else { 12 };
            let cap = max_d.min(s.empty_count().saturating_sub(3) as u8);
            cache[0] = eval.evaluate(&s);
            computed[0] = true;
            for d in 1..=cap {
                cache[d as usize] = ab.search(&s, SearchBudget::depth(d), eval.as_ref()).score;
                computed[d as usize] = true;
            }
            for &(dd, sd) in &PAIRS {
                if dd > cap || !computed[dd as usize] || !computed[sd as usize] {
                    continue;
                }
                local.push(format!("{stage},{dd},{sd},{},{}", cache[sd as usize], cache[dd as usize]));
            }
            local
        })
        .collect();

    let mut w = BufWriter::new(File::create(out).expect("create mpc csv"));
    writeln!(w, "stage,deep_depth,shallow_depth,shallow_score,deep_score").unwrap();
    for line in &rows {
        writeln!(w, "{line}").unwrap();
    }
    w.flush().unwrap();
    println!(
        "Collected {} MPC pairs into {} in {:.2}s",
        rows.len(),
        out.display(),
        sw.elapsed_ms() / 1000.0
    );
}

fn cmd_arena(a_spec: &str, b_spec: &str, openings_n: usize, time_ms: u64, seed: u64) {
    let spec_a = Arc::new(parse_spec(a_spec).expect("parse spec A"));
    let spec_b = Arc::new(parse_spec(b_spec).expect("parse spec B"));
    let openings = generate_xot_openings(openings_n, seed);
    let sw = Stopwatch::start_new();

    // Play each opening twice (A as Black, then A as White) in parallel
    let results: Vec<i32> = (0..openings.len() * 2)
        .into_par_iter()
        .map(|idx| {
            let opening = openings[idx / 2];
            let a_is_black = (idx % 2) == 0;
            let mut ab_a = AlphaBetaEngine::<Othello>::new(16);
            let mut ab_b = AlphaBetaEngine::<Othello>::new(16);
            let mcts_a = MctsEngine::<Othello>::new();
            let mcts_b = MctsEngine::<Othello>::new();
            let budget = SearchBudget::time_ms(time_ms);

            let diff_black = if a_is_black {
                play_game::<Othello, _, _>(
                    opening,
                    |s| run_search(&mut ab_a, &mcts_a, &spec_a.eval, &spec_a.search, s, budget).best_action,
                    |s| run_search(&mut ab_b, &mcts_b, &spec_b.eval, &spec_b.search, s, budget).best_action,
                )
            } else {
                play_game::<Othello, _, _>(
                    opening,
                    |s| run_search(&mut ab_b, &mcts_b, &spec_b.eval, &spec_b.search, s, budget).best_action,
                    |s| run_search(&mut ab_a, &mcts_a, &spec_a.eval, &spec_a.search, s, budget).best_action,
                )
            };
            if a_is_black { diff_black } else { -diff_black }
        })
        .collect();

    let mut wins_a = 0u32;
    let mut draws = 0u32;
    let mut wins_b = 0u32;
    let mut disc_sum = 0i64;
    for d in results {
        disc_sum += (d / 100) as i64;
        if d > 0 {
            wins_a += 1;
        } else if d < 0 {
            wins_b += 1;
        } else {
            draws += 1;
        }
    }
    let stats = MatchStats::from_counts(wins_a, draws, wins_b, disc_sum);
    println!("=== XOT Paired Arena ({}ms/move, {} games) ===", time_ms, stats.games);
    println!("  A: {}", spec_a.label);
    println!("  B: {}", spec_b.label);
    println!(
        "  Score A: {}W - {}D - {}L ({:.1}%) | Avg Disc Diff: {:+.2}",
        stats.wins_a,
        stats.draws,
        stats.wins_b,
        stats.win_rate_a * 100.0,
        stats.total_disc_diff_a as f64 / stats.games as f64
    );
    println!(
        "  Elo (A vs B): {:+.1} ± {:.1} (95% CI) | Elapsed: {:.1}s",
        stats.elo_diff_a,
        stats.elo_err_95,
        sw.elapsed_ms() / 1000.0
    );
}

fn query_edax_move(edax_exe: &PathBuf, state: &OthelloState, level: u8) -> Move {
    // Invoke Edax in clean single-shot mode using `-solve` or `-l <level> -book-file none` via stdin `setboard` + `go`
    let mut child = Command::new(edax_exe)
        .args(["-l", &level.to_string(), "-book-usage", "off", "-q"])
        .current_dir(edax_exe.parent().unwrap_or(std::path::Path::new(".")))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn edax");

    {
        let stdin = child.stdin.as_mut().unwrap();
        writeln!(stdin, "setboard {}", state.to_edax_string()).unwrap();
        writeln!(stdin, "go").unwrap();
        writeln!(stdin, "quit").unwrap();
    }

    let reader = BufReader::new(child.stdout.take().unwrap());
    let mut chosen = None;
    for line in reader.lines().map_while(Result::ok) {
        if let Some(pos) = line.find("plays ") {
            let tok = line[pos + 6..].split_whitespace().next().unwrap_or("");
            if let Some(m) = Move::parse(tok) {
                chosen = Some(m);
            }
        }
    }
    let _ = child.wait();
    chosen.unwrap_or_else(|| {
        let mut buf = ActionBuf::new();
        Othello::legal_actions(state, &mut buf);
        buf.as_slice()[0]
    })
}

fn cmd_edax_match(
    edax_exe: &PathBuf,
    engine_spec: &str,
    edax_level: u8,
    openings_n: usize,
    time_ms: u64,
    seed: u64,
) {
    let spec = Arc::new(parse_spec(engine_spec).expect("parse engine spec"));
    let openings = generate_xot_openings(openings_n, seed);
    let sw = Stopwatch::start_new();

    let mut wins_a = 0u32;
    let mut draws = 0u32;
    let mut wins_b = 0u32;
    let mut disc_sum = 0i64;
    let mut ab = AlphaBetaEngine::<Othello>::new(32);
    let mcts = MctsEngine::<Othello>::new();
    let budget = SearchBudget::time_ms(time_ms);

    for (idx, opening) in openings.iter().enumerate() {
        for a_is_black in [true, false] {
            ab.clear_tt();
            let diff_black = if a_is_black {
                play_game::<Othello, _, _>(
                    *opening,
                    |s| run_search(&mut ab, &mcts, &spec.eval, &spec.search, s, budget).best_action,
                    |s| query_edax_move(edax_exe, s, edax_level),
                )
            } else {
                play_game::<Othello, _, _>(
                    *opening,
                    |s| query_edax_move(edax_exe, s, edax_level),
                    |s| run_search(&mut ab, &mcts, &spec.eval, &spec.search, s, budget).best_action,
                )
            };
            let d = if a_is_black { diff_black } else { -diff_black };
            disc_sum += (d / 100) as i64;
            if d > 0 {
                wins_a += 1;
            } else if d < 0 {
                wins_b += 1;
            } else {
                draws += 1;
            }
        }
        if (idx + 1) % 5 == 0 || idx + 1 == openings.len() {
            eprintln!(
                "[edax L{}] {}/{} pairs: {}W-{}D-{}L",
                edax_level,
                idx + 1,
                openings.len(),
                wins_a,
                draws,
                wins_b
            );
        }
    }

    let stats = MatchStats::from_counts(wins_a, draws, wins_b, disc_sum);
    println!(
        "=== XOT Match: {} ({}ms) vs Edax Level {} (book=off, {} games) ===",
        spec.label, time_ms, edax_level, stats.games
    );
    println!(
        "  Result: {}W - {}D - {}L ({:.1}%) | Avg Disc Diff: {:+.2} | Elo: {:+.1} ± {:.1} ({:.1}s)",
        stats.wins_a,
        stats.draws,
        stats.wins_b,
        stats.win_rate_a * 100.0,
        stats.total_disc_diff_a as f64 / stats.games as f64,
        stats.elo_diff_a,
        stats.elo_err_95,
        sw.elapsed_ms() / 1000.0
    );
}

fn parse_gtp_color(tok: &str) -> Option<Side> {
    match tok.to_ascii_lowercase().as_str() {
        "b" | "black" | "x" => Some(Side::Black),
        "w" | "white" | "o" => Some(Side::White),
        _ => None,
    }
}

fn allocate_gtp_budget_ms(rem_ms: f64, empties: u32, n_legal: usize, solved_exact: bool) -> u64 {
    if n_legal <= 1 {
        return 15;
    }
    let avail = (rem_ms - 120.0).max(25.0);
    if solved_exact {
        return (avail * 0.25).min(400.0).max(25.0) as u64;
    }
    if (21..=27).contains(&empties) {
        return (avail * 0.46).min(3400.0).max(30.0) as u64;
    }
    let rem_my_moves = ((empties as f64 - 21.0).max(0.0) / 2.0 + 1.5).max(2.2);
    (avail / rem_my_moves).min(avail * 0.30).max(25.0) as u64
}

fn level_search_spec(level: u8, empties: u32) -> (bool, SearchBudget) {
    if level == 0 {
        return (false, SearchBudget::depth(1));
    }
    if level <= 10 {
        let d = if empties <= 2 * (level as u32) {
            empties as u8
        } else {
            level
        };
        return (false, SearchBudget::depth(d));
    }
    if level >= 60 {
        return (true, SearchBudget::depth((empties as u8).saturating_add(2)));
    }
    let exact_e: u32 = if level <= 18 {
        21
    } else if level <= 24 {
        24
    } else if level <= 29 {
        27
    } else if level <= 35 {
        30
    } else {
        (level as u32).saturating_sub(3).min(60)
    };
    if empties <= exact_e {
        (true, SearchBudget::depth(empties as u8))
    } else if empties <= exact_e + 3 {
        (
            true,
            SearchBudget::depth(empties as u8).with_max_selectivity_t(2.60),
        )
    } else if level >= 13 && empties <= exact_e + 6 {
        (
            true,
            SearchBudget::depth(empties as u8).with_max_selectivity_t(1.60),
        )
    } else {
        (true, SearchBudget::depth(level))
    }
}

fn run_gtp_search(
    ab: &mut AlphaBetaEngine<Othello>,
    eval: &LoadedEval,
    state: &OthelloState,
    budget: SearchBudget,
    threads: usize,
) -> gamecore::SearchResult<Move> {
    match eval {
        LoadedEval::Pattern(p) => ab.search_parallel(state, budget, p.as_ref(), threads),
        LoadedEval::Heuristic(h) => ab.search_parallel(state, budget, h, threads),
        LoadedEval::ResNet(r) => ab.search(state, budget, r.as_ref()),
    }
}

fn cmd_gtp(
    engine: &str,
    weights: Option<&PathBuf>,
    threads: usize,
    level: Option<u8>,
    time_ms: Option<u64>,
    game_time_sec: Option<f64>,
    tt_mb: usize,
) {
    let default_weights = PathBuf::from("weights/pattern.bin");
    let resolved_weights = weights.or_else(|| {
        if engine == "pattern" && default_weights.exists() {
            Some(&default_weights)
        } else {
            None
        }
    });
    let eval = load_eval(engine, resolved_weights).expect("load gtp eval");
    let mut ab = AlphaBetaEngine::<Othello>::new(tt_mb);
    let mut state = OthelloState::INITIAL;
    let mut history: Vec<OthelloState> = Vec::with_capacity(64);
    let mut buf = ActionBuf::new();

    let mut clock_active = game_time_sec.is_some();
    let mut init_game_ms = game_time_sec.unwrap_or(0.0) * 1000.0;
    let mut per_move_ms = time_ms;
    let mut rem_ms = [init_game_ms, init_game_ms];
    let mut solved_exact = [false, false];
    let fixed_level = level.unwrap_or(21);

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

    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut out = BufWriter::new(stdout.lock());

    let write_ok = |out: &mut BufWriter<std::io::StdoutLock<'_>>, id: &str, body: &str| {
        if body.is_empty() {
            let _ = write!(out, "={id}\n\n");
        } else {
            let _ = write!(out, "={id} {body}\n\n");
        }
        let _ = out.flush();
    };
    let write_err = |out: &mut BufWriter<std::io::StdoutLock<'_>>, id: &str, msg: &str| {
        let _ = write!(out, "?{id} {msg}\n\n");
        let _ = out.flush();
    };

    for raw in stdin.lock().lines().map_while(Result::ok) {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let mut parts = line.split_whitespace();
        let first = match parts.next() {
            Some(t) => t,
            None => continue,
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
            "protocol_version" => write_ok(&mut out, id, "2"),
            "name" => write_ok(&mut out, id, "AlphaOthello"),
            "version" => write_ok(&mut out, id, env!("CARGO_PKG_VERSION")),
            "list_commands" => write_ok(&mut out, id, &COMMANDS.join("\n")),
            "known_command" => {
                let known = args
                    .first()
                    .is_some_and(|c| COMMANDS.contains(&c.to_ascii_lowercase().as_str()));
                write_ok(&mut out, id, if known { "true" } else { "false" });
            }
            "boardsize" => {
                if args.first().and_then(|s| s.parse::<u32>().ok()) == Some(8) {
                    state = OthelloState::INITIAL;
                    history.clear();
                    ab.clear_tt();
                    rem_ms = [init_game_ms, init_game_ms];
                    solved_exact = [false, false];
                    write_ok(&mut out, id, "");
                } else {
                    write_err(&mut out, id, "unacceptable size");
                }
            }
            "komi" => write_ok(&mut out, id, ""),
            "clear_board" => {
                state = OthelloState::INITIAL;
                history.clear();
                ab.clear_tt();
                rem_ms = [init_game_ms, init_game_ms];
                solved_exact = [false, false];
                write_ok(&mut out, id, "");
            }
            "undo" => {
                if let Some(prev) = history.pop() {
                    state = prev;
                    write_ok(&mut out, id, "");
                } else {
                    write_err(&mut out, id, "cannot undo");
                }
            }
            "time_settings" => {
                if args.len() >= 3
                    && let (Ok(main_s), Ok(byo_s), Ok(stones)) = (
                        args[0].parse::<f64>(),
                        args[1].parse::<f64>(),
                        args[2].parse::<u32>(),
                    )
                {
                    if main_s > 0.0 && byo_s == 0.0 {
                        clock_active = true;
                        init_game_ms = main_s * 1000.0;
                        rem_ms = [init_game_ms, init_game_ms];
                        solved_exact = [false, false];
                        per_move_ms = None;
                    } else if main_s == 0.0 && byo_s > 0.0 {
                        clock_active = false;
                        per_move_ms = Some(((byo_s * 1000.0) / (stones.max(1) as f64)).max(10.0) as u64);
                    }
                    write_ok(&mut out, id, "");
                } else {
                    write_err(&mut out, id, "invalid time_settings");
                }
            }
            "time_left" => {
                if args.len() >= 2
                    && let (Some(side), Ok(sec)) = (parse_gtp_color(args[0]), args[1].parse::<f64>())
                {
                    let idx = usize::from(side == Side::White);
                    clock_active = true;
                    rem_ms[idx] = (sec * 1000.0).max(20.0);
                    write_ok(&mut out, id, "");
                } else {
                    write_err(&mut out, id, "invalid time_left");
                }
            }
            "play" => {
                if args.len() < 2 {
                    write_err(&mut out, id, "missing arguments");
                    continue;
                }
                let Some(side) = parse_gtp_color(args[0]) else {
                    write_err(&mut out, id, "invalid color");
                    continue;
                };
                let mv_tok = args[1].to_ascii_lowercase();
                let mv = if mv_tok == "pass" || mv_tok == "ps" {
                    Move::PASS
                } else if let Some(m) = Move::parse(&mv_tok) {
                    m
                } else {
                    write_err(&mut out, id, "invalid move");
                    continue;
                };
                if state.turn != side && state.legal_mask() == 0 && !state.is_terminal() {
                    history.push(state);
                    state = Othello::apply(&state, Move::PASS);
                }
                if mv.is_pass() {
                    if state.turn == side && state.legal_mask() == 0 && !state.is_terminal() {
                        history.push(state);
                        state = Othello::apply(&state, Move::PASS);
                    }
                    write_ok(&mut out, id, "");
                } else if state.turn == side && state.is_legal(mv) {
                    history.push(state);
                    state = Othello::apply(&state, mv);
                    write_ok(&mut out, id, "");
                } else {
                    write_err(&mut out, id, "illegal move");
                }
            }
            "genmove" | "reg_genmove" => {
                let commit = cmd == "genmove";
                let side = match args.first().and_then(|t| parse_gtp_color(t)) {
                    Some(s) => s,
                    None => state.turn,
                };
                if state.turn != side && state.legal_mask() == 0 && !state.is_terminal() {
                    if commit {
                        history.push(state);
                    }
                    state = Othello::apply(&state, Move::PASS);
                }
                if state.is_terminal() || state.legal_mask() == 0 {
                    if commit && !state.is_terminal() {
                        history.push(state);
                        state = Othello::apply(&state, Move::PASS);
                    }
                    write_ok(&mut out, id, "pass");
                    continue;
                }
                Othello::legal_actions(&state, &mut buf);
                let acts = buf.as_slice();
                let side_idx = usize::from(side == Side::White);
                let empties = state.empty_count();

                let chosen = if clock_active && acts.len() == 1 {
                    acts[0]
                } else if clock_active {
                    let ms = allocate_gtp_budget_ms(
                        rem_ms[side_idx],
                        empties,
                        acts.len(),
                        solved_exact[side_idx],
                    );
                    ab.set_mpc(true);
                    let sw = Stopwatch::start_new();
                    let res = run_gtp_search(
                        &mut ab,
                        &eval,
                        &state,
                        SearchBudget::time_ms(ms),
                        threads,
                    );
                    rem_ms[side_idx] = (rem_ms[side_idx] - sw.elapsed_ms()).max(20.0);
                    if res.certainty == Certainty::Exact {
                        solved_exact[side_idx] = true;
                    }
                    res.best_action
                } else if let Some(ms) = per_move_ms {
                    ab.set_mpc(true);
                    run_gtp_search(&mut ab, &eval, &state, SearchBudget::time_ms(ms), threads)
                        .best_action
                } else {
                    let (use_mpc, budget) = level_search_spec(fixed_level, empties);
                    ab.set_mpc(use_mpc);
                    run_gtp_search(&mut ab, &eval, &state, budget, threads).best_action
                };

                if commit {
                    history.push(state);
                    state = Othello::apply(&state, chosen);
                }
                let mv_str = chosen.to_algebraic().to_ascii_lowercase();
                write_ok(&mut out, id, &mv_str);
            }
            "final_score" => {
                let (bc, wc) = state.disc_counts();
                let empty = 64 - bc - wc;
                let diff = if bc > wc {
                    (bc - wc + empty) as i32
                } else if wc > bc {
                    -((wc - bc + empty) as i32)
                } else {
                    0
                };
                let s = if diff > 0 {
                    format!("B+{diff}")
                } else if diff < 0 {
                    format!("W+{}", -diff)
                } else {
                    "0".to_string()
                };
                write_ok(&mut out, id, &s);
            }
            "showboard" => {
                write_ok(&mut out, id, &state.to_edax_string());
            }
            "quit" => {
                write_ok(&mut out, id, "");
                break;
            }
            _ => write_err(&mut out, id, "unknown command"),
        }
    }
}

fn parse_obf_line(line: &str) -> Option<(OthelloState, Option<(i32, Vec<Move>)>)> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('%') || trimmed.starts_with('#') {
        return None;
    }
    let mut segs = trimmed.split(';');
    let board_part = segs.next()?.trim();
    let mut btoks = board_part.split_whitespace();
    let cells = btoks.next()?;
    let turn_tok = btoks.next()?;
    if cells.len() != 64 {
        return None;
    }
    let mut black = 0u64;
    let mut white = 0u64;
    for (sq, ch) in cells.bytes().enumerate() {
        match ch {
            b'X' | b'x' | b'*' | b'B' | b'b' => black |= 1u64 << sq,
            b'O' | b'o' | b'W' | b'w' => white |= 1u64 << sq,
            b'-' | b'.' => {}
            _ => return None,
        }
    }
    let turn = match turn_tok.bytes().next()? {
        b'X' | b'x' | b'*' | b'B' | b'b' => Side::Black,
        b'O' | b'o' | b'W' | b'w' => Side::White,
        _ => return None,
    };
    let state = OthelloState { black, white, turn };

    let mut best_sc: Option<i32> = None;
    let mut opt_moves: Vec<Move> = Vec::new();
    for seg in segs {
        let s = seg.trim();
        if s.is_empty() {
            continue;
        }
        if let Some((m_str, sc_str)) = s.split_once(':')
            && let Ok(sc) = sc_str.trim().parse::<i32>()
        {
            let m_clean = m_str.trim().to_ascii_lowercase();
            let mv = if m_clean == "pass" || m_clean == "ps" {
                Move::PASS
            } else if let Some(m) = Move::parse(&m_clean) {
                m
            } else {
                continue;
            };
            match best_sc {
                None => {
                    best_sc = Some(sc);
                    opt_moves.clear();
                    opt_moves.push(mv);
                }
                Some(b) if sc > b => {
                    best_sc = Some(sc);
                    opt_moves.clear();
                    opt_moves.push(mv);
                }
                Some(b) if sc == b => opt_moves.push(mv),
                _ => {}
            }
        }
    }
    Some((state, best_sc.map(|s| (s, opt_moves))))
}

fn cmd_search(file: &PathBuf, weights: &PathBuf, depth: Option<u8>, tt_mb: usize) {
    let eval = decode_pattern(&fs::read(weights).expect("read weights")).expect("decode pattern");
    let content = fs::read_to_string(file).expect("read suite");
    let mut ab = AlphaBetaEngine::<Othello>::new(tt_mb).with_mpc(true);
    let (mut total, mut wrong, mut total_nodes, mut total_ms) = (0usize, 0usize, 0u64, 0.0f64);
    for raw in content.lines() {
        let Some((state, expected)) = parse_obf_line(raw) else {
            continue;
        };
        total += 1;
        let empties = state.empty_count();
        ab.clear_tt();
        let target = depth.unwrap_or((empties as u8).saturating_add(2));
        let res = ab.search(&state, SearchBudget::depth(target), &eval);
        let verdict = match (&expected, depth) {
            (Some((score, moves)), None) => {
                if res.certainty == Certainty::Exact
                    && res.score / 100 == *score
                    && moves.contains(&res.best_action)
                {
                    "OK"
                } else {
                    wrong += 1;
                    "WRONG"
                }
            }
            _ => "",
        };
        total_nodes += res.nodes;
        total_ms += res.elapsed_ms;
        println!(
            "#{total:02} e={empties:2} move={} score={:+.2} depth={} cert={:?} nodes={} ms={:.1} {verdict}",
            res.best_action,
            res.score as f64 / 100.0,
            res.depth,
            res.certainty,
            res.nodes,
            res.elapsed_ms
        );
    }
    println!("total positions={total} wrong={wrong} nodes={total_nodes} ms={total_ms:.1}");
    if wrong != 0 {
        std::process::exit(1);
    }
}

fn cmd_solve_obf(
    file: &PathBuf,
    weights: &PathBuf,
    threads: usize,
    tt_mb: usize,
    wipeout_nodes: u64,
    certificate_dir: Option<PathBuf>,
) {
    let bytes = fs::read(weights).expect("read weights");
    let eval = decode_pattern(&bytes).expect("decode pattern");
    let content = fs::read_to_string(file).expect("read obf file");
    let mut ab = AlphaBetaEngine::<Othello>::new(tt_mb).with_mpc(true);

    let mut total_nodes = 0u64;
    let mut total_ms = 0.0f64;
    let mut passed = 0usize;
    let mut total = 0usize;

    for raw in content.lines() {
        let Some((state, expected)) = parse_obf_line(raw) else {
            continue;
        };
        total += 1;
        let empties = state.empty_count();
        ab.clear_tt();

        let probe_start = std::time::Instant::now();
        let (proof, probe_nodes) = if wipeout_nodes != 0 {
            othello::wipeout::prove(&state, &eval, wipeout_nodes)
        } else {
            (None, 0)
        };
        let probe_ms = if wipeout_nodes != 0 {
            probe_start.elapsed().as_secs_f64() * 1000.0
        } else {
            0.0
        };

        let (best_move, score, certainty, nodes, elapsed_ms) = match proof {
            Some(p) => {
                if let Some(dir) = certificate_dir.as_ref() {
                    fs::create_dir_all(dir).expect("create certificate directory");
                    fs::write(dir.join(format!("{total:03}.cert")), p.transcript())
                        .expect("write wipeout proof certificate");
                }
                (p.best, 6400, Certainty::Exact, probe_nodes, probe_ms)
            }
            None => {
                let res = ab.search_parallel(
                    &state,
                    SearchBudget::depth((empties as u8).saturating_add(2)),
                    &eval,
                    threads,
                );
                (
                    res.best_action,
                    res.score,
                    res.certainty,
                    probe_nodes + res.nodes,
                    probe_ms + res.elapsed_ms,
                )
            }
        };

        let got_sc = score / 100;
        let ok = certainty == Certainty::Exact
            && match &expected {
                Some((exp_sc, opt_moves)) => {
                    got_sc == *exp_sc && opt_moves.contains(&best_move)
                }
                None => true,
            };
        if ok {
            passed += 1;
        }
        total_nodes += nodes;
        total_ms += elapsed_ms;
        let mnps = if elapsed_ms > 0.0 {
            nodes as f64 / (elapsed_ms * 1000.0)
        } else {
            0.0
        };
        let exp_str = match &expected {
            Some((s, _)) => format!("{s:+3}"),
            None => "  -".to_string(),
        };
        println!(
            "#{:02} (e={:2}): move={} score={:+3} (exp={}) nodes={:11} ms={:8.1} ({:6.2} MNPS) [{}]",
            total,
            empties,
            best_move,
            got_sc,
            exp_str,
            nodes,
            elapsed_ms,
            mnps,
            if ok { "OK" } else { "FAIL" }
        );
    }

    let tot_sec = total_ms / 1000.0;
    let tot_mnps = if total_ms > 0.0 {
        total_nodes as f64 / (total_ms * 1000.0)
    } else {
        0.0
    };
    println!(
        "\nOBF Summary ({}, {threads}T, 100% exact): {passed}/{total} passed | total_time={tot_sec:.3}s | total_nodes={total_nodes} | {tot_mnps:.2} MNPS",
        file.display()
    );
    if passed != total {
        eprintln!("OBF EXACT VERIFICATION FAILED: {passed}/{total}");
        std::process::exit(1);
    }
}

#[tokio::main]
async fn main() {
    let cli = Cli::parse();
    match cli.cmd {
        Cmd::Perft { depth } => cmd_perft(depth),
        Cmd::Bench {
            engine,
            search,
            weights,
            time_ms,
            positions,
            threads,
        } => cmd_bench(&engine, &search, weights.as_ref(), time_ms, positions, threads),
        Cmd::EndgameBench {
            weights,
            empties,
            positions,
            threads,
        } => cmd_endgame_bench(&weights, empties, positions, threads),
        Cmd::Selfplay {
            out,
            games,
            depth,
            random_plies,
            eps,
            weights,
            exact_empties,
            seed,
        } => cmd_selfplay(
            &out,
            games,
            depth,
            random_plies,
            eps,
            weights.as_ref(),
            exact_empties,
            seed,
        ),
        Cmd::MpcData {
            weights,
            out,
            samples,
            seed,
        } => cmd_mpc_data(&weights, &out, samples, seed),
        Cmd::Arena {
            a,
            b,
            openings,
            time_ms,
            seed,
        } => cmd_arena(&a, &b, openings, time_ms, seed),
        Cmd::EdaxMatch {
            edax,
            engine,
            edax_level,
            openings,
            time_ms,
            seed,
        } => cmd_edax_match(&edax, &engine, edax_level, openings, time_ms, seed),
        Cmd::Serve {
            bind,
            engine,
            search,
            weights,
            tt_mb,
            threads,
        } => {
            let eval = load_eval(&engine, weights.as_ref()).expect("load eval");
            run_ws_server(&bind, eval, search, tt_mb, threads)
                .await
                .expect("ws server error");
        }
        Cmd::Gtp {
            engine,
            weights,
            threads,
            level,
            time_ms,
            game_time_sec,
            tt_mb,
        } => cmd_gtp(
            &engine,
            weights.as_ref(),
            threads,
            level,
            time_ms,
            game_time_sec,
            tt_mb,
        ),
        Cmd::Search {
            file,
            weights,
            depth,
            tt_mb,
        } => cmd_search(&file, &weights, depth, tt_mb),
        Cmd::SolveObf {
            wipeout_nodes,
            certificate_dir,
            file,
            weights,
            threads,
            tt_mb,
        } => cmd_solve_obf(&file, &weights, threads, tt_mb, wipeout_nodes, certificate_dir),
    }
}
