use crate::*;
use std::sync::Arc;
use std::time::{Duration, Instant};
use wuhui::game::{Fault, Forfeit, GameRecord, Ply, Reply, TimeControl};
use wuhui::{Move, OthelloState, SearchBudget, Side, engine};

const NOVICE: Seat = Seat::Wuhui {
    level: Level::Novice,
};

fn remote() -> Seat {
    Seat::Remote {
        url: "ws://127.0.0.1:9001".into(),
    }
}

#[test]
fn each_seat_spends_only_its_own_searches() {
    let start = OthelloState::INITIAL;
    let seats = Engine::new(1, 1);
    let black = seats.think(start, SearchBudget::depth(8)).unwrap();
    let next = start.apply_move(black.reply.mv);
    let probe = |e: &Engine, state| {
        let mut row = e.think(state, SearchBudget::nodes(1)).unwrap();
        row.elapsed_ms = 0.0;
        row
    };
    assert_eq!(probe(&seats, next), probe(&Engine::new(1, 1), next));
    assert_eq!(probe(&seats, start).depth, black.depth);
    seats.reset(true, true);
    assert_eq!(probe(&seats, start), probe(&Engine::new(1, 1), start));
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
        match game.turn() {
            Turn::Human { ticket, legal, .. } => {
                game.play(ticket, Reply::bare(legal[0])).unwrap();
            }
            Turn::Engine {
                ticket,
                position,
                budget,
            } => {
                let analysis = engine.think(position, budget).unwrap();
                game.play(ticket, analysis.reply).unwrap();
            }
            Turn::Remote {
                ticket, request, ..
            } => {
                let analysis = read_reply(answer(&request), ticket).unwrap();
                game.play(ticket, analysis.reply).unwrap();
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
fn a_live_socket_has_to_speak_the_current_protocol() {
    use wuhui_protocol::{ClientMessage, EngineMessage, PROTOCOL_VERSION};
    assert!(matches!(
        serde_json::from_str(&ping()),
        Ok(ClientMessage::Ping)
    ));
    let pong = EngineMessage::Pong {
        protocol: PROTOCOL_VERSION.into(),
    };
    assert!(accepts_pong(serde_json::to_string(&pong).unwrap()));
    assert!(!accepts_pong(
        r#"{"type":"pong","protocol":"unsupported"}"#.into()
    ));
    assert!(!accepts_pong(r#"{"type":"pong"}"#.into()));
    assert!(!accepts_pong(ping()));
}

#[test]
fn a_forced_pass_survives_the_wire_with_its_own_evidence() {
    let mut engine = wuhui::Engine::new(1, 1);
    let root = pass_position().start;
    for budget in [
        wuhui::SearchBudget::time_ms(20),
        wuhui::SearchBudget::depth(2),
    ] {
        let r = engine.think(&root, budget);
        let msg = wuhui_protocol::EngineMessage::from_search_result("turn-7".into(), &r);
        let a = read_reply(serde_json::to_string(&msg).unwrap(), 7).unwrap();
        assert_eq!(a.reply.mv, Move::PASS);
        assert_eq!(a.move_evals, r.move_evals);
    }
}

#[test]
fn ranking_individual_estimates_cannot_override_a_search_decision() {
    let a = read_reply(
        serde_json::json!({
            "type":"move", "id":"turn-4", "move":"g4", "score":-600, "depth":22,
            "move_evals":[
                {"move":"g4","score":-600,"depth":22,"interval":{"lower":-6400,"upper":6400}},
                {"move":"g5","score":-500,"depth":16,"interval":{"lower":-6400,"upper":6400}}
            ]
        })
        .to_string(),
        4,
    )
    .unwrap();
    assert_eq!(a.reply.best, Some(mv("g4")));
    let other = a.higher_estimate.unwrap();
    assert_eq!((other.mv, other.fewer), (mv("g5"), 6));
}

#[test]
fn turns_follow_the_seats_until_the_game_is_over() {
    let engine = Engine::new(4, 1);
    let game = Match::new(Start::Initial, Seat::Human, NOVICE, None).unwrap();
    let Turn::Human {
        ticket,
        position,
        legal,
    } = game.turn()
    else {
        panic!("Black is human");
    };
    assert_eq!(position, OthelloState::INITIAL);
    assert_eq!(legal, ["d3", "c4", "f5", "e6"].map(mv));
    assert_eq!(game.turn(), game.turn(), "asking again changes nothing");
    assert!(game.play(ticket, Reply::bare(mv("a1"))).is_err());
    game.play(ticket, Reply::bare(mv("f5"))).unwrap();
    assert!(
        game.play(ticket, Reply::bare(mv("d3"))).is_err(),
        "a stale position is refused"
    );

    let Turn::Engine {
        ticket,
        position,
        budget,
    } = game.turn()
    else {
        panic!("White is the engine");
    };
    let record = GameRecord::from_moves(OthelloState::INITIAL, &[mv("f5")]).unwrap();
    let clocks = wuhui::game::Clocks::new(TimeControl::default());
    assert_eq!(
        budget,
        engine::budget(Level::Novice.pace(), &record, &position, &clocks)
    );
    let analysis = engine.think(position, budget).unwrap();
    assert_eq!(analysis.reply.best, Some(analysis.reply.mv));
    game.play(ticket, analysis.reply).unwrap();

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
    assert_eq!(result.forfeit, None);
    assert!(matches!(game.turn(), Turn::Over { .. }));
    assert!(game.play(ticket, Reply::bare(mv("a1"))).is_err());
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
    let Turn::Human { ticket, legal, .. } = human.turn() else {
        panic!("Black is to move after White's pass");
    };
    assert_eq!(legal, [mv("c1")]);
    assert_eq!(human.view().plies[0].mv, Move::PASS);
    human.play(ticket, Reply::bare(mv("c1"))).unwrap();
    let Turn::Over { result } = human.turn() else {
        panic!("the board is full of black");
    };
    assert_eq!(result.black_discs, Some(64));
    assert_eq!(result.black_points, 1.0);

    for seat in [NOVICE, remote()] {
        let game = Match::from_opening(pass_position(), [seat, Seat::Human], None);
        assert!(matches!(game.turn(), Turn::Over { .. }));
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
        ticket,
        position: _,
        url,
        request,
    } = game.turn()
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
    let reply = read_reply(
        format!(
            r#"{{"type":"move","id":"turn-{ticket}","move":"d3","score":-200,"certainty":"exact"}}"#
        ),
        ticket,
    )
    .unwrap();
    assert!(read_reply(r#"{"type":"move","id":"other","move":"d3"}"#.into(), ticket).is_err());
    assert!(read_reply(r#"{"type":"move","move":"d3"}"#.into(), ticket).is_err());
    assert!(
        read_reply(
            format!(r#"{{"type":"move","id":"turn-{ticket}","move":"d3","certainty":"exact"}}"#),
            ticket
        )
        .is_err()
    );
    let candidate = serde_json::json!({
        "move":"d3", "score":null, "interval":{"lower":-6400,"upper":400}
    });
    let with = |moves: serde_json::Value| {
        read_reply(
            serde_json::json!({
                "type":"move","id":format!("turn-{ticket}"),"move":"d3","move_evals":moves
            })
            .to_string(),
            ticket,
        )
    };
    let report = with(serde_json::json!([candidate])).unwrap();
    assert_eq!(report.reply.value, None);
    assert_eq!(report.move_evals[0].score, None);
    assert!(with(serde_json::json!([candidate, candidate])).is_err());
    for (lower, upper, score) in [(-6400, 399, 0), (0, -200, 0), (0, 400, 500), (200, 200, 0)] {
        assert!(
            with(serde_json::json!([{
                "move":"d3","score":score,"depth":5,"interval":{"lower":lower,"upper":upper}
            }]))
            .is_err()
        );
    }
    assert_eq!(reply.reply.value, Some(-200));
    assert!(reply.reply.exact);
    game.play(ticket, reply.reply).unwrap();
    assert!(read_reply(r#"{"type":"error","message":"busy"}"#.into(), ticket).is_err());
    assert!(read_reply(r#"{"type":"pong","protocol":"x"}"#.into(), ticket).is_err());
    assert!(read_reply("not json".into(), ticket).is_err());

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
    let Turn::Human { ticket, legal, .. } = game.turn() else {
        panic!("Black is human after an XOT opening");
    };
    game.play(ticket, Reply::bare(legal[0])).unwrap();
    assert_eq!(game.view().clocks.unwrap().running, None);
    let Turn::Remote { request, .. } = game.turn() else {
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
fn a_failed_seat_has_no_regret_for_the_opening() {
    let game = Match::new(Start::Xot { index: 0 }, remote(), Seat::Human, None).unwrap();
    let Turn::Remote { ticket, .. } = game.turn() else {
        panic!("Black starts")
    };
    game.fail(ticket).unwrap();
    let study = Study::open(game.export()).unwrap();
    assert!(!study.audit_step(Arc::new(Engine::new(1, 1))));
    let v = study.view();
    assert!(v.original.result.unwrap().forfeit.is_some());
    assert_eq!(v.opening_len as usize, xot()[0].plies.len());
    assert_eq!(v.decisions, 0);
    assert!(v.rows.is_empty());
    assert!(v.last_chance.is_none() && v.largest.is_none());
    let inside = study.act(StudyAction::Seek { at: 2 }).unwrap();
    let mv = inside.original.positions[2].legal[0].mv;
    study.act(StudyAction::Place { mv }).unwrap();
    let practice = study.practice(Seat::Human, Seat::Human).unwrap();
    assert!(practice.undo().is_err());
    let v = Study::open(practice.export()).unwrap().view();
    assert_eq!((v.opening_len, v.decisions), (3, 0));
    assert!(v.original.result.is_none());
}

#[test]
fn a_mover_past_its_limit_loses_on_time() {
    let control = TimeControl {
        per_move: Some(Duration::from_millis(1)),
        ..TimeControl::default()
    };
    let game = Match::new(Start::Initial, Seat::Human, Seat::Human, Some(control)).unwrap();
    std::thread::sleep(Duration::from_millis(20));
    let idle = game.view().clocks.unwrap();
    assert_eq!((idle.running, idle.black_ms, idle.white_ms), (None, 1, 1));
    let Turn::Human { ticket, legal, .. } = game.turn() else {
        panic!()
    };
    game.cancel();
    assert!(game.play(ticket, Reply::bare(legal[0])).is_err());
    std::thread::sleep(Duration::from_millis(20));
    let Turn::Over { result } = game.turn() else {
        panic!("Black's flag fell");
    };
    assert!(matches!(
        result.forfeit,
        Some(Forfeit {
            side: Side::Black,
            cause: Fault::Timeout,
            ..
        })
    ));
    assert_eq!((result.black_points, result.black_discs), (0.0, None));
}

#[test]
fn practice_forks_from_any_position_without_rewinding_the_record() {
    let engine = Engine::new(4, 1);
    let game = Match::new(Start::Initial, NOVICE, NOVICE, None).unwrap();
    drive(&game, &engine);
    let full = game.view();
    assert!(game.undo().is_err());
    let source = Arc::new(game);
    let book = Study::from_match(source.clone());
    book.act(StudyAction::Seek { at: 10 }).unwrap();
    let game = book.practice(NOVICE, NOVICE).unwrap();
    let cut = game.view();
    assert_eq!(
        cut.plies,
        full.plies[..10]
            .iter()
            .map(|p| Ply::bare(p.mv))
            .collect::<Vec<_>>()
    );
    assert_eq!(source.view(), full);
    assert_eq!(cut.positions, full.positions[..11]);
    assert_eq!(cut.result, None);
    // Another move at position 10 makes another game.
    game.set_seat(cut.positions[10].turn, Seat::Human).unwrap();
    let Turn::Human { ticket, legal, .. } = game.turn() else {
        panic!("the seat was changed to a human");
    };
    let other = *legal.iter().find(|&&m| m != full.plies[10].mv).unwrap();
    game.play(ticket, Reply::bare(other)).unwrap();
    assert_eq!(game.view().plies[10].mv, other);

    let study = Study::from_match(Arc::new(game));
    study.act(StudyAction::Seek { at: 10 }).unwrap();
    study.audit_step(Arc::new(engine));
    let view = study.view();
    assert_eq!((view.opening_len, view.decisions), (10, 1));
    let row = view.rows[0];
    assert_eq!((row.ply, row.played), (10, other));
    assert!(study.act(StudyAction::Seek { at: 12 }).is_err());
}

#[test]
fn games_files_round_trip_through_the_kernel() {
    let engine = Engine::new(4, 1);
    let game = Match::new(Start::Xot { index: 0 }, NOVICE, Seat::Human, None).unwrap();
    drive(&game, &engine);
    let bytes = game.export();
    let study = Study::open(bytes.clone()).unwrap();
    assert_eq!(study.view().count, 1);
    assert_eq!(study.view().original.plies, game.view().plies);
    let back = Match::restore(bytes.clone(), Seat::Human, Seat::Human).unwrap();
    assert_eq!(back.view().plies, game.view().plies);
    assert_eq!(back.view().positions, game.view().positions);
    assert_eq!(back.view().result, game.view().result);
    assert!(Match::restore(bytes[..bytes.len() - 1].to_vec(), Seat::Human, Seat::Human).is_err());
    assert!(Study::open(bytes[..bytes.len() - 1].to_vec()).is_err());
}

#[test]
fn a_standard_pair_is_played_and_saved_from_the_first_choice() {
    let options = series_options(None);
    assert_eq!(options.plan.opening, Opening::Standard {});
    let series = Series::new(options.plan).unwrap();
    let engine = Engine::new(1, 1);
    for leg in 0..2 {
        let before = series.view();
        assert_eq!(before.current, Some(leg));
        assert_eq!(before.seed, None);
        assert_eq!(before.assessment, Assessment::Playing);
        assert!(before.score95.is_none() && before.paired.is_none());
        assert_eq!(before.rate.is_some(), leg != 0);
        assert_eq!(before.total, 2);
        assert!(before.games.iter().all(|g| g.opening.is_empty()));
        let game = series.game();
        assert_eq!(
            game.view().positions,
            std::slice::from_ref(&options.preview)
        );
        assert!(game.view().plies.is_empty());
        assert_eq!(game.view().clocks.unwrap().running, None);
        engine.reset(true, true);
        drive(&game, &engine);
        series.next_game().unwrap();
    }
    let end = series.view();
    assert_eq!(end.assessment, Assessment::OnePair);
    assert_eq!(end.paired.unwrap().count, 1);
    assert_eq!(end.rate, Some((2 * end.wins + end.draws) as f64 / 4.));
    assert_eq!(end.score95, None);
    let book = crate::archive::Archive::read(&series.export().unwrap()).unwrap();
    assert!(book.source.ends_with(" --standard"));
    assert_eq!(book.chapters.len(), 2);
    for ch in book.chapters {
        assert_eq!(ch.game.opening_len(), 0);
        assert_eq!(ch.game.decisions().next(), Some((0, OthelloState::INITIAL)));
    }
}

#[test]
fn a_standard_start_cannot_carry_random_draw_parameters() {
    let mut value = serde_json::to_value(series_options(None).plan).unwrap();
    value["opening"]["seed"] = 0.into();
    assert!(serde_json::from_value::<SeriesPlan>(value).is_err());
}

#[test]
fn rulings_count_for_points_but_cannot_determine_strength() {
    let series = Series::new(SeriesPlan {
        opening: Opening::Xot { seed: 42, pairs: 2 },
        ..series_options(None).plan
    })
    .unwrap();
    for _ in 0..4 {
        let game = series.game();
        let Turn::Engine { ticket, .. } = game.turn() else {
            panic!()
        };
        game.fail(ticket).unwrap();
        series.next_game().unwrap();
    }
    let s = series.view();
    assert_eq!(s.rate, Some(0.5));
    assert_eq!(s.forfeits, 4);
    assert_eq!(s.assessment, Assessment::Forfeits);
    assert!(s.paired.is_none() && s.score95.is_none());
}

#[test]
fn a_series_swaps_colours_and_keeps_the_score() {
    let a = NOVICE;
    let b = Seat::Wuhui {
        level: Level::Casual,
    };
    let plan = SeriesPlan {
        opening: Opening::Xot { seed: 5, pairs: 3 },
        ..series_options(None).plan
    };
    let series = Series::new(plan).unwrap();
    let engine = Engine::new(4, 1);
    let mut a_discs = Vec::new();
    let mut game = series.game();
    for i in 0..4 {
        let view = series.view();
        assert_eq!(view.current, Some(i));
        assert_eq!(view.games.len(), if i < 2 { 2 } else { 4 });
        assert_eq!(view.total, if i < 3 { 6 } else { 4 });
        if i == 2 {
            let records = series.export().unwrap();
            assert!(
                crate::archive::Archive::read(&records)
                    .unwrap()
                    .source
                    .ends_with(" --schedule 5")
            );
            series.finish_pair();
            assert_eq!(series.view().total, 4);
            assert_eq!(series.view().games, view.games);
            assert_eq!(series.export().unwrap(), records);
            assert!(std::sync::Arc::ptr_eq(&series.game(), &game));
        }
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
        let opening = &xot()[wuhui::game::opening_order(xot().len(), 5)
            .nth(i as usize / 2)
            .unwrap()];
        assert_eq!(seats.plies, opening.plies);
        engine.reset(true, true);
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
    assert_eq!(view.assessment, Assessment::Stopped);
    assert_eq!(view.score95, None);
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
    let paired = view.paired.unwrap();
    assert_eq!(paired.count, 2);
    assert_eq!(paired.margin, (pairs[0] + pairs[1]) / 2.0);
    assert_eq!(
        paired.b_min as i64 - paired.a_min as i64,
        i64::from(a_discs.iter().sum::<i32>())
    );
}

#[test]
fn the_plan_defines_both_the_schedule_and_the_clock() {
    let SeriesOptions {
        plan,
        preview,
        openings,
        max_seconds,
    } = series_options(Some(0));
    let first_game = Series::new(plan.clone()).unwrap().game().view();
    assert_eq!(first_game.positions.last(), Some(&preview));
    assert_eq!(first_game.black, plan.a);
    assert_eq!(first_game.white, plan.b);
    assert_eq!(plan.opening, Opening::Xot { seed: 0, pairs: 1 });
    assert_eq!(plan.seconds, 2);
    let unique: std::collections::HashSet<_> = xot()
        .iter()
        .map(|line| line.last_position().canonical())
        .collect();
    assert_eq!(unique.len(), openings as usize);
    for (pairs, seconds) in [
        (0, 1),
        (openings + 1, 1),
        (u32::MAX, 1),
        (1, 0),
        (1, max_seconds + 1),
    ] {
        assert!(
            Series::new(SeriesPlan {
                opening: Opening::Xot { seed: 0, pairs },
                seconds,
                ..plan.clone()
            })
            .is_err()
        );
    }
    let last = Series::new(SeriesPlan {
        opening: Opening::Xot {
            seed: u32::MAX,
            pairs: openings,
        },
        seconds: max_seconds,
        ..plan
    })
    .unwrap();
    assert_eq!(last.view().games.len(), 2);
    assert_eq!(last.view().total, openings * 2);
    assert_eq!(last.view().seed, Some(u32::MAX));
    assert_eq!(
        last.game().view().positions.last(),
        Some(&series_options(Some(u32::MAX)).preview)
    );
    assert_eq!(last.game().view().clocks.unwrap().running, None);
    assert!(matches!(last.game().turn(), Turn::Engine { .. }));
    let clocks = last.game().view().clocks.unwrap();
    let limit = u64::from(max_seconds) * 1_000;
    assert_eq!(clocks.running, Some(Side::Black));
    assert_eq!(clocks.white_ms, limit);
    assert!(clocks.black_ms <= limit);
    assert_eq!(clocks.limit_ms, Some(clocks.black_ms));
    assert_ne!(last.game().view().plies, first_game.plies);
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

#[test]
fn authority_does_not_follow_board_equality() {
    let g = Match::new(Start::Initial, Seat::Human, Seat::Human, None).unwrap();
    let request = || {
        let Turn::Human { ticket, .. } = g.turn() else {
            panic!()
        };
        ticket
    };
    let first = request();
    assert_eq!(first, request());
    let reply = Reply::bare(mv("d3"));
    g.play(first, reply).unwrap();
    assert_eq!(g.view().undo_at, Some(0));
    g.undo().unwrap();
    assert!(g.play(first, reply).is_err());
    let second = request();
    g.cancel();
    assert!(g.play(second, reply).is_err());
    let third = request();
    g.set_seat(Side::Black, NOVICE).unwrap();
    assert!(g.play(third, reply).is_err());
    assert_eq!(g.view().plies.len(), 0);
    let Turn::Engine { ticket, .. } = g.turn() else {
        panic!()
    };
    g.fail(ticket).unwrap();
    assert!(g.play(ticket, reply).is_err());
    let restored = Match::restore(g.export(), Seat::Human, Seat::Human).unwrap();
    let r = restored.view().result.unwrap();
    assert!(matches!(
        r.forfeit,
        Some(Forfeit {
            side: Side::Black,
            cause: Fault::SeatFailure { .. },
            ..
        })
    ));
    assert_eq!(r.black_discs, None);
}

#[test]
fn timed_competitions_have_fixed_seats_and_no_rewind() {
    let t = TimeControl {
        per_move: Some(Duration::from_secs(1)),
        ..Default::default()
    };
    let g = Match::new(Start::Initial, remote(), Seat::Human, Some(t)).unwrap();
    assert_eq!(g.view().clocks.unwrap().limit_ms, None);
    assert!(g.set_seat(Side::Black, Seat::Human).is_err());
    let Turn::Remote { ticket, .. } = g.turn() else {
        panic!()
    };
    g.play(ticket, Reply::bare(mv("a1"))).unwrap();
    let r = g.view().result.unwrap();
    assert!(matches!(
        r.forfeit,
        Some(Forfeit {
            cause: Fault::Illegal { .. },
            ..
        })
    ));
    assert!(r.black_discs.is_none());
    assert!(g.undo().is_err());
}

fn closing() -> GameRecord {
    GameRecord::from_moves(
        OthelloState::from_edax_string(
            "OOOOOXXOOOOOXXXOOOOXXXOXX-XOXXO--XOXOOX-XOXXXXXXOOOOOOXX-OO-XXXX X",
        )
        .unwrap(),
        &["b4", "a5", "a8", "h5", "d8", "h4"].map(mv),
    )
    .unwrap()
}

#[test]
fn two_futures_one_record_and_the_question_survive_reopening() {
    use StudyAction::*;
    let mut data = vec![];
    wuhui::game::write_header(&mut data, "anonymous");
    wuhui::game::write_game(&mut data, &closing());
    wuhui::game::write_game(&mut data, &pass_position());
    let s = Study::open(data).unwrap();
    let e = Arc::new(Engine::new(1, 1));
    assert_eq!(s.view().count, 2);
    assert_eq!(s.view().black, None);
    assert!(s.audit_step(e.clone()));
    let v = s.view();
    assert_eq!(v.last_chance, Some(4));
    assert_eq!(v.at, 4);
    assert_eq!(v.largest, None);
    assert_eq!(v.rows[0].regret, 1200);
    let c = v.comparison.unwrap();
    assert!(c.forces_pass);
    assert_eq!(
        (c.played_flips, c.best_flips, c.next_only),
        (4, 4, Some(mv("d8")))
    );
    s.act(Seek { at: 0 }).unwrap();
    assert!(s.audit_step(e.clone()));
    assert_eq!(s.view().rows[0].ply, 0);
    while s.audit_step(e.clone()) {}
    let v = s.view();
    assert_eq!(v.at, 0);
    assert_eq!(v.largest, Some(0));
    assert_eq!(v.previous_loss, Some(2));
    let black = &v.losses[0];
    assert_eq!(
        (
            black.side,
            black.checked,
            black.proved,
            black.mistakes,
            black.cents
        ),
        (Side::Black, 3, 3, 3, 3800)
    );
    assert!(v.rows.iter().any(|r| r.ply == 2 && r.lost_lead));
    s.act(Seek { at: 4 }).unwrap();
    assert!(s.act(Place { mv: mv("b1") }).is_err());
    assert!(s.view().draft.is_none());
    let after = s.act(Place { mv: mv("h4") }).unwrap().draft.unwrap();
    assert_eq!(after.plies.len(), 2);
    assert_eq!(after.plies[1].mv, Move::PASS);
    assert_eq!(after.positions[2].last, Some(mv("h4")));
    assert_eq!(
        after.positions[0]
            .legal
            .iter()
            .map(|p| p.flips)
            .collect::<Vec<_>>(),
        [4, 4]
    );
    assert_eq!(after.positions.last().unwrap().turn, Side::Black);
    assert!(s.act(Undo).unwrap().draft.unwrap().plies.is_empty());
    s.act(Place { mv: mv("h4") }).unwrap();
    let resumed = Study::open(s.export()).unwrap();
    let changed = s.act(Seek { at: 0 }).unwrap();
    assert_eq!(changed.at, 0);
    assert!(changed.draft.is_none());
    assert_eq!(changed.saved[0].moves, [mv("h4")]);
    assert_eq!(
        s.act(Revisit { index: 0 })
            .unwrap()
            .draft
            .unwrap()
            .plies
            .len(),
        2
    );
    let v = resumed.act(Place { mv: mv("d8") }).unwrap();
    assert_eq!(v.original.result.unwrap().black_discs, Some(-6));
    assert_eq!(v.draft.unwrap().result.unwrap().black_discs, Some(6));
    let back = resumed.act(Keep).unwrap();
    assert_eq!(
        (back.at, back.draft.is_none(), back.saved.len()),
        (4, true, 1)
    );
    assert_eq!(wuhui::game::read(&resumed.export()).unwrap().1.len(), 2);
    resumed.act(Select { index: 1 }).unwrap();
    let copied = Study::open(resumed.export()).unwrap();
    assert_eq!(copied.view().index, 1);
    assert!(copied.act(Select { index: 2 }).is_err());
    copied.act(Select { index: 0 }).unwrap();
    assert_eq!(
        copied
            .act(Revisit { index: 0 })
            .unwrap()
            .draft
            .unwrap()
            .result
            .unwrap()
            .black_discs,
        Some(6)
    );
    assert_eq!(copied.act(Return).unwrap().at, 4);
    assert_eq!(copied.view().original.plies, closing().plies);
}

#[test]
fn attribution_is_historical_not_a_network_capability() {
    let m = Match::new(Start::Initial, remote(), NOVICE, None).unwrap();
    let Turn::Remote { ticket, .. } = m.turn() else {
        panic!()
    };
    m.play(ticket, Reply::bare(mv("d3"))).unwrap();
    m.set_seat(Side::Black, Seat::Human).unwrap();
    let data = m.export();
    assert!(!String::from_utf8_lossy(&data).contains("127.0.0.1"));
    let v = Study::open(data).unwrap().view();
    assert_eq!(v.black, Some(Player::Remote));
    assert!(v.white.is_none());
}
