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
    }
}
