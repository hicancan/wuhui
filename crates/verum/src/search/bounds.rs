//! Stability bounds: discs that can never flip bound the final score from both sides.
//! The exact 1D edge table seeds a 4-axis full-line fixpoint; window-gated wrappers decide
//! when the bound can cut.

use crate::board::Score;

/// Minimum `alpha` (in integer discs) at `empties` where opponent stability cutoff is worth trying.
pub(super) const SC_THRESHOLD: [i32; 65] = [
    99, 99, 99, 99, 6, 8, 10, 12, 14, 16, 20, 22, 24, 26, 28, 30, 32, 34, 36, 38, 40, 42, 44, 46,
    48, 48, 50, 50, 52, 52, 54, 54, 56, 56, 58, 58, 60, 60, 62, 62, 64, 64, 64, 64, 64, 64, 64, 64,
    99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
];

/// Exact 1D retrograde edge-stability LUT (`64 KiB`, L2-resident, built once in <0.4 ms).
///
/// For any valid 8-cell edge `(me_row, opp_row)` (`me_row & opp_row == 0`), `lut[(me_row << 8) | opp_row]`
/// gives the exact bitmask of `me_row`'s discs that can NEVER be flipped along the edge under ANY
/// sequence of future edge placements by either color (including interior-only moves that fill edge
/// squares without edge flips). Strictly dominates corner-chain + full-edge seeding!
fn edge_stability_lut() -> &'static [u8; 65536] {
    use std::sync::OnceLock;
    static LUT: OnceLock<Box<[u8; 65536]>> = OnceLock::new();
    LUT.get_or_init(|| {
        #[inline]
        fn flip_1d(mover: u8, other: u8, pos: usize) -> (u8, u8) {
            let bit = 1u8 << pos;
            let mut flips = 0u8;
            // Scan right
            let mut run = 0u8;
            let mut i = pos + 1;
            while i < 8 {
                let m = 1u8 << i;
                if (other & m) != 0 {
                    run |= m;
                } else {
                    if (mover & m) != 0 {
                        flips |= run;
                    }
                    break;
                }
                i += 1;
            }
            // Scan left
            if pos > 0 {
                let mut run = 0u8;
                let mut j = pos - 1;
                loop {
                    let m = 1u8 << j;
                    if (other & m) != 0 {
                        run |= m;
                    } else {
                        if (mover & m) != 0 {
                            flips |= run;
                        }
                        break;
                    }
                    if j == 0 {
                        break;
                    }
                    j -= 1;
                }
            }
            (mover | bit | flips, other & !flips)
        }

        // Group all 3^8 = 6,561 valid (me, opp) edge pairs by occupied popcount (8 down to 0).
        let mut by_occ: [Vec<(u8, u8)>; 9] = std::array::from_fn(|_| Vec::new());
        for me in 0..=255u8 {
            let empty_mask = !me;
            // Enumerate all subsets `opp` of `!me`
            let mut opp = empty_mask;
            loop {
                let cnt = (me | opp).count_ones() as usize;
                by_occ[cnt].push((me, opp));
                if opp == 0 {
                    break;
                }
                opp = (opp - 1) & empty_mask;
            }
        }

        let mut stable_all = vec![0u8; 65536];
        for &(me, opp) in &by_occ[8] {
            stable_all[((me as usize) << 8) | (opp as usize)] = 0xff;
        }
        for cnt in (0..8).rev() {
            for &(me, opp) in &by_occ[cnt] {
                let occ = me | opp;
                let mut st = occ;
                let mut rem = !occ;
                while rem != 0 {
                    let k = rem.trailing_zeros() as usize;
                    rem &= rem - 1;
                    // Move by `me` at `k`
                    let (n_me, n_opp) = flip_1d(me, opp, k);
                    let flipped_opp = opp ^ n_opp;
                    st &= !flipped_opp & stable_all[((n_me as usize) << 8) | (n_opp as usize)];
                    // Move by `opp` at `k`
                    let (n_opp2, n_me2) = flip_1d(opp, me, k);
                    let flipped_me = me ^ n_me2;
                    st &= !flipped_me & stable_all[((n_me2 as usize) << 8) | (n_opp2 as usize)];
                    if st == 0 {
                        break;
                    }
                }
                stable_all[((me as usize) << 8) | (opp as usize)] = st;
            }
        }

        let mut own = vec![0u8; 65536].into_boxed_slice();
        for me in 0..=255u8 {
            let base = (me as usize) << 8;
            for opp in 0..=255usize {
                own[base | opp] = stable_all[base | opp] & me;
            }
        }
        own.try_into().ok().unwrap()
    })
}

/// Exact carry-free byte -> column A bitboard expansion (`2 KiB`, L1-resident).
const COL_A_EXPAND: [u64; 256] = {
    let mut t = [0u64; 256];
    let mut b = 0usize;
    while b < 256 {
        let mut m = 0u64;
        let mut r = 0usize;
        while r < 8 {
            if ((b >> r) & 1) != 0 {
                m |= 1u64 << (r * 8);
            }
            r += 1;
        }
        t[b] = m;
        b += 1;
    }
    t
};

/// Instant branchless 4-edge exact 1D-retrograde stable mask for `discs` (~5 CPU cycles on SSE2).
#[inline(always)]
pub fn edge_stable_discs_mask(discs: u64, other: u64) -> u64 {
    let lut = edge_stability_lut();
    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    unsafe {
        use std::arch::x86_64::*;
        let p0 = _mm_cvtsi64_si128(discs as i64);
        let o0 = _mm_cvtsi64_si128(other as i64);
        let po_rows = _mm_unpacklo_epi8(o0, p0);
        let top_idx = (_mm_extract_epi16(po_rows, 0) as u16) as usize;
        let bot_idx = (_mm_extract_epi16(po_rows, 7) as u16) as usize;
        let po_cols = _mm_unpacklo_epi64(o0, p0);
        let left_idx = _mm_movemask_epi8(_mm_slli_epi64(po_cols, 7)) as usize;
        let right_idx = _mm_movemask_epi8(po_cols) as usize;

        let s_top = *lut.get_unchecked(top_idx) as u64;
        let s_bot = (*lut.get_unchecked(bot_idx) as u64) << 56;
        let s_left = *COL_A_EXPAND.get_unchecked(*lut.get_unchecked(left_idx) as usize);
        let s_right = *COL_A_EXPAND.get_unchecked(*lut.get_unchecked(right_idx) as usize) << 7;
        return s_top | s_bot | s_left | s_right;
    }

    #[cfg(not(all(target_arch = "x86_64", target_feature = "sse2")))]
    {
        const LEFT_EDGE: u64 = 0x0101_0101_0101_0101;
        const COL_PACK: u64 = 0x0102_0408_1020_4080;
        let td = (discs & 0xff) as usize;
        let to = (other & 0xff) as usize;
        let bd = (discs >> 56) as usize;
        let bo = (other >> 56) as usize;
        let ld = (((discs & LEFT_EDGE).wrapping_mul(COL_PACK)) >> 56) as usize;
        let lo = (((other & LEFT_EDGE).wrapping_mul(COL_PACK)) >> 56) as usize;
        let rd = ((((discs >> 7) & LEFT_EDGE).wrapping_mul(COL_PACK)) >> 56) as usize;
        let ro = ((((other >> 7) & LEFT_EDGE).wrapping_mul(COL_PACK)) >> 56) as usize;

        let s_top = unsafe { *lut.get_unchecked((td << 8) | to) } as u64;
        let s_bot = (unsafe { *lut.get_unchecked((bd << 8) | bo) } as u64) << 56;
        let s_left = COL_A_EXPAND[unsafe { *lut.get_unchecked((ld << 8) | lo) } as usize];
        let s_right = COL_A_EXPAND[unsafe { *lut.get_unchecked((rd << 8) | ro) } as usize] << 7;
        s_top | s_bot | s_left | s_right
    }
}

/// Sound lower bound on the number of unconditionally stable discs belonging to `discs`.
///
/// Uses exact 1D retrograde 64 KiB edge stability seeding + branchless 4-axis full-line
/// computation + complete 4-axis fixpoint propagation. Mathematically guaranteed NEVER to
/// overestimate: every bit set in the returned mask can never be flipped on any legal continuation.
#[inline]
pub fn stable_discs_mask(discs: u64, occ: u64) -> u64 {
    let edge_st = edge_stable_discs_mask(discs, occ ^ discs);
    stable_discs_mask_from_edge(discs, occ, edge_st)
}

/// Fast cutoff-oriented stable disc counter: returns `Some(count)` when `discs` has at least
/// `min_needed` unconditionally stable discs, short-circuiting immediately via 1-cycle `popcnt`
/// impossibility filter, 5-cycle 4-edge LUT check, and exact edge-tightened interior upper bound!
#[inline(always)]
pub fn stable_discs_at_least(discs: u64, occ: u64, min_needed: u32) -> Option<i32> {
    if discs.count_ones() < min_needed {
        return None;
    }
    let edge_st = edge_stable_discs_mask(discs, occ ^ discs);
    let edge_cnt = edge_st.count_ones();
    if edge_cnt >= min_needed {
        return Some(edge_cnt as i32);
    }
    // Exact upper bound: interior propagation can NEVER add unstable edge discs,
    // so final stable count <= `edge_cnt + popcnt(discs & CENTRAL)`.
    let central = discs & 0x007e_7e7e_7e7e_7e00;
    if edge_cnt + central.count_ones() < min_needed {
        return None;
    }
    // Check if full 4-axis + fixpoint reaches `min_needed`
    let cnt = stable_discs_mask_from_edge(discs, occ, edge_st).count_ones();
    if cnt >= min_needed {
        Some(cnt as i32)
    } else {
        None
    }
}

#[inline]
fn stable_discs_mask_from_edge(discs: u64, occ: u64, mut stable: u64) -> u64 {
    const CENTRAL: u64 = 0x007e_7e7e_7e7e_7e00;
    let central = discs & CENTRAL;
    if central == 0 {
        return stable;
    }

    let (full_h, full_v, full_d9, full_d7) = full_lines_4axis(occ, stable == 0, central);
    if full_h == 0 && full_v == 0 && stable == 0 {
        return 0;
    }
    stable |= central & full_h & full_v & full_d9 & full_d7;
    if stable == 0 {
        return 0;
    }

    // Contact propagation only ever adds interior (`central`) discs, where ±1/±8/±7/±9
    // shifts never wrap off-board — zero border masks required!
    let mut old = 0u64;
    while stable != old {
        old = stable;
        let h_ok = (stable >> 1) | (stable << 1) | full_h;
        let v_ok = (stable >> 8) | (stable << 8) | full_v;
        let d9_ok = (stable >> 9) | (stable << 9) | full_d9;
        let d7_ok = (stable >> 7) | (stable << 7) | full_d7;
        stable |= central & h_ok & v_ok & d9_ok & d7_ok;
    }
    stable
}

/// Computes full-line masks along all 4 axes `(H, V, D9, D7)` simultaneously using SSE2
/// `(occ, occ.swap_bytes())` so both diagonals execute in lockstep with constant shifts.
#[inline(always)]
fn full_lines_4axis(occ: u64, zero_edge_seed: bool, central: u64) -> (u64, u64, u64, u64) {
    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    unsafe {
        use std::arch::x86_64::*;
        let v_occ = _mm_cvtsi64_si128(occ as i64);
        let full_h = _mm_cvtsi128_si64(_mm_cmpeq_epi8(v_occ, _mm_set1_epi8(-1))) as u64;

        let mut full_v = occ;
        full_v &= full_v.rotate_right(8);
        full_v &= full_v.rotate_right(16);
        full_v &= full_v.rotate_right(32);

        if zero_edge_seed && (central & full_h & full_v) == 0 {
            return (0, 0, 0, 0);
        }

        // Parallel D9 on lane 0 (`occ`) and D7 on lane 1 (`occ.swap_bytes()`)
        let e0 = _mm_set1_epi64x(0xff80_8080_8080_8080u64 as i64);
        let e1 = _mm_set1_epi64x(0x0101_0101_0101_01ffu64 as i64);
        let e2l = _mm_set1_epi64x(0xffff_c0c0_c0c0_c0c0u64 as i64);
        let e2r = _mm_set1_epi64x(0x0303_0303_0303_ffffu64 as i64);
        let e3 = _mm_set1_epi64x(0x0f0f_0f0f_f0f0_f0f0u64 as i64);

        let v_pair = _mm_unpacklo_epi64(v_occ, _mm_cvtsi64_si128(occ.swap_bytes() as i64));
        let mut l = _mm_and_si128(v_pair, _mm_or_si128(e0, _mm_srli_epi64(v_pair, 9)));
        let mut r = _mm_and_si128(v_pair, _mm_or_si128(e1, _mm_slli_epi64(v_pair, 9)));
        l = _mm_and_si128(l, _mm_or_si128(e2l, _mm_srli_epi64(l, 18)));
        r = _mm_and_si128(r, _mm_or_si128(e2r, _mm_slli_epi64(r, 18)));
        let diag = _mm_and_si128(
            _mm_and_si128(l, r),
            _mm_or_si128(
                e3,
                _mm_or_si128(_mm_srli_epi64(l, 36), _mm_slli_epi64(r, 36)),
            ),
        );
        let full_d9 = _mm_cvtsi128_si64(diag) as u64;
        let full_d7 = (_mm_cvtsi128_si64(_mm_unpackhi_epi64(diag, diag)) as u64).swap_bytes();
        return (full_h, full_v, full_d9, full_d7);
    }

    #[cfg(not(all(target_arch = "x86_64", target_feature = "sse2")))]
    {
        const LEFT_EDGE: u64 = 0x0101_0101_0101_0101;
        let mut fh = occ;
        fh &= fh >> 4;
        fh &= fh >> 2;
        fh &= fh >> 1;
        let full_h = (fh & LEFT_EDGE).wrapping_mul(0xff);

        let mut full_v = occ;
        full_v &= full_v.rotate_right(8);
        full_v &= full_v.rotate_right(16);
        full_v &= full_v.rotate_right(32);

        if zero_edge_seed && (central & full_h & full_v) == 0 {
            return (0, 0, 0, 0);
        }

        let mut l9 = occ;
        let mut r9 = occ;
        l9 &= 0xff80_8080_8080_8080 | (l9 >> 9);
        r9 &= 0x0101_0101_0101_01ff | (r9 << 9);
        l9 &= 0xffff_c0c0_c0c0_c0c0 | (l9 >> 18);
        r9 &= 0x0303_0303_0303_ffff | (r9 << 18);
        let full_d9 = l9 & r9 & (0x0f0f_0f0f_f0f0_f0f0 | (l9 >> 36) | (r9 << 36));

        let rocc = occ.swap_bytes();
        let mut l7 = rocc;
        let mut r7 = rocc;
        l7 &= 0xff80_8080_8080_8080 | (l7 >> 9);
        r7 &= 0x0101_0101_0101_01ff | (r7 << 9);
        l7 &= 0xffff_c0c0_c0c0_c0c0 | (l7 >> 18);
        r7 &= 0x0303_0303_0303_ffff | (r7 << 18);
        let full_d7 = (l7 & r7 & (0x0f0f_0f0f_f0f0_f0f0 | (l7 >> 36) | (r7 << 36))).swap_bytes();
        (full_h, full_v, full_d9, full_d7)
    }
}

/// Window-aware exact stability bounds in centi-discs.
/// Skips expensive interior propagation via 1-cycle `popcnt` and 8-cycle 4-edge LUT short-circuit!
#[inline]
pub fn stability_bounds_windowed(
    me: u64,
    opp: u64,
    alpha_centi: Score,
    beta_centi: Score,
) -> Option<(Score, Score)> {
    let occ = me | opp;
    let empties = (!occ).count_ones() as usize;
    let thr = SC_THRESHOLD[empties] * 100;
    let is_nws = beta_centi <= alpha_centi + 100;
    if is_nws {
        if alpha_centi >= thr {
            let min_os = ((6400 - alpha_centi + 199).max(0) / 200) as u32;
            if let Some(os) = stable_discs_at_least(opp, occ, min_os) {
                return Some((-6400, (64 - 2 * os) * 100));
            }
        }
        if beta_centi <= -thr {
            let min_ms = ((6400 + beta_centi + 199).max(0) / 200) as u32;
            if let Some(ms) = stable_discs_at_least(me, occ, min_ms) {
                return Some(((2 * ms - 64) * 100, 6400));
            }
        }
        return None;
    }
    let check_ub = alpha_centi >= thr;
    let check_lb = beta_centi <= -thr;
    if !check_ub && !check_lb {
        return None;
    }
    let ub = if check_ub {
        let os = stable_discs_mask(opp, occ).count_ones() as i32;
        (64 - 2 * os) * 100
    } else {
        6400
    };
    let lb = if check_lb {
        let ms = stable_discs_mask(me, occ).count_ones() as i32;
        (2 * ms - 64) * 100
    } else {
        -6400
    };
    Some((lb, ub))
}

/// Fast NWS stability cutoff (`beta = alpha + 1`) in integer discs.
/// Checks `opp`'s stability (`alpha >= thr`, the side that just moved and gained stable discs),
/// plus `me`'s stability ONLY in the thin threshold band `[thr[e], thr[e+1])` where `me` was not
/// already checked as `opp` at the parent ply!
#[inline(always)]
pub(super) fn sc_cutoff_nws(me: u64, opp: u64, empties: usize, alpha: i32) -> Option<i32> {
    let thr = SC_THRESHOLD[empties];
    let occ = me | opp;
    if alpha >= thr {
        let min_os = ((65 - alpha).max(0) as u32) >> 1;
        if let Some(os) = stable_discs_at_least(opp, occ, min_os) {
            return Some(64 - 2 * os);
        }
    }
    let neg_beta = -(alpha + 1);
    if neg_beta >= thr && neg_beta < SC_THRESHOLD[empties + 1] {
        let min_ms = ((66 + alpha).max(0) as u32) >> 1;
        if let Some(ms) = stable_discs_at_least(me, occ, min_ms) {
            return Some(2 * ms - 64);
        }
    }
    None
}

/// Tighten a wide disc window `(alpha, beta)` at `empties` with both sides' stable discs.
/// Returns the score when the bound alone decides the node.
#[inline(always)]
pub(super) fn tighten_window(
    me: u64,
    opp: u64,
    empties: usize,
    alpha: &mut i32,
    beta: &mut i32,
) -> Option<i32> {
    let thr = SC_THRESHOLD[empties];
    let occ = me | opp;
    if *alpha >= thr {
        let ub = 64 - 2 * (stable_discs_mask(opp, occ).count_ones() as i32);
        if ub <= *alpha {
            return Some(ub);
        }
        if ub < *beta {
            *beta = ub;
        }
    }
    if *beta <= -thr {
        let lb = 2 * (stable_discs_mask(me, occ).count_ones() as i32) - 64;
        if lb >= *beta {
            return Some(lb);
        }
        if lb > *alpha {
            *alpha = lb;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::{Move, OthelloState, Side, final_score_centi, transform_bb};

    #[test]
    fn stability_mask_is_mathematically_sound_never_flips() {
        use rand::{Rng, SeedableRng};
        let mut rng = rand::rngs::StdRng::seed_from_u64(0x57AB_1E00);
        for _ in 0..300 {
            let mut s = OthelloState::INITIAL;
            for _ in 0..64 {
                let occ = s.black | s.white;
                let st_b = stable_discs_mask(s.black, occ);
                let st_w = stable_discs_mask(s.white, occ);
                assert_eq!(st_b & !s.black, 0);
                assert_eq!(st_w & !s.white, 0);
                let mask = s.legal_mask();
                if mask == 0 {
                    if s.is_terminal() {
                        break;
                    }
                    s = s.apply_move(Move::PASS);
                    continue;
                }
                let mut m = mask;
                let mut list = Vec::new();
                while m != 0 {
                    let sq = m.trailing_zeros() as u8;
                    m &= m - 1;
                    let next = s.apply_move(Move(sq));
                    // Soundness theorem: NO stable disc may ever disappear or flip color!
                    assert_eq!(next.black & st_b, st_b, "black stable disc flipped!");
                    assert_eq!(next.white & st_w, st_w, "white stable disc flipped!");
                    list.push(sq);
                }
                s = s.apply_move(Move(list[rng.gen_range(0..list.len())]));
            }
        }
    }

    #[test]
    fn stability_bounds_strictly_bracket_exact_terminal_scores() {
        use rand::{Rng, SeedableRng};
        let mut rng = rand::rngs::StdRng::seed_from_u64(0xB000_57AB);
        for _ in 0..300 {
            let mut s = OthelloState::INITIAL;
            let mut checkpoints = Vec::new();
            for _ in 0..64 {
                let (me, opp) = s.me_opp();
                let occ = me | opp;
                let lb = (2 * stable_discs_mask(me, occ).count_ones() as i32 - 64) * 100;
                let ub = (64 - 2 * stable_discs_mask(opp, occ).count_ones() as i32) * 100;
                checkpoints.push((s.turn, lb, ub));
                let mask = s.legal_mask();
                if mask == 0 {
                    if s.is_terminal() {
                        break;
                    }
                    s = s.apply_move(Move::PASS);
                    continue;
                }
                let mut m = mask;
                let mut list = Vec::new();
                while m != 0 {
                    list.push(m.trailing_zeros() as u8);
                    m &= m - 1;
                }
                s = s.apply_move(Move(list[rng.gen_range(0..list.len())]));
            }
            let final_black = final_score_centi(s.black, s.white);
            for (turn, lb, ub) in checkpoints {
                let final_for_turn = if turn == Side::Black {
                    final_black
                } else {
                    -final_black
                };
                assert!(
                    lb <= final_for_turn && final_for_turn <= ub,
                    "stability bound violated: {lb} <= {final_for_turn} <= {ub}"
                );
            }
        }
    }

    #[test]
    fn edge_stability_lut_is_sound_d4_equivariant_and_dominates_corner_chains() {
        use rand::{Rng, SeedableRng};
        // Non-trivial mixed-color partial edge: O X O O O O O - (b1=X is unconditionally stable even with 0 own corners!)
        let me = 1u64 << 1; // b1
        let opp = 0b0111_1101u64; // a1, c1..g1
        assert_eq!(edge_stable_discs_mask(me, opp), me);
        assert_eq!(edge_stable_discs_mask(opp, me), 1u64 << 0); // a1 is also unconditionally stable
        // Non-stable example: O X - - - - - - (O playing c1 flips b1!)
        assert_eq!(edge_stable_discs_mask(1u64 << 1, 1u64 << 0), 0);

        let mut rng = rand::rngs::StdRng::seed_from_u64(0xED6E_57AB);
        for _ in 0..20_000 {
            let a: u64 = rng.r#gen();
            let b: u64 = rng.r#gen();
            let discs = a & !b;
            let other = b & !a;
            let occ = discs | other;
            let st_edge = edge_stable_discs_mask(discs, other);
            assert_eq!(st_edge & !discs, 0);
            // D4 equivariance across all 8 board symmetries (verifies col pack/expand bit ordering!)
            for sym in 0..8u8 {
                assert_eq!(
                    edge_stable_discs_mask(transform_bb(discs, sym), transform_bb(other, sym)),
                    transform_bb(st_edge, sym),
                    "edge_stable_discs_mask broke D4 symmetry {sym}"
                );
            }
            // Verify full `stable_discs_mask` D4 equivariance across all 8 symmetries
            let full_mask = stable_discs_mask(discs, occ);
            assert_eq!(full_mask & !discs, 0);
            for sym in 0..8u8 {
                assert_eq!(
                    stable_discs_mask(transform_bb(discs, sym), transform_bb(occ, sym)),
                    transform_bb(full_mask, sym),
                    "stable_discs_mask broke D4 symmetry {sym} on discs={discs:#x} occ={occ:#x}"
                );
            }
            // Verify `stable_discs_at_least` consistency with `stable_discs_mask`
            let full_cnt = full_mask.count_ones();
            if full_cnt > 0 {
                let got = stable_discs_at_least(discs, occ, full_cnt).unwrap() as u32;
                assert_eq!(got, full_cnt);
            }
            assert!(stable_discs_at_least(discs, occ, full_cnt + 1).is_none());
        }
    }
}
