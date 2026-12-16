use super::*;
use crate::{Move, OthelloState, Side};
use std::time::Duration;

#[test]
fn numbered_openings_form_a_portable_permutation() {
    assert_eq!(opening_order(0, 42).next(), None);
    assert_eq!(opening_order(1, 0).collect::<Vec<_>>(), [0]);
    let order: Vec<_> = opening_order(3623, 42).collect();
    assert_eq!(&order[..6], &[3223, 416, 161, 2967, 3097, 3071]);
    for seed in [0, 42, u32::MAX] {
        let mut indices: Vec<_> = opening_order(3623, seed).collect();
        indices.sort_unstable();
        assert!(indices.into_iter().eq(0..3623));
    }
}

#[test]
fn split_points_and_loss_are_different_questions() {
    let series = Series {
        openings: vec![standard()],
        paired: true,
    };
    let mut table = Standing::default();
    assert_eq!(table.rate(), None);
    table.games.push(GameScore {
        points: 0.,
        discs: Some(-4),
    });
    assert_eq!(table.rate(), Some(0.));
    assert_eq!(
        table.sample(&series).assess(1, false),
        (Assessment::Playing, None)
    );
    assert!(table.sample(&series).margins.is_empty());
    table.games.push(GameScore {
        points: 1.,
        discs: Some(12),
    });
    assert_eq!(table.rate(), Some(0.5));
    let sample = table.sample(&series);
    assert_eq!(sample.margins, [4.]);
    assert_eq!(sample.loss_lower, Some([0, 8]));
    assert_eq!(sample.assess(1, true), (Assessment::OnePair, None));
    table.games[0].discs = None;
    assert_eq!(table.rate(), Some(0.5));
    let sample = table.sample(&series);
    assert_eq!(sample.loss_lower, None);
    assert_eq!(sample.assess(1, true), (Assessment::Forfeits, None));
}

#[test]
fn a_small_sweep_stays_uncertain_and_stopping_cannot_lock_in_a_lead() {
    use Assessment::*;
    let sample = |n, points| Sample {
        points: vec![points; n],
        margins: vec![0.; n],
        loss_lower: None,
    };
    let (verdict, bound) = sample(2, 1.).assess(2, true);
    assert_eq!(verdict, Uncertain);
    assert_eq!(
        bound,
        Some(ScoreRange {
            low: 0.039,
            high: 1.
        })
    );
    assert_eq!(sample(8, 1.).assess(8, true).0, First);
    assert_eq!(sample(8, 0.).assess(8, true).0, Second);
    assert_eq!(sample(8, 1.).assess(10, true), (Stopped, None));
    assert_eq!(sample(8, 1.).assess(8, false), (Playing, None));
    assert_eq!(sample(40, 0.5).assess(40, true).0, Uncertain);
    let mut real = sample(40, 1.);
    real.points[0..9].fill(0.);
    assert_eq!(
        real.assess(40, true),
        (
            First,
            Some(ScoreRange {
                low: 0.56,
                high: 0.99
            })
        )
    );
}

/// Plays the lowest legal square, optionally sleeping on a fake clock first.
struct Lowest {
    think: Duration,
    clock: std::rc::Rc<std::cell::Cell<Duration>>,
}

impl Seat for Lowest {
    fn play(&mut self, _: &GameRecord, p: &OthelloState, _: &Clocks) -> Result<Reply, String> {
        self.clock.set(self.clock.get() + self.think);
        Ok(Reply {
            mv: Move(p.legal_mask().trailing_zeros() as u8),
            value: Some(-37),
            best: None,
            exact: false,
        })
    }
}

struct Fixed(Result<Move, String>);

impl Seat for Fixed {
    fn play(&mut self, _: &GameRecord, _: &OthelloState, _: &Clocks) -> Result<Reply, String> {
        self.0.clone().map(Reply::bare)
    }
}

fn fake_clock() -> std::rc::Rc<std::cell::Cell<Duration>> {
    std::rc::Rc::new(std::cell::Cell::new(Duration::ZERO))
}

fn lowest(clock: &std::rc::Rc<std::cell::Cell<Duration>>, ms: u64) -> Lowest {
    Lowest {
        think: Duration::from_millis(ms),
        clock: clock.clone(),
    }
}

fn run(
    black: &mut dyn Seat,
    white: &mut dyn Seat,
    control: TimeControl,
    clock: &std::rc::Rc<std::cell::Cell<Duration>>,
) -> Outcome {
    let c = clock.clone();
    play(
        GameRecord::new(OthelloState::INITIAL),
        [black, white],
        control,
        &mut move || c.get(),
    )
}

#[test]
fn full_game_with_passes_round_trips() {
    let clock = fake_clock();
    let (mut a, mut b) = (lowest(&clock, 3), lowest(&clock, 5));
    let out = run(&mut a, &mut b, TimeControl::default(), &clock);
    assert_eq!(out.record.forfeit(), None);
    let end = out.record.last_position();
    assert!(end.is_terminal());
    let positions = out.record.positions();
    let asked = |side| {
        (out.record.plies.iter().zip(&positions))
            .filter(|(_, s)| s.legal_mask().count_ones() > 1 && s.turn == side)
            .count() as u32
    };
    assert_eq!(
        out.used,
        [
            Duration::from_millis(3) * asked(Side::Black),
            Duration::from_millis(5) * asked(Side::White)
        ]
    );

    // Every pass is played exactly when the mover has no legal move, and only by the referee.
    for (ply, pos) in out.record.plies.iter().zip(out.record.positions()) {
        assert_eq!(ply.mv.is_pass(), pos.legal_mask() == 0);
        assert_eq!(ply.value.is_some(), pos.legal_mask().count_ones() > 1);
    }

    let mut game = out.record.clone();
    game.plies[0].best = Some(Move(19));
    game.plies[1].exact = true;
    assert!(!game.plies[1].valid_for(&game.positions()[1]));
    game.plies[1].value = Some(200);
    game.plies[2].time_ms = None;
    let mut bytes = Vec::new();
    write_header(&mut bytes, "test provenance ✓");
    write_game(&mut bytes, &game);
    write_game(
        &mut bytes,
        &GameRecord::from_moves(OthelloState::INITIAL, &[Move::parse("f5").unwrap()]).unwrap(),
    );
    let (prov, games) = read(&bytes).unwrap();
    assert_eq!(prov, "test provenance ✓");
    assert_eq!(games.len(), 2);
    assert_eq!(games[0], game);
    assert_eq!(games[0].positions(), game.positions());
    assert_eq!(games[0].black_discs(), out.record.black_discs());
    assert_eq!(games[1].black_discs(), None);
    assert!(read(&bytes[..bytes.len() - 1]).is_err());
}

#[test]
fn pass_positions_are_played_by_the_referee() {
    // Black X at a1, White O at b1 and c1: Black must pass only when nothing flanks.
    // Construct a position where White (to move) has no move but Black does.
    let start = OthelloState {
        black: 1 << 0,
        white: 1 << 1,
        turn: Side::White,
    };
    assert_eq!(start.legal_mask(), 0);
    assert!(!start.is_terminal());
    let clock = fake_clock();
    let (mut a, mut b) = (lowest(&clock, 1), lowest(&clock, 1));
    let c = clock.clone();
    let out = play(
        GameRecord::new(start),
        [&mut a, &mut b],
        TimeControl::default(),
        &mut move || c.get(),
    );
    assert_eq!(out.record.forfeit(), None);
    assert_eq!(out.record.plies[0], Ply::bare(Move::PASS));
    assert_eq!(out.record.plies[1].mv, Move::parse("c1").unwrap());
    assert_eq!(out.used, [Duration::ZERO; 2]);
    assert_eq!(out.record.black_discs(), Some(64));
    assert_eq!(out.black_points(), 1.0);
}

#[test]
fn push_accepts_exactly_the_legal_moves() {
    let mut game = GameRecord::new(OthelloState::INITIAL);
    assert!(!game.push(Ply::bare(Move::parse("a1").unwrap())));
    assert!(!game.push(Ply::bare(Move::PASS)));
    assert!(game.plies.is_empty());
    assert!(game.push(Ply::bare(Move::parse("f5").unwrap())));
    assert!(!game.push(Ply::bare(Move::parse("f5").unwrap())));
    assert_eq!(game.plies.len(), 1);

    // A pass is legal only when forced, and nothing is legal once the game is over.
    let start = OthelloState {
        black: 1 << 0,
        white: 1 << 1,
        turn: Side::White,
    };
    let mut game = GameRecord::new(start);
    assert!(!game.push(Ply::bare(Move::parse("c1").unwrap())));
    assert!(game.push(Ply::bare(Move::PASS)));
    assert!(!game.push(Ply::bare(Move::PASS)));
    assert!(game.push(Ply::bare(Move::parse("c1").unwrap())));
    assert!(game.last_position().is_terminal());
    assert!(!game.push(Ply::bare(Move::PASS)));
    assert_eq!(game.black_discs(), Some(64));
}

#[test]
fn illegal_moves_and_failures_lose() {
    let clock = fake_clock();
    let mut good = lowest(&clock, 0);
    let mut bad = Fixed(Ok(Move::parse("a1").unwrap()));
    let out = run(&mut good, &mut bad, TimeControl::default(), &clock);
    assert_eq!(
        out.record.forfeit(),
        Some(&Forfeit {
            side: Side::White,
            time_ms: 0,
            cause: Fault::Illegal { mv: Move(0) }
        })
    );
    assert_eq!(out.record.plies.len(), 1);
    assert_eq!(out.black_points(), 1.0);

    let mut pass = Fixed(Ok(Move::PASS));
    let out = run(&mut pass, &mut good, TimeControl::default(), &clock);
    assert_eq!(
        out.record.forfeit(),
        Some(&Forfeit {
            side: Side::Black,
            time_ms: 0,
            cause: Fault::Illegal { mv: Move::PASS }
        })
    );
    assert_eq!(out.black_points(), 0.0);

    let mut broken = Fixed(Err("pipe closed".into()));
    let out = run(&mut broken, &mut good, TimeControl::default(), &clock);
    assert_eq!(
        out.record.forfeit(),
        Some(&Forfeit {
            side: Side::Black,
            time_ms: 0,
            cause: Fault::SeatFailure {
                reason: "pipe closed".into()
            }
        })
    );
}

#[test]
fn clocks_forfeit_the_slow_side() {
    // 100 ms each, 10 ms increment: White spends 40 ms a move and falls on its 4th move;
    // Black spends 5 ms a move and never does.
    let control = TimeControl {
        game: Some(Duration::from_millis(100)),
        increment: Duration::from_millis(10),
        per_move: None,
    };
    let clock = fake_clock();
    let (mut fast, mut slow) = (lowest(&clock, 5), lowest(&clock, 40));
    let out = run(&mut fast, &mut slow, control, &clock);
    assert_eq!(
        out.record.forfeit(),
        Some(&Forfeit {
            side: Side::White,
            cause: Fault::Timeout,
            time_ms: 40
        })
    );
    assert_eq!(out.black_points(), 1.0);
    let white_moves = out
        .record
        .plies
        .iter()
        .filter(|p| p.time_ms == Some(40))
        .count();
    assert_eq!(white_moves, 3);

    // A per-move limit forfeits on the first move that exceeds it.
    let control = TimeControl {
        per_move: Some(Duration::from_millis(30)),
        ..TimeControl::default()
    };
    let out = run(&mut fast, &mut slow, control, &clock);
    assert_eq!(
        out.record.forfeit(),
        Some(&Forfeit {
            side: Side::White,
            cause: Fault::Timeout,
            time_ms: 40
        })
    );
    assert_eq!(out.record.plies.len(), 1);
    assert_eq!(out.used[Side::White as usize], Duration::from_millis(40));
}

#[test]
fn branch_rewinds_the_record_and_the_clocks() {
    let control = TimeControl {
        game: Some(Duration::from_secs(10)),
        ..TimeControl::default()
    };
    let mut referee = Referee::new(GameRecord::new(OthelloState::INITIAL), control);
    for (i, name) in ["f5", "d6", "c3", "d3"].iter().enumerate() {
        let reply = Reply::bare(Move::parse(name).unwrap());
        assert!(!referee.play(Reply::bare(Move(0)), Duration::ZERO));
        assert!(referee.play(reply, Duration::from_millis(100 * (i as u64 + 1))));
    }
    let after_two = referee.record().positions()[2];
    assert!(referee.branch(2));
    assert!(!referee.branch(3));
    assert_eq!(referee.record().plies.len(), 2);
    assert_eq!(referee.position(), after_two);
    assert_eq!(
        referee.clocks().remaining,
        [Duration::from_millis(9900), Duration::from_millis(9800)]
    );
    assert_eq!(referee.mover(), Some(Side::Black));

    // Past the end of the board the game is over and nothing more is played.
    let mut referee = Referee::new(
        GameRecord::new(OthelloState {
            black: 1 << 0,
            white: 1 << 1,
            turn: Side::White,
        }),
        TimeControl::default(),
    );
    assert!(referee.play(Reply::bare(Move::parse("c1").unwrap()), Duration::ZERO));
    assert_eq!(referee.mover(), None);
    assert_eq!(referee.outcome().unwrap().record.forfeit(), None);
    assert!(referee.branch(1));
    assert_eq!(referee.mover(), Some(Side::Black));
}

#[test]
fn a_prescribed_opening_replays_without_claiming_player_choices() {
    let initial = OthelloState::INITIAL;
    let mut opening = openings("f5d6c3d3c4f4").unwrap().pop().unwrap();
    let moves = opening.plies.iter().map(|p| p.mv).collect::<Vec<_>>();
    let anonymous = GameRecord::from_moves(initial, &moves).unwrap();
    assert_eq!(opening.plies, anonymous.plies);
    assert!(anonymous.decisions().count() > 0);
    assert_eq!(opening.decisions().count(), 0);
    let n = opening.opening_len();
    assert_eq!(n, moves.len());
    let legal = opening.last_position().legal_mask();
    assert!(legal.count_ones() > 1);
    assert!(opening.push(Ply::bare(Move(legal.trailing_zeros() as u8))));
    assert_eq!(opening.decisions().map(|(i, _)| i).collect::<Vec<_>>(), [n]);
    let mut data = Vec::new();
    write_header(&mut data, "");
    write_game(&mut data, &opening);
    let restored = read(&data).unwrap().1.pop().unwrap();
    assert_eq!(restored, opening);
    let mut referee = Referee::new(restored, TimeControl::default());
    assert!(!referee.branch(n - 1));
    assert!(referee.branch(n));
    assert_eq!(referee.record().last_position(), anonymous.last_position());
    // Prescribed moves form a prefix, with no times or evaluations attached.
    let middle = data.len() - 5;
    let flag = data[middle];
    data[middle] = 0;
    assert!(read(&data).is_err());
    data[middle] = flag | 1;
    assert!(read(&data).is_err());
}

#[test]
fn a_series_pairs_openings_and_scores_from_a_view() {
    let lines = openings("f5d6c3d3c4f4\n\nf5f6e6f4\n").unwrap();
    assert_eq!(lines[1].plies.len(), 4);
    assert!(openings("f5f5\n").is_err());
    let paired = Series {
        openings: lines.clone(),
        paired: true,
    };
    let colours: Vec<_> = (0..paired.len()).map(|i| paired.game(i)).collect();
    assert_eq!(
        colours,
        [
            (&lines[0], true),
            (&lines[0], false),
            (&lines[1], true),
            (&lines[1], false)
        ]
    );
    let single = Series {
        openings: lines.clone(),
        paired: false,
    };
    assert_eq!(single.game(1), (&lines[1], false));

    let win = |discs| GameScore {
        points: f64::from(i32::signum(discs) + 1) / 2.0,
        discs: Some(discs),
    };
    let forfeit = GameScore {
        points: 0.0,
        discs: None,
    };
    let standing = Standing {
        games: vec![win(10), win(-4), win(0), forfeit],
    };
    let halfway = Standing {
        games: vec![win(10)],
    };
    assert_eq!(halfway.sample(&paired), Sample::default());
    assert_eq!(halfway.sample(&single).loss_lower, None);
    assert_eq!(
        (standing.wins(), standing.draws(), standing.losses()),
        (1, 1, 2)
    );
    let sample = standing.sample(&paired);
    assert_eq!(sample.points, [0.5, 0.25]);
    assert_eq!(sample.margins, [3.0]);
    assert_eq!(sample.loss_lower, Some([0, 6]));
    let balanced = Standing {
        games: vec![win(10), win(-4), win(-8), win(2)],
    };
    let sample = balanced.sample(&paired);
    assert_eq!(sample.margins, [3.0, -3.0]);
    assert_eq!(sample.loss_lower, Some([6, 6]));
    let no_board = Standing {
        games: vec![win(12), forfeit],
    };
    assert_eq!(no_board.sample(&paired).loss_lower, None);
    let same = Standing {
        games: vec![win(8), win(-8)],
    };
    assert_eq!(same.sample(&paired).loss_lower, Some([0, 0]));
}

#[test]
fn a_forfeit_survives_a_file_but_not_a_fresh_line() {
    let control = TimeControl {
        per_move: Some(Duration::from_millis(50)),
        ..Default::default()
    };
    let start = GameRecord::new(OthelloState::INITIAL);
    let mut bytes = Vec::new();
    write_header(&mut bytes, "test");
    let mut outcomes = vec![Outcome::seat_failure(
        start.clone(),
        Side::White,
        "启动失败".into(),
    )];
    for (reply, ms, fault) in [
        (Ok(Reply::bare(Move(0))), 50, Fault::Illegal { mv: Move(0) }),
        (Ok(Reply::bare(Move(0))), 51, Fault::Timeout),
        (
            Err("closed".into()),
            18,
            Fault::SeatFailure {
                reason: "closed".into(),
            },
        ),
        (
            Ok(Reply::bare(Move(255))),
            18,
            Fault::SeatFailure {
                reason: "invalid reply".into(),
            },
        ),
        (
            Ok(Reply {
                value: Some(6401),
                ..Reply::bare(Move::parse("d3").unwrap())
            }),
            1,
            Fault::SeatFailure {
                reason: "invalid reply".into(),
            },
        ),
    ] {
        let mut judge = Referee::new(start.clone(), control);
        judge.submit(reply, Duration::from_millis(ms));
        assert_eq!(judge.record().forfeit().unwrap().cause, fault);
        outcomes.push(judge.outcome().unwrap());
    }
    for out in &outcomes {
        write_game(&mut bytes, &out.record);
        assert_eq!(out.score(true).discs, None);
    }
    let (_, restored) = read(&bytes).unwrap();
    assert_eq!(restored.len(), outcomes.len());
    for (mut game, out) in restored.into_iter().zip(outcomes) {
        assert!(!game.push(Ply::bare(Move::parse("d3").unwrap())));
        let mut judge = Referee::new(game, control);
        assert_eq!(judge.outcome().unwrap(), out);
        assert!(judge.branch(0));
        assert_eq!(judge.record(), &start);
        assert!(judge.outcome().is_none());
        assert_eq!(judge.mover(), Some(Side::Black));
    }
}

#[test]
fn impossible_or_truncated_rulings_never_become_moves() {
    let mut judge = Referee::new(
        GameRecord::new(OthelloState::INITIAL),
        TimeControl::default(),
    );
    judge.submit(Ok(Reply::bare(Move::PASS)), Duration::ZERO);
    let mut bytes = Vec::new();
    write_header(&mut bytes, "");
    let header = bytes.len();
    write_game(&mut bytes, judge.record());
    for n in header + 1..bytes.len() {
        assert!(read(&bytes[..n]).is_err());
    }
    for (offset, value) in [
        (16, 8),
        (18, 1),
        (18, 2),
        (23, 65),
        (23, Move::parse("d3").unwrap().0),
    ] {
        let mut corrupt = bytes.clone();
        corrupt[header + offset] = value;
        assert!(read(&corrupt).is_err());
    }
}
