//! Evaluation: the pattern network, its depth-1/2 lazy evaluations, the calibrated Multi-ProbCut
//! table and the weights file.

pub mod features;
pub mod nnue;
mod shallow;
pub mod weights;

use crate::board::{OthelloState, Score, final_score_centi, legal_moves_bb, transpose};
use features::{
    BtTables, BtVec, MOB_BINS, NUM_INSTANCES, OFF_BIAS, OFF_MY_MOB, OFF_OPP_MOB,
    PATTERN_TABLE_STRIDE, RowLuts, STAGE_STRIDE, bt_tables, bt_to_old_table, build_bt_weights,
    extract_bt_features, row_luts,
};
use nnue::NnueResidual;
pub use weights::decode_pattern;

pub const MAX_STAGES: usize = 60;
pub const MAX_MPC_DEPTH: usize = 32;

/// Calibrated Multi-ProbCut table entry `(shallow_depth, a, b, sigma)`.
#[derive(Debug, Clone, Copy, Default)]
pub struct MpcEntry {
    pub shallow_depth: u8,
    pub a: f32,
    pub b: f32,
    pub sigma: f32,
}

/// Parity-stratified 50-instance D4 Pattern Evaluator with 64-bin nonlinear mobility LUT,
/// AVX2 Othello-NNUE SCReLU residual head, and balanced-ternary incremental `depth 1..2` kernel.
#[derive(Clone)]
pub struct PatternEval {
    pub num_stages: usize,
    weights_bt: Vec<i16>,
    stage_tails: Vec<[i16; 1 + 2 * MOB_BINS]>, // [0]=bias, [1..33]=my_mob, [33..65]=opp_mob (3.9 KiB L1!)
    pub nnue: NnueResidual,
    pub mpc_table: Vec<(u8, u8, MpcEntry)>,
    mpc_grid: [[Option<MpcEntry>; MAX_MPC_DEPTH]; MAX_STAGES],
}

/// Quantize raw centi-disc leaf evaluation to integer discs (`100` centi-discs, matching Edax's
/// integer-disc granularity). Rounding noise (`RMSE +0.008d` on `5.3d` base) is negligible while
/// collapsing 100x finer transposition equivalence classes and eliminating spurious PVS re-searches!
#[inline(always)]
fn quantize_leaf_disc(raw: i32) -> Score {
    let clamped = raw.clamp(-6350, 6350);
    if clamped >= 0 {
        ((clamped + 50) / 100) * 100
    } else {
        ((clamped - 50) / 100) * 100
    }
}

impl PatternEval {
    pub fn new(weights: Vec<i16>, mpc_table: Vec<(u8, u8, MpcEntry)>, nnue: NnueResidual) -> Self {
        assert!(weights.len() % STAGE_STRIDE == 0 && !weights.is_empty());
        let num_stages = weights.len() / STAGE_STRIDE;
        let weights_bt = build_bt_weights(&weights, num_stages);
        let mut stage_tails = Vec::with_capacity(num_stages);
        for st in 0..num_stages {
            let base = st * STAGE_STRIDE;
            let mut t = [0i16; 1 + 2 * MOB_BINS];
            t[0] = weights[base + OFF_BIAS];
            t[1..1 + MOB_BINS].copy_from_slice(&weights[base + OFF_MY_MOB..base + OFF_MY_MOB + MOB_BINS]);
            t[1 + MOB_BINS..1 + 2 * MOB_BINS]
                .copy_from_slice(&weights[base + OFF_OPP_MOB..base + OFF_OPP_MOB + MOB_BINS]);
            stage_tails.push(t);
        }
        Self::from_bt(num_stages, weights_bt, stage_tails, mpc_table, nnue)
    }

    pub(crate) fn from_bt(
        num_stages: usize,
        weights_bt: Vec<i16>,
        stage_tails: Vec<[i16; 1 + 2 * MOB_BINS]>,
        mpc_table: Vec<(u8, u8, MpcEntry)>,
        nnue: NnueResidual,
    ) -> Self {
        assert!(num_stages > 0 && num_stages <= MAX_STAGES);
        assert_eq!(weights_bt.len(), num_stages * PATTERN_TABLE_STRIDE);
        assert_eq!(stage_tails.len(), num_stages);
        let mut mpc_grid = [[None; MAX_MPC_DEPTH]; MAX_STAGES];
        for &(st, d, e) in &mpc_table {
            if (st as usize) < MAX_STAGES && (d as usize) < MAX_MPC_DEPTH && e.sigma > 1.0 && e.a > 0.2 {
                mpc_grid[st as usize][d as usize] = Some(e);
            }
        }
        let _ = bt_tables();
        Self {
            num_stages,
            weights_bt,
            stage_tails,
            nnue,
            mpc_table,
            mpc_grid,
        }
    }

    /// Read canonical old-indexed linear weight without retaining a duplicate `weights` table.
    #[inline]
    pub(crate) fn weight_old_at(&self, stage: usize, old_idx: usize) -> i16 {
        if old_idx < PATTERN_TABLE_STRIDE {
            let bt_idx = bt_to_old_table()[old_idx];
            self.weights_bt[stage * PATTERN_TABLE_STRIDE + bt_idx]
        } else if old_idx == OFF_BIAS {
            self.stage_tails[stage][0]
        } else if old_idx < OFF_OPP_MOB {
            self.stage_tails[stage][1 + (old_idx - OFF_MY_MOB)]
        } else {
            self.stage_tails[stage][1 + MOB_BINS + (old_idx - OFF_OPP_MOB)]
        }
    }

    /// Maps `ply` (`0..60`) to stage index.
    /// For `num_stages == 30`, uses the parity-stratified manifold `2*(ply/4) + (ply%2)`
    /// so even plies and odd plies NEVER share a weight table!
    #[inline]
    pub fn stage_for_ply(&self, ply: u16) -> usize {
        let p = (ply as usize).min(59);
        if self.num_stages == 30 {
            (p / 4) * 2 + (p & 1)
        } else {
            ((p * self.num_stages) / 60).min(self.num_stages - 1)
        }
    }

    /// Full linear + NNUE evaluation using ONLY L3-resident `weights_bt` + `stage_tails` + `emb_bt`.
    /// Eliminates 33.8 MiB of cold `self.weights` + `emb_old` L3 thrashing (67.6 MiB -> 33.8 MiB < 36 MiB L3!).
    #[inline]
    pub fn evaluate_planes_with_mobs(
        &self,
        me: u64,
        opp: u64,
        ply: u16,
        my_mob: usize,
        opp_mob: usize,
    ) -> Score {
        let stage = self.stage_for_ply(ply);
        let bt = bt_tables();
        let v = extract_bt_features(me, opp);
        let w = &self.weights_bt[stage * PATTERN_TABLE_STRIDE..(stage + 1) * PATTERN_TABLE_STRIDE];
        let tail = &self.stage_tails[stage];
        let offs = &bt.inst_offsets;
        let mm = my_mob.min(MOB_BINS - 1);
        let om = opp_mob.min(MOB_BINS - 1);
        let mut acc: i32 = tail[0] as i32
            + tail[1 + mm] as i32
            + tail[1 + MOB_BINS + om] as i32;
        for i in 0..NUM_INSTANCES {
            acc += unsafe { *w.get_unchecked(offs[i] + v.0[i] as usize) } as i32;
        }
        acc += if self.nnue.hidden == 32 {
            self.nnue.eval_bt_full::<32>(&v, mm, om, stage, bt)
        } else {
            self.nnue.eval_bt_full::<64>(&v, mm, om, stage, bt)
        };
        quantize_leaf_disc(acc)
    }

    /// Pure linear pattern + nonlinear mobility evaluation using ONLY `weights_bt` + L1 `stage_tails`.
    /// Never touches `self.weights` (8.2 MiB) or `emb_old` (8.8 MiB), saving 17 MiB of L3 cache pressure!
    #[inline]
    pub fn evaluate_linear_planes(&self, me: u64, opp: u64, ply: u16) -> Score {
        let stage = self.stage_for_ply(ply);
        let bt = bt_tables();
        let v = extract_bt_features(me, opp);
        let w = &self.weights_bt[stage * PATTERN_TABLE_STRIDE..(stage + 1) * PATTERN_TABLE_STRIDE];
        let tail = &self.stage_tails[stage];
        let offs = &bt.inst_offsets;
        let mm = (legal_moves_bb(me, opp).count_ones() as usize).min(MOB_BINS - 1);
        let om = (legal_moves_bb(opp, me).count_ones() as usize).min(MOB_BINS - 1);
        let mut acc: i32 = tail[0] as i32
            + tail[1 + mm] as i32
            + tail[1 + MOB_BINS + om] as i32;
        for i in 0..NUM_INSTANCES {
            acc += unsafe { *w.get_unchecked(offs[i] + v.0[i] as usize) } as i32;
        }
        quantize_leaf_disc(acc)
    }

    /// Ultra-fast 12-pattern corner/edge endgame ordering evaluation (`4x` cheaper than full 50-pattern!):
    /// sums only `edge_2x` (0..4), `corner_3x3` (4..8), and `edge_block_10` (46..50) from `weights_bt`.
    #[inline]
    pub fn evaluate_endgame_order_fast(&self, me: u64, opp: u64, ply: u16) -> Score {
        let stage = self.stage_for_ply(ply);
        let bt = bt_tables();
        let luts = row_luts();
        let w = &self.weights_bt[stage * PATTERN_TABLE_STRIDE..(stage + 1) * PATTERN_TABLE_STRIDE];
        let offs = &bt.inst_offsets;

        let t_m = transpose(me);
        let t_o = transpose(opp);
        let rb = me.to_le_bytes();
        let rw = opp.to_le_bytes();
        let cb = t_m.to_le_bytes();
        let cw = t_o.to_le_bytes();

        #[inline(always)]
        fn cell_bt(me: u64, opp: u64, sq: u8) -> i32 {
            1 + (((opp >> sq) & 1) as i32) - (((me >> sq) & 1) as i32)
        }
        #[inline(always)]
        fn line8_bt(luts: &RowLuts, bb: u8, bw: u8) -> i32 {
            3280 + (luts.fwd[bw as usize] as i32) - (luts.fwd[bb as usize] as i32)
        }
        #[inline(always)]
        fn c3_lo_bt(luts: &RowLuts, bb: u8, bw: u8) -> i32 {
            13 + (luts.c3[(bw & 7) as usize] as i32) - (luts.c3[(bb & 7) as usize] as i32)
        }
        #[inline(always)]
        fn c3_hi_bt(luts: &RowLuts, bb: u8, bw: u8) -> i32 {
            13 + (luts.c3_rev[(bw >> 5) as usize] as i32) - (luts.c3_rev[(bb >> 5) as usize] as i32)
        }
        #[inline(always)]
        fn edge_blk_bt(luts: &RowLuts, r0b: u8, r0w: u8, r1b: u8, r1w: u8) -> usize {
            let hi = 364 + (luts.eb6[r0w as usize] as i32) - (luts.eb6[r0b as usize] as i32);
            let lo = 40 + (luts.eb4[r1w as usize] as i32) - (luts.eb4[r1b as usize] as i32);
            (hi * 81 + lo) as usize
        }

        let mut acc: i32 = self.stage_tails[stage][0] as i32;
        unsafe {
            // 0..4: edge_2x
            acc += *w.get_unchecked(offs[0] + (line8_bt(luts, rb[0], rw[0]) * 9 + cell_bt(me, opp, 9) * 3 + cell_bt(me, opp, 14)) as usize) as i32;
            acc += *w.get_unchecked(offs[1] + (line8_bt(luts, rb[7], rw[7]) * 9 + cell_bt(me, opp, 49) * 3 + cell_bt(me, opp, 54)) as usize) as i32;
            acc += *w.get_unchecked(offs[2] + (line8_bt(luts, cb[0], cw[0]) * 9 + cell_bt(me, opp, 9) * 3 + cell_bt(me, opp, 49)) as usize) as i32;
            acc += *w.get_unchecked(offs[3] + (line8_bt(luts, cb[7], cw[7]) * 9 + cell_bt(me, opp, 14) * 3 + cell_bt(me, opp, 54)) as usize) as i32;
            // 4..8: corner_3x3
            acc += *w.get_unchecked(offs[4] + (c3_lo_bt(luts, rb[0], rw[0]) * 729 + c3_lo_bt(luts, rb[1], rw[1]) * 27 + c3_lo_bt(luts, rb[2], rw[2])) as usize) as i32;
            acc += *w.get_unchecked(offs[5] + (c3_hi_bt(luts, rb[0], rw[0]) * 729 + c3_hi_bt(luts, rb[1], rw[1]) * 27 + c3_hi_bt(luts, rb[2], rw[2])) as usize) as i32;
            acc += *w.get_unchecked(offs[6] + (c3_lo_bt(luts, rb[7], rw[7]) * 729 + c3_lo_bt(luts, rb[6], rw[6]) * 27 + c3_lo_bt(luts, rb[5], rw[5])) as usize) as i32;
            acc += *w.get_unchecked(offs[7] + (c3_hi_bt(luts, rb[7], rw[7]) * 729 + c3_hi_bt(luts, rb[6], rw[6]) * 27 + c3_hi_bt(luts, rb[5], rw[5])) as usize) as i32;
            // 46..50: edge_block_10
            acc += *w.get_unchecked(offs[46] + edge_blk_bt(luts, rb[0], rw[0], rb[1], rw[1])) as i32;
            acc += *w.get_unchecked(offs[47] + edge_blk_bt(luts, rb[7], rw[7], rb[6], rw[6])) as i32;
            acc += *w.get_unchecked(offs[48] + edge_blk_bt(luts, cb[0], cw[0], cb[1], cw[1])) as i32;
            acc += *w.get_unchecked(offs[49] + edge_blk_bt(luts, cb[7], cw[7], cb[6], cw[6])) as i32;
        }
        acc.clamp(-6350, 6350)
    }

    #[inline]
    pub fn evaluate_planes(&self, me: u64, opp: u64, ply: u16) -> Score {
        let my_mob = legal_moves_bb(me, opp).count_ones() as usize;
        let opp_mob = legal_moves_bb(opp, me).count_ones() as usize;
        self.evaluate_planes_with_mobs(me, opp, ply, my_mob, opp_mob)
    }

    #[inline(always)]
    fn accumulate_lin_bt(&self, stage: usize, v: &BtVec, bt: &BtTables) -> i32 {
        let w = &self.weights_bt[stage * PATTERN_TABLE_STRIDE..(stage + 1) * PATTERN_TABLE_STRIDE];
        let offs = &bt.inst_offsets;
        let mut acc = 0i32;
        for i in 0..NUM_INSTANCES {
            acc += unsafe { *w.get_unchecked(offs[i] + v.0[i] as usize) } as i32;
        }
        acc
    }

    /// Full evaluation of `state` from the mover's point of view.
    #[inline]
    pub fn evaluate(&self, state: &OthelloState) -> Score {
        let (me, opp) = state.me_opp();
        self.evaluate_planes(me, opp, state.ply())
    }

    /// Linear backbone only (no NNUE gathers), from the mover's point of view.
    #[inline]
    pub fn evaluate_linear(&self, state: &OthelloState) -> Score {
        let (me, opp) = state.me_opp();
        self.evaluate_linear_planes(me, opp, state.ply())
    }

    /// Depth-0 leaf: computes both mobilities once for terminal detection and the mobility
    /// features; returns `(score, exact)`.
    #[inline]
    pub fn evaluate_leaf(&self, state: &OthelloState) -> (Score, bool) {
        let (me, opp) = state.me_opp();
        let my_m = legal_moves_bb(me, opp);
        let opp_m = legal_moves_bb(opp, me);
        if my_m == 0 && opp_m == 0 {
            return (final_score_centi(me, opp), true);
        }
        (
            self.evaluate_planes_with_mobs(
                me,
                opp,
                state.ply(),
                my_m.count_ones() as usize,
                opp_m.count_ones() as usize,
            ),
            false,
        )
    }

    /// Calibrated Multi-ProbCut regression for a `depth` search at `ply`, if one exists.
    #[inline]
    pub fn mpc(&self, ply: u16, depth: u8) -> Option<MpcEntry> {
        let d = depth as usize;
        if d >= MAX_MPC_DEPTH {
            return None;
        }
        self.mpc_grid[self.stage_for_ply(ply)][d]
    }
}

// ---- search hooks (removed once the search speaks Othello directly) ----
use crate::board::{Move, Othello, odd_quadrant_mask};
use crate::search::eval::{Evaluator, MpcParams};
use crate::search::exact::{
    corner_stability, potential_mobility, solve_endgame_exact_tt, stability_bounds_windowed,
    weighted_mobility,
};
use crate::search::tt::TranspositionTable;

/// Classic static square priorities for fast move ordering (higher = better).
#[rustfmt::skip]
const ORDER_TABLE: [i32; 64] = [
    120, -25,  20,  10,  10,  20, -25, 120,
    -25, -45,  -5,  -5,  -5,  -5, -45, -25,
     20,  -5,  15,   3,   3,  15,  -5,  20,
     10,  -5,   3,   3,   3,   3,  -5,  10,
     10,  -5,   3,   3,   3,   3,  -5,  10,
     20,  -5,  15,   3,   3,  15,  -5,  20,
    -25, -45,  -5,  -5,  -5,  -5, -45, -25,
    120, -25,  20,  10,  10,  20, -25, 120,
];

/// Static square-priority move-ordering hint; X/C squares lose their penalty once the adjacent
/// corner is occupied.
#[inline]
pub(crate) fn static_order_hint(state: &OthelloState, action: Move) -> i32 {
    if action.is_pass() {
        return -1000;
    }
    let sq = action.square();
    let occ = state.black | state.white;
    let bonus = match sq {
        1 | 8 | 9 if (occ & (1u64 << 0)) != 0 => 65,
        6 | 14 | 15 if (occ & (1u64 << 7)) != 0 => 65,
        48 | 49 | 57 if (occ & (1u64 << 56)) != 0 => 65,
        54 | 55 | 62 if (occ & (1u64 << 63)) != 0 => 65,
        _ => 0,
    };
    ORDER_TABLE[sq] + bonus
}

impl Evaluator<Othello> for PatternEval {
    #[inline]
    fn evaluate(&self, state: &OthelloState) -> Score {
        PatternEval::evaluate(self, state)
    }

    #[inline]
    fn evaluate_mpc_pregate(&self, state: &OthelloState) -> (Score, Score) {
        let (me, opp) = state.me_opp();
        (self.evaluate_linear_planes(me, opp, state.ply()), 200)
    }

    /// Fused `depth == 0` leaf evaluation: computes `legal_moves_bb` ONCE for both
    /// terminal detection and nonlinear mobility lookup.
    #[inline]
    fn evaluate_leaf(&self, state: &OthelloState) -> (Score, bool) {
        PatternEval::evaluate_leaf(self, state)
    }

    #[inline]
    fn move_order_hint(&self, state: &OthelloState, action: Move) -> i32 {
        static_order_hint(state, action)
    }

    #[inline]
    fn order_move_score(&self, state: &OthelloState, action: Move, next: &OthelloState, depth: u8) -> i32 {
        if action.is_pass() {
            return -100_000;
        }
        let empties = state.empty_count();
        let sq = action.square();
        let is_corner = matches!(sq, 0 | 7 | 56 | 63);
        let (n_me, n_opp) = next.me_opp();
        if (depth as u32) >= empties || empties <= 16 {
            let opp_mob = weighted_mobility(n_me, n_opp);
            let pot_mob = potential_mobility(n_me, n_opp);
            let c_stab = corner_stability(n_opp);
            let odd_mask = odd_quadrant_mask(!(state.black | state.white));
            let parity_bonus = if ((odd_mask >> sq) & 1) != 0 { 128 } else { 0 };
            let hint = static_order_hint(state, action);
            if empties <= 14 {
                // Pure fastest-first ordering for tiny exact trees (`e <= 14`).
                (36 - opp_mob) * 32768
                    + c_stab * 2048
                    + (36 - pot_mob) * 32
                    + parity_bonus
                    + hint
            } else {
                // Balanced proof-tree ordering (`p_i / c_i`): evaluation distinguishes real
                // cutoffs from blunders while opponent mobility minimizes subtree cost.
                let sign = if next.turn == state.turn { 1 } else { -1 };
                let pat = sign * self.evaluate_endgame_order_fast(n_me, n_opp, next.ply());
                let mob_w = if empties >= 20 { 250 } else { 450 };
                let stab_w = if empties >= 20 { 100 } else { 120 };
                let pot_w = if empties >= 20 { 15 } else { 20 };
                (36 - opp_mob) * mob_w
                    + c_stab * stab_w
                    + (36 - pot_mob) * pot_w
                    + parity_bonus
                    + pat
                    + hint
            }
        } else if depth >= 5 {
            let sign = if next.turn == state.turn { 1 } else { -1 };
            let opp_mob = weighted_mobility(n_me, n_opp);
            let c_stab = corner_stability(n_opp);
            sign * self.evaluate_linear_planes(n_me, n_opp, next.ply())
                + (24 - opp_mob) * 55
                + c_stab * 70
                + if is_corner { 350 } else { 0 }
        } else {
            static_order_hint(state, action)
        }
    }

    #[inline]
    fn mpc_params(&self, ply: u16, depth: u8) -> Option<MpcParams> {
        self.mpc(ply, depth).map(|e| MpcParams {
            shallow_depth: e.shallow_depth,
            a: e.a,
            b: e.b,
            sigma: e.sigma,
            t_sigma: 1.15,
        })
    }

    #[inline]
    fn exact_horizon(&self, state: &OthelloState) -> Option<u8> {
        Some(state.empty_count() as u8)
    }

    #[inline]
    fn exact_bounds(&self, state: &OthelloState, alpha: Score, beta: Score) -> Option<(Score, Score)> {
        let (me, opp) = state.me_opp();
        stability_bounds_windowed(me, opp, alpha, beta)
    }

    #[inline]
    fn fast_exact_leaf(
        &self,
        state: &OthelloState,
        depth: u8,
        alpha: Score,
        beta: Score,
        tt: &TranspositionTable<Othello>,
        can_split: bool,
        nodes: &mut u64,
        aborted: &mut bool,
        should_stop: &mut dyn FnMut(u64) -> bool,
    ) -> Option<Score> {
        let e = state.empty_count();
        let is_nws = beta - alpha <= 100 || (beta - alpha <= 200 && (alpha.div_euclid(100) & 1) == 0);
        let max_e = if !is_nws || can_split { 12 } else { 15 };
        if e <= 6 || (e <= max_e && (depth as u32) >= e) {
            let (me, opp) = state.me_opp();
            Some(solve_endgame_exact_tt(
                me,
                opp,
                state.turn,
                alpha,
                beta,
                tt,
                Some(self),
                nodes,
                aborted,
                should_stop,
            ))
        } else {
            None
        }
    }

    #[inline]
    fn fast_shallow_leaf(
        &self,
        state: &OthelloState,
        depth: u8,
        alpha: Score,
        beta: Score,
        nodes: &mut u64,
    ) -> Option<(Score, bool)> {
        (depth == 1 || depth == 2).then(|| self.shallow(state, depth, alpha, beta, nodes))
    }

    #[inline]
    fn fast_order_shallow(
        &self,
        state: &OthelloState,
        depth: u8,
        alpha: Score,
        beta: Score,
        nodes: &mut u64,
    ) -> Option<(Score, bool)> {
        (depth == 1 || depth == 2).then(|| self.shallow_linear(state, depth, alpha, beta, nodes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::Side;
    use features::extract_pattern_indices;
    use rand::{Rng, SeedableRng};


    #[test]
    fn parity_stratified_30_stages_never_mix_even_and_odd_plies() {
        let eval = PatternEval::new(vec![0i16; 30 * STAGE_STRIDE], vec![], NnueResidual::zero(32, 30));
        for p in 0..60u16 {
            let st = eval.stage_for_ply(p);
            assert!(st < 30);
            assert_eq!(st & 1, (p as usize) & 1, "ply {p} mapped to wrong parity stage {st}");
        }
    }


    #[test]
    fn evaluate_linear_planes_bt_matches_reference_weights_bit_for_bit() {
        let mut rng = rand::rngs::StdRng::seed_from_u64(0x2026_1201);
        let mut w = vec![0i16; 4 * STAGE_STRIDE];
        for slot in &mut w {
            *slot = rng.gen_range(-100..=100);
        }
        let w_ref = w.clone();
        let eval = PatternEval::new(w, vec![], NnueResidual::zero(32, 4));
        for _ in 0..500 {
            let a: u64 = rng.r#gen();
            let b: u64 = rng.r#gen();
            let black = a & !b;
            let white = b & !a;
            for turn in [Side::Black, Side::White] {
                let st = OthelloState { black, white, turn };
                let (me, opp) = st.me_opp();
                let ply = st.ply();
                let got = eval.evaluate_linear_planes(me, opp, ply);
                // Compute reference directly from `extract_pattern_indices` + `w_ref`
                let stage = eval.stage_for_ply(ply);
                let base = &w_ref[stage * STAGE_STRIDE..(stage + 1) * STAGE_STRIDE];
                let mut idxs = [0u32; NUM_INSTANCES];
                extract_pattern_indices(me, opp, &mut idxs);
                let mut sum = base[OFF_BIAS] as i32;
                for &idx in &idxs {
                    sum += base[idx as usize] as i32;
                }
                let my_mob = legal_moves_bb(me, opp).count_ones().min((MOB_BINS - 1) as u32) as usize;
                let opp_mob = legal_moves_bb(opp, me).count_ones().min((MOB_BINS - 1) as u32) as usize;
                sum += base[OFF_MY_MOB + my_mob] as i32;
                sum += base[OFF_OPP_MOB + opp_mob] as i32;
                let exp = quantize_leaf_disc(sum);
                assert_eq!(got, exp, "evaluate_linear_planes mismatch on turn={turn:?}");
            }
        }
    }

    #[test]
    fn nnue_v3_format_roundtrip_and_bt_eval_match_reference_bit_for_bit() {
        let mut rng = rand::rngs::StdRng::seed_from_u64(0x2026_1204);
        let hidden = 64usize;
        let stages = 2usize;
        let feat_space = PATTERN_TABLE_STRIDE + 2 * MOB_BINS;

        let w: Vec<i16> = (0..stages * STAGE_STRIDE).map(|_| rng.gen_range(-60..=60)).collect();
        let emb_old: Vec<i8> = (0..feat_space * hidden).map(|_| rng.gen_range(-127..=127)).collect();
        let st_bias: Vec<i16> = (0..stages * hidden).map(|_| rng.gen_range(-800..=800)).collect();
        let out_w: Vec<i16> = (0..stages * hidden).map(|_| rng.gen_range(-16000..=16000)).collect();
        let out_b: Vec<i16> = (0..stages).map(|_| rng.gen_range(-150..=150)).collect();
        let nnue = NnueResidual::new(hidden, stages, emb_old, st_bias, out_w, out_b);

        let eval_orig = PatternEval::new(w, vec![], nnue);
        let encoded = crate::model::weights::encode_pattern(&eval_orig);
        assert_eq!(crate::model::weights::peek_kind(&encoded).unwrap(), crate::model::weights::KIND_PATTERN_NNUE_V3);
        let eval = crate::model::weights::decode_pattern(&encoded).expect("decode V3");
        assert_eq!(
            crate::model::weights::encode_pattern(&eval),
            encoded,
            "single-copy BT encode_pattern roundtrip must be byte-identical"
        );
        for _ in 0..200 {
            let a: u64 = rng.r#gen();
            let b: u64 = rng.r#gen();
            let black = a & !b;
            let white = b & !a;
            for turn in [Side::Black, Side::White] {
                let st = OthelloState { black, white, turn };
                let (me, opp) = st.me_opp();
                // BT evaluate_planes_with_mobs matches the old-indexed reference bit-for-bit.
                let mm = (legal_moves_bb(me, opp).count_ones() as usize).min(MOB_BINS - 1);
                let om = (legal_moves_bb(opp, me).count_ones() as usize).min(MOB_BINS - 1);
                let stage = eval.stage_for_ply(st.ply());
                let mut idxs = [0u32; NUM_INSTANCES];
                extract_pattern_indices(me, opp, &mut idxs);
                let mut leg = eval.weight_old_at(stage, OFF_BIAS) as i32
                    + eval.weight_old_at(stage, OFF_MY_MOB + mm) as i32
                    + eval.weight_old_at(stage, OFF_OPP_MOB + om) as i32;
                for &idx in &idxs {
                    leg += eval.weight_old_at(stage, idx as usize) as i32;
                }
                leg += eval.nnue.eval_old_indices::<64>(&idxs, mm, om, stage);
                assert_eq!(
                    eval.evaluate_planes_with_mobs(me, opp, st.ply(), mm, om),
                    quantize_leaf_disc(leg),
                    "BT evaluate_planes_with_mobs drifted from legacy weights/emb_old!"
                );
            }
        }
    }
}
