//! The last empties: unrolled 1-4 empty null-window kernels, the hash-free 5-6 empty solver and
//! the 1-empty last-flip count.

use super::Counter;
use super::bounds::sc_cutoff_nws;
use super::order::odd_quadrant_mask;
use crate::board::{final_score_disc, flips_bb, legal_moves_bb};

/// Presorted corner-to-X disjoint partition of all 64 squares for 5..6 empty zero-sort scanning.
const PRESORTED_BUCKETS: [u64; 4] = [
    0x8100_0000_0000_0081, // corners (A1, H1, A8, H8)
    0x3c00_bdbd_bdbd_003c, // good edges (non-C) + center/sweet-16 interior
    0x003c_4242_4242_3c00, // ring-2 non-X
    0x42c3_0000_0000_c342, // C-squares & X-squares (searched last)
];

const _: () = {
    let u =
        PRESORTED_BUCKETS[0] | PRESORTED_BUCKETS[1] | PRESORTED_BUCKETS[2] | PRESORTED_BUCKETS[3];
    assert!(u == u64::MAX, "PRESORTED_BUCKETS must cover all 64 squares");
    assert!(
        (PRESORTED_BUCKETS[0] & PRESORTED_BUCKETS[1]) == 0
            && (PRESORTED_BUCKETS[0] & PRESORTED_BUCKETS[2]) == 0
            && (PRESORTED_BUCKETS[0] & PRESORTED_BUCKETS[3]) == 0
            && (PRESORTED_BUCKETS[1] & PRESORTED_BUCKETS[2]) == 0
            && (PRESORTED_BUCKETS[1] & PRESORTED_BUCKETS[3]) == 0
            && (PRESORTED_BUCKETS[2] & PRESORTED_BUCKETS[3]) == 0,
        "PRESORTED_BUCKETS must be pairwise disjoint"
    );
};

/// Quadrant ID bit per square (`1, 2, 4, 8`).
const QUAD_BIT: [u8; 64] = {
    let mut t = [0u8; 64];
    let mut sq = 0usize;
    while sq < 64 {
        let r = sq >> 3;
        let c = sq & 7;
        t[sq] = 1u8 << (((r >> 2) << 1) | (c >> 2));
        sq += 1;
    }
    t
};

/// Diagonal masks for 3-cycle magic-multiply diagonal projection (`* 0x0101_0101_0101_0101 >> 56`).
const DIAG1_MASK: [u64; 64] = {
    let mut t = [0u64; 64];
    let mut sq = 0usize;
    while sq < 64 {
        let r0 = (sq / 8) as i32;
        let c0 = (sq % 8) as i32;
        let diff = r0 - c0;
        let mut m = 0u64;
        let mut r = 0i32;
        while r < 8 {
            let c = r - diff;
            if c >= 0 && c < 8 {
                m |= 1u64 << ((r * 8 + c) as usize);
            }
            r += 1;
        }
        t[sq] = m;
        sq += 1;
    }
    t
};

const DIAG2_MASK: [u64; 64] = {
    let mut t = [0u64; 64];
    let mut sq = 0usize;
    while sq < 64 {
        let r0 = (sq / 8) as i32;
        let c0 = (sq % 8) as i32;
        let sum = r0 + c0;
        let mut m = 0u64;
        let mut r = 0i32;
        while r < 8 {
            let c = sum - r;
            if c >= 0 && c < 8 {
                m |= 1u64 << ((r * 8 + c) as usize);
            }
            r += 1;
        }
        t[sq] = m;
        sq += 1;
    }
    t
};

/// 2 KiB L1-resident LUT: exact flip count on a full 8-cell line when placing `me` at `pos`
/// (1-empty endgame: all non-`me` bits on the line are `opp`, out-of-board diagonal bits are 0).
const LAST_FLIP_LUT: [[u8; 8]; 256] = {
    let mut lut = [[0u8; 8]; 256];
    let mut b = 0usize;
    while b < 256 {
        let mut pos = 0usize;
        while pos < 8 {
            let mut cnt = 0u8;
            // Scan right
            let mut i = pos + 1;
            while i < 8 {
                if ((b >> i) & 1) != 0 {
                    cnt += (i - pos - 1) as u8;
                    break;
                }
                i += 1;
            }
            // Scan left
            if pos > 0 {
                let mut j = pos - 1;
                loop {
                    if ((b >> j) & 1) != 0 {
                        cnt += (pos - j - 1) as u8;
                        break;
                    }
                    if j == 0 {
                        break;
                    }
                    j -= 1;
                }
            }
            lut[b][pos] = cnt;
            pos += 1;
        }
        b += 1;
    }
    lut
};

/// Exact 1-empty flip count in ~14 CPU cycles (zero branches, zero `opp`, 4 magic-line LUT lookups).
/// Precondition: `sq` is the sole empty square on the board (`opp == !(me | (1 << sq))`).
#[inline(always)]
pub(super) fn count_last_flip(me: u64, sq: u8) -> i32 {
    let s = sq as usize;
    let r = s >> 3;
    let c = s & 7;
    let row_b = ((me >> (r * 8)) & 0xff) as usize;
    let col_b =
        ((((me >> c) & 0x0101_0101_0101_0101).wrapping_mul(0x0102_0408_1020_4080)) >> 56) as usize;
    let d1_b = (((me & DIAG1_MASK[s]).wrapping_mul(0x0101_0101_0101_0101)) >> 56) as usize;
    let d2_b = (((me & DIAG2_MASK[s]).wrapping_mul(0x0101_0101_0101_0101)) >> 56) as usize;
    (LAST_FLIP_LUT[row_b][c]
        + LAST_FLIP_LUT[col_b][r]
        + LAST_FLIP_LUT[d1_b][c]
        + LAST_FLIP_LUT[d2_b][c]) as i32
}

/// 1-empty NWS solver with 14-cycle `count_last_flip` + lazy pass-skip!
/// Callers count entering this 1-empty node; only a pass-to-opponent leaf adds +1 node here.
#[inline(always)]
fn solve_1_nws(me: u64, opp: u64, alpha: i32, sq: u8, nodes: &mut impl Counter) -> Option<i32> {
    let my_cnt = me.count_ones() as i32;
    let f = count_last_flip(me, sq);
    if f > 0 {
        return Some(2 * (my_cnt + f) - 62);
    }
    // Player passes: provisional double-pass score is an upper bound on true score!
    let base = if my_cnt >= 32 {
        2 * my_cnt - 62
    } else {
        2 * my_cnt - 64
    };
    if base <= alpha {
        return Some(base); // Lazy fail-low skip: avoids opponent flip lookup completely!
    }
    let fo = count_last_flip(opp, sq);
    if fo > 0 {
        nodes.visit()?;
        Some(2 * (my_cnt - fo) - 64)
    } else {
        Some(base)
    }
}

/// 1-empty exact score for any window (no lazy fail-low skip); counts this node and a pass.
#[inline(always)]
pub(super) fn solve_1(me: u64, opp: u64, sq: u8, nodes: &mut impl Counter) -> Option<i32> {
    nodes.visit()?;
    let my_cnt = me.count_ones() as i32;
    let f = count_last_flip(me, sq);
    if f > 0 {
        return Some(2 * (my_cnt + f) - 62);
    }
    let fo = count_last_flip(opp, sq);
    if fo > 0 {
        nodes.visit()?;
        return Some(2 * (my_cnt - fo) - 64);
    }
    Some(if my_cnt >= 32 {
        2 * my_cnt - 62
    } else {
        2 * my_cnt - 64
    })
}

/// 2-empty NWS solver (`beta = alpha + 1`).
#[inline(always)]
fn solve_2_nws(
    me: u64,
    opp: u64,
    alpha: i32,
    sq1: u8,
    sq2: u8,
    passed: bool,
    nodes: &mut impl Counter,
) -> Option<i32> {
    let beta = alpha + 1;
    let mut best = -65;
    let mut had = false;

    let f1 = flips_bb(me, opp, sq1);
    if f1 != 0 {
        had = true;
        nodes.visit()?;
        let sc = -solve_1_nws(opp ^ f1, me | (1u64 << sq1) | f1, -beta, sq2, nodes)?;
        if sc >= beta {
            return Some(sc);
        }
        best = sc;
    }

    let f2 = flips_bb(me, opp, sq2);
    if f2 != 0 {
        nodes.visit()?;
        let sc = -solve_1_nws(opp ^ f2, me | (1u64 << sq2) | f2, -beta, sq1, nodes)?;
        return Some(if sc > best { sc } else { best });
    }

    if !had {
        if passed {
            return Some(final_score_disc(me, opp));
        }
        nodes.visit()?;
        return Some(-solve_2_nws(opp, me, -beta, sq1, sq2, true, nodes)?);
    }
    Some(best)
}

/// 3-empty NWS solver with quadrant-parity ordering (`beta = alpha + 1`).
#[inline(always)]
fn solve_3_nws(
    me: u64,
    opp: u64,
    alpha: i32,
    [mut sq1, mut sq2, mut sq3]: [u8; 3],
    parity: u8,
    passed: bool,
    nodes: &mut impl Counter,
) -> Option<i32> {
    // Parity-first ordering: place odd-quadrant square first
    if (parity & QUAD_BIT[sq1 as usize]) == 0 {
        if (parity & QUAD_BIT[sq2 as usize]) != 0 {
            core::mem::swap(&mut sq1, &mut sq2);
        } else if (parity & QUAD_BIT[sq3 as usize]) != 0 {
            core::mem::swap(&mut sq1, &mut sq3);
        }
    }

    let beta = alpha + 1;
    let mut best = -65;
    let mut had = false;

    let f1 = flips_bb(me, opp, sq1);
    if f1 != 0 {
        had = true;
        nodes.visit()?;
        let sc = -solve_2_nws(
            opp ^ f1,
            me | (1u64 << sq1) | f1,
            -beta,
            sq2,
            sq3,
            false,
            nodes,
        )?;
        if sc >= beta {
            return Some(sc);
        }
        best = sc;
    }

    let f2 = flips_bb(me, opp, sq2);
    if f2 != 0 {
        had = true;
        nodes.visit()?;
        let sc = -solve_2_nws(
            opp ^ f2,
            me | (1u64 << sq2) | f2,
            -beta,
            sq1,
            sq3,
            false,
            nodes,
        )?;
        if sc >= beta {
            return Some(sc);
        }
        if sc > best {
            best = sc;
        }
    }

    let f3 = flips_bb(me, opp, sq3);
    if f3 != 0 {
        nodes.visit()?;
        let sc = -solve_2_nws(
            opp ^ f3,
            me | (1u64 << sq3) | f3,
            -beta,
            sq1,
            sq2,
            false,
            nodes,
        )?;
        return Some(if sc > best { sc } else { best });
    }

    if !had {
        if passed {
            return Some(final_score_disc(me, opp));
        }
        nodes.visit()?;
        return Some(-solve_3_nws(
            opp,
            me,
            -beta,
            [sq1, sq2, sq3],
            parity,
            true,
            nodes,
        )?);
    }
    Some(best)
}

/// 4-empty NWS solver with stability cutoff & explicit 1+1+2 quadrant-hole ordering (`beta = alpha + 1`).
#[inline(always)]
fn solve_4_nws(
    me: u64,
    opp: u64,
    empty: u64,
    alpha: i32,
    passed: bool,
    nodes: &mut impl Counter,
) -> Option<i32> {
    if let Some(sc) = sc_cutoff_nws(me, opp, 4, alpha) {
        return Some(sc);
    }

    let s0 = empty.trailing_zeros() as u8;
    let m1 = empty & (empty - 1);
    let s1 = m1.trailing_zeros() as u8;
    let m2 = m1 & (m1 - 1);
    let s2 = m2.trailing_zeros() as u8;
    let s3 = (m2 & (m2 - 1)).trailing_zeros() as u8;

    let p0 = QUAD_BIT[s0 as usize];
    let p1 = QUAD_BIT[s1 as usize];
    let p2 = QUAD_BIT[s2 as usize];
    let p3 = QUAD_BIT[s3 as usize];
    let parity = p0 ^ p1 ^ p2 ^ p3;

    let mut sqs = [s0, s1, s2, s3];
    if parity != 0 && parity != 0x0f {
        let o0 = (parity & p0) != 0;
        let o1 = (parity & p1) != 0;
        let o2 = (parity & p2) != 0;
        let o3 = (parity & p3) != 0;
        if !(o0 && o1 && o2 && o3) {
            let mut n = 0usize;
            if o0 {
                sqs[n] = s0;
                n += 1;
            }
            if o1 {
                sqs[n] = s1;
                n += 1;
            }
            if o2 {
                sqs[n] = s2;
                n += 1;
            }
            if o3 {
                sqs[n] = s3;
                n += 1;
            }
            if !o0 {
                sqs[n] = s0;
                n += 1;
            }
            if !o1 {
                sqs[n] = s1;
                n += 1;
            }
            if !o2 {
                sqs[n] = s2;
                n += 1;
            }
            if !o3 {
                sqs[n] = s3;
            }
        }
    }

    let [q0, q1, q2, q3] = sqs;
    let beta = alpha + 1;
    let mut best = -65;
    let mut had = false;

    for (sq, r0, r1, r2) in [
        (q0, q1, q2, q3),
        (q1, q0, q2, q3),
        (q2, q0, q1, q3),
        (q3, q0, q1, q2),
    ] {
        let f = flips_bb(me, opp, sq);
        if f != 0 {
            had = true;
            nodes.visit()?;
            let p_next = parity ^ QUAD_BIT[sq as usize];
            let sc = -solve_3_nws(
                opp ^ f,
                me | (1u64 << sq) | f,
                -beta,
                [r0, r1, r2],
                p_next,
                false,
                nodes,
            )?;
            if sc >= beta {
                return Some(sc);
            }
            if sc > best {
                best = sc;
            }
        }
    }

    if !had {
        if passed {
            return Some(final_score_disc(me, opp));
        }
        nodes.visit()?;
        return Some(-solve_4_nws(opp, me, empty, -beta, true, nodes)?);
    }
    Some(best)
}

/// 0..6 empty zero-hash NWS solver: direct unrolled 1..4 kernels + `legal_moves_bb`-masked
/// odd-quadrant-first corner-to-X presorted buckets for 5..6 empties.
pub(super) fn solve_shallow_nws(
    me: u64,
    opp: u64,
    empty: u64,
    empties: u32,
    alpha: i32,
    passed: bool,
    nodes: &mut impl Counter,
) -> Option<i32> {
    match empties {
        0 => return Some(final_score_disc(me, opp)),
        1 => {
            nodes.visit()?;
            return solve_1_nws(me, opp, alpha, empty.trailing_zeros() as u8, nodes);
        }
        2 => {
            let sq1 = empty.trailing_zeros() as u8;
            let sq2 = (empty & (empty - 1)).trailing_zeros() as u8;
            return solve_2_nws(me, opp, alpha, sq1, sq2, passed, nodes);
        }
        3 => {
            let sq1 = empty.trailing_zeros() as u8;
            let m2 = empty & (empty - 1);
            let sq2 = m2.trailing_zeros() as u8;
            let sq3 = (m2 & (m2 - 1)).trailing_zeros() as u8;
            let parity = QUAD_BIT[sq1 as usize] ^ QUAD_BIT[sq2 as usize] ^ QUAD_BIT[sq3 as usize];
            return solve_3_nws(me, opp, alpha, [sq1, sq2, sq3], parity, passed, nodes);
        }
        4 => return solve_4_nws(me, opp, empty, alpha, passed, nodes),
        _ => {}
    }
    if let Some(sc) = sc_cutoff_nws(me, opp, empties as usize, alpha) {
        return Some(sc);
    }

    let beta = alpha + 1;
    let moves = legal_moves_bb(me, opp);
    if moves == 0 {
        if passed {
            return Some(final_score_disc(me, opp));
        }
        nodes.visit()?;
        return Some(-solve_shallow_nws(
            opp, me, empty, empties, -beta, true, nodes,
        )?);
    }

    // Single legal move fast path: skip parity/bucket masks completely!
    if (moves & (moves - 1)) == 0 {
        let sq = moves.trailing_zeros() as u8;
        let f = flips_bb(me, opp, sq);
        if f == opp {
            return Some(64);
        }
        nodes.visit()?;
        let next_me = opp ^ f;
        let next_opp = me | (1u64 << sq) | f;
        let next_empty = empty ^ (1u64 << sq);
        return Some(if empties == 5 {
            -solve_4_nws(next_me, next_opp, next_empty, -beta, false, nodes)?
        } else {
            -solve_shallow_nws(
                next_me,
                next_opp,
                next_empty,
                empties - 1,
                -beta,
                false,
                nodes,
            )?
        });
    }

    let odd_mask = odd_quadrant_mask(empty);
    let odd = moves & odd_mask;
    let even = moves & !odd;
    let mut best = -65;

    for region in [odd, even] {
        if region == 0 {
            continue;
        }
        for &bucket in &PRESORTED_BUCKETS {
            let mut rem = region & bucket;
            while rem != 0 {
                let sq = rem.trailing_zeros() as u8;
                rem &= rem - 1;
                let f = flips_bb(me, opp, sq);
                if f == opp {
                    return Some(64);
                }
                nodes.visit()?;
                let next_me = opp ^ f;
                let next_opp = me | (1u64 << sq) | f;
                let next_empty = empty ^ (1u64 << sq);
                let sc = if empties == 5 {
                    -solve_4_nws(next_me, next_opp, next_empty, -beta, false, nodes)?
                } else {
                    -solve_shallow_nws(
                        next_me,
                        next_opp,
                        next_empty,
                        empties - 1,
                        -beta,
                        false,
                        nodes,
                    )?
                };
                if sc >= beta {
                    return Some(sc);
                }
                if sc > best {
                    best = sc;
                }
            }
        }
    }
    Some(best)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn count_last_flip_matches_flips_bb_on_20000_random_boards() {
        use rand::{Rng, SeedableRng};
        let mut rng = rand::rngs::StdRng::seed_from_u64(0x1A57_F11B);
        for _ in 0..20_000 {
            let sq = rng.gen_range(0..64u8);
            let sq_bit = 1u64 << sq;
            let me = rng.r#gen::<u64>() & !sq_bit;
            let opp = !(me | sq_bit);
            let expected = flips_bb(me, opp, sq).count_ones() as i32;
            let got = count_last_flip(me, sq);
            assert_eq!(
                got, expected,
                "count_last_flip mismatch at sq={sq} me={me:#x}"
            );
        }
    }
}
