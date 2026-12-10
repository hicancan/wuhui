use crate::*;
use std::sync::Arc;
use std::time::{Duration, Instant};
use verum::game::{End, GameRecord, Reply, TimeControl};
use verum::{Move, OthelloState, SearchBudget, Side, engine};

const NOVICE: Seat = Seat::Verum {
    level: Level::Novice,
};

fn remote() -> Seat {
    Seat::Remote {
        url: "ws://127.0.0.1:9001".into(),
    }
}

/// A remote engine that plays the first legal move the request offers.
fn answer(request: &str) -> String {
    let request: serde_json::Value = serde_json::from_str(request).unwrap();
    let mv = request["legal_moves"][0].as_str().unwrap();
    format!(r#"{{"type":"move","id":{},"move":"{mv}"}}"#, request["id"])
}

/// Play `game` to its end the way a client does: humans take their first legal move.
fn drive(game: &Match, engine: &Engine) -> GameResult {
    loop {
        match game.next() {
            Turn::Human { position, legal } => {
                game.play(position, Reply::bare(legal[0])).unwrap();
            }
            Turn::Engine { position, budget } => {
                let analysis = engine.think(position, budget).unwrap();
                game.play(position, analysis.reply).unwrap();
            }
            Turn::Remote {
                position, request, ..
            } => {
                let analysis = read_reply(answer(&request)).unwrap();
                game.play(position, analysis.reply).unwrap();
            }
            Turn::Over { result } => return result,
        }
    }
}

fn mv(name: &str) -> Move {
    Move::parse(name).unwrap()
}

/// White to move with no move, Black then has exactly one: c1, which ends the game 3-0.
fn pass_position() -> GameRecord {
    GameRecord::new(OthelloState {
        black: 1 << 0,
        white: 1 << 1,
        turn: Side::White,
    })
}

#[test]
fn turns_follow_the_seats_until_the_game_is_over() {
    let engine = Engine::new(4, 1);
    let game = Match::new(Start::Initial, Seat::Human, NOVICE, None).unwrap();
    let Turn::Human { position, legal } = game.next() else {
        panic!("Black is human");
    };
    assert_eq!(position, OthelloState::INITIAL);
    assert_eq!(legal, ["d3", "c4", "f5", "e6"].map(mv));
    assert_eq!(game.next(), game.next(), "asking again changes nothing");
    assert!(game.play(position, Reply::bare(mv("a1"))).is_err());
    game.play(position, Reply::bare(mv("f5"))).unwrap();
    assert!(
        game.play(position, Reply::bare(mv("d3"))).is_err(),
        "a stale position is refused"
    );

    let Turn::Engine { position, budget } = game.next() else {
        panic!("White is the engine");
    };
    let record = GameRecord::from_moves(OthelloState::INITIAL, &[mv("f5")]).unwrap();
    let clocks = verum::game::Clocks::new(TimeControl::default());
    assert_eq!(
        budget,
        engine::budget(Level::Novice.pace(), &record, &position, &clocks)
    );
    let analysis = engine.think(position, budget).unwrap();
    assert_eq!(analysis.reply.best, Some(analysis.reply.mv));
    game.play(position, analysis.reply).unwrap();

    let result = drive(&game, &engine);
    let view = game.view();
    let end = view.positions.last().unwrap();
    assert!(end.terminal && end.legal.is_empty());
    // Empty squares go to the winner.
    let lead = end.black_count as i32 - end.white_count as i32;
    assert_eq!(
        result.black_discs,
        Some(lead + lead.signum() * end.empties as i32)
    );
    assert_eq!(view.result, Some(result.clone()));
    assert_eq!(result.end, End::Finished);
    assert!(matches!(game.next(), Turn::Over { .. }));
    assert!(game.play(end.position, Reply::bare(mv("a1"))).is_err());
    // The engine's plies carry their values and time; the human's carry only time.
    assert!(
        view.plies
            .iter()
            .all(|p| p.time_ms.is_some() || p.mv.is_pass())
    );
    assert!(view.plies[1].value.is_some() && view.plies[0].value.is_none());
}

#[test]
fn forced_passes_are_played_and_forced_replies_only_for_non_humans() {
    let human = Match::from_opening(pass_position(), [Seat::Human, Seat::Human], None);
    let Turn::Human { position, legal } = human.next() else {
        panic!("Black is to move after White's pass");
    };
    assert_eq!(legal, [mv("c1")]);
    assert_eq!(human.view().plies[0].mv, Move::PASS);
    human.play(position, Reply::bare(mv("c1"))).unwrap();
    let Turn::Over { result } = human.next() else {
        panic!("the board is full of black");
    };
    assert_eq!(result.black_discs, Some(64));
    assert_eq!(result.black_points, 1.0);

    for seat in [NOVICE, remote()] {
        let game = Match::from_opening(pass_position(), [seat, Seat::Human], None);
        assert!(matches!(game.next(), Turn::Over { .. }));
        let plies = game.view().plies;
        assert_eq!(
            plies.iter().map(|p| p.mv).collect::<Vec<_>>(),
            [Move::PASS, mv("c1")]
        );
        assert_eq!(plies[1].value, None);
    }
}

#[test]
fn remote_seats_get_the_game_and_the_clock_share() {
    let game = Match::new(Start::Initial, remote(), Seat::Human, None).unwrap();
    let Turn::Remote {
        position,
        url,
        request,
    } = game.next()
    else {
        panic!("Black is remote");
    };
    assert_eq!(url, "ws://127.0.0.1:9001");
    let json: serde_json::Value = serde_json::from_str(&request).unwrap();
    assert_eq!(json["type"], "think");
    assert_eq!(json["moves"], serde_json::json!([]));
    assert!(
        json["budget"].is_null(),
        "untimed: the remote plays at its own pace"
    );
    let reply =
        read_reply(r#"{"type":"move","move":"d3","score":-150,"certainty":"exact"}"#.into())
            .unwrap();
    assert_eq!(reply.reply.value, Some(-150));
    assert!(reply.reply.exact);
    game.play(position, reply.reply).unwrap();
    assert!(read_reply(r#"{"type":"error","message":"busy"}"#.into()).is_err());
    assert!(read_reply(r#"{"type":"pong","protocol":"x"}"#.into()).is_err());
    assert!(read_reply("not json".into()).is_err());

    let control = TimeControl {
        game: Some(Duration::from_secs(60)),
        ..TimeControl::default()
    };
    let game = Match::new(
        Start::Xot { index: 3 },
        Seat::Human,
        remote(),
        Some(control),
    )
    .unwrap();
    let opening = &xot()[3];
    assert_eq!(game.view().plies, opening.plies);
    let Turn::Human { position, legal } = game.next() else {
        panic!("Black is human after an XOT opening");
    };
    game.play(position, Reply::bare(legal[0])).unwrap();
    let Turn::Remote { request, .. } = game.next() else {
        panic!("White is remote");
    };
    let json: serde_json::Value = serde_json::from_str(&request).unwrap();
    assert_eq!(
        json["moves"].as_array().unwrap().len(),
        opening.plies.len() + 1
    );
    assert!(json["budget"]["max_time_ms"].as_u64().unwrap() > 0);
    let clocks = game.view().clocks.unwrap();
    assert_eq!(clocks.running, Some(Side::White));
    assert!(clocks.white_ms <= 60_000 && clocks.black_ms <= 60_000);
}

#[test]
fn a_mover_past_its_limit_loses_on_time() {
    let control = TimeControl {
        per_move: Some(Duration::from_millis(1)),
        ..TimeControl::default()
    };
    let game = Match::new(Start::Initial, Seat::Human, Seat::Human, Some(control)).unwrap();
    std::thread::sleep(Duration::from_millis(20));
    let Turn::Over { result } = game.next() else {
        panic!("Black's flag fell");
    };
    assert_eq!(result.end, End::TimeForfeit { side: Side::Black });
    assert_eq!((result.black_points, result.black_discs), (0.0, None));
}

#[test]
fn branch_cuts_the_record_and_play_goes_on_from_there() {
    let engine = Engine::new(4, 1);
    let game = Match::new(Start::Initial, NOVICE, NOVICE, None).unwrap();
    drive(&game, &engine);
    let full = game.view();
    assert!(game.branch(full.plies.len() as u32 + 1).is_err());
    game.branch(10).unwrap();
    let cut = game.view();
    assert_eq!(cut.plies, full.plies[..10]);
    assert_eq!(cut.positions, full.positions[..11]);
    assert_eq!(cut.result, None);
    // Another move at position 10 makes another game.
    game.set_seat(cut.positions[10].turn, Seat::Human);
    let Turn::Human { position, legal } = game.next() else {
        panic!("the seat was changed to a human");
    };
    let other = *legal.iter().find(|&&m| m != full.plies[10].mv).unwrap();
    game.play(position, Reply::bare(other)).unwrap();
    assert_eq!(game.view().plies[10].mv, other);

    let game = Arc::new(game);
    let audit = engine
        .audit(Arc::clone(&game), 10, SearchBudget::depth(2))
        .unwrap();
    assert_eq!(audit.map(|a| (a.ply, a.played)), Some((10, other)));
    assert!(engine.audit(game, 11, SearchBudget::depth(2)).is_err());
}

#[test]
fn games_files_round_trip_through_the_kernel() {
    let engine = Engine::new(4, 1);
    let game = Match::new(Start::Xot { index: 0 }, NOVICE, Seat::Human, None).unwrap();
    drive(&game, &engine);
    let bytes = game.export();
    let info = games_info(bytes.clone()).unwrap();
    assert_eq!(info.count, 1);
    assert!(info.provenance.starts_with("verum-app "));
    let back = Match::import(bytes.clone(), 0, Seat::Human, Seat::Human, None).unwrap();
    assert_eq!(back.view().plies, game.view().plies);
    assert_eq!(back.view().positions, game.view().positions);
    assert_eq!(back.view().result, game.view().result);
    assert!(Match::import(bytes.clone(), 1, Seat::Human, Seat::Human, None).is_err());
    assert!(games_info(bytes[..bytes.len() - 1].to_vec()).is_err());
}

#[test]
fn a_series_swaps_colours_and_keeps_the_score() {
    let a = NOVICE;
    let b = Seat::Verum {
        level: Level::Casual,
    };
    let series = Series::new(a.clone(), b.clone(), 2, 5, None).unwrap();
    let engine = Engine::new(4, 1);
    let mut a_discs = Vec::new();
    let mut game = series.game();
    for i in 0..4 {
        let view = series.view();
        assert_eq!(view.current, Some(i));
        let a_black = i % 2 == 0;
        assert_eq!(view.games[i as usize].a_black, a_black);
        let seats = game.view();
        assert_eq!(
            (seats.black, seats.white),
            if a_black {
                (a.clone(), b.clone())
            } else {
                (b.clone(), a.clone())
            }
        );
        let opening = &xot()[5 + i as usize / 2];
        assert_eq!(seats.plies, opening.plies);
        engine.clear();
        let result = drive(&game, &engine);
        let discs = result.black_discs.unwrap();
        a_discs.push(if a_black { discs } else { -discs });
        match series.next_game().unwrap() {
            Some(next) => game = next,
            None => assert_eq!(i, 3),
        }
    }
    assert!(series.next_game().unwrap().is_none());
    let view = series.view();
    assert_eq!(view.current, None);
    let points = |d: i32| f64::from(d.signum() + 1) / 2.0;
    let scores: Vec<_> = view.games.iter().map(|g| g.score.unwrap()).collect();
    assert_eq!(
        scores.iter().map(|s| s.discs.unwrap()).collect::<Vec<_>>(),
        a_discs
    );
    assert_eq!(
        scores.iter().map(|s| s.points).collect::<Vec<_>>(),
        a_discs.iter().map(|&d| points(d)).collect::<Vec<_>>()
    );
    assert_eq!(
        (view.wins, view.draws, view.losses),
        (
            a_discs.iter().filter(|&&d| d > 0).count() as u32,
            a_discs.iter().filter(|&&d| d == 0).count() as u32,
            a_discs.iter().filter(|&&d| d < 0).count() as u32
        )
    );
    let pairs = [
        (a_discs[0] + a_discs[1]) as f64 / 2.0,
        (a_discs[2] + a_discs[3]) as f64 / 2.0,
    ];
    assert_eq!(view.disc_margin, Some((pairs[0] + pairs[1]) / 2.0));
    assert!(Series::new(a, b, 1, xot_count(), None).is_err());
}

#[test]
fn stop_ends_a_running_search_with_a_legal_move() {
    for threads in [1, 2] {
        let engine = Arc::new(Engine::new(16, threads));
        let thinker = {
            let engine = Arc::clone(&engine);
            std::thread::spawn(move || engine.think(OthelloState::INITIAL, SearchBudget::depth(40)))
        };
        std::thread::sleep(Duration::from_millis(200));
        let t0 = Instant::now();
        engine.stop();
        let analysis = thinker.join().unwrap().unwrap();
        assert!(t0.elapsed() < Duration::from_secs(2), "{threads} threads");
        assert!(OthelloState::INITIAL.is_legal(analysis.reply.mv));
        assert!(analysis.depth < 40);
        // A stop does not outlive the search it ended.
        let next = engine
            .think(OthelloState::INITIAL, SearchBudget::depth(3))
            .unwrap();
        assert!(next.depth >= 3, "{threads} threads: {}", next.depth);
    }
}
