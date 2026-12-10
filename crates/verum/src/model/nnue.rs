//! Othello-NNUE residual: quantized embedding accumulator and SCReLU head on top of the
//! linear pattern backbone.

use super::features::{
    BtTables, BtVec, MOB_BINS, NUM_INSTANCES, PATTERN_TABLE_STRIDE, bt_to_old_table,
};
use super::quantize_leaf_disc;
use crate::board::Score;

/// Stage-shared quantized `int8/int16` nonlinear residual head (Othello-NNUE V3 1L-SCReLU).
#[derive(Clone)]
pub struct NnueResidual {
    pub hidden: usize,
    pub emb_bt: Vec<i8>,   // PATTERN_TABLE_STRIDE * hidden
    pub emb_mob: Vec<i8>,  // (2 * MOB_BINS) * hidden
    pub st_bias: Vec<i16>, // num_stages * hidden (scale 64)
    pub out_w: Vec<i16>,   // num_stages * hidden (SCReLU scale 400)
    pub out_b: Vec<i16>,   // num_stages (centi-discs)
}

impl NnueResidual {
    pub fn new(
        hidden: usize,
        num_stages: usize,
        emb_old: Vec<i8>,
        st_bias: Vec<i16>,
        out_w: Vec<i16>,
        out_b: Vec<i16>,
    ) -> Self {
        let feat_space = PATTERN_TABLE_STRIDE + 2 * MOB_BINS;
        assert_eq!(emb_old.len(), feat_space * hidden);
        let bt_to_old = bt_to_old_table();
        let mut emb_bt = vec![0i8; PATTERN_TABLE_STRIDE * hidden];
        for i in 0..PATTERN_TABLE_STRIDE {
            let src_off = bt_to_old[i] * hidden;
            let dst_off = i * hidden;
            emb_bt[dst_off..dst_off + hidden].copy_from_slice(&emb_old[src_off..src_off + hidden]);
        }
        let emb_mob = emb_old[PATTERN_TABLE_STRIDE * hidden..].to_vec();
        Self::from_bt(hidden, num_stages, emb_bt, emb_mob, st_bias, out_w, out_b)
    }

    /// All-zero residual: the evaluator reduces exactly to its linear backbone.
    #[cfg(test)]
    pub(crate) fn zero(hidden: usize, num_stages: usize) -> Self {
        let feat_space = PATTERN_TABLE_STRIDE + 2 * MOB_BINS;
        Self::new(
            hidden,
            num_stages,
            vec![0; feat_space * hidden],
            vec![0; num_stages * hidden],
            vec![0; num_stages * hidden],
            vec![0; num_stages],
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn from_bt(
        hidden: usize,
        num_stages: usize,
        emb_bt: Vec<i8>,
        emb_mob: Vec<i8>,
        st_bias: Vec<i16>,
        out_w: Vec<i16>,
        out_b: Vec<i16>,
    ) -> Self {
        assert!(hidden == 32 || hidden == 64, "NNUE hidden must be 32 or 64");
        assert_eq!(emb_bt.len(), PATTERN_TABLE_STRIDE * hidden);
        assert_eq!(emb_mob.len(), 2 * MOB_BINS * hidden);
        assert_eq!(st_bias.len(), num_stages * hidden);
        assert_eq!(out_w.len(), num_stages * hidden);
        assert_eq!(out_b.len(), num_stages);
        Self {
            hidden,
            emb_bt,
            emb_mob,
            st_bias,
            out_w,
            out_b,
        }
    }

    /// Read the canonical old-indexed embedding row without retaining a duplicate `emb_old` table.
    #[cfg(test)]
    #[inline]
    pub(crate) fn emb_old_row(&self, old_idx: usize) -> &[i8] {
        let h = self.hidden;
        if old_idx < PATTERN_TABLE_STRIDE {
            let bt_idx = bt_to_old_table()[old_idx];
            &self.emb_bt[bt_idx * h..(bt_idx + 1) * h]
        } else {
            let mob_idx = old_idx - PATTERN_TABLE_STRIDE;
            &self.emb_mob[mob_idx * h..(mob_idx + 1) * h]
        }
    }

    #[inline(always)]
    fn add_i8_row<const H: usize>(acc: &mut [i16; H], row: *const i8) {
        #[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
        unsafe {
            use std::arch::x86_64::*;
            let ap = acc.as_mut_ptr() as *mut __m256i;
            let chunks = H / 16;
            for k in 0..chunks {
                let e = _mm256_cvtepi8_epi16(_mm_loadu_si128(row.add(k * 16) as *const __m128i));
                let cur = _mm256_loadu_si256(ap.add(k));
                _mm256_storeu_si256(ap.add(k), _mm256_add_epi16(cur, e));
            }
        }
        #[cfg(not(all(target_arch = "x86_64", target_feature = "avx2")))]
        unsafe {
            for j in 0..H {
                acc[j] = acc[j].wrapping_add(*row.add(j) as i16);
            }
        }
    }

    #[inline(always)]
    fn delta_i8_rows<const H: usize>(acc: &mut [i16; H], new_row: *const i8, old_row: *const i8) {
        #[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
        unsafe {
            use std::arch::x86_64::*;
            let ap = acc.as_mut_ptr() as *mut __m256i;
            let chunks = H / 16;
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
            for j in 0..H {
                acc[j] = acc[j]
                    .wrapping_sub(*old_row.add(j) as i16)
                    .wrapping_add(*new_row.add(j) as i16);
            }
        }
    }

    /// Overflow-proof 13-cycle AVX2 SCReLU + dot product head (identical bit-for-bit to scalar!).
    #[inline(always)]
    fn screlu_head<const H: usize>(&self, acc: &[i16; H], stage: usize) -> i32 {
        let base = stage * H;
        let sb = &self.st_bias[base..base + H];
        let ow = &self.out_w[base..base + H];
        let ob = self.out_b[stage] as i32;

        #[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
        let dot_i64: i64 = unsafe {
            use std::arch::x86_64::*;
            let zero = _mm256_setzero_si256();
            let v127 = _mm256_set1_epi16(127);
            let ap = acc.as_ptr() as *const __m256i;
            let bp = sb.as_ptr() as *const __m256i;
            let wp = ow.as_ptr() as *const __m256i;

            let mut total: i64 = 0;
            let chunks = H / 16;
            for k in 0..chunks {
                let h =
                    _mm256_add_epi16(_mm256_loadu_si256(ap.add(k)), _mm256_loadu_si256(bp.add(k)));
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
            for j in 0..H {
                let h = (acc[j] as i32 + sb[j] as i32).clamp(0, 127);
                let sq = (h * h) as i64;
                total += sq * (ow[j] as i64);
            }
            total
        };

        ((dot_i64 >> 16) as i32) + ob
    }

    #[cfg(test)]
    #[inline(always)]
    pub(crate) fn eval_old_indices<const H: usize>(
        &self,
        idxs: &[u32; NUM_INSTANCES],
        my_mob: usize,
        opp_mob: usize,
        stage: usize,
    ) -> i32 {
        let mut acc = [0i16; H];
        for &idx in idxs {
            Self::add_i8_row::<H>(&mut acc, self.emb_old_row(idx as usize).as_ptr());
        }
        let mob_ptr = self.emb_mob.as_ptr();
        Self::add_i8_row::<H>(&mut acc, unsafe { mob_ptr.add(my_mob * H) });
        Self::add_i8_row::<H>(&mut acc, unsafe { mob_ptr.add((MOB_BINS + opp_mob) * H) });
        self.screlu_head::<H>(&acc, stage)
    }

    #[inline(always)]
    pub(crate) fn accumulate_bt<const H: usize>(&self, v: &BtVec, bt: &BtTables) -> [i16; H] {
        let mut acc = [0i16; H];
        let offs = &bt.inst_offsets;
        let base_ptr = self.emb_bt.as_ptr();
        for i in 0..NUM_INSTANCES {
            let idx = offs[i] + v.0[i] as usize;
            Self::add_i8_row::<H>(&mut acc, unsafe { base_ptr.add(idx * H) });
        }
        acc
    }

    /// Differential update of ONLY the ~15 changed NNUE embedding rows (`i8 -> i16` AVX2).
    #[inline(always)]
    pub(crate) fn diff_h_only<const H: usize>(
        &self,
        base_h: &[i16; H],
        base_v: &BtVec,
        child_v: &BtVec,
        bt: &BtTables,
    ) -> [i16; H] {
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
                    Self::delta_i8_rows::<H>(
                        &mut acc,
                        emb_ptr.add(new_idx * H),
                        emb_ptr.add(old_idx * H),
                    );
                }
            }
        }

        #[cfg(not(all(target_arch = "x86_64", target_feature = "avx2")))]
        unsafe {
            for i in 0..NUM_INSTANCES {
                let nv = child_v.0[i];
                let ov = base_v.0[i];
                if nv != ov {
                    let o = offs[i];
                    Self::delta_i8_rows::<H>(
                        &mut acc,
                        emb_ptr.add((o + nv as usize) * H),
                        emb_ptr.add((o + ov as usize) * H),
                    );
                }
            }
        }

        acc
    }

    #[inline(always)]
    pub(crate) fn finish_leaf_from_lin<const H: usize>(
        &self,
        mut acc: [i16; H],
        lin_total: i32,
        my_mob: usize,
        opp_mob: usize,
        stage: usize,
    ) -> Score {
        let mob_ptr = self.emb_mob.as_ptr();
        Self::add_i8_row::<H>(&mut acc, unsafe { mob_ptr.add(my_mob * H) });
        Self::add_i8_row::<H>(&mut acc, unsafe { mob_ptr.add((MOB_BINS + opp_mob) * H) });
        quantize_leaf_disc(lin_total + self.screlu_head::<H>(&acc, stage))
    }

    #[inline(always)]
    pub(crate) fn eval_bt_full<const H: usize>(
        &self,
        v: &BtVec,
        my_mob: usize,
        opp_mob: usize,
        stage: usize,
        bt: &BtTables,
    ) -> i32 {
        let mut acc = self.accumulate_bt::<H>(v, bt);
        let mob_ptr = self.emb_mob.as_ptr();
        Self::add_i8_row::<H>(&mut acc, unsafe { mob_ptr.add(my_mob * H) });
        Self::add_i8_row::<H>(&mut acc, unsafe { mob_ptr.add((MOB_BINS + opp_mob) * H) });
        self.screlu_head::<H>(&acc, stage)
    }
}
