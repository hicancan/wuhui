//! Search a board or a sequence of decisions. The same root question can
//! come from a suite or from a particular prefix of a recorded game.
use crate::report::{self, Report};
use clap::{ArgGroup, Args};
use rand::SeedableRng;
use rand::rngs::StdRng;
use rayon::prelude::*;
use serde_json::json;
use std::fmt::Write as _;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::Instant;
use wuhui::audit::{self, Audit, LossSummary};
use wuhui::game::{self, GameRecord, Ply};
use wuhui::{Certainty, Engine, Move, OthelloState, Pruning, SearchBudget, SearchResult, Side};

#[derive(Args)]
#[command(group(ArgGroup::new("input").required(true).args(["file", "games"])))]
#[command(group(ArgGroup::new("budget").args(["depth","nodes","time_ms"])))]
pub struct SearchArgs {
    /// OBF suite. Unbudgeted solves check any supplied answers.
    #[arg(long)]
    file: Option<PathBuf>,
    /// Audit choices in a .games record.
    #[arg(long)]
    games: Option<PathBuf>,
    /// Choose a game, counting from one.
    #[arg(long, requires = "games")]
    game: Option<usize>,
    /// Search just the position before this ply (one-based, passes included).
    #[arg(long, requires = "games")]
    ply: Option<usize>,
    /// Search depth in placements. By default solve to the end.
    #[arg(long,value_parser=clap::value_parser!(u8).range(1..=64))]
    depth: Option<u8>,
    #[arg(long,value_parser=clap::value_parser!(u64).range(1..))]
    nodes: Option<u64>,
    #[arg(long,value_parser=clap::value_parser!(u64).range(1..))]
    time_ms: Option<u64>,
    /// Spend the same budget on explaining alternatives at the root too.
    #[arg(long, conflicts_with = "wipeout_nodes")]
    all_moves: bool,
    #[arg(long, default_value_t = 64)]
    tt_mb: usize,
    /// Separate +64 proof probe per suite position, before the regular search.
    #[arg(long,requires="file",value_parser=clap::value_parser!(u64).range(1..))]
    wipeout_nodes: Option<u64>,
    /// Write independent proofs as NNN.cert in this directory.
    #[arg(long, requires = "wipeout_nodes")]
    certificate_dir: Option<PathBuf>,
    /// Write a new JSON Lines file with build identity, inputs, work and evidence.
    #[arg(long)]
    report: Option<PathBuf>,
    /// Record: calibrate Multi-ProbCut from scores at depths 0..=N.
    #[arg(long,requires_all=["games","out"],conflicts_with_all=["budget","ply","all_moves"],value_parser=clap::value_parser!(u8).range(2..=64))]
    calibrate: Option<u8>,
    #[arg(long, default_value_t = 1200, requires = "calibrate")]
    samples: usize,
    #[arg(long, default_value_t = 123, requires = "calibrate")]
    seed: u64,
    /// New calibration CSV.
    #[arg(long, requires = "calibrate")]
    out: Option<PathBuf>,
}

impl SearchArgs {
    fn budget(&self) -> SearchBudget {
        let mut b = if let Some(n) = self.nodes {
            SearchBudget::nodes(n)
        } else if let Some(ms) = self.time_ms {
            SearchBudget::time_ms(ms)
        } else {
            SearchBudget::depth(self.depth.unwrap_or(64))
        };
        b.analyze_all_moves = self.all_moves;
        b
    }
}

pub fn run(a: SearchArgs) -> Result<(), String> {
    if a.tt_mb == 0 {
        return Err("--tt-mb must be positive".into());
    }
    if a.all_moves && a.games.is_some() && a.ply.is_none() {
        return Err("choose a position with --ply for --all-moves".into());
    }
    let path = a.file.as_ref().or(a.games.as_ref()).expect("one input");
    let data = fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    let begin = |mode: &str, memory: &str| -> Result<Report, String> {
        let mut log = Report::open(a.report.as_deref())?;
        if a.report.is_some() {
            let build = report::build()?;
            log.row(||json!({"kind":"search", "mode":mode, "build":build, "input_sha256":report::digest(&data),
                "score_unit":"centi-disc", "view":"mover", "tt_mb":a.tt_mb, "search_threads":1,
                "memory":memory, "game":a.game, "ply":a.ply, "wipeout_nodes":a.wipeout_nodes,
                "budget":a.calibrate.is_none().then(||a.budget()), "calibration":a.calibrate.map(|depth|json!({"depth":depth,"samples":a.samples,"seed":a.seed}))
            }))?;
        }
        Ok(log)
    };
    if a.file.is_some() {
        let input = std::str::from_utf8(&data).map_err(|e| e.to_string())?;
        let positions = input
            .lines()
            .enumerate()
            .filter(|(_, line)| {
                !line.trim().is_empty() && !line.trim_start().starts_with(['%', '#'])
            })
            .map(|(i, line)| {
                parse_obf_line(line).map_err(|e| format!("{}:{}: {e}", path.display(), i + 1))
            })
            .collect::<Result<Vec<_>, _>>()?;
        if positions.is_empty() {
            return Err("empty suite".into());
        }
        return suite(&a, positions, &mut begin("suite", "fresh per position")?);
    }
    let (_, games) = game::read(&data).map_err(|e| format!("{}: {e}", path.display()))?;
    if games.is_empty() {
        return Err("empty record".into());
    }
    let offset = match a.game {
        None if a.ply.is_some() && games.len() > 1 => {
            return Err("choose --game for this multi-game record".into());
        }
        None => 0,
        Some(n) if (1..=games.len()).contains(&n) => n - 1,
        _ => return Err(format!("--game must be in 1..={}", games.len())),
    };
    let games = if a.game.is_some() {
        &games[offset..=offset]
    } else {
        &games[..]
    };
    if let Some(n) = a.ply {
        let state = n
            .checked_sub(1)
            .and_then(|i| games[0].positions().get(i).copied())
            .ok_or_else(|| format!("--ply must be in 1..={}", games[0].plies.len() + 1))?;
        if state.is_terminal() {
            return Err("the board is already terminal".into());
        }
        return suite(
            &a,
            vec![Problem {
                state,
                expected: None,
                recorded: games[0].plies.get(n - 1).copied(),
            }],
            &mut begin("position", "fresh")?,
        );
    }
    let engine = || Engine::new(a.tt_mb, 1);
    if let Some(depth) = a.calibrate {
        if a.samples == 0 {
            return Err("--samples must be positive".into());
        }
        let mut log = begin("calibrate", "fresh per sample, ascending full-width depths")?;
        let out = a.out.as_ref().expect("calibration requires --out");
        let (samples, rows) = calibrate(engine, games, depth, a.samples, a.seed, out)?;
        return log.row(|| json!({"kind":"summary","samples":samples,"rows":rows}));
    }
    audit_games(
        engine,
        games,
        offset,
        a.budget(),
        &mut begin(
            "audit",
            "fresh per decision, continuation shares the decision budget",
        )?,
    )
}

struct Problem {
    state: OthelloState,
    expected: Option<(i32, Vec<Move>)>,
    recorded: Option<Ply>,
}

/// What the seat said at the time. A reported score is never an expected answer.
fn observation(p: Ply) -> serde_json::Value {
    json!({
        "score":p.value, "exact":p.exact, "best":p.best.map(|m|m.to_string()), "ms":p.time_ms
    })
}

fn parse_obf_line(line: &str) -> Result<Problem, String> {
    let mut fields = line.trim().split(';');
    let state = OthelloState::from_edax_string(fields.next().unwrap()).ok_or("invalid board")?;
    if state.is_terminal() {
        return Err("the board is already terminal".into());
    }
    let mut best: Option<(i32, Vec<Move>)> = None;
    let mut seen = [false; 65];
    for field in fields.map(str::trim).filter(|s| !s.is_empty()) {
        let answer = field
            .split_once(':')
            .and_then(|(m, s)| Some((Move::parse(m)?, s.trim().parse::<i32>().ok()?)));
        let Some((mv, sc)) = answer.filter(|(m, v)| {
            state.is_legal(*m) && (-64..=64).contains(v) && Certainty::Exact.accepts(Some(v * 100))
        }) else {
            return Err(format!("invalid answer {field:?}"));
        };
        if std::mem::replace(&mut seen[mv.square()], true) {
            return Err(format!("duplicate answer {mv}"));
        }
        match &mut best {
            Some((b, moves)) if sc == *b => moves.push(mv),
            Some((b, _)) if sc < *b => {}
            _ => best = Some((sc, vec![mv])),
        }
    }
    Ok(Problem {
        state,
        expected: best,
        recorded: None,
    })
}

fn suite(a: &SearchArgs, positions: Vec<Problem>, log: &mut Report) -> Result<(), String> {
    let (total, mut wrong, mut total_nodes, mut total_ms) = (positions.len(), 0, 0u64, 0.0);
    let mut engine = Engine::new(a.tt_mb, 1);
    let budget = a.budget();
    for (
        i,
        Problem {
            state,
            expected,
            recorded,
        },
    ) in positions.into_iter().enumerate()
    {
        let number = i + 1;
        let empties = state.empty_count();
        engine.clear();
        let t0 = Instant::now();
        let (proof, probe_nodes) = a
            .wipeout_nodes
            .map_or((None, 0), |n| engine.prove_wipeout(&state, n));
        let probe_ms = if a.wipeout_nodes.is_some() {
            t0.elapsed().as_secs_f64() * 1000.0
        } else {
            0.0
        };
        let r = if let Some(p) = &proof {
            if let Some(dir) = &a.certificate_dir {
                fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
                report::create(&dir.join(format!("{number:03}.cert")))?
                    .write_all(p.transcript().as_bytes())
                    .map_err(|e| format!("write certificate: {e}"))?;
            }
            SearchResult {
                best_action: p.best,
                displaced: None,
                score: 6400,
                depth: empties as u8,
                interval: Certainty::Exact.interval(6400),
                nodes: 0,
                elapsed_ms: 0.0,
                pv: vec![p.best],
                move_evals: vec![],
            }
        } else {
            engine.think(&state, budget)
        };
        let nodes = probe_nodes + r.nodes;
        let ms = probe_ms + r.elapsed_ms;
        let certainty = r.certainty();
        let best = r.best_action;
        let verdict = match &expected {
            Some((score, moves))
                if a.depth.is_none() && a.time_ms.is_none() && a.nodes.is_none() =>
            {
                if certainty == Certainty::Exact && r.score == *score * 100 && moves.contains(&best)
                {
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
            "#{number:02} e={empties:2} move={best} score={:+.2} depth={} cert={certainty:?} nodes={nodes} ms={ms:.1} {verdict}",
            r.score as f64 / 100.0,
            r.depth
        );
        if a.all_moves {
            for m in &r.move_evals {
                let score = m
                    .score
                    .map_or_else(|| "?".into(), |s| format!("{:+.2}", discs(s.into())));
                println!(
                    "  {} {score} [{:+.2}, {:+.2}]",
                    m.action,
                    discs(m.interval.lower.into()),
                    discs(m.interval.upper.into())
                );
            }
        }
        log.row(||json!({
            "kind":"position", "index":number, "position":state, "budget":budget,
            "played":recorded.map(|p|p.mv.to_string()),"recorded":recorded.map(observation),
            "move":best.to_string(),"displaced":r.displaced.map(|m|m.to_string()),"score":r.score,"certainty":certainty,"interval":r.interval,
            "depth":r.depth,"nodes":nodes,"ms":ms,
            "probe":{"nodes":probe_nodes,"ms":probe_ms,"proved":proof.is_some()},
            "pv":r.pv.iter().map(ToString::to_string).collect::<Vec<_>>(),
            "moves":r.move_evals.iter().map(|m|json!({"move":m.action.to_string(),"score":m.score,"depth":m.depth,
                "interval":m.interval})).collect::<Vec<_>>(),
            "checked":(!verdict.is_empty()).then_some(verdict)
        }))?;
    }
    println!("total positions={total} wrong={wrong} nodes={total_nodes} ms={total_ms:.1}");
    log.row(||json!({"kind":"summary","positions":total,"wrong":wrong,"nodes":total_nodes,"ms":total_ms}))?;
    if wrong != 0 {
        std::process::exit(1)
    }
    Ok(())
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
    games: &[GameRecord],
    offset: usize,
    budget: SearchBudget,
    log: &mut Report,
) -> Result<(), String> {
    let t0 = Instant::now();
    let audits: Vec<Audit> = games
        .par_iter()
        .map(|g| audit::audit(&mut engine(), g, budget))
        .collect();
    let all = Audit::totals(&audits);
    let mut nodes = 0;
    for (index, audit) in audits.iter().enumerate() {
        let moves = audit.rows();
        let i = offset + index;
        let game = &games[index];
        let positions = game.positions();
        for r in moves {
            let a = r.assess();
            nodes += r.decision_nodes + r.continuation_nodes;
            log.row(||json!({
                "kind":"decision","game":i+1,"ply":r.ply+1,"position":positions[r.ply],"side":r.side,
                "played":r.played.to_string(),"best":a.best.map(|m|m.to_string()),"best_proved":a.best_proved,
                "score":a.value,"played_score":a.played_value,"regret":r.regret(),
                "before":r.before,"after":r.after,"loss":r.loss,
                "decision_nodes":r.decision_nodes,"continuation_nodes":r.continuation_nodes,
                "recorded":observation(game.plies[r.ply])
            }))?;
        }
        let totals = audit.losses();
        log.row(|| {
            json!({"kind":"game","losses":totals,"game":i+1,"opening_len":game.opening_len(),"decisions":moves.len(),
                "last_chance":audit::last_chance(game,moves).map(|j|j+1),
                "black_discs":game.black_discs(),"forfeit":game.forfeit()
            })
        })?;
        for a in moves.iter().filter(|a| a.regret() > 0) {
            let reading = a.assess();
            println!(
                "game {} ply {} {} e={} played {} {:+.2} best {} {:+.2} regret {:.2}{}",
                i + 1,
                a.ply + 1,
                side_name(a.side),
                a.empties,
                a.played,
                discs(reading.played_value.into()),
                reading.best.map_or_else(|| "?".into(), |m| m.to_string()),
                discs(reading.value.into()),
                discs(a.regret().into()),
                if a.loss.exact() { " exact" } else { "" }
            );
        }
        println!("game {} {}", i + 1, totals_line(totals));
    }
    println!(
        "total games={} {} ms={:.1}",
        games.len(),
        totals_line(&all),
        t0.elapsed().as_secs_f64() * 1000.0
    );
    log.row(|| json!({"kind":"summary","games":games.len(),"nodes":nodes,"losses":all}))
}

fn totals_line(totals: &[LossSummary; 2]) -> String {
    let mut s = String::new();
    for t in totals {
        let _ = write!(
            s,
            "{}{} regret {:.2} [{:.2}, {:.2}] (exact {:.2}/{}, rest {:.2}/{})",
            if s.is_empty() { "" } else { " " },
            side_name(t.side),
            discs(t.cents),
            discs(t.lower),
            discs(t.upper),
            discs(t.proved_cents),
            t.proved,
            discs(t.cents - t.proved_cents),
            t.checked - t.proved,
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
    games: &[GameRecord],
    max_depth: u8,
    samples: usize,
    seed: u64,
    out: &Path,
) -> Result<(usize, usize), String> {
    let t0 = Instant::now();
    let pool: Vec<OthelloState> = games
        .iter()
        .filter(|g| g.black_discs().is_some())
        .flat_map(|g| g.positions())
        .filter(|s| s.empty_count() > 10 && s.legal_mask() != 0)
        .collect();
    if pool.is_empty() {
        return Err("no eligible calibration positions".into());
    }
    let mut target = report::create(out)?;
    let mut rng = StdRng::seed_from_u64(seed);
    let picked = rand::seq::index::sample(&mut rng, pool.len(), samples.min(pool.len()));
    let rows: Vec<String> = picked
        .into_vec()
        .into_par_iter()
        .flat_map_iter(|i| {
            let s = pool[i];
            let mut e = engine();
            let (stage, static_value) = e.evaluate(&s);
            let cap = max_depth.min(s.empty_count().saturating_sub(3) as u8);
            let mut scores = vec![static_value];
            for d in 1..=cap {
                scores.push(
                    e.think(&s, SearchBudget::depth(d).with_pruning(Pruning::Full))
                        .score,
                );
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
    writeln!(
        target,
        "stage,deep_depth,shallow_depth,shallow_score,deep_score"
    )
    .map_err(|e| e.to_string())?;
    for row in &rows {
        writeln!(target, "{row}").map_err(|e| e.to_string())?;
    }
    println!(
        "calibrated {} positions into {} rows in {} ({:.1}s)",
        samples.min(pool.len()),
        rows.len(),
        out.display(),
        t0.elapsed().as_secs_f64()
    );
    Ok((samples.min(pool.len()), rows.len()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_incomplete_or_contradictory_problems() {
        let board = OthelloState::INITIAL.to_edax_string();
        assert!(
            parse_obf_line(&format!("{board}; D3:+0; F5:+0;"))
                .unwrap()
                .expected
                .unwrap()
                .1
                .len()
                == 2
        );
        for bad in ["bad", "a1:0", "D3:65", "D3:0;D3:2", "pass:0", "D3:x"] {
            assert!(parse_obf_line(&format!("{board}; {bad}")).is_err());
        }
        assert!(parse_obf_line(&format!("{} X;", "X".repeat(64))).is_err());
    }
}
