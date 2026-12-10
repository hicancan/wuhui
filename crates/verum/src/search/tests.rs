//! The whole search against an independent minimax reference on random Othello positions:
//! every window, one and four threads, warm and interrupted tables.

use super::tt::SEL_FULL_WIDTH;
use super::*;
use crate::board::Side;
use crate::model::decode_pattern;
use crate::model::features::STAGE_STRIDE;
use crate::model::nnue::NnueResidual;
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
pub(super) fn exact_value(s: &OthelloState) -> Score {
    minimax(s, -64, 64) * 100
}

/// Exact value for any size: minimax up to 12 empties, beyond that the endgame solver on a
/// fresh table (itself checked against minimax up to 13 empties in `exact`).
fn true_value(s: &OthelloState, eval: &PatternEval) -> Score {
    if s.empty_count() <= 12 {
        return exact_value(s);
    }
    let (me, opp) = s.me_opp();
    let tt = TranspositionTable::with_capacity(1 << 16);
    let (mut nodes, mut aborted) = (0u64, false);
    let v = exact::solve(
        me,
        opp,
        s.turn,
        -MAX_SCORE,
        MAX_SCORE,
        &tt,
        eval,
        &mut nodes,
        &mut aborted,
        &mut |_| false,
    );
    assert!(!aborted);
    v
}

/// A random non-terminal position with exactly `empties` empty squares.
pub(super) fn random_position(rng: &mut StdRng, empties: u32) -> OthelloState {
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

/// An evaluation that knows nothing: ordering and pruning lose every hint, soundness must not.
pub(super) fn zero_eval() -> PatternEval {
    PatternEval::new(
        vec![0i16; 2 * STAGE_STRIDE],
        vec![],
        NnueResidual::zero(32, 2),
    )
}

/// The shipped weights (with their Multi-ProbCut table), or the zero evaluation without them.
fn shipped_eval() -> PatternEval {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../weights/pattern.bin");
    std::fs::read(path)
        .ok()
        .and_then(|b| decode_pattern(&b).ok())
        .unwrap_or_else(zero_eval)
}

/// One exact-pass node search of `s` at full depth, on `threads` threads sharing the table.
fn probe(
    search: &mut Search,
    s: &OthelloState,
    alpha: Score,
    beta: Score,
    threads: usize,
    eval: &PatternEval,
) -> (Score, bool) {
    search.killers = [[None; 2]; MAX_PLY];
    search.nodes = 0;
    search.aborted = false;
    search.max_nodes = None;
    search.max_time_ms = None;
    search.mpc_level = 0;
    search.use_mpc = false;
    search.mpc_t_override = None;
    search.exact_solve_pass = true;
    let depth = s.empty_count() as u8;
    let (r, _) = search.with_workers(threads, None, eval, |sr| {
        sr.negamax(s, depth, alpha, beta, 1, eval)
    });
    search.exact_solve_pass = false;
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
fn warm(
    search: &mut Search,
    s: &OthelloState,
    threads: usize,
    eval: &PatternEval,
    rng: &mut StdRng,
) {
    search.set_mpc(true);
    let _ = search.search_parallel(s, SearchBudget::depth(rng.gen_range(2..=7)), eval, threads);
    let budget = SearchBudget {
        max_nodes: Some(rng.gen_range(50..20_000)),
        ..SearchBudget::depth(64)
    };
    let _ = search.search_parallel(s, budget, eval, threads);
    search.set_mpc(rng.gen_bool(0.5));
}

/// Search on every kind of window (wide, null, even-disc, off-grid centi-disc edges), cold and
/// warm, one and four threads: a result inside the window is the value, a result at an edge is
/// a bound on that side. Thirteen to sixteen empties keep the recursion (ETC, splits) above the
/// exact handoff.
#[test]
fn search_returns_sound_fail_soft_bounds_against_minimax() {
    let eval = shipped_eval();
    let mut rng = StdRng::seed_from_u64(0x5ea2_c400);
    for threads in [1usize, 4] {
        for i in 0..64 {
            let e = [6, 8, 10, 12, 13, 14, 15, 16][i % 8];
            let s = random_position(&mut rng, e);
            let v = true_value(&s, &eval);
            let mut search = Search::new(4);
            if i % 2 == 1 {
                warm(&mut search, &s, threads, &eval, &mut rng);
            }
            let (sc, ex) = probe(&mut search, &s, -MAX_SCORE, MAX_SCORE, threads, &eval);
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
                let (sc, ex) = probe(&mut search, &s, alpha, beta, threads, &eval);
                assert_bound(sc, ex, v, alpha, beta, &format!("e={e} {threads}T"));
            }
            let r = search.search_parallel(&s, SearchBudget::depth(e as u8), &eval, threads);
            assert_eq!(
                (r.certainty, r.score),
                (Certainty::Exact, v),
                "root search e={e} {threads}T"
            );
            assert_eq!(
                -true_value(&s.apply_move(r.best_action), &eval),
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
    let eval = shipped_eval();
    let mut rng = StdRng::seed_from_u64(0x7e57_ab07);
    for threads in [1usize, 4] {
        for i in 0..28 {
            let e = 10 + (i % 7) as u32;
            let s = random_position(&mut rng, e);
            let v = true_value(&s, &eval);
            let mut buf = [Move::PASS; 64];
            let n = legal_moves(&s, &mut buf);
            let children: Vec<(OthelloState, Score)> = buf[..n]
                .iter()
                .map(|&m| {
                    let c = s.apply_move(m);
                    (c, true_value(&c, &eval))
                })
                .collect();
            let mut search = Search::new(4);
            for round in 0..4 {
                search.set_mpc(rng.gen_bool(0.5));
                let budget = SearchBudget {
                    max_nodes: Some(rng.gen_range(20..40_000)),
                    ..SearchBudget::depth(64)
                };
                let r = search.search_parallel(&s, budget, &eval, threads);
                let what = format!("e={e} {threads}T round {round}");
                if r.certainty == Certainty::Exact {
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
    let eval = shipped_eval();
    let mut rng = StdRng::seed_from_u64(0x5e1e_c700);
    for i in 0..20 {
        let e = 12 + (i % 5) as u32;
        let s = random_position(&mut rng, e);
        let v = true_value(&s, &eval);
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
            let (sc, b) = lie(true_value(&c, &eval));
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
            let (sc, ex) = probe(&mut search, &s, -MAX_SCORE, MAX_SCORE, threads, &eval);
            assert_bound(
                sc,
                ex,
                v,
                -MAX_SCORE,
                MAX_SCORE,
                &format!("full e={e} {threads}T"),
            );
            let (alpha, beta) = (v - 1, v);
            let (sc, ex) = probe(&mut search, &s, alpha, beta, threads, &eval);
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
    let eval = shipped_eval();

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
                ab.set_mpc(false);
                let _ = ab.search_parallel(&pos, SearchBudget::depth(4), &eval, threads);
                let _ = ab.search_parallel(&pos, SearchBudget::depth(7), &eval, threads);
                let interrupted = SearchBudget {
                    max_nodes: Some(500),
                    ..SearchBudget::depth(14)
                };
                let _ = ab.search_parallel(&pos, interrupted, &eval, threads);
                for (what, budget) in [
                    ("full", SearchBudget::depth(14)),
                    ("cached", SearchBudget::depth(2)),
                ] {
                    let r = ab.search_parallel(&pos, budget, &eval, threads);
                    assert_eq!(
                        r.certainty,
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
    ab_child.set_mpc(false);
    let rc = ab_child.search_parallel(&child_a8, SearchBudget::depth(13), &eval, 4);
    assert_eq!(
        (rc.certainty, rc.score, rc.best_action.to_string()),
        (Certainty::Exact, -2400, "d1".to_string())
    );
    for threads in [4usize, 8] {
        for _ in 0..20 {
            let mut ab = Search::new(16);
            ab.set_mpc(false);
            let r = ab.search_parallel(&pos90, SearchBudget::depth(14), &eval, threads);
            assert_eq!(
                (r.certainty, r.score, r.best_action.to_string()),
                (Certainty::Exact, 2400, "a8".to_string())
            );
        }
    }
}

/// 14-empty positions reached from XOT openings: every thread count and MPC setting proves the
/// one-thread value, and the chosen move attains it (checked by a fresh exact solve).
#[test]
fn ybwc_14e_exact_audit_matches_1t_oracle() {
    let eval = shipped_eval();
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
        let r1 = ab1.search(&pos, SearchBudget::depth(14), &eval);
        assert_eq!(r1.certainty, Certainty::Exact, "1T not exact on #{i}");
        for threads in [4usize, 8] {
            for mpc in [true, false] {
                let mut abp = Search::new(16);
                abp.set_mpc(mpc);
                let rp = abp.search_parallel(&pos, SearchBudget::depth(14), &eval, threads);
                let what = format!("#{i} ({threads}T mpc={mpc}) board={}", pos.to_edax_string());
                assert_eq!(
                    (rp.certainty, rp.score),
                    (Certainty::Exact, r1.score),
                    "{what}"
                );
                let child = pos.apply_move(rp.best_action);
                let mut fresh = Search::new(1);
                let (child_v, ex) = probe(&mut fresh, &child, -MAX_SCORE, MAX_SCORE, 1, &eval);
                assert!(ex);
                assert_eq!(-child_v, r1.score, "witness {} of {what}", rp.best_action);
            }
        }
    }
}
