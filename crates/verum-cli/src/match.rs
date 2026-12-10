//! `match`: games between two seats from paired or random openings under one hard time control.

use crate::seat::{SeatSpec, random_move};
use clap::{ArgGroup, Args};
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};
use verum::game::{self, End, GameRecord, Outcome, Series, Standing, TimeControl};
use verum::{Move, OthelloState, Side};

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
    /// First opening line used.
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
    /// Games played at once.
    #[arg(long, default_value_t = 1)]
    jobs: usize,
    #[arg(long, default_value_t = 1)]
    seed: u64,
}

fn parse_range(s: &str) -> Result<(usize, usize), String> {
    let (lo, hi) = s.split_once('-').unwrap_or((s, s));
    match (lo.trim().parse(), hi.trim().parse()) {
        (Ok(lo), Ok(hi)) if lo <= hi => Ok((lo, hi)),
        _ => Err(format!("--random-plies {s:?}: expected MIN-MAX")),
    }
}

fn parse_time(s: &str) -> Result<(Duration, Duration), String> {
    let (game, inc) = s.split_once('+').unwrap_or((s, "0"));
    match (game.trim().parse::<f64>(), inc.trim().parse::<f64>()) {
        (Ok(g), Ok(i)) if g > 0.0 && i >= 0.0 => {
            Ok((Duration::from_secs_f64(g), Duration::from_secs_f64(i)))
        }
        _ => Err(format!(
            "--time {s:?}: expected SECONDS or SECONDS+INCREMENT"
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
    game
}

fn xot_openings(a: &MatchArgs, count: usize) -> Result<Vec<GameRecord>, String> {
    let text =
        std::fs::read_to_string(&a.xot).map_err(|e| format!("read {}: {e}", a.xot.display()))?;
    let mut lines = game::openings(&text).map_err(|e| format!("{}: {e}", a.xot.display()))?;
    if a.start + count > lines.len() {
        return Err(format!(
            "{} has {} lines; need {} from line {}",
            a.xot.display(),
            lines.len(),
            count,
            a.start
        ));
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
    let openings = match random {
        Some(range) => (0..n_openings)
            .map(|k| random_opening(&mut StdRng::seed_from_u64(game_seed(a.seed, k)), range))
            .collect(),
        None => xot_openings(a, n_openings)?,
    };
    let series = Series { openings, paired };
    let mut record = match &a.record {
        Some(path) => {
            let mut file = std::fs::File::create(path)
                .map_err(|e| format!("create {}: {e}", path.display()))?;
            let mut header = Vec::new();
            let command: Vec<String> = std::env::args().collect();
            let provenance = format!(
                "verum {}\ncommand: {}\nseed: {}\n",
                env!("CARGO_PKG_VERSION"),
                command.join(" "),
                a.seed
            );
            game::write_header(&mut header, &provenance);
            file.write_all(&header).map_err(|e| e.to_string())?;
            Some(file)
        }
        None => None,
    };

    let wall = Instant::now();
    let next = AtomicUsize::new(0);
    let (tx, rx) = channel::<(usize, Outcome)>();
    let mut standing = Standing::default();
    let mut abnormal = Vec::new();
    let mut used = [Duration::ZERO; 2];
    std::thread::scope(|scope| {
        for _ in 0..a.jobs.max(1) {
            let tx = tx.clone();
            let (series, specs, next) = (&series, &specs, &next);
            scope.spawn(move || {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= series.len() {
                        break;
                    }
                    let out = play_game(series, i, specs, control, game_seed(a.seed, i));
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
            while let Some(out) = pending.remove(&standing.games.len()) {
                let i = standing.games.len();
                let (opening, a_black) = series.game(i);
                let s = out.score(a_black);
                let (sa, sb) = if a_black {
                    (Side::Black, Side::White)
                } else {
                    (Side::White, Side::Black)
                };
                used[0] += out.used[sa as usize];
                used[1] += out.used[sb as usize];
                let end = describe_end(&out.end, a_black);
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
                if out.end != End::Finished {
                    abnormal.push(format!("game {} ({}): {end}", i + 1, opening_text(opening)));
                }
                if let Some(file) = record.as_mut() {
                    let mut bytes = Vec::new();
                    game::write_game(&mut bytes, &out.record);
                    file.write_all(&bytes).expect("write record");
                }
                standing.games.push(s);
            }
        }
    });

    summarize(a, &series, &standing, used, &abnormal, wall.elapsed());
    Ok(())
}

fn game_seed(seed: u64, i: usize) -> u64 {
    seed.wrapping_add((i as u64).wrapping_mul(0x9e37_79b9))
}

fn play_game(
    series: &Series,
    i: usize,
    specs: &[SeatSpec; 2],
    control: TimeControl,
    seed: u64,
) -> Outcome {
    let (opening, a_black) = series.game(i);
    let (black, white) = if a_black {
        (&specs[0], &specs[1])
    } else {
        (&specs[1], &specs[0])
    };
    let build = |spec: &SeatSpec, side: Side| {
        spec.build(control, seed ^ (side as u64 + 1))
            .map_err(|e| (side, e))
    };
    let seats = build(black, Side::Black).and_then(|b| Ok((b, build(white, Side::White)?)));
    match seats {
        Ok((mut b, mut w)) => {
            let origin = Instant::now();
            game::play(
                opening.clone(),
                [b.as_mut(), w.as_mut()],
                control,
                &mut || origin.elapsed(),
            )
        }
        Err((side, reason)) => Outcome {
            record: opening.clone(),
            end: End::SeatFailure { side, reason },
            used: [Duration::ZERO; 2],
        },
    }
}

fn describe_end(end: &End, a_black: bool) -> String {
    let who = |s: &Side| {
        let a = (*s == Side::Black) == a_black;
        format!(
            "{} ({})",
            if a { "A" } else { "B" },
            if *s == Side::Black { "black" } else { "white" }
        )
    };
    match end {
        End::Finished => "finished".into(),
        End::Illegal { side, mv } => format!("illegal move {mv} by {}", who(side)),
        End::TimeForfeit { side } => format!("time forfeit by {}", who(side)),
        End::SeatFailure { side, reason } => format!("seat failure of {}: {reason}", who(side)),
    }
}

/// Mean and the 2.5% / 97.5% quantiles of the mean over bootstrap resamples of `units`.
fn bootstrap(units: &[f64]) -> (f64, f64, f64) {
    if units.is_empty() {
        return (0.0, 0.0, 0.0);
    }
    const RESAMPLES: usize = 10_000;
    let mut rng = StdRng::seed_from_u64(283_335);
    let n = units.len();
    let mut means: Vec<f64> = (0..RESAMPLES)
        .map(|_| (0..n).map(|_| units[rng.gen_range(0..n)]).sum::<f64>() / n as f64)
        .collect();
    means.sort_by(f64::total_cmp);
    let mean = units.iter().sum::<f64>() / n as f64;
    (
        mean,
        means[RESAMPLES * 25 / 1000],
        means[RESAMPLES * 975 / 1000],
    )
}

/// Elo difference and its 95% half-width from a W-D-L count.
fn elo(w: usize, d: usize, l: usize) -> (f64, f64) {
    let n = (w + d + l).max(1) as f64;
    let p = (w as f64 + 0.5 * d as f64) / n;
    let to_elo = |p: f64| -400.0 * (1.0 / p.clamp(1e-4, 1.0 - 1e-4) - 1.0).log10();
    let var =
        (w as f64 * (1.0 - p).powi(2) + d as f64 * (0.5 - p).powi(2) + l as f64 * p.powi(2)) / n;
    let se = (var.max(1e-12) / n).sqrt();
    (
        to_elo(p),
        0.5 * (to_elo(p + 1.96 * se) - to_elo(p - 1.96 * se)),
    )
}

fn summarize(
    a: &MatchArgs,
    series: &Series,
    standing: &Standing,
    used: [Duration; 2],
    abnormal: &[String],
    wall: Duration,
) {
    let (w, d, l) = (standing.wins(), standing.draws(), standing.losses());
    let units = standing.units(series.unit());
    let points: Vec<f64> = units.iter().map(|u| u.0).collect();
    let discs: Vec<f64> = units.iter().filter_map(|u| u.1).collect();
    let (score, lo, hi) = bootstrap(&points);
    let (disc_mean, disc_lo, disc_hi) = bootstrap(&discs);
    let (e, e_ci) = elo(w, d, l);
    let n = standing.games.len().max(1) as f64;
    let unit = if series.paired { "pairs" } else { "games" };
    println!("\nA = {}\nB = {}", a.a, a.b);
    println!(
        "{} games: A {w}W-{d}D-{l}L  score {:.1}%  95% CI [{:.1}%, {:.1}%] (bootstrap over {} {unit})  Elo {e:+.0} ± {e_ci:.0}",
        standing.games.len(),
        score * 100.0,
        lo * 100.0,
        hi * 100.0,
        points.len()
    );
    println!(
        "disc difference A: {disc_mean:+.2}  95% CI [{disc_lo:+.2}, {disc_hi:+.2}] over {} finished {unit}",
        discs.len()
    );
    println!(
        "thinking time per game: A {:.2}s  B {:.2}s  (wall {:.1}s)",
        used[0].as_secs_f64() / n,
        used[1].as_secs_f64() / n,
        wall.as_secs_f64()
    );
    if abnormal.is_empty() {
        println!("abnormal games: none");
    } else {
        println!("abnormal games: {}", abnormal.len());
        for line in abnormal {
            println!("  {line}");
        }
    }
}
