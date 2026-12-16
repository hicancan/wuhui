//! `match`: games between two seats from paired or random openings under one hard time control.

use crate::report::{self, Report};
use crate::seat::{SeatSpec, random_move};
use crate::seconds;
use clap::{ArgGroup, Args};
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};
use wuhui::game::{self, Fault, Forfeit, GameRecord, Outcome, Series, Standing, TimeControl};
use wuhui::{Move, OthelloState, Side};

#[derive(Args)]
#[command(group(ArgGroup::new("count").required(true).args(["pairs", "games"])))]
pub struct MatchArgs {
    /// Seat A.
    a: String,
    /// Seat B.
    b: String,
    /// Openings played twice, A taking Black first, then White.
    #[arg(long)]
    pairs: Option<usize>,
    /// Single games, A taking Black in even-numbered games.
    #[arg(long)]
    games: Option<usize>,
    /// Opening lines (one move sequence per line).
    #[arg(long, default_value = "bench/xot.txt")]
    xot: PathBuf,
    /// Numbered draw without replacement, shared with the clients. Omit for file order.
    #[arg(long, conflicts_with = "random_plies")]
    schedule: Option<u32>,
    /// Skip this many openings in the selected order.
    #[arg(long, default_value_t = 0)]
    start: usize,
    /// Random openings of MIN-MAX (or N) random plies instead of opening lines.
    #[arg(long)]
    random_plies: Option<String>,
    /// Game time per side in seconds, optionally plus an increment per move: `60` or `60+0.5`.
    #[arg(long)]
    time: Option<String>,
    /// Hard limit per move in milliseconds.
    #[arg(long)]
    move_time: Option<u64>,
    /// Write every game to this `.games` file.
    #[arg(long)]
    record: Option<PathBuf>,
    /// Write experiment settings and ordered results to a new JSON Lines file.
    #[arg(long)]
    report: Option<PathBuf>,
    /// Games played at once.
    #[arg(long, default_value_t = 1)]
    jobs: usize,
    /// Random plies and exploration, independent of the numbered opening draw.
    #[arg(long, default_value_t = 1)]
    seed: u64,
}

fn parse_range(s: &str) -> Result<(usize, usize), String> {
    let (lo, hi) = s.split_once('-').unwrap_or((s, s));
    match (lo.trim().parse(), hi.trim().parse()) {
        (Ok(lo), Ok(hi)) if lo <= hi && hi <= 120 => Ok((lo, hi)),
        _ => Err(format!(
            "--random-plies {s:?}: expected MIN-MAX within 0..120"
        )),
    }
}

fn parse_time(s: &str) -> Result<(Duration, Duration), String> {
    let (game, inc) = s.split_once('+').unwrap_or((s, "0"));
    match (seconds(game), seconds(inc)) {
        (Ok(g), Ok(i)) if !g.is_zero() => Ok((g, i)),
        _ => Err(format!(
            "--time {s:?}: expected positive SECONDS and optional nonnegative +INCREMENT"
        )),
    }
}

fn random_opening(rng: &mut StdRng, (lo, hi): (usize, usize)) -> GameRecord {
    let mut game = GameRecord::new(OthelloState::INITIAL);
    let mut pos = OthelloState::INITIAL;
    for _ in 0..rng.gen_range(lo..=hi) {
        if pos.is_terminal() {
            break;
        }
        let legal = pos.legal_mask();
        let mv = if legal == 0 {
            Move::PASS
        } else {
            random_move(legal, rng)
        };
        game.plies.push(game::Ply::bare(mv));
        pos = pos.apply_move(mv);
    }
    game.into_opening()
}

fn xot_openings(a: &MatchArgs, count: usize) -> Result<Vec<GameRecord>, String> {
    let text =
        std::fs::read_to_string(&a.xot).map_err(|e| format!("read {}: {e}", a.xot.display()))?;
    let mut lines = game::openings(&text).map_err(|e| format!("{}: {e}", a.xot.display()))?;
    if count > lines.len().saturating_sub(a.start) {
        return Err(format!(
            "{} has {} lines; need {} from line {}",
            a.xot.display(),
            lines.len(),
            count,
            a.start
        ));
    }
    if let Some(seed) = a.schedule {
        return Ok(game::opening_order(lines.len(), seed)
            .skip(a.start)
            .take(count)
            .map(|i| lines[i].clone())
            .collect());
    }
    lines.truncate(a.start + count);
    Ok(lines.split_off(a.start))
}

fn opening_text(g: &GameRecord) -> String {
    g.plies.iter().map(|p| p.mv.to_string()).collect()
}

pub fn run(a: MatchArgs) {
    if let Err(e) = run_match(&a) {
        eprintln!("match: {e}");
        std::process::exit(2);
    }
}

fn run_match(a: &MatchArgs) -> Result<(), String> {
    let specs = [SeatSpec::parse(&a.a)?, SeatSpec::parse(&a.b)?];
    let game_time = a.time.as_deref().map(parse_time).transpose()?;
    let control = TimeControl {
        game: game_time.map(|t| t.0),
        increment: game_time.map_or(Duration::ZERO, |t| t.1),
        per_move: a.move_time.map(Duration::from_millis),
    };
    let random = a.random_plies.as_deref().map(parse_range).transpose()?;
    let (n_openings, paired) = match (a.pairs, a.games) {
        (Some(p), _) => (p, true),
        (_, Some(g)) => (g, false),
        _ => unreachable!("clap requires --pairs or --games"),
    };
    if n_openings == 0
        || a.jobs == 0
        || a.move_time
            .is_some_and(|ms| ms == 0 || ms > u64::from(u32::MAX))
    {
        return Err(
            "use a positive number of games, workers and milliseconds per move (up to 4294967295)"
                .into(),
        );
    }
    if random.is_some() && a.start != 0 {
        return Err("--start requires an opening list".into());
    }
    if a.report.is_some() && a.record == a.report {
        return Err("choose separate paths for --record and --report".into());
    }
    let openings = match random {
        Some(range) => (0..n_openings)
            .map(|k| random_opening(&mut StdRng::seed_from_u64(game_seed(a.seed, k)), range))
            .collect(),
        None => xot_openings(a, n_openings)?,
    };
    let series = Series { openings, paired };
    // A slice starts at its original game number, including the colour rotation
    // of unpaired games and any per-game exploration stream.
    let offset = a.start * series.unit();
    let assignment = |i| {
        let (opening, a_black) = series.game(i);
        (
            opening,
            a_black == offset.is_multiple_of(2),
            game_seed(a.seed, offset + i),
        )
    };
    let mut log = Report::open(a.report.as_deref())?;
    let mut record = a.record.as_deref().map(report::create).transpose()?;
    if record.is_some() || a.report.is_some() {
        let mut opening_bytes = Vec::new();
        for game in &series.openings {
            game::write_game(&mut opening_bytes, game)
        }
        let details = json!({"kind":"match","build":report::build()?,"a":specs[0].identity(),"b":specs[1].identity(),
            "clock":control,"paired":paired,"schedule":a.schedule,"seed":a.seed,"jobs":a.jobs,"games":series.len(),
            "openings_sha256":report::digest(&opening_bytes),"start":a.start,"random_plies":random});
        if let Some(file) = &mut record {
            let mut header = Vec::new();
            game::write_header(&mut header, &details.to_string());
            file.write_all(&header).map_err(|e| e.to_string())?;
        }
        log.row(|| details)?;
    }

    let wall = Instant::now();
    let next = AtomicUsize::new(0);
    let (tx, rx) = channel::<(usize, Played)>();
    let mut standing = Standing::default();
    let mut abnormal = Vec::new();
    let mut used = [Duration::ZERO; 2];
    std::thread::scope(|scope| -> Result<(), String> {
        for _ in 0..a.jobs.min(series.len()) {
            let tx = tx.clone();
            let (series, specs, next) = (&series, &specs, &next);
            scope.spawn(move || {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= series.len() {
                        break;
                    }
                    let out = play_game(assignment(i), specs, control);
                    if tx.send((i, out)).is_err() {
                        break;
                    }
                }
            });
        }
        drop(tx);

        let mut pending = BTreeMap::new();
        for (i, out) in rx {
            pending.insert(i, out);
            while let Some(Played { out, nodes }) = pending.remove(&standing.games.len()) {
                let i = standing.games.len();
                let (opening, a_black, seed) = assignment(i);
                let s = out.score(a_black);
                let (sa, sb) = if a_black {
                    (Side::Black, Side::White)
                } else {
                    (Side::White, Side::Black)
                };
                used[0] += out.used[sa as usize];
                used[1] += out.used[sb as usize];
                let end = describe_end(out.record.forfeit(), a_black);
                println!(
                    "game {:>3}/{} {:<16} A {} {:<8} {} | A {:.1}s B {:.1}s",
                    i + 1,
                    series.len(),
                    opening_text(opening),
                    if a_black { "black" } else { "white" },
                    match s.discs {
                        Some(d) => format!("A {d:+}"),
                        None => format!("A {}", s.points),
                    },
                    end,
                    out.used[sa as usize].as_secs_f64(),
                    out.used[sb as usize].as_secs_f64(),
                );
                if out.record.forfeit().is_some() {
                    abnormal.push(format!("game {} ({}): {end}", i + 1, opening_text(opening)));
                }
                if let Some(file) = record.as_mut() {
                    let mut bytes = Vec::new();
                    game::write_game(&mut bytes, &out.record);
                    file.write_all(&bytes)
                        .map_err(|e| format!("write record: {e}"))?;
                }
                log.row(||json!({"kind":"game","game":i+1,"unit":i/series.unit()+1,"seed":seed,
                    "opening":opening_text(opening),"a_black":a_black,"a_score":s,"forfeit":out.record.forfeit(),
                    "a_ms":out.used[sa as usize].as_secs_f64()*1000.0,"b_ms":out.used[sb as usize].as_secs_f64()*1000.0,
                    "a_nodes":nodes[sa as usize],"b_nodes":nodes[sb as usize],
                    "moves":out.record.plies.iter().map(|p|p.mv.to_string()).collect::<Vec<_>>()
                }))?;
                standing.games.push(s);
            }
        }
        Ok(())
    })?;
    let labels = std::array::from_fn(|i| match &specs[i] {
        SeatSpec::Engine { .. } => [a.a.as_str(), a.b.as_str()][i],
        spec => spec.label(),
    });
    let summary = summarize(labels, &series, &standing, used, &abnormal, wall.elapsed());
    log.row(|| summary)
}

fn game_seed(seed: u64, i: usize) -> u64 {
    seed.wrapping_add((i as u64).wrapping_mul(0x9e37_79b9))
}

struct Played {
    out: Outcome,
    nodes: [Option<u64>; 2],
}

fn play_game(
    (opening, a_black, seed): (&GameRecord, bool, u64),
    specs: &[SeatSpec; 2],
    control: TimeControl,
) -> Played {
    let (black, white) = if a_black {
        (&specs[0], &specs[1])
    } else {
        (&specs[1], &specs[0])
    };
    let build = |spec: &SeatSpec, side: Side| {
        spec.build(control, seed ^ (side as u64 + 1), Default::default())
            .map_err(|e| (side, e))
    };
    let seats = build(black, Side::Black).and_then(|b| Ok((b, build(white, Side::White)?)));
    match seats {
        Ok((mut b, mut w)) => {
            let origin = Instant::now();
            let out = game::play(
                opening.clone(),
                [b.as_mut(), w.as_mut()],
                control,
                &mut || origin.elapsed(),
            );
            Played {
                out,
                nodes: [b.nodes(), w.nodes()],
            }
        }
        Err((side, reason)) => Played {
            out: Outcome::seat_failure(opening.clone(), side, reason),
            nodes: [None; 2],
        },
    }
}

fn describe_end(loss: Option<&Forfeit>, a_black: bool) -> String {
    let who = |s: &Side| {
        let a = (*s == Side::Black) == a_black;
        format!(
            "{} ({})",
            if a { "A" } else { "B" },
            if *s == Side::Black { "black" } else { "white" }
        )
    };
    let Some(loss) = loss else {
        return "finished".into();
    };
    let player = who(&loss.side);
    match &loss.cause {
        Fault::Illegal { mv } => format!("illegal move {mv} by {player}"),
        Fault::Timeout => format!("time forfeit by {player}"),
        Fault::SeatFailure { reason } => format!("seat failure of {player}: {reason}"),
    }
}

/// Mean and the 2.5% / 97.5% quantiles of the mean over bootstrap resamples of `units`.
fn bootstrap(units: &[f64]) -> Option<(f64, Option<[f64; 2]>)> {
    let first = *units.first()?;
    if units.len() == 1 {
        return Some((first, None));
    }
    const RESAMPLES: usize = 10_000;
    let mut rng = StdRng::seed_from_u64(283_335);
    let n = units.len();
    let mut means: Vec<f64> = (0..RESAMPLES)
        .map(|_| (0..n).map(|_| units[rng.gen_range(0..n)]).sum::<f64>() / n as f64)
        .collect();
    means.sort_by(f64::total_cmp);
    let mean = units.iter().sum::<f64>() / n as f64;
    Some((
        mean,
        Some([means[RESAMPLES * 25 / 1000], means[RESAMPLES * 975 / 1000]]),
    ))
}

/// The rating interval is the image of the same score interval. A perfect
/// sample has no finite rating estimate.
fn rating(score: f64) -> f64 {
    400.0 * (score / (1.0 - score)).log10()
}

fn summarize(
    labels: [&str; 2],
    series: &Series,
    standing: &Standing,
    used: [Duration; 2],
    abnormal: &[String],
    wall: Duration,
) -> Value {
    let (w, d, l) = (standing.wins(), standing.draws(), standing.losses());
    let game::Sample {
        points,
        margins: discs,
        loss_lower,
    } = standing.sample(series);
    let (score, interval) = bootstrap(&points).expect("at least one scoring unit");
    let margin = bootstrap(&discs);
    let n = standing.games.len();
    let unit = if series.paired { "pairs" } else { "games" };
    println!("\nA = {}\nB = {}", labels[0], labels[1]);
    print!(
        "{n} games: A {w}W-{d}D-{l}L  score {:.1}%  Elo {:+.0}",
        score * 100.0,
        rating(score)
    );
    if let Some([lo, hi]) = interval {
        print!(
            "  bootstrap 95% [{:.1}%, {:.1}%]  Elo [{:+.0}, {:+.0}]",
            lo * 100.0,
            hi * 100.0,
            rating(lo),
            rating(hi)
        );
    }
    println!(" over {} {unit}", points.len());
    if let Some((mean, ci)) = margin {
        print!("disc difference A: {mean:+.2}");
        if let Some([lo, hi]) = ci {
            print!("  bootstrap 95% [{lo:+.2}, {hi:+.2}]");
        }
        println!(" over {} finished {unit}", discs.len());
    } else {
        println!("disc difference A: unavailable (no finished {unit})")
    }
    if let Some([a, b]) = loss_lower {
        println!("total regret over finished pairs: A >= {a} discs, B >= {b} discs");
    }
    println!(
        "thinking time per game: A {:.2}s  B {:.2}s  (wall {:.1}s)",
        used[0].as_secs_f64() / n as f64,
        used[1].as_secs_f64() / n as f64,
        wall.as_secs_f64()
    );
    if abnormal.is_empty() {
        println!("abnormal games: none")
    } else {
        println!("abnormal games: {}", abnormal.len());
        for line in abnormal {
            println!("  {line}");
        }
    }
    json!({"kind":"summary","wins":w,"draws":d,"losses":l,"units":points.len(),"abnormal":abnormal.len(),
        "score":score,"score_95":interval,"finished_units":discs.len(),"disc_mean":margin.map(|m|m.0),
        "loss_lower_discs":loss_lower.map(|[a,b]|json!({"a":a,"b":b})),
        "disc_95":margin.and_then(|m|m.1),"wall_ms":wall.as_secs_f64()*1000.0})
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn schedule_offsets_select_the_same_openings_as_a_full_draw() {
        use clap::Parser;
        let args = [
            "wuhui",
            "match",
            "engine",
            "engine",
            "--pairs",
            "2",
            "--schedule",
            "42",
        ];
        let crate::Cmd::Match(mut a) = crate::Cli::try_parse_from(args).unwrap().cmd else {
            panic!()
        };
        a.xot = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../bench/xot.txt");
        let full = xot_openings(&a, 2).unwrap();
        assert_eq!(opening_text(&full[0]), "f5f6e6d6c5g4g5e3");
        a.start = 1;
        assert_eq!(xot_openings(&a, 1).unwrap(), full[1..]);
        a.start = usize::MAX;
        assert!(xot_openings(&a, 1).is_err());
        assert!(
            crate::Cli::try_parse_from(args.into_iter().chain(["--random-plies", "8"])).is_err()
        );
    }

    #[test]
    fn a_missing_margin_is_not_a_draw() {
        assert_eq!(bootstrap(&[]), None);
        assert_eq!(bootstrap(&[0.]), Some((0., None)));
        assert_eq!(bootstrap(&[0.5, 0.5]), Some((0.5, Some([0.5, 0.5]))));
        assert_eq!(rating(0.5), 0.);
        assert!(!rating(1.).is_finite());
    }
    #[test]
    fn bad_parameters_are_rejected_before_the_match() {
        for arg in ["inf", "0.0", "NaN", "1+inf", "1+-1", "1+NaN", "1e100"] {
            assert!(parse_time(arg).is_err());
        }
        for seat in [
            "engine[threads=0]",
            "engine[eps=NaN]",
            "engine[eps=2]",
            "engine[nodes=0]",
            "engine[depth=1,depth=2]",
            "engine[level=1,exact=2]",
            "engine[tt=0]",
        ] {
            assert!(SeatSpec::parse(seat).is_err());
        }
    }
}
