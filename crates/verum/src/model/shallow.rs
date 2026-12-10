//! Depth-1 and depth-2 lazy evaluations: incremental balanced-ternary features, differential
//! linear sums and lazily derived NNUE accumulators, with exact terminal and wipeout detection.

use super::PatternEval;
use super::features::{
    BtTables, BtVec, MOB_BINS, PATTERN_TABLE_STRIDE, bt_apply_move, bt_swap_color, bt_tables,
    diff_lin, extract_bt_features,
};
use super::nnue::NnueResidual;
use super::quantize_leaf_disc;
use crate::board::{OthelloState, Score, Side, final_score_centi, flips_bb, legal_moves_bb};

impl PatternEval {
    /// Depth-1 Lazy 2-Ply Hierarchical Othello-NNUE kernel:
    /// Because NNUE is a tight residual (`std ~ 1.5d`) atop our 50-pattern GMRF, leaves whose
    /// linear score sits `>= 5.5 discs` outside `[best.max(alpha), beta]` skip `emb_bt` completely.
    /// When a contested leaf DOES require NNUE, `base_h` (`h1`) is lazily derived via a 15-row diff
    /// from the depth-2 parent `h0` (itself lazily initialized ONCE per ~40 leaves!), cutting
    /// accumulator initialization cost by 3.3x with bit-for-bit identical scores!
    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    fn eval_1_bt_nnue_cached<const H: usize>(
        &self,
        nnue: &NnueResidual,
        me: u64,
        opp: u64,
        is_black: bool,
        ply: u16,
        f: &BtVec,
        base_v: &BtVec,
        base_lin: i32,
        leaf_stage: usize,
        mut parent_h0: Option<(&BtVec, &mut [i16; H], &mut bool)>,
        alpha: Score,
        beta: Score,
        nodes: &mut u64,
        bt: &BtTables,
    ) -> (Score, bool) {
        let moves = legal_moves_bb(me, opp);
        if moves == 0 {
            if legal_moves_bb(opp, me) == 0 {
                return (final_score_centi(me, opp), true);
            }
            *nodes += 1;
            let (s, ex) = self.eval_1_bt(opp, me, !is_black, ply, f, -beta, -alpha, nodes, bt);
            return (-s, ex);
        }

        const LAZY_MARGIN: i32 = 550; // 5.5 discs (~3.5 sigma of NNUE residual!)
        let use_lazy = alpha > -6000 && beta < 6000;
        let child_is_black = !is_black;
        let w = &self.weights_bt
            [leaf_stage * PATTERN_TABLE_STRIDE..(leaf_stage + 1) * PATTERN_TABLE_STRIDE];
        let tail = &self.stage_tails[leaf_stage];
        let base_bias = tail[0] as i32;

        let mut base_h = [0i16; H];
        let mut has_base_h = false;

        const CORNERS: u64 = 0x8100_0000_0000_0081;
        let mut best = -6500;
        let mut all_exact = true;
        for mut rem in [moves & CORNERS, moves & !CORNERS] {
            while rem != 0 {
                let sq = rem.trailing_zeros() as u8;
                rem &= rem - 1;
                let fl = flips_bb(me, opp, sq);
                if fl == opp {
                    return (6400, true);
                }
                let f_child = bt_apply_move(f, is_black, sq, fl, bt);
                *nodes += 1;
                let c_me = opp ^ fl;
                let c_opp = me | (1u64 << sq) | fl;
                let my_m = legal_moves_bb(c_me, c_opp);
                let opp_m = legal_moves_bb(c_opp, c_me);
                let (s, ex) = if my_m == 0 && opp_m == 0 {
                    (final_score_centi(c_me, c_opp), true)
                } else {
                    let v_child = if child_is_black {
                        f_child
                    } else {
                        bt_swap_color(&f_child, bt)
                    };
                    let mm = (my_m.count_ones() as usize).min(MOB_BINS - 1);
                    let om = (opp_m.count_ones() as usize).min(MOB_BINS - 1);
                    let c_lin = diff_lin(base_lin, base_v, &v_child, w, bt);
                    let lin_total =
                        base_bias + c_lin + tail[1 + mm] as i32 + tail[1 + MOB_BINS + om] as i32;
                    let bound_lo = best.max(alpha);
                    if use_lazy
                        && (-lin_total >= beta + LAZY_MARGIN
                            || -lin_total <= bound_lo - LAZY_MARGIN)
                    {
                        (quantize_leaf_disc(lin_total), false)
                    } else {
                        if !has_base_h {
                            if let Some((p_v0, p_h0, p_has_h0)) = parent_h0.as_mut() {
                                if !**p_has_h0 {
                                    **p_h0 = nnue.accumulate_bt::<H>(p_v0, bt);
                                    **p_has_h0 = true;
                                }
                                base_h = nnue.diff_h_only::<H>(p_h0, p_v0, base_v, bt);
                            } else {
                                base_h = nnue.accumulate_bt::<H>(base_v, bt);
                            }
                            has_base_h = true;
                        }
                        let c_h = nnue.diff_h_only::<H>(&base_h, base_v, &v_child, bt);
                        (
                            nnue.finish_leaf_from_lin::<H>(c_h, lin_total, mm, om, leaf_stage),
                            false,
                        )
                    }
                };
                let sc = -s;
                if sc >= beta {
                    return (sc, ex);
                }
                if !ex {
                    all_exact = false;
                }
                if sc > best {
                    best = sc;
                }
            }
        }
        (best, all_exact)
    }

    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    fn eval_1_bt_nnue<const H: usize>(
        &self,
        nnue: &NnueResidual,
        me: u64,
        opp: u64,
        is_black: bool,
        ply: u16,
        f: &BtVec,
        alpha: Score,
        beta: Score,
        nodes: &mut u64,
        bt: &BtTables,
    ) -> (Score, bool) {
        let child_is_black = !is_black;
        let base_v = if child_is_black {
            *f
        } else {
            bt_swap_color(f, bt)
        };
        let leaf_stage = self.stage_for_ply(ply + 1);
        let base_lin = self.accumulate_lin_bt(leaf_stage, &base_v, bt);
        self.eval_1_bt_nnue_cached::<H>(
            nnue, me, opp, is_black, ply, f, &base_v, base_lin, leaf_stage, None, alpha, beta,
            nodes, bt,
        )
    }

    /// 2-ply Lazy Hierarchical Othello-NNUE kernel: maintains differential linear base `lin0 -> lin1`
    /// at zero NNUE cost, and lazily shares `h0` across all `depth=1` children so `h1` only pays a
    /// 15-row diff (never a 50-row full scan!) when contested leaves arise.
    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    fn eval_2_bt_nnue<const H: usize>(
        &self,
        nnue: &NnueResidual,
        me: u64,
        opp: u64,
        is_black: bool,
        ply: u16,
        f: &BtVec,
        moves: u64,
        mut alpha: Score,
        beta: Score,
        nodes: &mut u64,
        bt: &BtTables,
    ) -> (Score, bool) {
        let leaf_stage = self.stage_for_ply(ply + 2);
        let w = &self.weights_bt
            [leaf_stage * PATTERN_TABLE_STRIDE..(leaf_stage + 1) * PATTERN_TABLE_STRIDE];
        let v0 = if is_black { *f } else { bt_swap_color(f, bt) };
        let lin0 = self.accumulate_lin_bt(leaf_stage, &v0, bt);
        let mut h0 = [0i16; H];
        let mut has_h0 = false;

        const CORNERS: u64 = 0x8100_0000_0000_0081;
        let mut best = -6500;
        let mut all_exact = true;
        for mut rem in [moves & CORNERS, moves & !CORNERS] {
            while rem != 0 {
                let sq = rem.trailing_zeros() as u8;
                rem &= rem - 1;
                let fl = flips_bb(me, opp, sq);
                if fl == opp {
                    return (6400, true);
                }
                let f1 = bt_apply_move(f, is_black, sq, fl, bt);
                let v1 = if is_black { f1 } else { bt_swap_color(&f1, bt) };
                let lin1 = diff_lin(lin0, &v0, &v1, w, bt);
                *nodes += 1;
                let (s, ex) = self.eval_1_bt_nnue_cached::<H>(
                    nnue,
                    opp ^ fl,
                    me | (1u64 << sq) | fl,
                    !is_black,
                    ply + 1,
                    &f1,
                    &v1,
                    lin1,
                    leaf_stage,
                    Some((&v0, &mut h0, &mut has_h0)),
                    -beta,
                    -alpha,
                    nodes,
                    bt,
                );
                let sc = -s;
                if sc >= beta {
                    return (sc, ex);
                }
                if !ex {
                    all_exact = false;
                }
                if sc > best {
                    best = sc;
                    if sc > alpha {
                        alpha = sc;
                    }
                }
            }
        }
        (best, all_exact)
    }

    /// Depth-1 incremental AVX2 search: updates all 50 patterns in ~5 cycles per move,
    /// and updates ONLY the changed Othello-NNUE embedding rows via the AVX2 diff mask!
    #[inline]
    fn eval_1_bt(
        &self,
        me: u64,
        opp: u64,
        is_black: bool,
        ply: u16,
        f: &BtVec,
        alpha: Score,
        beta: Score,
        nodes: &mut u64,
        bt: &BtTables,
    ) -> (Score, bool) {
        let moves = legal_moves_bb(me, opp);
        if moves == 0 {
            if legal_moves_bb(opp, me) == 0 {
                return (final_score_centi(me, opp), true);
            }
            *nodes += 1;
            let (s, ex) = self.eval_1_bt(opp, me, !is_black, ply, f, -beta, -alpha, nodes, bt);
            return (-s, ex);
        }

        let nnue = &self.nnue;
        if nnue.hidden == 32 {
            self.eval_1_bt_nnue::<32>(nnue, me, opp, is_black, ply, f, alpha, beta, nodes, bt)
        } else {
            self.eval_1_bt_nnue::<64>(nnue, me, opp, is_black, ply, f, alpha, beta, nodes, bt)
        }
    }

    /// Depth-2 incremental AVX2 search: computes features ONCE, then runs incremental `eval_1_bt`!
    #[inline]
    fn eval_2_bt(
        &self,
        me: u64,
        opp: u64,
        is_black: bool,
        ply: u16,
        f: &BtVec,
        alpha: Score,
        beta: Score,
        nodes: &mut u64,
        bt: &BtTables,
    ) -> (Score, bool) {
        let moves = legal_moves_bb(me, opp);
        if moves == 0 {
            if legal_moves_bb(opp, me) == 0 {
                return (final_score_centi(me, opp), true);
            }
            *nodes += 1;
            let (s, ex) = self.eval_2_bt(opp, me, !is_black, ply, f, -beta, -alpha, nodes, bt);
            return (-s, ex);
        }

        let nnue = &self.nnue;
        if nnue.hidden == 32 {
            self.eval_2_bt_nnue::<32>(
                nnue, me, opp, is_black, ply, f, moves, alpha, beta, nodes, bt,
            )
        } else {
            self.eval_2_bt_nnue::<64>(
                nnue, me, opp, is_black, ply, f, moves, alpha, beta, nodes, bt,
            )
        }
    }
    /// Differential pure-linear depth-1 shallow move-ordering kernel: updates ONLY the ~15 changed
    /// pattern linear weights per leaf via `diff_lin_only` (3.3x fewer L3 lookups than full scan,
    /// zero NNUE gathers, bit-for-bit identical linear scores!).
    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    fn eval_1_bt_linear_cached(
        &self,
        me: u64,
        opp: u64,
        is_black: bool,
        ply: u16,
        f: &BtVec,
        base_v: &BtVec,
        base_lin: i32,
        leaf_stage: usize,
        alpha: Score,
        beta: Score,
        nodes: &mut u64,
        bt: &BtTables,
    ) -> (Score, bool) {
        let moves = legal_moves_bb(me, opp);
        if moves == 0 {
            if legal_moves_bb(opp, me) == 0 {
                return (final_score_centi(me, opp), true);
            }
            *nodes += 1;
            let (s, ex) =
                self.eval_1_bt_linear(opp, me, !is_black, ply, f, -beta, -alpha, nodes, bt);
            return (-s, ex);
        }
        let child_is_black = !is_black;
        let w = &self.weights_bt
            [leaf_stage * PATTERN_TABLE_STRIDE..(leaf_stage + 1) * PATTERN_TABLE_STRIDE];
        let tail = &self.stage_tails[leaf_stage];
        let base_bias = tail[0] as i32;

        const CORNERS: u64 = 0x8100_0000_0000_0081;
        let mut best = -6500;
        let mut all_exact = true;
        for mut rem in [moves & CORNERS, moves & !CORNERS] {
            while rem != 0 {
                let sq = rem.trailing_zeros() as u8;
                rem &= rem - 1;
                let fl = flips_bb(me, opp, sq);
                if fl == opp {
                    return (6400, true);
                }
                let f_child = bt_apply_move(f, is_black, sq, fl, bt);
                *nodes += 1;
                let c_me = opp ^ fl;
                let c_opp = me | (1u64 << sq) | fl;
                let my_m = legal_moves_bb(c_me, c_opp);
                let opp_m = legal_moves_bb(c_opp, c_me);
                let (s, ex) = if my_m == 0 && opp_m == 0 {
                    (final_score_centi(c_me, c_opp), true)
                } else {
                    let v_child = if child_is_black {
                        f_child
                    } else {
                        bt_swap_color(&f_child, bt)
                    };
                    let mm = (my_m.count_ones() as usize).min(MOB_BINS - 1);
                    let om = (opp_m.count_ones() as usize).min(MOB_BINS - 1);
                    let c_lin = diff_lin(base_lin, base_v, &v_child, w, bt);
                    let lin_total =
                        base_bias + c_lin + tail[1 + mm] as i32 + tail[1 + MOB_BINS + om] as i32;
                    (quantize_leaf_disc(lin_total), false)
                };
                let sc = -s;
                if sc >= beta {
                    return (sc, ex);
                }
                if !ex {
                    all_exact = false;
                }
                if sc > best {
                    best = sc;
                }
            }
        }
        (best, all_exact)
    }

    #[inline]
    fn eval_1_bt_linear(
        &self,
        me: u64,
        opp: u64,
        is_black: bool,
        ply: u16,
        f: &BtVec,
        alpha: Score,
        beta: Score,
        nodes: &mut u64,
        bt: &BtTables,
    ) -> (Score, bool) {
        let child_is_black = !is_black;
        let base_v = if child_is_black {
            *f
        } else {
            bt_swap_color(f, bt)
        };
        let leaf_stage = self.stage_for_ply(ply + 1);
        let base_lin = self.accumulate_lin_bt(leaf_stage, &base_v, bt);
        self.eval_1_bt_linear_cached(
            me, opp, is_black, ply, f, &base_v, base_lin, leaf_stage, alpha, beta, nodes, bt,
        )
    }

    /// Differential 2-ply pure-linear move-ordering kernel (`lin0 -> lin1 -> lin2`, 3.3x fewer L3 lookups!).
    #[inline]
    fn eval_2_bt_linear(
        &self,
        me: u64,
        opp: u64,
        is_black: bool,
        ply: u16,
        f: &BtVec,
        mut alpha: Score,
        beta: Score,
        nodes: &mut u64,
        bt: &BtTables,
    ) -> (Score, bool) {
        let moves = legal_moves_bb(me, opp);
        if moves == 0 {
            if legal_moves_bb(opp, me) == 0 {
                return (final_score_centi(me, opp), true);
            }
            *nodes += 1;
            let (s, ex) =
                self.eval_2_bt_linear(opp, me, !is_black, ply, f, -beta, -alpha, nodes, bt);
            return (-s, ex);
        }
        let leaf_stage = self.stage_for_ply(ply + 2);
        let w = &self.weights_bt
            [leaf_stage * PATTERN_TABLE_STRIDE..(leaf_stage + 1) * PATTERN_TABLE_STRIDE];
        let v0 = if is_black { *f } else { bt_swap_color(f, bt) };
        let lin0 = self.accumulate_lin_bt(leaf_stage, &v0, bt);

        const CORNERS: u64 = 0x8100_0000_0000_0081;
        let mut best = -6500;
        let mut all_exact = true;
        for mut rem in [moves & CORNERS, moves & !CORNERS] {
            while rem != 0 {
                let sq = rem.trailing_zeros() as u8;
                rem &= rem - 1;
                let fl = flips_bb(me, opp, sq);
                if fl == opp {
                    return (6400, true);
                }
                let f1 = bt_apply_move(f, is_black, sq, fl, bt);
                let v1 = if is_black { f1 } else { bt_swap_color(&f1, bt) };
                let lin1 = diff_lin(lin0, &v0, &v1, w, bt);
                *nodes += 1;
                let (s, ex) = self.eval_1_bt_linear_cached(
                    opp ^ fl,
                    me | (1u64 << sq) | fl,
                    !is_black,
                    ply + 1,
                    &f1,
                    &v1,
                    lin1,
                    leaf_stage,
                    -beta,
                    -alpha,
                    nodes,
                    bt,
                );
                let sc = -s;
                if sc >= beta {
                    return (sc, ex);
                }
                if !ex {
                    all_exact = false;
                }
                if sc > best {
                    best = sc;
                    if sc > alpha {
                        alpha = sc;
                    }
                }
            }
        }
        (best, all_exact)
    }

    /// Depth-1 or depth-2 search with the full network at the leaves; returns `(score, exact)`.
    pub(crate) fn shallow(
        &self,
        state: &OthelloState,
        depth: u8,
        alpha: Score,
        beta: Score,
        nodes: &mut u64,
    ) -> (Score, bool) {
        debug_assert!(depth == 1 || depth == 2);
        let bt = bt_tables();
        let f = extract_bt_features(state.black, state.white);
        let is_black = state.turn == Side::Black;
        let (me, opp) = state.me_opp();
        let ply = state.ply();
        if depth == 1 {
            self.eval_1_bt(me, opp, is_black, ply, &f, alpha, beta, nodes, bt)
        } else {
            self.eval_2_bt(me, opp, is_black, ply, &f, alpha, beta, nodes, bt)
        }
    }

    /// Depth-1 or depth-2 search on the linear backbone only (move ordering).
    pub(crate) fn shallow_linear(
        &self,
        state: &OthelloState,
        depth: u8,
        alpha: Score,
        beta: Score,
        nodes: &mut u64,
    ) -> (Score, bool) {
        debug_assert!(depth == 1 || depth == 2);
        let bt = bt_tables();
        let f = extract_bt_features(state.black, state.white);
        let is_black = state.turn == Side::Black;
        let (me, opp) = state.me_opp();
        let ply = state.ply();
        if depth == 1 {
            self.eval_1_bt_linear(me, opp, is_black, ply, &f, alpha, beta, nodes, bt)
        } else {
            self.eval_2_bt_linear(me, opp, is_black, ply, &f, alpha, beta, nodes, bt)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::features::STAGE_STRIDE;
    use super::*;
    use crate::board::Move;
    use rand::{Rng, SeedableRng};

    #[test]
    fn nnue_avx2_incremental_eval_matches_reference_bit_for_bit() {
        let mut rng = rand::rngs::StdRng::seed_from_u64(0x2026_1101);
        let feat_space = PATTERN_TABLE_STRIDE + 2 * MOB_BINS;
        for hidden in [32usize, 64usize] {
            let mut w = vec![0i16; 2 * STAGE_STRIDE];
            for slot in &mut w {
                *slot = rng.gen_range(-60..=60);
            }
            let mut emb_old = vec![0i8; feat_space * hidden];
            for v in &mut emb_old {
                *v = rng.gen_range(-80..=80);
            }
            let st_bias: Vec<i16> = (0..2 * hidden).map(|_| rng.gen_range(-300..=300)).collect();
            let out_w: Vec<i16> = (0..2 * hidden)
                .map(|_| rng.gen_range(-4000..=4000))
                .collect();
            let out_b: Vec<i16> = vec![rng.gen_range(-100..=100), rng.gen_range(-100..=100)];
            let nnue = NnueResidual::new(hidden, 2, emb_old, st_bias, out_w, out_b);
            let eval = PatternEval::new(w, vec![], nnue);
            let bt = bt_tables();

            // Full games: differential eval_1_bt_nnue matches brute-force depth-1 reference bit-for-bit!
            for _ in 0..12 {
                let mut st = OthelloState::INITIAL;
                while !st.is_terminal() {
                    let (me, opp) = st.me_opp();
                    let m = legal_moves_bb(me, opp);
                    if m != 0 {
                        let f = extract_bt_features(st.black, st.white);
                        let mut n_dummy = 0u64;
                        let (got_sc, got_ex) = eval.eval_1_bt(
                            me,
                            opp,
                            st.turn == Side::Black,
                            st.ply(),
                            &f,
                            -6500,
                            6500,
                            &mut n_dummy,
                            bt,
                        );
                        // Brute-force depth-1 over all legal moves using scalar evaluate_leaf
                        let mut ref_best = -6500;
                        let mut ref_all_ex = true;
                        let mut rem = m;
                        while rem != 0 {
                            let sq = rem.trailing_zeros() as u8;
                            rem &= rem - 1;
                            let nxt = st.apply_move(Move(sq));
                            let (cs, cex) = if nxt.turn == st.turn {
                                // wipeout or pass? Check wipeout first
                                let fl = flips_bb(me, opp, sq);
                                if fl == opp {
                                    (6400, true)
                                } else {
                                    let (s, e) = eval.evaluate_leaf(&nxt);
                                    (s, e)
                                }
                            } else {
                                let (s, e) = eval.evaluate_leaf(&nxt);
                                (-s, e)
                            };
                            if cs > ref_best {
                                ref_best = cs;
                            }
                            if !cex {
                                ref_all_ex = false;
                            }
                        }
                        assert_eq!(
                            (got_sc, got_ex),
                            (ref_best, ref_all_ex),
                            "NNUE H={hidden} differential eval_1_bt mismatch at ply={}",
                            st.ply()
                        );
                        // Also verify 2-ply differential eval_2_bt matches brute-force depth-2 minimax!
                        let (got2, _) = eval.eval_2_bt(
                            me,
                            opp,
                            st.turn == Side::Black,
                            st.ply(),
                            &f,
                            -6500,
                            6500,
                            &mut n_dummy,
                            bt,
                        );
                        let mut ref2 = -6500;
                        let mut rem2 = m;
                        while rem2 != 0 {
                            let sq1 = rem2.trailing_zeros() as u8;
                            rem2 &= rem2 - 1;
                            let fl1 = flips_bb(me, opp, sq1);
                            let sc1 = if fl1 == opp {
                                6400
                            } else {
                                let nxt1 = st.apply_move(Move(sq1));
                                let f1 = extract_bt_features(nxt1.black, nxt1.white);
                                let (m1, o1) = nxt1.me_opp();
                                let (s1, _) = eval.eval_1_bt(
                                    m1,
                                    o1,
                                    nxt1.turn == Side::Black,
                                    nxt1.ply(),
                                    &f1,
                                    -6500,
                                    6500,
                                    &mut n_dummy,
                                    bt,
                                );
                                -s1
                            };
                            if sc1 > ref2 {
                                ref2 = sc1;
                            }
                        }
                        assert_eq!(
                            got2,
                            ref2,
                            "NNUE H={hidden} 2-ply eval_2_bt mismatch at ply={}",
                            st.ply()
                        );
                        let sq = m.trailing_zeros() as u8;
                        st = st.apply_move(Move(sq));
                    } else {
                        st = st.apply_move(Move::PASS);
                    }
                }
            }
        }
    }
}
