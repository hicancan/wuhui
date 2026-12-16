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
#[command(group(ArgGroup::new("count").args(["pairs", "games"])))]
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
    /// Start at the four centre discs and swap colours once (the default).
    #[arg(long, conflicts_with_all = ["xot", "schedule", "random_plies", "games"])]
    standard: bool,
    /// Explicit opening file. Without a schedule, preserve file order.
    #[arg(long, conflicts_with = "random_plies")]
    xot: Option<PathBuf>,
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
    let mut game = game::standard();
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

fn selected_openings(a: &MatchArgs, count: usize) -> Result<Vec<GameRecord>, String> {
    let Some(path) = &a.xot else {
        if let Some(seed) = a.schedule {
            return game::draw(game::xot(), seed, a.start, count);
        }
        if count != 1 || a.start != 0 {
            return Err("standard has one opening. For multiple openings use --schedule, --xot or --random-plies".into());
        }
        return Ok(vec![game::standard()]);
    };
    let text =
        std::fs::read_to_string(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    let mut lines = game::openings(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    if let Some(seed) = a.schedule {
        return game::draw(&lines, seed, a.start, count);
    }
    if count > lines.len().saturating_sub(a.start) {
        return Err(format!(
            "{} has {} lines, need {count} from offset {}",
            path.display(),
            lines.len(),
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
        (None, None) => (1, true),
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
        None => selected_openings(a, n_openings)?,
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
        let opening = if random.is_some() {
            "random_plies"
        } else if a.xot.is_some() {
            "file"
        } else if a.schedule.is_some() {
            "xot"
        } else {
            "standard"
        };
        let details = json!({"kind":"match","build":report::build()?,"a":specs[0].identity(),"b":specs[1].identity(),
            "clock":control,"paired":paired,"opening":opening,"schedule":a.schedule,"seed":a.seed,"jobs":a.jobs,"games":series.len(),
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
                    if opening.plies.is_empty() {
                        "standard".into()
                    } else {
                        opening_text(opening)
                    },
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
    let summary = summarize(
        labels,
        &series,
        &standing,
        a.schedule.is_some(),
        used,
        &abnormal,
        wall.elapsed(),
    );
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

fn summarize(
    labels: [&str; 2],
    series: &Series,
    standing: &Standing,
    scheduled: bool,
    used: [Duration; 2],
    abnormal: &[String],
    wall: Duration,
) -> Value {
    let (w, d, l) = (standing.wins(), standing.draws(), standing.losses());
    let sample = standing.sample(series);
    let (assessment, interval) =
        if series.paired && (scheduled || series.openings.len() == 1 || !abnormal.is_empty()) {
            let (result, interval) = sample.assess(series.openings.len(), true);
            (Some(result), interval)
        } else {
            (None, None)
        };
    let game::Sample {
        points,
        margins: discs,
        loss_lower,
    } = sample;
    let score = standing.rate().expect("at least one game");
    let margin = (!discs.is_empty()).then(|| discs.iter().sum::<f64>() / discs.len() as f64);
    let n = standing.games.len();
    let unit = |count| match (series.paired, count) {
        (true, 1) => "pair",
        (true, _) => "pairs",
        (false, 1) => "game",
        (false, _) => "games",
    };
    println!("\nA = {}\nB = {}", labels[0], labels[1]);
    println!(
        "A {w}W-{d}D-{l}L  score {:.1}% over {} {}",
        score * 100.,
        points.len(),
        unit(points.len())
    );
    if let Some(range) = interval {
        println!(
            "A score 95% [{:.1}%, {:.1}%] assuming a random draw fixed before play",
            range.low * 100.,
            range.high * 100.
        );
    }
    use game::Assessment::*;
    println!(
        "{}",
        match assessment {
            Some(First) => "A has the higher estimated score under these conditions",
            Some(Second) => "B has the higher estimated score under these conditions",
            Some(Uncertain) => "No clear score advantage",
            Some(OnePair) => "One pair describes this opening only",
            Some(Forfeits) => "Forfeits count for points only. No strength inference",
            _ => "Descriptive results only",
        }
    );
    if let Some(mean) = margin {
        println!(
            "disc difference A: {mean:+.2} over {} finished {}",
            discs.len(),
            unit(discs.len())
        );
    } else {
        println!("disc difference A: unavailable (no finished {})", unit(0))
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
        "score":score,"score_95":interval,"finished_units":discs.len(),"disc_mean":margin,"assessment":assessment,
        "loss_lower_discs":loss_lower.map(|[a,b]|json!({"a":a,"b":b})),
        "wall_ms":wall.as_secs_f64()*1000.0})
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
        let full = selected_openings(&a, 2).unwrap();
        a.xot = Some(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../bench/xot.txt"));
        assert_eq!(selected_openings(&a, 2).unwrap(), full);
        assert_eq!(opening_text(&full[0]), "f5f6e6d6c5g4g5e3");
        a.start = 1;
        assert_eq!(selected_openings(&a, 1).unwrap(), full[1..]);
        a.start = usize::MAX;
        assert!(selected_openings(&a, 1).is_err());
        assert!(
            crate::Cli::try_parse_from(args.into_iter().chain(["--random-plies", "8"])).is_err()
        );
    }

    #[test]
    fn default_has_no_prescribed_moves_or_phantom_pairs() {
        use clap::Parser;
        let args = ["wuhui", "match", "engine", "engine"];
        let crate::Cmd::Match(a) = crate::Cli::try_parse_from(args).unwrap().cmd else {
            panic!()
        };
        assert_eq!(selected_openings(&a, 1).unwrap(), [game::standard()]);
        assert!(selected_openings(&a, 2).is_err());
        for extra in [
            ["--schedule", "0"],
            ["--random-plies", "8"],
            ["--xot", "file"],
            ["--games", "2"],
        ] {
            assert!(
                crate::Cli::try_parse_from(args.into_iter().chain(["--standard"]).chain(extra))
                    .is_err()
            );
        }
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
