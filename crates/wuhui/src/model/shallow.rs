//! Depth-1 and depth-2 lazy evaluations: incremental balanced-ternary features, differential
//! linear sums and lazily derived NNUE accumulators, with exact terminal and wipeout detection.

use super::features::{
    BtTables, BtVec, MOB_BINS, PATTERN_TABLE_STRIDE, bt_apply_move, bt_swap_color, bt_tables,
    diff_lin, extract_bt_features,
};
use super::{HIDDEN, Model, quantize_leaf_disc, stage};
use crate::board::{OthelloState, Score, Side, final_score_centi, flips_bb, legal_moves_bb};

/// Features stay in board colours. The two bitboards follow the player
/// about to move. Passing changes the latter and nothing on the board.
#[derive(Clone, Copy)]
struct Frontier<'a> {
    me: u64,
    opp: u64,
    is_black: bool,
    ply: u16,
    f: &'a BtVec,
    bt: &'a BtTables,
}

impl Frontier<'_> {
    fn pass(self) -> Self {
        Self {
            me: self.opp,
            opp: self.me,
            is_black: !self.is_black,
            ..self
        }
    }
}

/// Linear base already computed by the parent. Only the first contested
/// grandchild needs to populate its parent's hidden activations.
struct Base<'a> {
    v: &'a BtVec,
    linear: i32,
    parent: Option<(&'a BtVec, &'a mut [i16; HIDDEN], &'a mut bool)>,
}

impl Model {
    /// The last placement. Linear ordering and full evaluation differ only
    /// in whether a close leaf pays for the residual network.
    #[inline(always)]
    fn last<const NETWORK: bool>(
        &self,
        position: Frontier,
        base: Base,
        (alpha, beta): (Score, Score),
        visit: &mut impl FnMut() -> Option<()>,
    ) -> Option<(Score, bool)> {
        let Frontier {
            me,
            opp,
            is_black,
            ply,
            f,
            bt,
        } = position;
        let Base {
            v: base_v,
            linear: base_lin,
            parent: mut parent_h0,
        } = base;
        let leaf_stage = stage(ply + 1);
        let moves = legal_moves_bb(me, opp);
        if moves == 0 {
            if legal_moves_bb(opp, me) == 0 {
                return Some((final_score_centi(me, opp), true));
            }
            visit()?;
            let (s, ex) = self.one::<NETWORK>(position.pass(), (-beta, -alpha), visit)?;
            return Some((-s, ex));
        }
        const LAZY_MARGIN: i32 = 550;
        let use_lazy = alpha > -6000 && beta < 6000;
        let child_is_black = !is_black;
        let w = &self.weights_bt
            [leaf_stage * PATTERN_TABLE_STRIDE..(leaf_stage + 1) * PATTERN_TABLE_STRIDE];

        let mut base_h = [0i16; HIDDEN];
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
                    return Some((6400, true));
                }
                let f_child = bt_apply_move(f, is_black, sq, fl, bt);
                visit()?;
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
                    let lin_total = c_lin + self.mobility_bias(leaf_stage, mm, om);
                    let bound_lo = best.max(alpha);
                    if !NETWORK
                        || use_lazy
                            && (-lin_total >= beta + LAZY_MARGIN
                                || -lin_total <= bound_lo - LAZY_MARGIN)
                    {
                        (quantize_leaf_disc(lin_total), false)
                    } else {
                        if !has_base_h {
                            if let Some((p_v0, p_h0, p_has_h0)) = parent_h0.as_mut() {
                                if !**p_has_h0 {
                                    **p_h0 = self.nnue.accumulate_bt(p_v0, bt);
                                    **p_has_h0 = true;
                                }
                                base_h = self.nnue.diff_h_only(p_h0, p_v0, base_v, bt);
                            } else {
                                base_h = self.nnue.accumulate_bt(base_v, bt);
                            }
                            has_base_h = true;
                        }
                        let c_h = self.nnue.diff_h_only(&base_h, base_v, &v_child, bt);
                        (
                            self.nnue
                                .finish_leaf_from_lin(c_h, lin_total, mm, om, leaf_stage),
                            false,
                        )
                    }
                };
                let sc = -s;
                if sc >= beta {
                    return Some((sc, ex));
                }
                if !ex {
                    all_exact = false;
                }
                if sc > best {
                    best = sc;
                }
            }
        }
        Some((best, all_exact))
    }

    #[inline]
    fn one<const NETWORK: bool>(
        &self,
        position: Frontier,
        window: (Score, Score),
        visit: &mut impl FnMut() -> Option<()>,
    ) -> Option<(Score, bool)> {
        let Frontier {
            is_black,
            ply,
            f,
            bt,
            ..
        } = position;
        let v = if !is_black { *f } else { bt_swap_color(f, bt) };
        let linear = self.accumulate_lin_bt(stage(ply + 1), &v, bt);
        self.last::<NETWORK>(
            position,
            Base {
                v: &v,
                linear,
                parent: None,
            },
            window,
            visit,
        )
    }

    #[inline]
    fn two<const NETWORK: bool>(
        &self,
        position: Frontier,
        (mut alpha, beta): (Score, Score),
        visit: &mut impl FnMut() -> Option<()>,
    ) -> Option<(Score, bool)> {
        let Frontier {
            me,
            opp,
            is_black,
            ply,
            f,
            bt,
        } = position;
        let moves = legal_moves_bb(me, opp);
        if moves == 0 {
            if legal_moves_bb(opp, me) == 0 {
                return Some((final_score_centi(me, opp), true));
            }
            visit()?;
            let (s, ex) = self.two::<NETWORK>(position.pass(), (-beta, -alpha), visit)?;
            return Some((-s, ex));
        }
        let leaf_stage = stage(ply + 2);
        let w = &self.weights_bt
            [leaf_stage * PATTERN_TABLE_STRIDE..(leaf_stage + 1) * PATTERN_TABLE_STRIDE];
        let v0 = if is_black { *f } else { bt_swap_color(f, bt) };
        let lin0 = self.accumulate_lin_bt(leaf_stage, &v0, bt);
        let mut h0 = [0i16; HIDDEN];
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
                    return Some((6400, true));
                }
                let f1 = bt_apply_move(f, is_black, sq, fl, bt);
                let v1 = if is_black { f1 } else { bt_swap_color(&f1, bt) };
                let lin1 = diff_lin(lin0, &v0, &v1, w, bt);
                visit()?;
                let child = Frontier {
                    me: opp ^ fl,
                    opp: me | (1u64 << sq) | fl,
                    is_black: !is_black,
                    ply: ply + 1,
                    f: &f1,
                    bt,
                };
                let base = Base {
                    v: &v1,
                    linear: lin1,
                    parent: Some((&v0, &mut h0, &mut has_h0)),
                };
                let (s, ex) = self.last::<NETWORK>(child, base, (-beta, -alpha), visit)?;
                let sc = -s;
                if sc >= beta {
                    return Some((sc, ex));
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
        Some((best, all_exact))
    }

    pub(crate) fn shallow<const NETWORK: bool>(
        &self,
        state: &OthelloState,
        depth: u8,
        alpha: Score,
        beta: Score,
        mut visit: impl FnMut() -> Option<()>,
    ) -> Option<(Score, bool)> {
        debug_assert!(depth == 1 || depth == 2);
        let f = extract_bt_features(state.black, state.white);
        let (me, opp) = state.me_opp();
        let position = Frontier {
            me,
            opp,
            is_black: state.turn == Side::Black,
            ply: state.ply(),
            f: &f,
            bt: bt_tables(),
        };
        if depth == 1 {
            self.one::<NETWORK>(position, (alpha, beta), &mut visit)
        } else {
            self.two::<NETWORK>(position, (alpha, beta), &mut visit)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::weights::Weights;
    use super::*;
    use crate::Move;
    use rand::{Rng, SeedableRng};

    fn full(eval: &Model, state: OthelloState, depth: u8, network: bool) -> Score {
        if state.is_terminal() {
            let (me, opp) = state.me_opp();
            return final_score_centi(me, opp);
        }
        if depth == 0 {
            return if network {
                eval.evaluate(&state)
            } else {
                eval.evaluate_linear(&state)
            };
        }
        let mask = state.legal_mask();
        if mask == 0 {
            return -full(eval, state.apply_move(Move::PASS), depth, network);
        }
        (0..64)
            .filter(|i| mask >> i & 1 != 0)
            .map(|i| -full(eval, state.apply_move(Move(i)), depth - 1, network))
            .max()
            .unwrap()
    }

    fn check<const NETWORK: bool>(eval: &Model, state: OthelloState, depth: u8) {
        let mut n = 0;
        let (got, proved) = eval
            .shallow::<NETWORK>(&state, depth, -6500, 6500, || {
                n += 1;
                Some(())
            })
            .unwrap();
        assert_eq!(
            got,
            full(eval, state, depth, NETWORK),
            "{} depth={depth}",
            state.to_edax_string()
        );
        if proved {
            assert_eq!(got % 200, 0);
        }
        if n > 0 {
            let mut left = n - 1;
            let result = eval.shallow::<NETWORK>(&state, depth, -6500, 6500, || {
                if left == 0 {
                    return None;
                }
                left -= 1;
                Some(())
            });
            assert!(result.is_none());
        }
    }

    #[test]
    fn incremental_leaves_match_full_recomputation() {
        let eval = Model::new(Weights::random(0x2026_1101));
        let mut rng = rand::rngs::StdRng::seed_from_u64(11);
        for _ in 0..12 {
            let mut state = OthelloState::INITIAL;
            while !state.is_terminal() {
                for depth in [1, 2] {
                    check::<true>(&eval, state, depth);
                    check::<false>(&eval, state, depth);
                }
                let mut m = state.legal_mask();
                if m != 0 {
                    for _ in 0..rng.gen_range(0..m.count_ones()) {
                        m &= m - 1;
                    }
                }
                state = state.apply_move(Move(m.trailing_zeros() as u8));
            }
        }
    }
}
