//! High-speed bitboard exact endgame micro-solver (`empties <= 10`).
//!
//! Architecture:
//! - Exact centi-disc <-> even disc-difference window reduction (proves NWS equivalence
//!   whenever `ceil(beta/100) <= floor(alpha/100) + 2` on even bounds).
//! - Unrolled 1..4-empty kernels with 14-cycle `count_last_flip` + lazy pass-skip.
//! - Zero-hash parity-ordered shallow solver for 5..6 empties (corner-to-X presorted mask).
//! - Thread-local L2-resident 4096-entry hash table + fastest-first weighted-mobility /
//!   potential-mobility / corner-stability lazy selection sort for 7..10 empties
//!   (zero atomic contention across parallel workers).

use crate::board::{
    count_last_flip, final_score_centi, flips_bb, legal_moves_bb, odd_quadrant_mask,
    stable_discs_mask,
};
use gamecore::Score;
use std::cell::RefCell;

const CORNERS: u64 = 0x8100_0000_0000_0081;
const NOT_A: u64 = 0xfefe_fefe_fefe_fefe;
const NOT_H: u64 = 0x7f7f_7f7f_7f7f_7f7f;

/// Minimum `alpha` (in integer discs) at `empties` where opponent stability cutoff is worth trying.
const SC_THRESHOLD: [i32; 65] = [
    99, 99, 99, 99, 6, 8, 10, 12,
    14, 16, 20, 22, 24, 26, 28, 30,
    32, 34, 36, 38, 40, 42, 44, 46,
    48, 48, 50, 50, 52, 52, 54, 54,
    56, 56, 58, 58, 60, 60, 62, 62,
    64, 64, 64, 64, 64, 64, 64, 64,
    99, 99, 99, 99, 99, 99, 99, 99,
    99, 99, 99, 99, 99, 99, 99, 99,
    99,
];

/// Square static quality for fast tie-breaking in shallow endgame move ordering.
#[rustfmt::skip]
const SQ_PRIORITY: [i32; 64] = [
    18,  4, 16, 12, 12, 16,  4, 18,
     4,  2,  6,  8,  8,  6,  2,  4,
    16,  6, 14, 10, 10, 14,  6, 16,
    12,  8, 10,  0,  0, 10,  8, 12,
    12,  8, 10,  0,  0, 10,  8, 12,
    16,  6, 14, 10, 10, 14,  6, 16,
     4,  2,  6,  8,  8,  6,  2,  4,
    18,  4, 16, 12, 12, 16,  4, 18,
];

/// Presorted corner-to-X disjoint partition of all 64 squares for 5..6 empty zero-sort scanning.
const PRESORTED_BUCKETS: [u64; 4] = [
    0x8100_0000_0000_0081, // corners (A1, H1, A8, H8)
    0x3c00_bdbd_bdbd_003c, // good edges (non-C) + center/sweet-16 interior
    0x003c_4242_4242_3c00, // ring-2 non-X
    0x42c3_0000_0000_c342, // C-squares & X-squares (searched last)
];

const _: () = {
    let u = PRESORTED_BUCKETS[0] | PRESORTED_BUCKETS[1] | PRESORTED_BUCKETS[2] | PRESORTED_BUCKETS[3];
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

/// Fast weighted mobility: legal move count with corner moves counted double.
#[inline(always)]
pub fn weighted_mobility(me: u64, opp: u64) -> i32 {
    let m = legal_moves_bb(me, opp);
    (m.count_ones() + (m & CORNERS).count_ones()) as i32
}

/// Fast potential mobility: empty squares adjacent to opponent discs (corners double).
#[inline(always)]
pub fn potential_mobility(me: u64, opp: u64) -> i32 {
    let empty = !(me | opp);
    let adj = ((opp & NOT_H) << 1)
        | ((opp & NOT_A) >> 1)
        | (opp << 8)
        | (opp >> 8)
        | ((opp & NOT_H) << 9)
        | ((opp & NOT_A) >> 9)
        | ((opp & NOT_A) << 7)
        | ((opp & NOT_H) >> 7);
    let pm = empty & adj;
    (pm.count_ones() + (pm & CORNERS).count_ones()) as i32
}

/// Instant 6-cycle corner + corner-adjacent edge stability count.
#[inline(always)]
pub fn corner_stability(discs: u64) -> i32 {
    let c = discs & CORNERS;
    let s = c
        | (((c & 0x0100_0000_0000_0001) << 1) & discs)
        | (((c & 0x8000_0000_0000_0080) >> 1) & discs)
        | (((c & 0x0000_0000_0000_0081) << 8) & discs)
        | (((c & 0x8100_0000_0000_0000) >> 8) & discs);
    s.count_ones() as i32
}

const FULL_EDGES_CHECK: [u64; 4] = [
    0x0000_0000_0000_00ff,
    0xff00_0000_0000_0000,
    0x0101_0101_0101_0101,
    0x8080_8080_8080_8080,
];

#[inline(always)]
fn may_have_stable(discs: u64, occ: u64) -> bool {
    (discs & CORNERS) != 0
        || ((occ & FULL_EDGES_CHECK[0]) == FULL_EDGES_CHECK[0] && (discs & FULL_EDGES_CHECK[0]) != 0)
        || ((occ & FULL_EDGES_CHECK[1]) == FULL_EDGES_CHECK[1] && (discs & FULL_EDGES_CHECK[1]) != 0)
        || ((occ & FULL_EDGES_CHECK[2]) == FULL_EDGES_CHECK[2] && (discs & FULL_EDGES_CHECK[2]) != 0)
        || ((occ & FULL_EDGES_CHECK[3]) == FULL_EDGES_CHECK[3] && (discs & FULL_EDGES_CHECK[3]) != 0)
}

/// Window-aware exact stability bounds in centi-discs (`gamecore` Evaluator hook).
/// Skips expensive `stable_discs_mask` calls whenever the window cannot possibly cut.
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
    let check_ub = alpha_centi >= thr && may_have_stable(opp, occ);
    let check_lb = beta_centi <= -thr && may_have_stable(me, occ);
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

#[inline(always)]
fn final_score_disc(me: u64, opp: u64) -> i32 {
    let my_c = me.count_ones() as i32;
    let opp_c = opp.count_ones() as i32;
    let diff = my_c - opp_c;
    let empty = 64 - my_c - opp_c;
    if diff > 0 {
        diff + empty
    } else if diff < 0 {
        diff - empty
    } else {
        0
    }
}

/// Fast NWS stability cutoff (`beta = alpha + 1`) in integer discs.
#[inline(always)]
fn sc_cutoff_nws(me: u64, opp: u64, empties: usize, alpha: i32) -> Option<i32> {
    let thr = SC_THRESHOLD[empties];
    let occ = me | opp;
    if alpha >= thr && may_have_stable(opp, occ) {
        let ub = 64 - 2 * (stable_discs_mask(opp, occ).count_ones() as i32);
        if ub <= alpha {
            return Some(ub);
        }
    }
    if alpha + 1 <= -thr && may_have_stable(me, occ) {
        let lb = 2 * (stable_discs_mask(me, occ).count_ones() as i32) - 64;
        if lb > alpha {
            return Some(lb);
        }
    }
    None
}

/// 1-empty NWS solver with 14-cycle `count_last_flip` + lazy pass-skip!
#[inline(always)]
fn solve_1_nws(me: u64, opp: u64, alpha: i32, sq: u8, nodes: &mut u64) -> i32 {
    *nodes += 1;
    let my_cnt = me.count_ones() as i32;
    let f = count_last_flip(me, sq);
    if f > 0 {
        return 2 * (my_cnt + f) - 62;
    }
    // Player passes: provisional double-pass score is an upper bound on true score!
    let base = if my_cnt >= 32 {
        2 * my_cnt - 62
    } else {
        2 * my_cnt - 64
    };
    if base <= alpha {
        return base; // Lazy fail-low skip: avoids opponent flip lookup completely!
    }
    let fo = count_last_flip(opp, sq);
    if fo > 0 {
        *nodes += 1;
        2 * (my_cnt - fo) - 64
    } else {
        base
    }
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
    nodes: &mut u64,
) -> i32 {
    let beta = alpha + 1;
    let mut best = -65;
    let mut had = false;

    let f1 = flips_bb(me, opp, sq1);
    if f1 != 0 {
        had = true;
        *nodes += 1;
        let sc = -solve_1_nws(opp ^ f1, me | (1u64 << sq1) | f1, -beta, sq2, nodes);
        if sc >= beta {
            return sc;
        }
        best = sc;
    }

    let f2 = flips_bb(me, opp, sq2);
    if f2 != 0 {
        *nodes += 1;
        let sc = -solve_1_nws(opp ^ f2, me | (1u64 << sq2) | f2, -beta, sq1, nodes);
        return if sc > best { sc } else { best };
    }

    if !had {
        if passed {
            return final_score_disc(me, opp);
        }
        *nodes += 1;
        return -solve_2_nws(opp, me, -beta, sq1, sq2, true, nodes);
    }
    best
}

/// 3-empty NWS solver with quadrant-parity ordering (`beta = alpha + 1`).
#[inline(always)]
fn solve_3_nws(
    me: u64,
    opp: u64,
    alpha: i32,
    mut sq1: u8,
    mut sq2: u8,
    mut sq3: u8,
    parity: u8,
    passed: bool,
    nodes: &mut u64,
) -> i32 {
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
        *nodes += 1;
        let sc = -solve_2_nws(opp ^ f1, me | (1u64 << sq1) | f1, -beta, sq2, sq3, false, nodes);
        if sc >= beta {
            return sc;
        }
        best = sc;
    }

    let f2 = flips_bb(me, opp, sq2);
    if f2 != 0 {
        had = true;
        *nodes += 1;
        let sc = -solve_2_nws(opp ^ f2, me | (1u64 << sq2) | f2, -beta, sq1, sq3, false, nodes);
        if sc >= beta {
            return sc;
        }
        if sc > best {
            best = sc;
        }
    }

    let f3 = flips_bb(me, opp, sq3);
    if f3 != 0 {
        *nodes += 1;
        let sc = -solve_2_nws(opp ^ f3, me | (1u64 << sq3) | f3, -beta, sq1, sq2, false, nodes);
        return if sc > best { sc } else { best };
    }

    if !had {
        if passed {
            return final_score_disc(me, opp);
        }
        *nodes += 1;
        return -solve_3_nws(opp, me, -beta, sq1, sq2, sq3, parity, true, nodes);
    }
    best
}

/// 4-empty NWS solver with stability cutoff & quadrant-parity ordering (`beta = alpha + 1`).
#[inline(always)]
fn solve_4_nws(
    me: u64,
    opp: u64,
    empty: u64,
    alpha: i32,
    passed: bool,
    nodes: &mut u64,
) -> i32 {
    if let Some(sc) = sc_cutoff_nws(me, opp, 4, alpha) {
        return sc;
    }
    let odd = empty & odd_quadrant_mask(empty);
    let even = empty & !odd;
    let mut sqs = [0u8; 4];
    let mut n = 0usize;
    let mut m = odd;
    while m != 0 {
        sqs[n] = m.trailing_zeros() as u8;
        m &= m - 1;
        n += 1;
    }
    let mut m = even;
    while m != 0 {
        sqs[n] = m.trailing_zeros() as u8;
        m &= m - 1;
        n += 1;
    }
    let parity = QUAD_BIT[sqs[0] as usize]
        ^ QUAD_BIT[sqs[1] as usize]
        ^ QUAD_BIT[sqs[2] as usize]
        ^ QUAD_BIT[sqs[3] as usize];

    let [s0, s1, s2, s3] = sqs;
    let beta = alpha + 1;
    let mut best = -65;
    let mut had = false;

    for (sq, r0, r1, r2) in [
        (s0, s1, s2, s3),
        (s1, s0, s2, s3),
        (s2, s0, s1, s3),
        (s3, s0, s1, s2),
    ] {
        let f = flips_bb(me, opp, sq);
        if f != 0 {
            had = true;
            *nodes += 1;
            let p_next = parity ^ QUAD_BIT[sq as usize];
            let sc = -solve_3_nws(
                opp ^ f,
                me | (1u64 << sq) | f,
                -beta,
                r0,
                r1,
                r2,
                p_next,
                false,
                nodes,
            );
            if sc >= beta {
                return sc;
            }
            if sc > best {
                best = sc;
            }
        }
    }

    if !had {
        if passed {
            return final_score_disc(me, opp);
        }
        *nodes += 1;
        return -solve_4_nws(opp, me, empty, -beta, true, nodes);
    }
    best
}

/// 0..6 empty zero-hash NWS solver: direct unrolled 1..4 kernels + odd-quadrant-first
/// corner-to-X presorted buckets for 5..6 empties.
fn solve_shallow_nws(
    me: u64,
    opp: u64,
    empty: u64,
    empties: u32,
    alpha: i32,
    passed: bool,
    nodes: &mut u64,
) -> i32 {
    match empties {
        0 => return final_score_disc(me, opp),
        1 => return solve_1_nws(me, opp, alpha, empty.trailing_zeros() as u8, nodes),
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
            return solve_3_nws(me, opp, alpha, sq1, sq2, sq3, parity, passed, nodes);
        }
        4 => return solve_4_nws(me, opp, empty, alpha, passed, nodes),
        _ => {}
    }
    if let Some(sc) = sc_cutoff_nws(me, opp, empties as usize, alpha) {
        return sc;
    }

    let odd_mask = odd_quadrant_mask(empty);
    let odd = empty & odd_mask;
    let even = empty & !odd;
    let beta = alpha + 1;
    let mut best = -65;
    let mut had = false;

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
                if f == 0 {
                    continue;
                }
                had = true;
                if f == opp {
                    return 64;
                }
                *nodes += 1;
                let next_me = opp ^ f;
                let next_opp = me | (1u64 << sq) | f;
                let next_empty = empty ^ (1u64 << sq);
                let sc = if empties == 5 {
                    -solve_4_nws(next_me, next_opp, next_empty, -beta, false, nodes)
                } else {
                    -solve_shallow_nws(next_me, next_opp, next_empty, empties - 1, -beta, false, nodes)
                };
                if sc >= beta {
                    return sc;
                }
                if sc > best {
                    best = sc;
                }
            }
        }
    }

    if !had {
        if passed {
            return final_score_disc(me, opp);
        }
        *nodes += 1;
        return -solve_shallow_nws(opp, me, empty, empties, -beta, true, nodes);
    }
    best
}

/// Thread-local 2-way 32768-entry L2-resident exact endgame hash table (16384 cache-line-aligned
/// 64-byte buckets = 1.0 MiB/thread, zero atomics, fits cleanly in half of L2 cache!).
/// Slot 0 = depth-preferred (`empties` protected); Slot 1 = always-replace (recency).
const LOCAL_TT_BUCKETS: usize = 16384;
const LOCAL_TT_MASK: usize = LOCAL_TT_BUCKETS - 1;

#[derive(Clone, Copy)]
struct LocalEntry {
    me: u64,
    opp: u64,
    lower: i8,
    upper: i8,
    best_move: u8,
    empties: u8,
}

impl Default for LocalEntry {
    fn default() -> Self {
        Self {
            me: 0,
            opp: 0,
            lower: -64,
            upper: 64,
            best_move: 255,
            empties: 0,
        }
    }
}

#[derive(Clone, Copy, Default)]
#[repr(C, align(64))]
struct LocalBucket {
    slots: [LocalEntry; 2],
}

const _: () = assert!(std::mem::size_of::<LocalBucket>() == 64);

struct LocalTt {
    buckets: Box<[LocalBucket; LOCAL_TT_BUCKETS]>,
}

impl LocalTt {
    fn new() -> Self {
        Self {
            buckets: vec![LocalBucket::default(); LOCAL_TT_BUCKETS]
                .into_boxed_slice()
                .try_into()
                .ok()
                .unwrap(),
        }
    }

    #[inline(always)]
    fn hash_idx(me: u64, opp: u64) -> usize {
        let mut h = me.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ opp.wrapping_mul(0xbf58_476d_1ce4_e5b9);
        h ^= h >> 31;
        h = h.wrapping_mul(0x94d0_49bb_1331_11eb);
        ((h ^ (h >> 27)) as usize) & LOCAL_TT_MASK
    }

    #[inline(always)]
    fn probe(&self, me: u64, opp: u64) -> Option<LocalEntry> {
        let b = unsafe { self.buckets.get_unchecked(Self::hash_idx(me, opp)) };
        let s0 = b.slots[0];
        if s0.me == me && s0.opp == opp {
            return Some(s0);
        }
        let s1 = b.slots[1];
        if s1.me == me && s1.opp == opp {
            return Some(s1);
        }
        None
    }

    #[inline(always)]
    fn store(&mut self, me: u64, opp: u64, empties: u8, best: i32, beta: i32, best_sq: u8) {
        let b = unsafe { self.buckets.get_unchecked_mut(Self::hash_idx(me, opp)) };
        let is_lower = best >= beta;
        let b_i8 = best.clamp(-64, 64) as i8;
        for slot in &mut b.slots {
            if slot.me == me && slot.opp == opp {
                if is_lower {
                    if b_i8 > slot.lower {
                        slot.lower = b_i8;
                        slot.best_move = best_sq;
                    } else if slot.best_move == 255 {
                        slot.best_move = best_sq;
                    }
                } else if b_i8 < slot.upper {
                    slot.upper = b_i8;
                }
                slot.empties = slot.empties.max(empties);
                return;
            }
        }
        // Depth-preferred in slot 0, always-replace recency in slot 1 (demote evicted slot 0 -> slot 1!)
        let new_entry = LocalEntry {
            me,
            opp,
            lower: if is_lower { b_i8 } else { -64 },
            upper: if is_lower { 64 } else { b_i8 },
            best_move: if is_lower { best_sq } else { 255 },
            empties,
        };
        if empties >= b.slots[0].empties {
            b.slots[1] = b.slots[0];
            b.slots[0] = new_entry;
        } else {
            b.slots[1] = new_entry;
        }
    }
}

thread_local! {
    static LOCAL_TT: RefCell<LocalTt> = RefCell::new(LocalTt::new());
}

#[derive(Clone, Copy, Default)]
struct ScoredEndMove {
    sq: u8,
    flipped: u64,
    score: i32,
}

/// 7..12 empty NWS solver with 2-way 64B-aligned L2 hash, `tt_move`-first cutoff before sibling
/// scoring, child ETC + proven-loser skipping (`e >= 9`), and fastest-first weighted-mobility ordering.
fn solve_local_nws(
    me: u64,
    opp: u64,
    empty: u64,
    empties: u32,
    alpha: i32,
    passed: bool,
    nodes: &mut u64,
    tt: &mut LocalTt,
) -> i32 {
    if empties <= 6 {
        return solve_shallow_nws(me, opp, empty, empties, alpha, passed, nodes);
    }
    if let Some(sc) = sc_cutoff_nws(me, opp, empties as usize, alpha) {
        return sc;
    }

    let moves_bb = legal_moves_bb(me, opp);
    let beta = alpha + 1;

    if moves_bb == 0 {
        if passed {
            return final_score_disc(me, opp);
        }
        *nodes += 1;
        return -solve_local_nws(opp, me, empty, empties, -beta, true, nodes, tt);
    }

    // Single legal move: skip TT & sorting completely!
    if (moves_bb & (moves_bb - 1)) == 0 {
        let sq = moves_bb.trailing_zeros() as u8;
        let f = flips_bb(me, opp, sq);
        if f == opp {
            return 64;
        }
        *nodes += 1;
        return -solve_local_nws(
            opp ^ f,
            me | (1u64 << sq) | f,
            empty ^ (1u64 << sq),
            empties - 1,
            -beta,
            false,
            nodes,
            tt,
        );
    }

    // Probe 2-way L2 hash table (exact 128-bit board match — zero collisions!)
    let mut tt_move = 255u8;
    if let Some(e) = tt.probe(me, opp) {
        if (e.lower as i32) >= beta {
            return e.lower as i32;
        }
        if (e.upper as i32) <= alpha {
            return e.upper as i32;
        }
        tt_move = e.best_move;
    }

    let mut best = -65;
    let mut best_sq = 255u8;
    let mut rem = moves_bb;

    // Fast path: try legal `tt_move` FIRST before scoring ANY sibling move!
    if tt_move < 64 && ((moves_bb >> tt_move) & 1) != 0 {
        let f = flips_bb(me, opp, tt_move);
        if f == opp {
            return 64;
        }
        *nodes += 1;
        let sc = -solve_local_nws(
            opp ^ f,
            me | (1u64 << tt_move) | f,
            empty ^ (1u64 << tt_move),
            empties - 1,
            -beta,
            false,
            nodes,
            tt,
        );
        if sc >= beta {
            tt.store(me, opp, empties as u8, sc, beta, tt_move);
            return sc;
        }
        best = sc;
        best_sq = tt_move;
        rem &= !(1u64 << tt_move);
    }

    // Child ETC (e >= 11) + proven-loser skipping + fastest-first sibling scoring
    let odd_mask = odd_quadrant_mask(empty);
    let do_etc = empties >= 11;
    let mut list = [ScoredEndMove::default(); 32];
    let mut n_moves = 0usize;
    while rem != 0 {
        let sq = rem.trailing_zeros() as u8;
        rem &= rem - 1;
        let f = flips_bb(me, opp, sq);
        if f == opp {
            return 64;
        }
        let n_me = opp ^ f;
        let n_opp = me | (1u64 << sq) | f;
        if do_etc
            && let Some(ce) = tt.probe(n_me, n_opp)
        {
            let child_hi = -(ce.upper as i32);
            if child_hi >= beta {
                tt.store(me, opp, empties as u8, child_hi, beta, sq);
                return child_hi;
            }
            let child_lo_ub = -(ce.lower as i32);
            if child_lo_ub <= alpha {
                // Proven unable to beat alpha: sound upper bound, skip recursion completely!
                if child_lo_ub > best {
                    best = child_lo_ub;
                    best_sq = sq;
                }
                continue;
            }
        }
        let opp_mob = weighted_mobility(n_me, n_opp);
        let pot_mob = potential_mobility(n_me, n_opp);
        let c_stab = corner_stability(n_opp);
        let par = if ((odd_mask >> sq) & 1) != 0 { 8 } else { 0 };
        let sc = (36 - opp_mob) * 32768
            + c_stab * 2048
            + (36 - pot_mob) * 32
            + par
            + SQ_PRIORITY[sq as usize];
        list[n_moves] = ScoredEndMove {
            sq,
            flipped: f,
            score: sc,
        };
        n_moves += 1;
    }

    // Lazy selection sort: pick next highest-scoring move one by one, stopping on beta cutoff
    for i in 0..n_moves {
        let mut bi = i;
        let mut bs = list[i].score;
        for j in (i + 1)..n_moves {
            if list[j].score > bs {
                bs = list[j].score;
                bi = j;
            }
        }
        if bi != i {
            list.swap(i, bi);
        }
        let mv = list[i];
        *nodes += 1;
        let sc = -solve_local_nws(
            opp ^ mv.flipped,
            me | (1u64 << mv.sq) | mv.flipped,
            empty ^ (1u64 << mv.sq),
            empties - 1,
            -beta,
            false,
            nodes,
            tt,
        );
        if sc > best {
            best = sc;
            best_sq = mv.sq;
            if best >= beta {
                break;
            }
        }
    }

    tt.store(me, opp, empties as u8, best, beta, best_sq);
    best
}

/// Wide-window PVS wrapper over `solve_local_nws` for `empties <= 12`.
fn solve_local_pvs(
    me: u64,
    opp: u64,
    empty: u64,
    empties: u32,
    mut alpha: i32,
    mut beta: i32,
    passed: bool,
    nodes: &mut u64,
    tt: &mut LocalTt,
) -> i32 {
    // Null window (or even-score null window `[2k, 2k+2]`) -> pure NWS with ZERO re-searches!
    if beta <= alpha + 1 || (beta == alpha + 2 && (alpha & 1) == 0) {
        return solve_local_nws(me, opp, empty, empties, alpha, passed, nodes, tt);
    }
    if empties == 0 {
        return final_score_disc(me, opp);
    }
    if empties == 1 {
        let sq = empty.trailing_zeros() as u8;
        *nodes += 1;
        let my_cnt = me.count_ones() as i32;
        let f = count_last_flip(me, sq);
        if f > 0 {
            return 2 * (my_cnt + f) - 62;
        }
        let fo = count_last_flip(opp, sq);
        if fo > 0 {
            *nodes += 1;
            return 2 * (my_cnt - fo) - 64;
        }
        return if my_cnt >= 32 {
            2 * my_cnt - 62
        } else {
            2 * my_cnt - 64
        };
    }

    // Window-gated symmetric exact stability bounds
    let thr = SC_THRESHOLD[empties as usize];
    if alpha >= thr {
        let ub = 64 - 2 * (stable_discs_mask(opp, me | opp).count_ones() as i32);
        if ub <= alpha {
            return ub;
        }
        if ub < beta {
            beta = ub;
        }
    }
    if beta <= -thr {
        let lb = 2 * (stable_discs_mask(me, me | opp).count_ones() as i32) - 64;
        if lb >= beta {
            return lb;
        }
        if lb > alpha {
            alpha = lb;
        }
    }
    if beta <= alpha + 1 || (beta == alpha + 2 && (alpha & 1) == 0) {
        return solve_local_nws(me, opp, empty, empties, alpha, passed, nodes, tt);
    }

    let moves_bb = legal_moves_bb(me, opp);
    if moves_bb == 0 {
        if passed {
            return final_score_disc(me, opp);
        }
        *nodes += 1;
        return -solve_local_pvs(opp, me, empty, empties, -beta, -alpha, true, nodes, tt);
    }

    let mut tt_move = 255u8;
    if empties >= 7
        && let Some(e) = tt.probe(me, opp)
    {
        let lo = e.lower as i32;
        let hi = e.upper as i32;
        if lo >= beta {
            return lo;
        }
        if hi <= alpha {
            return hi;
        }
        if lo == hi {
            return lo;
        }
        if lo > alpha {
            alpha = lo;
        }
        if hi < beta {
            beta = hi;
        }
        if alpha >= beta {
            return alpha;
        }
        tt_move = e.best_move;
    }

    let odd_mask = odd_quadrant_mask(empty);
    let mut list = [ScoredEndMove::default(); 32];
    let mut n_moves = 0usize;
    let mut rem = moves_bb;
    while rem != 0 {
        let sq = rem.trailing_zeros() as u8;
        rem &= rem - 1;
        let f = flips_bb(me, opp, sq);
        if f == opp {
            return 64;
        }
        let sc = if sq == tt_move {
            1 << 29
        } else {
            let n_me = opp ^ f;
            let n_opp = me | (1u64 << sq) | f;
            let opp_mob = if empties >= 6 {
                weighted_mobility(n_me, n_opp)
            } else {
                0
            };
            let par = if ((odd_mask >> sq) & 1) != 0 { 16 } else { 0 };
            (36 - opp_mob) * 1024 + par + SQ_PRIORITY[sq as usize]
        };
        list[n_moves] = ScoredEndMove {
            sq,
            flipped: f,
            score: sc,
        };
        n_moves += 1;
    }

    let orig_alpha = alpha;
    let mut best = -65;
    let mut best_sq = list[0].sq;
    for i in 0..n_moves {
        let mut bi = i;
        let mut bs = list[i].score;
        for j in (i + 1)..n_moves {
            if list[j].score > bs {
                bs = list[j].score;
                bi = j;
            }
        }
        if bi != i {
            list.swap(i, bi);
        }
        let mv = list[i];
        *nodes += 1;
        let n_me = opp ^ mv.flipped;
        let n_opp = me | (1u64 << mv.sq) | mv.flipped;
        let n_emp = empty ^ (1u64 << mv.sq);
        let sc = if i == 0 {
            -solve_local_pvs(n_me, n_opp, n_emp, empties - 1, -beta, -alpha, false, nodes, tt)
        } else {
            let ps = -solve_local_nws(n_me, n_opp, n_emp, empties - 1, -alpha - 1, false, nodes, tt);
            if ps > alpha && ps < beta {
                -solve_local_pvs(n_me, n_opp, n_emp, empties - 1, -beta, -alpha, false, nodes, tt)
            } else {
                ps
            }
        };
        if sc > best {
            best = sc;
            best_sq = mv.sq;
            if best >= beta {
                if empties >= 7 {
                    tt.store(me, opp, empties as u8, best, beta, best_sq);
                }
                return best;
            }
            if best > alpha {
                alpha = best;
            }
        }
    }
    if empties >= 7 {
        if best > orig_alpha {
            // Exact score inside `(orig_alpha, beta)`: tighten both lower and upper to `best`!
            tt.store(me, opp, empties as u8, best, best, best_sq);
            tt.store(me, opp, empties as u8, best, best + 1, best_sq);
        } else {
            tt.store(me, opp, empties as u8, best, beta, best_sq);
        }
    }
    best
}

/// Public entry point for fast exact endgame solving (`empties <= 10`).
/// Returns mathematically exact (or sound fail-low/fail-high) score in centi-discs (`[-6400, +6400]`).
#[inline]
pub fn solve_endgame_exact(
    me: u64,
    opp: u64,
    alpha_centi: Score,
    beta_centi: Score,
    nodes: &mut u64,
) -> Score {
    let empty = !(me | opp);
    let empties = empty.count_ones();
    if empties == 0 {
        return final_score_centi(me, opp);
    }

    // Exact centi-disc -> integer disc window mapping:
    //   100 * d <= alpha_centi  <=>  d <= floor(alpha_centi / 100)
    //   100 * d >= beta_centi   <=>  d >= ceil(beta_centi / 100)
    let a_d = alpha_centi.div_euclid(100).clamp(-65, 64);
    let b_d = (beta_centi + 99).div_euclid(100).clamp(-64, 65);
    let is_nws = b_d <= a_d + 1 || (b_d == a_d + 2 && (a_d & 1) == 0);

    let sc = if is_nws && empties <= 6 {
        solve_shallow_nws(me, opp, empty, empties, a_d, false, nodes)
    } else {
        LOCAL_TT.with(|cell| {
            let mut tt = cell.borrow_mut();
            if is_nws {
                solve_local_nws(me, opp, empty, empties, a_d, false, nodes, &mut tt)
            } else {
                solve_local_pvs(me, opp, empty, empties, a_d, b_d, false, nodes, &mut tt)
            }
        })
    };
    sc * 100
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::solve_tiny_empties;
    use rand::{Rng, SeedableRng};

    #[test]
    fn fast_endgame_solver_matches_reference_exact_on_random_6_to_9_empties() {
        let mut rng = rand::rngs::StdRng::seed_from_u64(0xbeef_cafe);
        let mut tested = 0usize;
        for _ in 0..400 {
            let mut me = (1u64 << 28) | (1u64 << 35);
            let mut opp = (1u64 << 27) | (1u64 << 36);
            let target_empties = rng.gen_range(5..=8);
            while (!(me | opp)).count_ones() > target_empties {
                let m = legal_moves_bb(me, opp);
                if m == 0 {
                    if legal_moves_bb(opp, me) == 0 {
                        break;
                    }
                    core::mem::swap(&mut me, &mut opp);
                    continue;
                }
                let cnt = m.count_ones();
                let pick = rng.gen_range(0..cnt);
                let mut rem = m;
                for _ in 0..pick {
                    rem &= rem - 1;
                }
                let sq = rem.trailing_zeros() as u8;
                let f = flips_bb(me, opp, sq);
                let nme = opp ^ f;
                let nopp = me | (1u64 << sq) | f;
                me = nme;
                opp = nopp;
            }
            let e = (!(me | opp)).count_ones();
            if e < 5 || e > 8 {
                continue;
            }
            let mut n1 = 0u64;
            let mut n2 = 0u64;
            let ref_sc = solve_tiny_empties(me, opp, -6400, 6400, false, &mut n1);
            let fast_sc = solve_endgame_exact(me, opp, -6400, 6400, &mut n2);
            assert_eq!(fast_sc, ref_sc, "full-window mismatch on e={e} me={me:#x} opp={opp:#x}");

            // Also test strict NWS cutoffs around the exact score!
            let mut n3 = 0u64;
            let fail_hi = solve_endgame_exact(me, opp, ref_sc - 1, ref_sc, &mut n3);
            assert!(fail_hi >= ref_sc, "NWS fail-high violation: got {fail_hi} < {ref_sc}");
            let mut n4 = 0u64;
            let fail_lo = solve_endgame_exact(me, opp, ref_sc, ref_sc + 1, &mut n4);
            assert!(fail_lo <= ref_sc, "NWS fail-low violation: got {fail_lo} > {ref_sc}");
            tested += 1;
            if tested >= 60 {
                break;
            }
        }
        assert!(tested >= 40, "expected >= 40 random endgame positions");
    }
}
