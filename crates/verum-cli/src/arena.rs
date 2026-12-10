//! `match`: games between two seats from paired or random openings under one hard time control.

use crate::child::{EgaroucidSeat, GtpSeat};
use clap::{ArgGroup, Args};
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};
use verum::engine::{Engine, EngineSeat, Pace};
use verum::game::{self, Clocks, End, GameRecord, Outcome, Reply, Seat, TimeControl};
use verum::{Move, OthelloState, PatternEval, Side};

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
    /// Weights of the engine seats.
    #[arg(long, default_value = "weights/pattern.bin")]
    weights: PathBuf,
}

/// What sits in a seat, parsed from `engine[k=v,...]`, `gtp:<command line>` or
/// `egaroucid:<command line>`.
#[derive(Clone)]
enum SeatSpec {
    Engine {
        threads: usize,
        tt_mb: usize,
        pace: Pace,
        eps: f64,
    },
    Gtp(String),
    Egaroucid(String),
}

impl SeatSpec {
    fn parse(s: &str) -> Result<Self, String> {
        if let Some(cmd) = s.strip_prefix("gtp:") {
            return Ok(Self::Gtp(cmd.to_string()));
        }
        if let Some(cmd) = s.strip_prefix("egaroucid:") {
            return Ok(Self::Egaroucid(cmd.to_string()));
        }
        let opts = match s.strip_prefix("engine") {
            Some("") => "",
            Some(rest) => rest
                .strip_prefix('[')
                .and_then(|r| r.strip_suffix(']'))
                .ok_or_else(|| format!("seat {s:?}: expected engine[key=value,...]"))?,
            None => {
                return Err(format!(
                    "seat {s:?}: expected engine[...], gtp:<command> or egaroucid:<command>"
                ));
            }
        };
        let (mut threads, mut tt_mb, mut eps) = (1, 64, 0.0);
        let (mut level, mut depth, mut exact, mut nodes) = (None, None, 0, None);
        for kv in opts.split(',').filter(|kv| !kv.is_empty()) {
            let (k, v) = kv
                .split_once('=')
                .ok_or_else(|| format!("seat {s:?}: {kv:?} is not key=value"))?;
            let bad = || format!("seat {s:?}: bad value in {kv:?}");
            match k.trim() {
                "threads" => threads = v.trim().parse().map_err(|_| bad())?,
                "tt" => tt_mb = v.trim().parse().map_err(|_| bad())?,
                "eps" => eps = v.trim().parse().map_err(|_| bad())?,
                "level" => level = Some(v.trim().parse().map_err(|_| bad())?),
                "depth" => depth = Some(v.trim().parse().map_err(|_| bad())?),
                "exact" => exact = v.trim().parse().map_err(|_| bad())?,
                "nodes" => nodes = Some(v.trim().parse().map_err(|_| bad())?),
                _ => return Err(format!("seat {s:?}: unknown key {k:?}")),
            }
        }
        let pace = match (level, depth, nodes) {
            (None, None, None) => Pace::Level(21),
            (Some(l), None, None) => Pace::Level(l),
            (None, Some(depth), None) => Pace::Depth { depth, exact },
            (None, None, Some(n)) => Pace::Nodes(n),
            _ => return Err(format!("seat {s:?}: choose one of level, depth, nodes")),
        };
        Ok(Self::Engine {
            threads,
            tt_mb,
            pace,
            eps,
        })
    }

    fn build(
        &self,
        eval: Option<&Arc<PatternEval>>,
        control: TimeControl,
        seed: u64,
    ) -> Result<Box<dyn Seat>, String> {
        Ok(match self {
            Self::Engine {
                threads,
                tt_mb,
                pace,
                eps,
            } => {
                let seat = EngineSeat::new(
                    Engine::new(
                        eval.expect("engine seats load weights").clone(),
                        *tt_mb,
                        *threads,
                    ),
                    *pace,
                );
                if *eps > 0.0 {
                    Box::new(Explore {
                        seat,
                        eps: *eps,
                        rng: StdRng::seed_from_u64(seed),
                    })
                } else {
                    Box::new(seat)
                }
            }
            Self::Gtp(cmd) => Box::new(GtpSeat::start(cmd, control)?),
            Self::Egaroucid(cmd) => Box::new(EgaroucidSeat::start(cmd, control)?),
        })
    }
}

/// An engine seat that, above 12 empties, plays a uniformly random legal move with probability
/// `eps`; the engine's value and best move still label the position.
struct Explore {
    seat: EngineSeat,
    eps: f64,
    rng: StdRng,
}

impl Seat for Explore {
    fn play(
        &mut self,
        game: &GameRecord,
        position: &OthelloState,
        clocks: &Clocks,
    ) -> Result<Reply, String> {
        let reply = self.seat.play(game, position, clocks)?;
        let legal = position.legal_mask();
        if position.empty_count() > 12 && self.rng.gen_bool(self.eps) && legal.count_ones() > 1 {
            return Ok(Reply {
                mv: random_move(legal, &mut self.rng),
                ..reply
            });
        }
        Ok(reply)
    }
}

fn random_move(mut legal: u64, rng: &mut StdRng) -> Move {
    for _ in 0..rng.gen_range(0..legal.count_ones()) {
        legal &= legal - 1;
    }
    Move(legal.trailing_zeros() as u8)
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
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let chosen = lines.get(a.start..a.start + count).ok_or_else(|| {
        format!(
            "{} has {} lines; need {} from line {}",
            a.xot.display(),
            lines.len(),
            count,
            a.start
        )
    })?;
    chosen
        .iter()
        .map(|line| {
            let moves: Option<Vec<Move>> = (0..line.len())
                .step_by(2)
                .map(|i| line.get(i..i + 2).and_then(Move::parse))
                .collect();
            moves
                .and_then(|m| GameRecord::from_moves(OthelloState::INITIAL, &m))
                .ok_or_else(|| format!("illegal opening line {line:?}"))
        })
        .collect()
}

fn opening_text(g: &GameRecord) -> String {
    g.plies.iter().map(|p| p.mv.to_string()).collect()
}

struct Planned {
    opening: GameRecord,
    a_black: bool,
}

/// One game seen from seat A.
struct Scored {
    points: f64,
    discs: Option<i32>,
}

impl Scored {
    fn of(out: &Outcome, a_black: bool) -> Self {
        let sign = if a_black { 1 } else { -1 };
        let bp = out.black_points();
        Self {
            points: if a_black { bp } else { 1.0 - bp },
            discs: matches!(out.end, End::Finished)
                .then(|| sign * out.record.black_discs().expect("finished")),
        }
    }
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
    let plan: Vec<Planned> = openings
        .into_iter()
        .enumerate()
        .flat_map(|(k, opening)| {
            let colors: &[bool] = if paired {
                &[true, false]
            } else if k % 2 == 0 {
                &[true]
            } else {
                &[false]
            };
            colors.iter().map(move |&a_black| Planned {
                opening: opening.clone(),
                a_black,
            })
        })
        .collect();
    let eval = specs
        .iter()
        .any(|s| matches!(s, SeatSpec::Engine { .. }))
        .then(|| crate::load_eval(&a.weights));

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
    let mut scored = Vec::with_capacity(plan.len());
    let mut abnormal = Vec::new();
    let mut used = [Duration::ZERO; 2];
    std::thread::scope(|scope| {
        for _ in 0..a.jobs.max(1) {
            let tx = tx.clone();
            let (plan, specs, eval, next) = (&plan, &specs, &eval, &next);
            scope.spawn(move || {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(p) = plan.get(i) else { break };
                    let out = play_planned(p, specs, eval.as_ref(), control, game_seed(a.seed, i));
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
            while let Some(out) = pending.remove(&scored.len()) {
                let i = scored.len();
                let p = &plan[i];
                let s = Scored::of(&out, p.a_black);
                let (sa, sb) = if p.a_black {
                    (Side::Black, Side::White)
                } else {
                    (Side::White, Side::Black)
                };
                used[0] += out.used[sa as usize];
                used[1] += out.used[sb as usize];
                let end = describe_end(&out.end, p.a_black);
                println!(
                    "game {:>3}/{} {:<16} A {} {:<8} {} | A {:.1}s B {:.1}s",
                    i + 1,
                    plan.len(),
                    opening_text(&p.opening),
                    if p.a_black { "black" } else { "white" },
                    match s.discs {
                        Some(d) => format!("A {d:+}"),
                        None => format!("A {}", s.points),
                    },
                    end,
                    out.used[sa as usize].as_secs_f64(),
                    out.used[sb as usize].as_secs_f64(),
                );
                if out.end != End::Finished {
                    abnormal.push(format!(
                        "game {} ({}): {end}",
                        i + 1,
                        opening_text(&p.opening)
                    ));
                }
                if let Some(file) = record.as_mut() {
                    let mut bytes = Vec::new();
                    game::write_game(&mut bytes, &out.record);
                    file.write_all(&bytes).expect("write record");
                }
                scored.push(s);
            }
        }
    });

    summarize(a, &scored, paired, used, &abnormal, wall.elapsed());
    Ok(())
}

fn game_seed(seed: u64, i: usize) -> u64 {
    seed.wrapping_add((i as u64).wrapping_mul(0x9e37_79b9))
}

fn play_planned(
    p: &Planned,
    specs: &[SeatSpec; 2],
    eval: Option<&Arc<PatternEval>>,
    control: TimeControl,
    seed: u64,
) -> Outcome {
    let (black, white) = if p.a_black {
        (&specs[0], &specs[1])
    } else {
        (&specs[1], &specs[0])
    };
    let build = |spec: &SeatSpec, side: Side| {
        spec.build(eval, control, seed ^ (side as u64 + 1))
            .map_err(|e| (side, e))
    };
    let seats = build(black, Side::Black).and_then(|b| Ok((b, build(white, Side::White)?)));
    match seats {
        Ok((mut b, mut w)) => {
            let origin = Instant::now();
            game::play(
                p.opening.clone(),
                [b.as_mut(), w.as_mut()],
                control,
                &mut || origin.elapsed(),
            )
        }
        Err((side, e)) => Outcome {
            record: p.opening.clone(),
            end: End::SeatFailure(side, e),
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
        End::Illegal(s, mv) => format!("illegal move {mv} by {}", who(s)),
        End::TimeForfeit(s) => format!("time forfeit by {}", who(s)),
        End::SeatFailure(s, e) => format!("seat failure of {}: {e}", who(s)),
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
    games: &[Scored],
    paired: bool,
    used: [Duration; 2],
    abnormal: &[String],
    wall: Duration,
) {
    let count = |x: f64| games.iter().filter(|g| g.points == x).count();
    let (w, d, l) = (count(1.0), count(0.5), count(0.0));
    let units: Vec<&[Scored]> = games.chunks(if paired { 2 } else { 1 }).collect();
    let points: Vec<f64> = units
        .iter()
        .map(|u| u.iter().map(|g| g.points).sum::<f64>() / u.len() as f64)
        .collect();
    let discs: Vec<f64> = units
        .iter()
        .filter_map(|u| {
            u.iter()
                .map(|g| g.discs.map(f64::from))
                .sum::<Option<f64>>()
                .map(|s| s / u.len() as f64)
        })
        .collect();
    let (score, lo, hi) = bootstrap(&points);
    let (disc_mean, disc_lo, disc_hi) = bootstrap(&discs);
    let (e, e_ci) = elo(w, d, l);
    let n = games.len().max(1) as f64;
    let unit = if paired { "pairs" } else { "games" };
    println!("\nA = {}\nB = {}", a.a, a.b);
    println!(
        "{} games: A {w}W-{d}D-{l}L  score {:.1}%  95% CI [{:.1}%, {:.1}%] (bootstrap over {} {unit})  Elo {e:+.0} ± {e_ci:.0}",
        games.len(),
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
