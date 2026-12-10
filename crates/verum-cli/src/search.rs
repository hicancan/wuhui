//! `search`: one budget over many positions — an `.obf` suite, or every move of a `.games` record.

use clap::{ArgGroup, Args};
use rand::SeedableRng;
use rand::rngs::StdRng;
use rayon::prelude::*;
use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;
use std::time::Instant;
use verum::audit::{self, MoveAudit, Totals};
use verum::engine::Engine;
use verum::{Certainty, Move, OthelloState, SearchBudget, Side};

#[derive(Args)]
#[command(group(ArgGroup::new("input").required(true).args(["file", "games"])))]
pub struct SearchArgs {
    /// `.obf` suite; positions with answers are checked when solved exactly.
    #[arg(long)]
    file: Option<PathBuf>,
    /// `.games` record: audit the regret of every move with a choice.
    #[arg(long)]
    games: Option<PathBuf>,
    #[arg(long, default_value = "weights/pattern.bin")]
    weights: PathBuf,
    /// Search depth; without it every position is solved exactly.
    #[arg(long)]
    depth: Option<u8>,
    #[arg(long, default_value_t = 64)]
    tt_mb: usize,
    /// Suite: first probe each position for a certified +64 wipeout within this many nodes.
    #[arg(long, default_value_t = 0, requires = "file")]
    wipeout_nodes: u64,
    /// Suite: write each wipeout proof as an independently checkable `NNN.cert` here.
    #[arg(long, requires = "wipeout_nodes")]
    certificate_dir: Option<PathBuf>,
    /// Record: instead of auditing, calibrate Multi-ProbCut with scores at depths 0..=N.
    #[arg(long, requires = "games", requires = "out")]
    calibrate: Option<u8>,
    /// Calibration: positions sampled from the record.
    #[arg(long, default_value_t = 1200)]
    samples: usize,
    #[arg(long, default_value_t = 123)]
    seed: u64,
    /// Calibration: CSV output (`stage,deep_depth,shallow_depth,shallow_score,deep_score`).
    #[arg(long)]
    out: Option<PathBuf>,
}

pub fn run(a: SearchArgs) {
    let eval = crate::load_eval(&a.weights);
    let engine = || Engine::new(eval.clone(), a.tt_mb, 1);
    match (&a.file, &a.games, a.calibrate) {
        (Some(file), _, _) => suite(
            &mut engine(),
            file,
            a.depth,
            a.wipeout_nodes,
            a.certificate_dir.as_ref(),
        ),
        (_, Some(games), None) => audit_games(engine, &read_games(games), a.depth),
        (_, Some(games), Some(max_depth)) => calibrate(
            engine,
            &read_games(games),
            max_depth,
            a.samples,
            a.seed,
            a.out.as_ref().expect("clap requires --out"),
        ),
        (None, None, _) => unreachable!("clap requires --file or --games"),
    }
}

fn read_games(path: &PathBuf) -> Vec<verum::game::GameRecord> {
    let bytes = fs::read(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    verum::game::read(&bytes)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        .1
}

fn parse_obf_line(line: &str) -> Option<(OthelloState, Option<(i32, Vec<Move>)>)> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('%') || trimmed.starts_with('#') {
        return None;
    }
    let mut segs = trimmed.split(';');
    let mut btoks = segs.next()?.split_whitespace();
    let cells = btoks.next()?;
    let turn_tok = btoks.next()?;
    if cells.len() != 64 {
        return None;
    }
    let (mut black, mut white) = (0u64, 0u64);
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

    let mut best: Option<(i32, Vec<Move>)> = None;
    for seg in segs {
        let Some((m, sc)) = seg.trim().split_once(':') else {
            continue;
        };
        let (Ok(sc), Some(mv)) = (sc.trim().parse::<i32>(), Move::parse(m)) else {
            continue;
        };
        match &mut best {
            Some((b, moves)) if sc == *b => moves.push(mv),
            Some((b, _)) if sc < *b => {}
            _ => best = Some((sc, vec![mv])),
        }
    }
    Some((state, best))
}

fn suite(
    engine: &mut Engine,
    file: &PathBuf,
    depth: Option<u8>,
    wipeout_nodes: u64,
    certificate_dir: Option<&PathBuf>,
) {
    let content = fs::read_to_string(file).expect("read suite");
    let (mut total, mut wrong, mut total_nodes, mut total_ms) = (0usize, 0usize, 0u64, 0.0f64);
    for raw in content.lines() {
        let Some((state, expected)) = parse_obf_line(raw) else {
            continue;
        };
        total += 1;
        let empties = state.empty_count();
        engine.clear();
        let t0 = Instant::now();
        let (proof, probe_nodes) = if wipeout_nodes != 0 {
            engine.prove_wipeout(&state, wipeout_nodes)
        } else {
            (None, 0)
        };
        let (best, score, depth_done, certainty, nodes, ms) = match proof {
            Some(p) => {
                if let Some(dir) = certificate_dir {
                    fs::create_dir_all(dir).expect("create certificate directory");
                    fs::write(dir.join(format!("{total:03}.cert")), p.transcript())
                        .expect("write wipeout certificate");
                }
                let ms = t0.elapsed().as_secs_f64() * 1000.0;
                (
                    p.best,
                    6400,
                    empties as u8,
                    Certainty::Exact,
                    probe_nodes,
                    ms,
                )
            }
            None => {
                let probe_ms = if wipeout_nodes != 0 {
                    t0.elapsed().as_secs_f64() * 1000.0
                } else {
                    0.0
                };
                let target = depth.unwrap_or((empties as u8).saturating_add(2));
                let r = engine.think(&state, SearchBudget::depth(target));
                (
                    r.best_action,
                    r.score,
                    r.depth,
                    r.certainty,
                    probe_nodes + r.nodes,
                    probe_ms + r.elapsed_ms,
                )
            }
        };
        let verdict = match (&expected, depth) {
            (Some((sc, moves)), None) => {
                if certainty == Certainty::Exact && score / 100 == *sc && moves.contains(&best) {
                    "OK"
                } else {
                    wrong += 1;
                    "WRONG"
                }
            }
            _ => "",
        };
        total_nodes += nodes;
        total_ms += ms;
        println!(
            "#{total:02} e={empties:2} move={best} score={:+.2} depth={depth_done} cert={certainty:?} nodes={nodes} ms={ms:.1} {verdict}",
            score as f64 / 100.0,
        );
    }
    println!("total positions={total} wrong={wrong} nodes={total_nodes} ms={total_ms:.1}");
    if wrong != 0 {
        std::process::exit(1);
    }
}

fn discs(centi: i64) -> f64 {
    centi as f64 / 100.0
}

fn side_name(side: Side) -> &'static str {
    match side {
        Side::Black => "black",
        Side::White => "white",
    }
}

fn audit_games(
    engine: impl Fn() -> Engine + Sync,
    games: &[verum::game::GameRecord],
    depth: Option<u8>,
) {
    let budget = SearchBudget::depth(depth.unwrap_or(64));
    let t0 = Instant::now();
    let audits: Vec<Vec<MoveAudit>> = games
        .par_iter()
        .map(|g| audit::audit(&mut engine(), g, budget))
        .collect();
    let mut all = Totals::default();
    for (i, moves) in audits.iter().enumerate() {
        for a in moves.iter().filter(|a| a.regret() > 0) {
            println!(
                "game {} ply {} {} e={} played {} {:+.2} best {} {:+.2} regret {:.2}{}",
                i + 1,
                a.ply + 1,
                side_name(a.side),
                a.empties,
                a.played,
                discs(a.played_value.into()),
                a.best,
                discs(a.best_value.into()),
                discs(a.regret().into()),
                if a.exact { " exact" } else { "" }
            );
        }
        let mut t = Totals::default();
        t.add(moves);
        all.add(moves);
        println!("game {} {}", i + 1, totals_line(&t));
    }
    println!(
        "total games={} {} ms={:.1}",
        games.len(),
        totals_line(&all),
        t0.elapsed().as_secs_f64() * 1000.0
    );
}

/// `black regret R (exact E/n, rest X/m) white ...` in discs.
fn totals_line(t: &Totals) -> String {
    let mut s = String::new();
    for side in [Side::Black, Side::White] {
        let (r, m) = (t.regret[side as usize], t.moves[side as usize]);
        let _ = write!(
            s,
            "{}{} regret {:.2} (exact {:.2}/{}, rest {:.2}/{})",
            if s.is_empty() { "" } else { " " },
            side_name(side),
            discs(r[0] + r[1]),
            discs(r[1]),
            m[1],
            discs(r[0]),
            m[0],
        );
    }
    s
}

/// Multi-ProbCut calibration: for positions sampled from `games`, the static value and the
/// full-width scores at depths `1..=max_depth` on one table, in strictly ascending depth so the
/// root warm start never answers a shallower depth with a deeper cached result; one CSV row per
/// same-parity `(deep, shallow)` pair.
fn calibrate(
    engine: impl Fn() -> Engine + Sync,
    games: &[verum::game::GameRecord],
    max_depth: u8,
    samples: usize,
    seed: u64,
    out: &PathBuf,
) {
    let t0 = Instant::now();
    let pool: Vec<OthelloState> = games
        .iter()
        .flat_map(|g| g.positions())
        .filter(|s| s.empty_count() > 10 && s.legal_mask() != 0)
        .collect();
    let mut rng = StdRng::seed_from_u64(seed);
    let picked = rand::seq::index::sample(&mut rng, pool.len(), samples.min(pool.len()));
    let rows: Vec<String> = picked
        .into_vec()
        .into_par_iter()
        .flat_map_iter(|i| {
            let s = pool[i];
            let mut e = engine();
            e.set_mpc(false);
            let (stage, static_value) = e.evaluate(&s);
            let cap = max_depth.min(s.empty_count().saturating_sub(3) as u8);
            let mut scores = vec![static_value];
            for d in 1..=cap {
                scores.push(e.think(&s, SearchBudget::depth(d)).score);
            }
            let mut rows = Vec::new();
            for dd in 1..scores.len() {
                for sd in (dd % 2..dd).step_by(2) {
                    rows.push(format!("{stage},{dd},{sd},{},{}", scores[sd], scores[dd]));
                }
            }
            rows
        })
        .collect();
    let mut csv = String::from("stage,deep_depth,shallow_depth,shallow_score,deep_score\n");
    for row in &rows {
        csv.push_str(row);
        csv.push('\n');
    }
    fs::write(out, csv).unwrap_or_else(|e| panic!("write {}: {e}", out.display()));
    println!(
        "calibrated {} positions into {} rows in {} ({:.1}s)",
        samples.min(pool.len()),
        rows.len(),
        out.display(),
        t0.elapsed().as_secs_f64()
    );
}
