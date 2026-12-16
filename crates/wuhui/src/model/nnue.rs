//! Othello-NNUE residual: quantized embedding accumulator and SCReLU head on top of the
//! linear pattern backbone.

use super::features::{
    BtTables, BtVec, MOB_BINS, OFF_BIAS, OFF_MY_MOB, PATTERN_TABLE_STRIDE, canonical_slots,
};
use super::quantize_leaf_disc;
use super::{ACT_MAX, HIDDEN, OUT_SHIFT};
use crate::board::Score;

/// Quantized `int8/int16` nonlinear residual head (Othello-NNUE 1L-SCReLU) with per-stage output.
pub struct NnueResidual {
    emb_bt: Vec<i8>,   // PATTERN_TABLE_STRIDE * HIDDEN
    emb_mob: Vec<i8>,  // (2 * MOB_BINS) * HIDDEN
    st_bias: Vec<i16>, // STAGES * HIDDEN (ACT_SCALE)
    out_w: Vec<i16>,   // STAGES * HIDDEN (OUT_SCALE)
    out_b: Vec<i16>,   // STAGES (centi-discs)
}

impl NnueResidual {
    /// Expand the reduced embedding (one row per parameter class) to one row per feature.
    pub(crate) fn new(emb: &[i8], st_bias: Vec<i16>, out_w: Vec<i16>, out_b: Vec<i16>) -> Self {
        let slot = canonical_slots();
        let row = |i: usize| {
            let s = slot[i] as usize * HIDDEN;
            &emb[s..s + HIDDEN]
        };
        let emb_bt = (0..PATTERN_TABLE_STRIDE).flat_map(row).copied().collect();
        let emb_mob = (OFF_MY_MOB..OFF_BIAS).flat_map(row).copied().collect();
        Self {
            emb_bt,
            emb_mob,
            st_bias,
            out_w,
            out_b,
        }
    }

    #[inline(always)]
    fn add_i8_row(acc: &mut [i16; HIDDEN], row: *const i8) {
        #[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
        unsafe {
            use std::arch::x86_64::*;
            let ap = acc.as_mut_ptr() as *mut __m256i;
            let chunks = HIDDEN / 16;
            for k in 0..chunks {
                let e = _mm256_cvtepi8_epi16(_mm_loadu_si128(row.add(k * 16) as *const __m128i));
                let cur = _mm256_loadu_si256(ap.add(k));
                _mm256_storeu_si256(ap.add(k), _mm256_add_epi16(cur, e));
            }
        }
        #[cfg(not(all(target_arch = "x86_64", target_feature = "avx2")))]
        unsafe {
            for j in 0..HIDDEN {
                acc[j] = acc[j].wrapping_add(*row.add(j) as i16);
            }
        }
    }

    #[inline(always)]
    fn delta_i8_rows(acc: &mut [i16; HIDDEN], new_row: *const i8, old_row: *const i8) {
        #[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
        unsafe {
            use std::arch::x86_64::*;
            let ap = acc.as_mut_ptr() as *mut __m256i;
            let chunks = HIDDEN / 16;
            for k in 0..chunks {
                let en =
                    _mm256_cvtepi8_epi16(_mm_loadu_si128(new_row.add(k * 16) as *const __m128i));
                let eo =
                    _mm256_cvtepi8_epi16(_mm_loadu_si128(old_row.add(k * 16) as *const __m128i));
                let cur = _mm256_loadu_si256(ap.add(k));
                let upd = _mm256_add_epi16(_mm256_sub_epi16(cur, eo), en);
                _mm256_storeu_si256(ap.add(k), upd);
            }
        }
        #[cfg(not(all(target_arch = "x86_64", target_feature = "avx2")))]
        unsafe {
            for j in 0..HIDDEN {
                acc[j] = acc[j]
                    .wrapping_sub(*old_row.add(j) as i16)
                    .wrapping_add(*new_row.add(j) as i16);
            }
        }
    }

    /// Overflow-proof 13-cycle AVX2 SCReLU + dot product head (identical bit-for-bit to scalar!).
    #[inline(always)]
    fn screlu_head(&self, acc: &[i16; HIDDEN], stage: usize) -> i32 {
        let base = stage * HIDDEN;
        let sb = &self.st_bias[base..base + HIDDEN];
        let ow = &self.out_w[base..base + HIDDEN];
        let ob = self.out_b[stage] as i32;

        #[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
        let dot_i64: i64 = unsafe {
            use std::arch::x86_64::*;
            let zero = _mm256_setzero_si256();
            let v127 = _mm256_set1_epi16(ACT_MAX as i16);
            let ap = acc.as_ptr() as *const __m256i;
            let bp = sb.as_ptr() as *const __m256i;
            let wp = ow.as_ptr() as *const __m256i;

            let mut total: i64 = 0;
            let chunks = HIDDEN / 16;
            for k in 0..chunks {
                // Saturation followed by [0, ACT_MAX] is identical to the scalar
                // i32 clamp, even for a bias at either limit of i16.
                let h =
                    _mm256_adds_epi16(_mm256_loadu_si256(ap.add(k)), _mm256_loadu_si256(bp.add(k)));
                let c = _mm256_min_epi16(_mm256_max_epi16(h, zero), v127);
                let sq = _mm256_mullo_epi16(c, c);
                let prod = _mm256_madd_epi16(sq, _mm256_loadu_si256(wp.add(k)));
                let mut lanes = [0i32; 8];
                _mm256_storeu_si256(lanes.as_mut_ptr() as *mut __m256i, prod);
                total += (lanes[0] as i64)
                    + (lanes[1] as i64)
                    + (lanes[2] as i64)
                    + (lanes[3] as i64)
                    + (lanes[4] as i64)
                    + (lanes[5] as i64)
                    + (lanes[6] as i64)
                    + (lanes[7] as i64);
            }
            total
        };

        #[cfg(not(all(target_arch = "x86_64", target_feature = "avx2")))]
        let dot_i64: i64 = {
            let mut total: i64 = 0;
            for j in 0..HIDDEN {
                let h = (acc[j] as i32 + sb[j] as i32).clamp(0, ACT_MAX);
                let sq = (h * h) as i64;
                total += sq * (ow[j] as i64);
            }
            total
        };

        ((dot_i64 >> OUT_SHIFT) as i32) + ob
    }

    #[inline(always)]
    pub(crate) fn accumulate_bt(&self, v: &BtVec, bt: &BtTables) -> [i16; HIDDEN] {
        let mut acc = [0i16; HIDDEN];
        let offs = &bt.inst_offsets;
        let base_ptr = self.emb_bt.as_ptr();
        for (&off, &pattern) in offs.iter().zip(&v.0) {
            let idx = off + pattern as usize;
            Self::add_i8_row(&mut acc, unsafe { base_ptr.add(idx * HIDDEN) });
        }
        acc
    }

    /// Differential update of ONLY the ~15 changed NNUE embedding rows (`i8 -> i16` AVX2).
    #[inline(always)]
    pub(crate) fn diff_h_only(
        &self,
        base_h: &[i16; HIDDEN],
        base_v: &BtVec,
        child_v: &BtVec,
        bt: &BtTables,
    ) -> [i16; HIDDEN] {
        let mut acc = *base_h;
        let offs = &bt.inst_offsets;
        let emb_ptr = self.emb_bt.as_ptr();

        #[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
        unsafe {
            use std::arch::x86_64::*;
            let bp = base_v.0.as_ptr() as *const __m256i;
            let cp = child_v.0.as_ptr() as *const __m256i;
            for chunk in 0..4usize {
                let eq = _mm256_cmpeq_epi16(
                    _mm256_load_si256(bp.add(chunk)),
                    _mm256_load_si256(cp.add(chunk)),
                );
                let mut m = (!(_mm256_movemask_epi8(eq) as u32))
                    & if chunk == 3 { 0x0000_0005 } else { 0x5555_5555 };
                let base_i = chunk * 16;
                while m != 0 {
                    let i = base_i + (m.trailing_zeros() >> 1) as usize;
                    m &= m - 1;
                    let o = offs[i];
                    let new_idx = o + child_v.0[i] as usize;
                    let old_idx = o + base_v.0[i] as usize;
                    Self::delta_i8_rows(
                        &mut acc,
                        emb_ptr.add(new_idx * HIDDEN),
                        emb_ptr.add(old_idx * HIDDEN),
                    );
                }
            }
        }

        #[cfg(not(all(target_arch = "x86_64", target_feature = "avx2")))]
        unsafe {
            for (i, &o) in offs.iter().enumerate() {
                let nv = child_v.0[i];
                let ov = base_v.0[i];
                if nv != ov {
                    Self::delta_i8_rows(
                        &mut acc,
                        emb_ptr.add((o + nv as usize) * HIDDEN),
                        emb_ptr.add((o + ov as usize) * HIDDEN),
                    );
                }
            }
        }

        acc
    }

    #[inline(always)]
    pub(crate) fn finish_leaf_from_lin(
        &self,
        mut acc: [i16; HIDDEN],
        lin_total: i32,
        my_mob: usize,
        opp_mob: usize,
        stage: usize,
    ) -> Score {
        let mob_ptr = self.emb_mob.as_ptr();
        Self::add_i8_row(&mut acc, unsafe { mob_ptr.add(my_mob * HIDDEN) });
        Self::add_i8_row(&mut acc, unsafe {
            mob_ptr.add((MOB_BINS + opp_mob) * HIDDEN)
        });
        quantize_leaf_disc(lin_total + self.screlu_head(&acc, stage))
    }

    #[inline(always)]
    pub(crate) fn eval_bt_full(
        &self,
        v: &BtVec,
        my_mob: usize,
        opp_mob: usize,
        stage: usize,
        bt: &BtTables,
    ) -> i32 {
        let mut acc = self.accumulate_bt(v, bt);
        let mob_ptr = self.emb_mob.as_ptr();
        Self::add_i8_row(&mut acc, unsafe { mob_ptr.add(my_mob * HIDDEN) });
        Self::add_i8_row(&mut acc, unsafe {
            mob_ptr.add((MOB_BINS + opp_mob) * HIDDEN)
        });
        self.screlu_head(&acc, stage)
    }
}
