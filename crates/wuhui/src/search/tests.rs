//! The whole search against an independent minimax reference on random Othello positions:
//! every window, one and four threads, warm and interrupted tables.

use super::tt::SEL_FULL_WIDTH;
use super::*;
use crate::board::Side;
use crate::model::MODEL;
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};

/// Plain fail-hard alpha-beta in discs: the reference every test compares against.
pub(super) fn minimax(s: &OthelloState, mut alpha: i32, beta: i32) -> i32 {
    let mut mask = s.legal_mask();
    if mask == 0 {
        if s.is_terminal() {
            let (me, opp) = s.me_opp();
            return final_score_centi(me, opp) / 100;
        }
        return -minimax(&s.apply_move(Move::PASS), -beta, -alpha);
    }
    while mask != 0 {
        let sq = mask.trailing_zeros() as u8;
        mask &= mask - 1;
        let v = -minimax(&s.apply_move(Move(sq)), -beta, -alpha);
        if v >= beta {
            return beta;
        }
        alpha = alpha.max(v);
    }
    alpha
}

/// Exact value of `s` in centi-discs for the side to move.
pub(crate) fn exact_value(s: &OthelloState) -> Score {
    minimax(s, -64, 64) * 100
}

/// Exact value for any size: minimax up to 12 empties, beyond that the endgame solver on a
/// fresh table (itself checked against minimax up to 13 empties in `exact`).
fn true_value(s: &OthelloState, eval: &Model) -> Score {
    if s.empty_count() <= 12 {
        return exact_value(s);
    }
    let tt = TranspositionTable::with_capacity(1 << 16);
    exact::Solver {
        global_tt: &tt,
        local: &mut None,
        eval,
    }
    .solve(s, -MAX_SCORE, MAX_SCORE, &mut 0u64, &mut |_| false)
    .expect("unlimited search")
}

/// A random non-terminal position with exactly `empties` empty squares.
pub(crate) fn random_position(rng: &mut StdRng, empties: u32) -> OthelloState {
    'retry: loop {
        let mut s = OthelloState::INITIAL;
        while s.empty_count() > empties {
            let mask = s.legal_mask();
            if mask == 0 {
                if s.is_terminal() {
                    continue 'retry;
                }
                s = s.apply_move(Move::PASS);
                continue;
            }
            let n = mask.count_ones();
            let mut m = mask;
            for _ in 0..rng.gen_range(0..n) {
                m &= m - 1;
            }
            s = s.apply_move(Move(m.trailing_zeros() as u8));
        }
        if !s.is_terminal() {
            return s;
        }
    }
}

#[test]
fn a_proved_upper_bound_is_not_a_second_winning_move() {
    // White can secure +4 on H4. H5 lets Black play H4, pass, D8 and win by six.
    let pos = OthelloState::from_edax_string(
        "OOOOOXXOOOOOXXXOOOOXXXOXOOXOXXO-OOOOOOX-OOXXXXXXOXOOOOXXXOO-XXXX O",
    )
    .unwrap();
    let mut e = crate::Engine::new(1, 1);
    let budget = SearchBudget::depth(3).with_pruning(Pruning::Full);
    let best = e.think(&pos, budget);
    assert_eq!(
        (best.best_action, best.score, best.certainty()),
        (Move(31), 400, Certainty::Exact)
    );
    let probe = best
        .move_evals
        .iter()
        .find(|ev| ev.action == Move(39))
        .unwrap();
    assert_eq!(
        (probe.score, probe.interval),
        (None, Certainty::Upper.interval(400))
    );
    let warm = e.think(&pos, budget);
    assert_eq!(warm.move_evals.len(), 1);
    let all = e.think(&pos, budget.with_analysis());
    let h5 = all
        .move_evals
        .iter()
        .find(|ev| ev.action == Move(39))
        .unwrap();
    assert_eq!(
        (h5.score, h5.interval),
        (Some(-600), Certainty::Exact.interval(-600))
    );
}

#[test]
fn every_published_candidate_contains_its_minimax_value() {
    let mut rng = StdRng::seed_from_u64(0xe71d_3ace);
    for threads in [1, 4] {
        let mut e = crate::Engine::new(1, threads);
        for n in 0..90 {
            let state = random_position(&mut rng, 2 + n % 8);
            let mut moves = [Move::PASS; 64];
            let count = legal_moves(&state, &mut moves);
            let full = SearchBudget::depth(64);
            for budget in [
                SearchBudget::nodes(10).with_analysis(),
                full,
                full.with_analysis(),
            ] {
                let r = e.think(&state, budget);
                if budget.limit.nodes().is_none() && budget.analyze_all_moves {
                    assert_eq!(r.move_evals.len(), count);
                    assert!(r.move_evals.iter().all(|m| m.interval.exact()), "{r:?}");
                }
                for ev in r.move_evals {
                    let actual = -exact_value(&state.apply_move(ev.action));
                    let interval = ev.interval;
                    assert!(ev.valid());
                    assert!(
                        (interval.lower..=interval.upper).contains(&actual),
                        "{} {ev:?} vs {actual}",
                        state.to_edax_string()
                    );
                }
            }
        }
    }
}

#[test]
fn a_deeper_challenge_can_change_the_recommendation_without_finishing_the_round() {
    let p = OthelloState::from_edax_string(
        "-OOOO---X-OX-X--XOOOX---XOOXO--XXOXOOOXOXOOXOXXO-OOOOOOOOOOOOOOO X",
    )
    .unwrap();
    let r = crate::Engine::new(2, 1).think(&p, SearchBudget::nodes(256));
    assert_eq!(r.depth, 2);
    assert_eq!(r.certainty(), Certainty::Heuristic);
    assert_eq!(r.pv.first(), Some(&r.best_action));
    assert_eq!(r.best_action, Move::parse("f4").unwrap());
    assert!(
        r.move_evals
            .iter()
            .any(|v| v.action == r.best_action && v.score.is_some() && !v.interval.exact())
    );
}

#[test]
fn zero_completed_iterations_report_the_static_root_without_fictitious_move_values() {
    let mut rng = StdRng::seed_from_u64(57);
    let mut engine = crate::Engine::new(1, 1);
    let mut saw_nonzero = false;
    let mut saw_partial = false;
    for empties in [4, 6, 9, 24, 34, 38] {
        let state = random_position(&mut rng, empties);
        let expected = engine.evaluate(&state).1;
        for cap in [0, 1, 2, 4, 8, 16, 32, 64] {
            engine.clear();
            let r = engine.think(&state, SearchBudget::nodes(cap).with_analysis());
            if cap == 0 {
                assert!(r.move_evals.is_empty());
            }
            if r.depth == 0 {
                let lower = r
                    .move_evals
                    .iter()
                    .map(|m| m.interval.lower)
                    .max()
                    .unwrap_or(-MAX_SCORE);
                assert_eq!(r.score, expected.max(lower));
                assert!(r.pv.is_empty());
                assert_eq!(r.certainty(), Certainty::Heuristic);
                saw_nonzero |= r.score != 0;
                saw_partial |= !r.move_evals.is_empty();
            }
        }
    }
    assert!(saw_nonzero && saw_partial);
}

#[test]
fn one_ceiling_covers_workers_shallow_evaluation_and_the_last_empty() {
    let mut rng = StdRng::seed_from_u64(0xc0_57);
    for empties in [1, 2, 4, 6, 7, 9, 10, 12, 16, 30, 60] {
        let state = random_position(&mut rng, empties);
        for threads in [1, 4] {
            let mut e = crate::Engine::new(1, threads);
            for cap in [0, 1, 2, 3, 5, 16, 255, 2048, 4400, 8800] {
                for budget in [
                    SearchBudget::nodes(cap),
                    SearchBudget::nodes(cap).with_analysis(),
                ] {
                    let r = e.think(&state, budget);
                    assert!(
                        r.nodes <= cap && state.is_legal(r.best_action),
                        "{empties} {threads}T {cap}: {r:?}"
                    );
                    if r.certainty() == Certainty::Exact && empties <= 10 {
                        assert_eq!(r.score, exact_value(&state));
                    }
                }
            }
        }
    }
}

#[test]
fn a_new_game_has_no_memory_of_earlier_searches() {
    let mut rng = StdRng::seed_from_u64(84);
    for empties in [7, 9, 11, 13] {
        let state = random_position(&mut rng, empties);
        let search = |engine: &mut crate::Engine| {
            let r = engine.think(&state, SearchBudget::depth(64));
            (r.best_action, r.score, r.nodes, r.pv, r.move_evals)
        };
        let mut engine = crate::Engine::new(1, 1);
        let cold = search(&mut engine);
        assert_eq!(cold, search(&mut crate::Engine::new(1, 1)));
        engine.clear();
        assert_eq!(cold, search(&mut engine));
    }
}

/// An evaluation that knows nothing: ordering and pruning lose every hint, soundness must not.
pub(super) fn zero_eval() -> &'static Model {
    Model::zero()
}

/// One exact-pass node search of `s` at full depth, on `threads` threads sharing the table.
fn probe(
    search: &mut Search,
    s: &OthelloState,
    alpha: Score,
    beta: Score,
    threads: usize,
    eval: &Model,
) -> (Score, bool) {
    search.killers = [[None; 2]; MAX_PLY];
    search.nodes = 0;
    search.aborted = false;
    search.max_nodes = None;
    search.max_time_ms = None;
    search.mpc_level = 0;
    search.coverage = Coverage::Solve;
    let depth = s.empty_count() as u8;
    let (r, _) = search.with_workers(threads, None, eval, |sr| {
        sr.negamax(s, depth, alpha, beta, 1, eval)
    });
    search.coverage = Coverage::Full;
    r
}

fn assert_bound(sc: Score, exact: bool, v: Score, alpha: Score, beta: Score, what: &str) {
    assert!(exact, "{what}: exact pass returned a heuristic score");
    if sc <= alpha {
        assert!(
            v <= sc,
            "{what}: fail-low {sc} below value {v} in ({alpha},{beta})"
        );
    } else if sc >= beta {
        assert!(
            v >= sc,
            "{what}: fail-high {sc} above value {v} in ({alpha},{beta})"
        );
    } else {
        assert_eq!(sc, v, "{what}: inside ({alpha},{beta})");
    }
}

fn random_window(rng: &mut StdRng, v: Score) -> (Score, Score) {
    let alpha = if rng.gen_bool(0.5) {
        v + rng.gen_range(-700..=600)
    } else {
        rng.gen_range(-6500..=6400)
    };
    let width = [1, 2, 100, 101, 200, rng.gen_range(1..3000)][rng.gen_range(0..6)];
    (alpha, alpha + width)
}

/// Prime the table the way real play does: shallow selective searches, then an exact search cut
/// off at a random node budget.
fn warm(search: &mut Search, s: &OthelloState, threads: usize, eval: &Model, rng: &mut StdRng) {
    let _ = search.search_parallel(s, SearchBudget::depth(rng.gen_range(2..=7)), eval, threads);
    let budget = SearchBudget::nodes(rng.gen_range(50..20_000));
    let _ = search.search_parallel(s, budget, eval, threads);
}

/// Search on every kind of window (wide, null, even-disc, off-grid centi-disc edges), cold and
/// warm, one and four threads: a result inside the window is the value, a result at an edge is
/// a bound on that side. Thirteen to sixteen empties keep the recursion (ETC, splits) above the
/// exact handoff.
#[test]
fn search_returns_sound_fail_soft_bounds_against_minimax() {
    let eval: &Model = &MODEL;
    let mut rng = StdRng::seed_from_u64(0x5ea2_c400);
    for threads in [1usize, 4] {
        for i in 0..64 {
            let e = [6, 8, 10, 12, 13, 14, 15, 16][i % 8];
            let s = random_position(&mut rng, e);
            let v = true_value(&s, eval);
            let mut search = Search::new(4);
            if i % 2 == 1 {
                warm(&mut search, &s, threads, eval, &mut rng);
            }
            let (sc, ex) = probe(&mut search, &s, -MAX_SCORE, MAX_SCORE, threads, eval);
            assert_bound(
                sc,
                ex,
                v,
                -MAX_SCORE,
                MAX_SCORE,
                &format!("full e={e} {threads}T"),
            );
            for _ in 0..8 {
                let (alpha, beta) = random_window(&mut rng, v);
                let (sc, ex) = probe(&mut search, &s, alpha, beta, threads, eval);
                assert_bound(sc, ex, v, alpha, beta, &format!("e={e} {threads}T"));
            }
            let r = search.search_parallel(&s, SearchBudget::depth(e as u8), eval, threads);
            assert_eq!(
                (r.certainty(), r.score),
                (Certainty::Exact, v),
                "root search e={e} {threads}T"
            );
            assert_eq!(
                -true_value(&s.apply_move(r.best_action), eval),
                v,
                "witness e={e} {threads}T"
            );
        }
    }
}

/// Searches interrupted at random node budgets, with and without Multi-ProbCut, one and four
/// threads, leave only sound proofs: every result and every root or child table entry marked
/// exact, or searched full width to the end of the game, contains the true value.
#[test]
fn interrupted_searches_leave_only_sound_exact_bounds() {
    let eval: &Model = &MODEL;
    let mut rng = StdRng::seed_from_u64(0x7e57_ab07);
    for threads in [1usize, 4] {
        for i in 0..28 {
            let e = 10 + (i % 7) as u32;
            let s = random_position(&mut rng, e);
            let v = true_value(&s, eval);
            let mut buf = [Move::PASS; 64];
            let n = legal_moves(&s, &mut buf);
            let children: Vec<(OthelloState, Score)> = buf[..n]
                .iter()
                .map(|&m| {
                    let c = s.apply_move(m);
                    (c, true_value(&c, eval))
                })
                .collect();
            let mut search = Search::new(4);
            for round in 0..4 {
                let pruning = if rng.gen_bool(0.5) {
                    Pruning::Adaptive
                } else {
                    Pruning::Full
                };
                let cap = rng.gen_range(20..40_000);
                let budget = SearchBudget::nodes(cap).with_pruning(pruning);
                let r = search.search_parallel(&s, budget, eval, threads);
                let what = format!("e={e} {threads}T round {round}");
                assert!(r.nodes <= cap, "{what}: overspent {}", r.nodes);
                if r.certainty() == Certainty::Exact {
                    assert_eq!(r.score, v, "{what}: exact result");
                }
                // A full-width search to the end of the game is a proof whatever its flag says.
                for (pos, value) in std::iter::once((s, v)).chain(children.iter().copied()) {
                    if let Some(t) = search.tt.probe(pos.hash())
                        && (t.certainty == Certainty::Exact
                            || (t.selectivity >= SEL_FULL_WIDTH
                                && t.depth as u32 >= pos.empty_count()))
                    {
                        assert!(
                            t.lower <= value && value <= t.upper,
                            "{what}: [{}, {}] excludes {value}",
                            t.lower,
                            t.upper
                        );
                    }
                }
            }
        }
    }
}

/// Heuristic entries stored at the exact selectivity level, with wrong bounds on the root and
/// on every child, never answer an exact search.
#[test]
fn exact_search_ignores_heuristic_entries_at_exact_selectivity() {
    let eval: &Model = &MODEL;
    let mut rng = StdRng::seed_from_u64(0x5e1e_c700);
    for i in 0..20 {
        let e = 12 + (i % 5) as u32;
        let s = random_position(&mut rng, e);
        let v = true_value(&s, eval);
        let mut search = Search::new(4);
        let lie = |sc: Score| {
            if sc < MAX_SCORE {
                ((sc + 1000).min(MAX_SCORE), Bound::Lower)
            } else {
                (sc - 1000, Bound::Upper)
            }
        };
        let mut buf = [Move::PASS; 64];
        let n = legal_moves(&s, &mut buf);
        for &m in &buf[..n] {
            let c = s.apply_move(m);
            let (sc, b) = lie(true_value(&c, eval));
            search.tt.store(
                c.hash(),
                None,
                sc,
                e as u8,
                b,
                Certainty::Heuristic,
                SEL_EXACT,
                2,
            );
        }
        let (sc, b) = lie(v);
        search.tt.store(
            s.hash(),
            None,
            sc,
            e as u8,
            b,
            Certainty::Heuristic,
            SEL_EXACT,
            2,
        );
        for threads in [1usize, 4] {
            let (sc, ex) = probe(&mut search, &s, -MAX_SCORE, MAX_SCORE, threads, eval);
            assert_bound(
                sc,
                ex,
                v,
                -MAX_SCORE,
                MAX_SCORE,
                &format!("full e={e} {threads}T"),
            );
            let (alpha, beta) = (v - 1, v);
            let (sc, ex) = probe(&mut search, &s, alpha, beta, threads, eval);
            assert_bound(sc, ex, v, alpha, beta, &format!("null e={e} {threads}T"));
        }
    }
}

fn parse_pos(board: &str, turn: Side) -> OthelloState {
    let (mut black, mut white) = (0u64, 0u64);
    for (i, ch) in board.chars().enumerate() {
        match ch {
            'X' => black |= 1u64 << i,
            'O' => white |= 1u64 << i,
            _ => {}
        }
    }
    OthelloState { black, white, turn }
}

#[test]
fn ybwc_warm_interrupt_and_etc_envelope_regressions() {
    let eval: &Model = &MODEL;

    // 1. Warm, interrupt at 500 nodes, then the full and the cached search on two 14-empty
    //    witness/abort cases.
    let cases: [(&str, Score, &[&str]); 2] = [
        (
            "---OOX--O-OOO---OOOXOXX-OXXXOOXXOXXXXOO-OXXXOOOOOXXXXOX-OXOOOO--",
            0,
            &["f2", "h5"],
        ),
        (
            "--OOOOO-X-OOOO--XXXXOOOOXXXOXOXX-XOXXOO-OXXXXOOO-XXOOO---XOOOO--",
            -200,
            &["h5"],
        ),
    ];
    for (board, exp_score, opt_moves) in cases {
        let pos = parse_pos(board, Side::Black);
        for threads in [1usize, 4, 8] {
            for _ in 0..4 {
                let mut ab = Search::new(8);
                for prime in [
                    SearchBudget::depth(4),
                    SearchBudget::depth(7),
                    SearchBudget::nodes(500),
                ] {
                    let _ =
                        ab.search_parallel(&pos, prime.with_pruning(Pruning::Full), eval, threads);
                }
                for (what, budget) in [
                    ("full", SearchBudget::depth(14)),
                    ("cached", SearchBudget::depth(2)),
                ] {
                    let r =
                        ab.search_parallel(&pos, budget.with_pruning(Pruning::Full), eval, threads);
                    assert_eq!(
                        r.certainty(),
                        Certainty::Exact,
                        "{what} not exact ({threads}T)"
                    );
                    assert_eq!(r.score, exp_score, "{what} score ({threads}T)");
                    assert!(
                        opt_moves.contains(&r.best_action.to_string().as_str()),
                        "{what} witness ({threads}T): {}",
                        r.best_action
                    );
                }
            }
        }
    }

    // 2. ETC upper-bound envelope on a 14-empty board (exact +24, unique a8).
    let pos90 = parse_pos(
        "-XX-OO--O-XX-OOOOOOXXXXXOOOOXX---OXXOXO-XOOXOOXOO-OOXXXX-XXXXX--",
        Side::Black,
    );
    let child_a8 = pos90.apply_move(Move::parse("a8").unwrap());
    let mut ab_child = Search::new(16);
    let rc = ab_child.search_parallel(
        &child_a8,
        SearchBudget::depth(13).with_pruning(Pruning::Full),
        eval,
        4,
    );
    assert_eq!(
        (rc.certainty(), rc.score, rc.best_action.to_string()),
        (Certainty::Exact, -2400, "d1".to_string())
    );
    for threads in [4usize, 8] {
        for _ in 0..20 {
            let mut ab = Search::new(16);
            let r = ab.search_parallel(
                &pos90,
                SearchBudget::depth(14).with_pruning(Pruning::Full),
                eval,
                threads,
            );
            assert_eq!(
                (r.certainty(), r.score, r.best_action.to_string()),
                (Certainty::Exact, 2400, "a8".to_string())
            );
        }
    }
}

/// 14-empty positions reached from XOT openings: every thread count and MPC setting proves the
/// one-thread value, and the chosen move attains it (checked by a fresh exact solve).
#[test]
fn ybwc_14e_exact_audit_matches_1t_oracle() {
    let eval: &Model = &MODEL;
    let xot = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bench/xot.txt"),
    )
    .expect("read XOT openings");
    let mut rng = StdRng::seed_from_u64(0x14E0_2026);
    let mut boards = Vec::new();
    for line in xot.lines().take(96) {
        let line = line.trim();
        let mut s = (0..line.len())
            .step_by(2)
            .fold(OthelloState::INITIAL, |s, i| {
                s.apply_move(Move::parse(&line[i..i + 2]).expect("XOT move"))
            });
        let mut buf = [Move::PASS; 64];
        while s.empty_count() > 14 && !s.is_terminal() {
            let n = legal_moves(&s, &mut buf);
            s = s.apply_move(buf[rng.gen_range(0..n)]);
        }
        if s.empty_count() == 14 && !s.is_terminal() {
            boards.push(s);
        }
    }
    assert!(boards.len() >= 40);

    for (i, &pos) in boards.iter().enumerate() {
        let mut ab1 = Search::new(16);
        let r1 = ab1.search(&pos, SearchBudget::depth(14), eval);
        assert_eq!(r1.certainty(), Certainty::Exact, "1T not exact on #{i}");
        for threads in [4usize, 8] {
            for pruning in [Pruning::Adaptive, Pruning::Full] {
                let mut abp = Search::new(16);
                let rp = abp.search_parallel(
                    &pos,
                    SearchBudget::depth(14).with_pruning(pruning),
                    eval,
                    threads,
                );
                let what = format!(
                    "#{i} ({threads}T {pruning:?}) board={}",
                    pos.to_edax_string()
                );
                assert_eq!(
                    (rp.certainty(), rp.score),
                    (Certainty::Exact, r1.score),
                    "{what}"
                );
                let child = pos.apply_move(rp.best_action);
                let mut fresh = Search::new(1);
                let (child_v, ex) = probe(&mut fresh, &child, -MAX_SCORE, MAX_SCORE, 1, eval);
                assert!(ex);
                assert_eq!(-child_v, r1.score, "witness {} of {what}", rp.best_action);
            }
        }
    }
}
