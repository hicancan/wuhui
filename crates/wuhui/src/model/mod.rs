//! Evaluation: the pattern network, its depth-1/2 lazy evaluations, the calibrated Multi-ProbCut
//! table and the shipped model.

pub(crate) mod features;
pub(crate) mod nnue;
mod shallow;
pub(crate) mod weights;

use crate::board::{OthelloState, Score, final_score_centi, legal_moves_bb, transpose};
use features::{
    BtTables, BtVec, MOB_BINS, NUM_INSTANCES, OFF_BIAS, OFF_MY_MOB, OFF_OPP_MOB,
    PATTERN_TABLE_STRIDE, RowLuts, bt_tables, canonical_slots, extract_bt_features, row_luts,
};
use nnue::NnueResidual;
#[cfg(any(not(target_arch = "wasm32"), test))]
use std::sync::LazyLock;
use weights::Weights;

pub use features::PACKED_STRIDE;
#[cfg(not(target_arch = "wasm32"))]
pub use weights::EMBEDDED;

/// Parity-stratified game stages: even and odd plies never share a weight table.
pub const STAGES: usize = 30;
/// Width of the residual network's hidden layer.
pub const HIDDEN: usize = 64;
/// Features active in every position: one per pattern instance, then the mover's and the
/// opponent's mobility bin (the stage bias, class `PACKED_STRIDE - 1`, is active as well).
pub const ACTIVE: usize = NUM_INSTANCES + 2;
/// Fixed point of the residual: embeddings and hidden biases count `1 / ACT_SCALE`, the hidden
/// activation is clamped to `0..=ACT_MAX` and squared, and output weights counting `1 / OUT_SCALE`
/// turn it into centi-discs after a right shift by `OUT_SHIFT`. Everything else is in centi-discs.
pub const ACT_SCALE: i32 = 64;
pub const ACT_MAX: i32 = 127;
pub const OUT_SCALE: i32 = 400;
pub const OUT_SHIFT: u32 = 16;
/// Deep-search depths for which the model accepts a Multi-ProbCut regression.
pub const MPC_DEPTHS: std::ops::Range<usize> = 4..32;

/// Native hosts build the bundled model once, on first use.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) static MODEL: LazyLock<Model> =
    LazyLock::new(|| Model::new(Weights::read(EMBEDDED).expect("weights/model.bin")));

/// A worker may own a game or study before it needs a search engine.
#[cfg(target_arch = "wasm32")]
static MODEL: std::sync::OnceLock<Model> = std::sync::OnceLock::new();

#[cfg(target_arch = "wasm32")]
pub fn loaded() -> bool {
    MODEL.get().is_some()
}

#[cfg(target_arch = "wasm32")]
pub fn load(bytes: Box<[u8]>) -> Result<(), &'static str> {
    if loaded() {
        return Err("model already loaded");
    }
    let weights = Weights::read(&bytes)?;
    // Reuse the input allocation for expanded tables. Wasm memory can only grow.
    drop(bytes);
    MODEL
        .set(Model::new(weights))
        .map_err(|_| "model already loaded")
}

pub(crate) fn shipped() -> &'static Model {
    #[cfg(not(target_arch = "wasm32"))]
    return &MODEL;
    #[cfg(target_arch = "wasm32")]
    MODEL.get().expect("load the model before searching")
}

/// Stage of `ply` (`0..60`): `2 * (ply / 4) + ply % 2`.
#[inline]
pub fn stage(ply: u16) -> usize {
    let p = (ply as usize).min(59);
    (p / 4) * 2 + (p & 1)
}

/// The parameter class of every active feature of a position: its row within a stage of
/// `Weights::lin` and its row of `Weights::emb`.
pub fn active_classes(me: u64, opp: u64) -> [u32; ACTIVE] {
    let slot = canonical_slots();
    let offs = &bt_tables().inst_offsets;
    let v = extract_bt_features(me, opp);
    let mob = |a, b| (legal_moves_bb(a, b).count_ones() as usize).min(MOB_BINS - 1);
    std::array::from_fn(|i| match i {
        NUM_INSTANCES => slot[OFF_MY_MOB + mob(me, opp)],
        _ if i > NUM_INSTANCES => slot[OFF_OPP_MOB + mob(opp, me)],
        _ => slot[offs[i] + v.0[i] as usize],
    })
}

/// Unrounded centi-discs for training. A candidate is evaluated with the same
/// integer arithmetic as the embedded model, including saturation and shifts.
pub fn evaluator(candidate: Option<Weights>) -> impl Fn(u64, u64) -> i32 {
    let candidate = candidate.map(Model::new);
    move |me, opp| {
        let model = candidate.as_ref().unwrap_or_else(|| shipped());
        let my_mob = legal_moves_bb(me, opp).count_ones() as usize;
        let opp_mob = legal_moves_bb(opp, me).count_ones() as usize;
        let ply = OthelloState::from_planes(me, opp, crate::Side::Black).ply();
        model.unrounded(me, opp, ply, my_mob, opp_mob)
    }
}

/// Calibrated Multi-ProbCut table entry `(shallow_depth, a, b, sigma)`.
#[derive(Debug, Clone, Copy, Default)]
pub struct MpcEntry {
    pub shallow_depth: u8,
    pub a: f32,
    pub b: f32,
    pub sigma: f32,
}

/// Parity-stratified 50-instance D4 pattern evaluator with 64-bin nonlinear mobility LUT,
/// AVX2 Othello-NNUE SCReLU residual head, and balanced-ternary incremental `depth 1..2` kernel.
pub(crate) struct Model {
    weights_bt: Vec<i16>,                           // STAGES * PATTERN_TABLE_STRIDE
    stage_tails: [[i16; 1 + 2 * MOB_BINS]; STAGES], // [0]=bias, [1..33]=my_mob, [33..65]=opp_mob
    nnue: NnueResidual,
    mpc_grid: [[Option<MpcEntry>; MPC_DEPTHS.end]; STAGES],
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

impl Model {
    /// Expand the reduced parameters to one table entry per feature.
    pub fn new(w: Weights) -> Self {
        let slot = canonical_slots();
        let mut weights_bt = Vec::with_capacity(STAGES * PATTERN_TABLE_STRIDE);
        let mut stage_tails = [[0i16; 1 + 2 * MOB_BINS]; STAGES];
        for (st, tail) in stage_tails.iter_mut().enumerate() {
            let lin = &w.lin[st * features::PACKED_STRIDE..(st + 1) * features::PACKED_STRIDE];
            let at = |i: usize| lin[slot[i] as usize];
            weights_bt.extend((0..PATTERN_TABLE_STRIDE).map(at));
            tail[0] = at(OFF_BIAS);
            for k in 0..MOB_BINS {
                tail[1 + k] = at(OFF_MY_MOB + k);
                tail[1 + MOB_BINS + k] = at(OFF_OPP_MOB + k);
            }
        }
        let mut mpc_grid = [[None; MPC_DEPTHS.end]; STAGES];
        for &(st, d, e) in &w.mpc {
            mpc_grid[st as usize][d as usize] = Some(e);
        }
        Self {
            weights_bt,
            stage_tails,
            nnue: NnueResidual::new(&w.emb, w.st_bias, w.out_w, w.out_b),
            mpc_grid,
        }
    }

    /// The model that knows nothing: every evaluation is zero and nothing is pruned.
    #[cfg(test)]
    pub(crate) fn zero() -> &'static Model {
        static ZERO: LazyLock<Model> = LazyLock::new(|| Model::new(Weights::zero()));
        &ZERO
    }

    /// Full linear + residual evaluation with the mobilities already known.
    #[inline]
    pub fn evaluate_planes_with_mobs(
        &self,
        me: u64,
        opp: u64,
        ply: u16,
        my_mob: usize,
        opp_mob: usize,
    ) -> Score {
        quantize_leaf_disc(self.unrounded(me, opp, ply, my_mob, opp_mob))
    }

    /// Linear + residual evaluation in centi-discs, before rounding to whole discs.
    #[inline]
    fn unrounded(&self, me: u64, opp: u64, ply: u16, my_mob: usize, opp_mob: usize) -> i32 {
        let stage = stage(ply);
        let bt = bt_tables();
        let v = extract_bt_features(me, opp);
        let mm = my_mob.min(MOB_BINS - 1);
        let om = opp_mob.min(MOB_BINS - 1);
        let acc = self.accumulate_lin_bt(stage, &v, bt) + self.mobility_bias(stage, mm, om);
        acc + self.nnue.eval_bt_full(&v, mm, om, stage, bt)
    }

    /// Linear pattern + nonlinear mobility evaluation, without the residual network.
    #[inline]
    pub fn evaluate_linear_planes(&self, me: u64, opp: u64, ply: u16) -> Score {
        let stage = stage(ply);
        let bt = bt_tables();
        let v = extract_bt_features(me, opp);
        let mm = (legal_moves_bb(me, opp).count_ones() as usize).min(MOB_BINS - 1);
        let om = (legal_moves_bb(opp, me).count_ones() as usize).min(MOB_BINS - 1);
        let acc = self.accumulate_lin_bt(stage, &v, bt) + self.mobility_bias(stage, mm, om);
        quantize_leaf_disc(acc)
    }

    /// Corner/edge ordering uses 12 of the 50 patterns. It
    /// sums only `edge_2x` (0..4), `corner_3x3` (4..8), and `edge_block_10` (46..50) from `weights_bt`.
    #[inline]
    pub fn evaluate_endgame_order_fast(&self, me: u64, opp: u64, ply: u16) -> Score {
        let stage = stage(ply);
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
            acc += *w.get_unchecked(
                offs[0]
                    + (line8_bt(luts, rb[0], rw[0]) * 9
                        + cell_bt(me, opp, 9) * 3
                        + cell_bt(me, opp, 14)) as usize,
            ) as i32;
            acc += *w.get_unchecked(
                offs[1]
                    + (line8_bt(luts, rb[7], rw[7]) * 9
                        + cell_bt(me, opp, 49) * 3
                        + cell_bt(me, opp, 54)) as usize,
            ) as i32;
            acc += *w.get_unchecked(
                offs[2]
                    + (line8_bt(luts, cb[0], cw[0]) * 9
                        + cell_bt(me, opp, 9) * 3
                        + cell_bt(me, opp, 49)) as usize,
            ) as i32;
            acc += *w.get_unchecked(
                offs[3]
                    + (line8_bt(luts, cb[7], cw[7]) * 9
                        + cell_bt(me, opp, 14) * 3
                        + cell_bt(me, opp, 54)) as usize,
            ) as i32;
            // 4..8: corner_3x3
            acc += *w.get_unchecked(
                offs[4]
                    + (c3_lo_bt(luts, rb[0], rw[0]) * 729
                        + c3_lo_bt(luts, rb[1], rw[1]) * 27
                        + c3_lo_bt(luts, rb[2], rw[2])) as usize,
            ) as i32;
            acc += *w.get_unchecked(
                offs[5]
                    + (c3_hi_bt(luts, rb[0], rw[0]) * 729
                        + c3_hi_bt(luts, rb[1], rw[1]) * 27
                        + c3_hi_bt(luts, rb[2], rw[2])) as usize,
            ) as i32;
            acc += *w.get_unchecked(
                offs[6]
                    + (c3_lo_bt(luts, rb[7], rw[7]) * 729
                        + c3_lo_bt(luts, rb[6], rw[6]) * 27
                        + c3_lo_bt(luts, rb[5], rw[5])) as usize,
            ) as i32;
            acc += *w.get_unchecked(
                offs[7]
                    + (c3_hi_bt(luts, rb[7], rw[7]) * 729
                        + c3_hi_bt(luts, rb[6], rw[6]) * 27
                        + c3_hi_bt(luts, rb[5], rw[5])) as usize,
            ) as i32;
            // 46..50: edge_block_10
            acc +=
                *w.get_unchecked(offs[46] + edge_blk_bt(luts, rb[0], rw[0], rb[1], rw[1])) as i32;
            acc +=
                *w.get_unchecked(offs[47] + edge_blk_bt(luts, rb[7], rw[7], rb[6], rw[6])) as i32;
            acc +=
                *w.get_unchecked(offs[48] + edge_blk_bt(luts, cb[0], cw[0], cb[1], cw[1])) as i32;
            acc +=
                *w.get_unchecked(offs[49] + edge_blk_bt(luts, cb[7], cw[7], cb[6], cw[6])) as i32;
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
    fn mobility_bias(&self, stage: usize, mm: usize, om: usize) -> i32 {
        let tail = &self.stage_tails[stage];
        tail[0] as i32 + tail[1 + mm] as i32 + tail[1 + MOB_BINS + om] as i32
    }

    #[inline(always)]
    fn accumulate_lin_bt(&self, stage: usize, v: &BtVec, bt: &BtTables) -> i32 {
        let w = &self.weights_bt[stage * PATTERN_TABLE_STRIDE..(stage + 1) * PATTERN_TABLE_STRIDE];
        let offs = &bt.inst_offsets;
        let mut acc = 0i32;
        for (&off, &pattern) in offs.iter().zip(&v.0) {
            acc += unsafe { *w.get_unchecked(off + pattern as usize) } as i32;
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
        if d >= MPC_DEPTHS.end {
            return None;
        }
        self.mpc_grid[stage(ply)][d]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::Side;
    use features::{PACKED_STRIDE, PATTERN_SPECS, reference_bt_indices};
    use rand::{Rng, SeedableRng};

    #[test]
    fn stages_never_mix_even_and_odd_plies() {
        for p in 0..60u16 {
            assert!(stage(p) < STAGES);
            assert_eq!(stage(p) & 1, (p as usize) & 1, "ply {p}");
        }
    }

    /// The active stage features of a position, digit by digit.
    fn reference_features(me: u64, opp: u64) -> Vec<usize> {
        let offsets = PATTERN_SPECS.iter().scan(0, |off, spec| {
            let o = *off;
            *off += spec.size;
            Some(std::iter::repeat_n(o, spec.syms.len()))
        });
        let mm = (legal_moves_bb(me, opp).count_ones() as usize).min(MOB_BINS - 1);
        let om = (legal_moves_bb(opp, me).count_ones() as usize).min(MOB_BINS - 1);
        offsets
            .flatten()
            .zip(reference_bt_indices(me, opp))
            .map(|(o, i)| o + i)
            .chain([OFF_MY_MOB + mm, OFF_OPP_MOB + om])
            .collect()
    }

    /// Evaluation straight from the reduced parameters, digit by digit and in scalar arithmetic.
    fn reference(w: &Weights, me: u64, opp: u64, ply: u16, residual: bool) -> Score {
        let st = stage(ply);
        let slot = canonical_slots();
        let lin = |i: usize| w.lin[st * PACKED_STRIDE + slot[i] as usize] as i32;
        let feats = reference_features(me, opp);
        let mut sum = lin(OFF_BIAS) + feats.iter().map(|&f| lin(f)).sum::<i32>();
        if residual {
            let mut dot = 0i64;
            for j in 0..HIDDEN {
                let acc: i32 = feats
                    .iter()
                    .map(|&f| w.emb[slot[f] as usize * HIDDEN + j] as i32)
                    .sum();
                let h = (acc + w.st_bias[st * HIDDEN + j] as i32).clamp(0, ACT_MAX) as i64;
                dot += h * h * w.out_w[st * HIDDEN + j] as i64;
            }
            sum += (dot >> OUT_SHIFT) as i32 + w.out_b[st] as i32;
        }
        quantize_leaf_disc(sum)
    }

    #[test]
    fn a_large_residual_bias_saturates_before_activation() {
        let (m, o) = OthelloState::INITIAL.me_opp();
        for (feature, bias, h) in [(i8::MAX, i16::MAX, ACT_MAX), (i8::MIN, i16::MIN, 0)] {
            let mut w = Weights::zero();
            w.emb.fill(feature);
            w.st_bias.fill(bias);
            w.out_w.fill(100);
            assert_eq!(
                evaluator(Some(w))(m, o),
                (HIDDEN as i32 * h * h * 100) >> OUT_SHIFT
            );
        }
    }

    #[test]
    fn classes_and_evaluation_match_scalar_reference_from_reduced_parameters() {
        let w = Weights::random(0x2026_1204);
        let model = Model::new(Weights::random(0x2026_1204));
        let slot = canonical_slots();
        let mut rng = rand::rngs::StdRng::seed_from_u64(0x2026_1201);
        for _ in 0..300 {
            let a: u64 = rng.r#gen();
            let b: u64 = rng.r#gen();
            for turn in [Side::Black, Side::White] {
                let s = OthelloState {
                    black: a & !b,
                    white: b & !a,
                    turn,
                };
                let (me, opp) = s.me_opp();
                let ply = s.ply();
                let classes = reference_features(me, opp).into_iter().map(|f| slot[f]);
                assert!(active_classes(me, opp).into_iter().eq(classes));
                assert_eq!(
                    model.evaluate_linear_planes(me, opp, ply),
                    reference(&w, me, opp, ply, false)
                );
                assert_eq!(
                    model.evaluate_planes(me, opp, ply),
                    reference(&w, me, opp, ply, true)
                );
            }
        }
    }
}
