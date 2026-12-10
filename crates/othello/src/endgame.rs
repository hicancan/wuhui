//! High-speed bitboard exact endgame micro-solver (`empties <= 15`).
//!
//! Memory-hierarchy stratified exact solver:
//! - `0..4` empties: unrolled zero-hash kernels with 14-cycle `count_last_flip`, legal pre-mask,
//!   and lazy pass-skip.
//! - `5..6` empties: zero-hash `legal_moves_bb`-masked odd-quadrant-first corner-to-X solver.
//! - `7..8` empties: L2-resident 2-way `1 MiB` thread-local hash table (zero atomics, ~4ns probe).
//! - `9..15` empties: zero-allocation bitboard solver directly sharing the lock-free 4-way
//!   `TranspositionTable<Othello>` with `AlphaBetaEngine` (inherits midgame/MPC `move0/move1`,
//!   eliminates `LocalTt` capacity thrashing, and shares exact bounds across all YBWC threads!).

use crate::board::{
    Move, Othello, Side, count_last_flip, final_score_centi, flips_bb, flips_bb_legal, hash_planes,
    legal_moves_bb, odd_quadrant_mask, stable_discs_at_least, stable_discs_mask,
};
use crate::pattern::{EndOrderEval, Eo16Vec, eo16_apply_move, extract_eo16_features};
use gamecore::{Bound, Certainty, SCORE_INF, SEL_EXACT, Score, TranspositionTable};
use std::cell::RefCell;

const GLOBAL_TT_MIN_E: u32 = 10;
const EO_MIN_E: u32 = 14;
const CENTER16_MASK: u64 = 0x0000_3c3c_3c3c_0000;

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

/// Window-aware exact stability bounds in centi-discs (`gamecore` Evaluator hook).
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
/// Checks `opp`'s stability (`alpha >= thr`, the side that just moved and gained stable discs),
/// plus `me`'s stability ONLY in the thin threshold band `[thr[e], thr[e+1])` where `me` was not
/// already checked as `opp` at the parent ply!
#[inline(always)]
fn sc_cutoff_nws(me: u64, opp: u64, empties: usize, alpha: i32) -> Option<i32> {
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

/// 1-empty NWS solver with 14-cycle `count_last_flip` + lazy pass-skip!
/// Callers count entering this 1-empty node; only a pass-to-opponent leaf adds +1 node here.
#[inline(always)]
fn solve_1_nws(me: u64, opp: u64, alpha: i32, sq: u8, nodes: &mut u64) -> i32 {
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

/// 4-empty NWS solver with stability cutoff & explicit 1+1+2 quadrant-hole ordering (`beta = alpha + 1`).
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
            if o0 { sqs[n] = s0; n += 1; }
            if o1 { sqs[n] = s1; n += 1; }
            if o2 { sqs[n] = s2; n += 1; }
            if o3 { sqs[n] = s3; n += 1; }
            if !o0 { sqs[n] = s0; n += 1; }
            if !o1 { sqs[n] = s1; n += 1; }
            if !o2 { sqs[n] = s2; n += 1; }
            if !o3 { sqs[n] = s3; }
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

/// 0..6 empty zero-hash NWS solver: direct unrolled 1..4 kernels + `legal_moves_bb`-masked
/// odd-quadrant-first corner-to-X presorted buckets for 5..6 empties.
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
        1 => {
            *nodes += 1;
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
            return solve_3_nws(me, opp, alpha, sq1, sq2, sq3, parity, passed, nodes);
        }
        4 => return solve_4_nws(me, opp, empty, alpha, passed, nodes),
        _ => {}
    }
    if let Some(sc) = sc_cutoff_nws(me, opp, empties as usize, alpha) {
        return sc;
    }

    let beta = alpha + 1;
    let moves = legal_moves_bb(me, opp);
    if moves == 0 {
        if passed {
            return final_score_disc(me, opp);
        }
        *nodes += 1;
        return -solve_shallow_nws(opp, me, empty, empties, -beta, true, nodes);
    }

    // Single legal move fast path: skip parity/bucket masks completely!
    if (moves & (moves - 1)) == 0 {
        let sq = moves.trailing_zeros() as u8;
        let f = flips_bb(me, opp, sq);
        if f == opp {
            return 64;
        }
        *nodes += 1;
        let next_me = opp ^ f;
        let next_opp = me | (1u64 << sq) | f;
        let next_empty = empty ^ (1u64 << sq);
        return if empties == 5 {
            -solve_4_nws(next_me, next_opp, next_empty, -beta, false, nodes)
        } else {
            -solve_shallow_nws(next_me, next_opp, next_empty, empties - 1, -beta, false, nodes)
        };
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

/// 7..9 empty NWS solver with 2-way 64B-aligned L2 hash, `tt_move`-first cutoff before sibling
/// scoring, and fastest-first weighted-mobility ordering.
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
        let f = flips_bb_legal(me, opp, sq);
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
        let opp_moves = legal_moves_bb(n_me, n_opp);
        if opp_moves == 0 && legal_moves_bb(n_opp, n_me) == 0 {
            let sc = -final_score_disc(n_me, n_opp);
            if sc >= beta {
                tt.store(me, opp, empties as u8, sc, beta, sq);
                return sc;
            }
            if sc > best {
                best = sc;
                best_sq = sq;
            }
            continue;
        }
        let opp_mob = (opp_moves.count_ones() + (opp_moves & CORNERS).count_ones()) as i32;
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
        let f = flips_bb_legal(me, opp, sq);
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

/// Zero-allocation bitboard exact NWS solver (`empties >= GLOBAL_TT_MIN_E`) directly backed by the
/// shared 4-way lock-free `TranspositionTable<Othello>`.
///
/// Bridges midgame/MPC TT hints (`move0/move1`), child ETC + proven-loser pruning, post-ETC `tt_m0`
/// fast-path before sibling scoring, value-guided fastest-first ordering (`e >= 12`), instant
/// terminal recognition, and cross-thread YBWC exact-bound sharing at full bitboard speed!
#[allow(clippy::too_many_arguments)]
fn solve_global_nws(
    me: u64,
    opp: u64,
    empty: u64,
    empties: u32,
    turn: Side,
    alpha: i32,
    passed: bool,
    nodes: &mut u64,
    aborted: &mut bool,
    should_stop: &mut dyn FnMut(u64) -> bool,
    local_tt: &mut LocalTt,
    global_tt: &TranspositionTable<Othello>,
    order_eval: Option<&crate::pattern::PatternEval>,
    eo: Option<&EndOrderEval>,
    eo_in: Option<(&Eo16Vec, i32)>,
) -> i32 {
    if empties < GLOBAL_TT_MIN_E {
        return solve_local_nws(me, opp, empty, empties, alpha, passed, nodes, local_tt);
    }
    if empties >= 11 && should_stop(*nodes) {
        *aborted = true;
        return 0;
    }
    if let Some(sc) = sc_cutoff_nws(me, opp, empties as usize, alpha) {
        return sc;
    }

    let moves_bb = legal_moves_bb(me, opp);
    let beta = alpha + 1;
    let is_black = matches!(turn, Side::Black);

    if moves_bb == 0 {
        if passed {
            return final_score_disc(me, opp);
        }
        *nodes += 1;
        return -solve_global_nws(
            opp,
            me,
            empty,
            empties,
            turn.opp(),
            -beta,
            true,
            nodes,
            aborted,
            should_stop,
            local_tt,
            global_tt,
            order_eval,
            eo,
            eo_in,
        );
    }

    // Single legal move: skip TT & ordering completely!
    if (moves_bb & (moves_bb - 1)) == 0 {
        let sq = moves_bb.trailing_zeros() as u8;
        let f = flips_bb_legal(me, opp, sq);
        if f == opp {
            return 64;
        }
        *nodes += 1;
        if empties > EO_MIN_E
            && let (Some(eoe), Some((ev, esum))) = (eo, eo_in)
        {
            let nv = eo16_apply_move(*ev, is_black, sq, f);
            let nsum = eoe.diff_sum(esum, ev, &nv);
            return -solve_global_nws(
                opp ^ f,
                me | (1u64 << sq) | f,
                empty ^ (1u64 << sq),
                empties - 1,
                turn.opp(),
                -beta,
                false,
                nodes,
                aborted,
                should_stop,
                local_tt,
                global_tt,
                order_eval,
                eo,
                Some((&nv, nsum)),
            );
        }
        return -solve_global_nws(
            opp ^ f,
            me | (1u64 << sq) | f,
            empty ^ (1u64 << sq),
            empties - 1,
            turn.opp(),
            -beta,
            false,
            nodes,
            aborted,
            should_stop,
            local_tt,
            global_tt,
            order_eval,
            eo,
            None,
        );
    }

    let start_nodes = *nodes;
    let key = hash_planes(me, opp, turn);
    let alpha_c = alpha * 100;
    let beta_c = beta * 100;
    let mut tt_m0 = 255u8;
    let mut tt_m1 = 255u8;

    if let Some(e) = global_tt.probe(key) {
        if e.certainty == Certainty::Exact {
            if e.lower >= beta_c {
                return e.lower.div_euclid(100).min(64);
            }
            if e.upper <= alpha_c {
                return (e.upper + 99).div_euclid(100).max(-64);
            }
        }
        if e.has_move0 && e.move0.0 < 64 {
            tt_m0 = e.move0.0;
        }
        if e.has_move1 && e.move1.0 < 64 {
            tt_m1 = e.move1.0;
        }
    }

    let mut best = -65;
    let mut best_sq = 255u8;
    let mut rem = moves_bb;

    // Fast path (`e <= 12`): try `tt_m0` BEFORE probing/scoring siblings to skip ~75% of ETC probes!
    let pre_etc = empties >= 13;
    if !pre_etc && tt_m0 < 64 && ((moves_bb >> tt_m0) & 1) != 0 {
        let f = flips_bb_legal(me, opp, tt_m0);
        if f == opp {
            global_tt.store(
                key,
                Some(Move(tt_m0)),
                6400,
                empties as u8,
                Bound::Exact,
                Certainty::Exact,
                SEL_EXACT,
                0,
            );
            return 64;
        }
        *nodes += 1;
        let sc = -if empties > EO_MIN_E
            && let (Some(eoe), Some((ev, esum))) = (eo, eo_in)
        {
            let nv = eo16_apply_move(*ev, is_black, tt_m0, f);
            let nsum = eoe.diff_sum(esum, ev, &nv);
            solve_global_nws(
                opp ^ f,
                me | (1u64 << tt_m0) | f,
                empty ^ (1u64 << tt_m0),
                empties - 1,
                turn.opp(),
                -beta,
                false,
                nodes,
                aborted,
                should_stop,
                local_tt,
                global_tt,
                order_eval,
                eo,
                Some((&nv, nsum)),
            )
        } else {
            solve_global_nws(
                opp ^ f,
                me | (1u64 << tt_m0) | f,
                empty ^ (1u64 << tt_m0),
                empties - 1,
                turn.opp(),
                -beta,
                false,
                nodes,
                aborted,
                should_stop,
                local_tt,
                global_tt,
                order_eval,
                eo,
                None,
            )
        };
        if *aborted {
            return 0;
        }
        if sc >= beta {
            let cost = (*nodes - start_nodes).max(1).ilog2() as u8;
            global_tt.store(
                key,
                Some(Move(tt_m0)),
                sc * 100,
                empties as u8,
                Bound::Lower,
                Certainty::Exact,
                SEL_EXACT,
                cost,
            );
            return sc;
        }
        best = sc;
        best_sq = tt_m0;
        rem &= !(1u64 << tt_m0);
    }

    // Pass 1: generate legal children & issue parallel L3/DRAM prefetches for all child TT keys!
    let do_etc = empties >= 12;
    let n_turn = turn.opp();

    // Compact 24-byte raw child (reconstructs n_me/n_opp in 2 ALU cycles to keep stack frame < 2 KiB!).
    #[derive(Clone, Copy)]
    struct RawChild {
        flipped: u64,
        key: u64,
        tt_bonus: i32,
        sq: u8,
    }
    let mut raw = [std::mem::MaybeUninit::<RawChild>::uninit(); 32];
    let mut n_raw = 0usize;
    while rem != 0 {
        let sq = rem.trailing_zeros() as u8;
        rem &= rem - 1;
        let f = flips_bb_legal(me, opp, sq);
        if f == opp {
            global_tt.store(
                key,
                Some(Move(sq)),
                6400,
                empties as u8,
                Bound::Exact,
                Certainty::Exact,
                SEL_EXACT,
                0,
            );
            return 64;
        }
        let ckey = if do_etc {
            let k = hash_planes(opp ^ f, me | (1u64 << sq) | f, n_turn);
            global_tt.prefetch(k);
            k
        } else {
            0
        };
        raw[n_raw].write(RawChild {
            flipped: f,
            key: ckey,
            tt_bonus: 0,
            sq,
        });
        n_raw += 1;
    }

    // Pass 2A: Child ETC & proven-loser filtering BEFORE scoring any sibling!
    let mut live_n = 0usize;
    let mut m0_live_idx: Option<usize> = None;
    let min_hint_d = (empties as u8).saturating_sub(5);
    for idx in 0..n_raw {
        let mut c = unsafe { raw[idx].assume_init() };
        if do_etc && let Some(ce) = global_tt.probe(c.key) {
            if ce.certainty == Certainty::Exact {
                if ce.upper < SCORE_INF && -ce.upper >= beta_c {
                    let ret = (-ce.upper).div_euclid(100).min(64);
                    let cost = (*nodes - start_nodes).max(1).ilog2() as u8;
                    global_tt.store(
                        key,
                        Some(Move(c.sq)),
                        ret * 100,
                        empties as u8,
                        Bound::Lower,
                        Certainty::Exact,
                        SEL_EXACT,
                        cost,
                    );
                    return ret;
                }
                if ce.lower > -SCORE_INF && -ce.lower <= alpha_c {
                    let ub = (-ce.lower + 99).div_euclid(100).max(-64);
                    if ub > best {
                        best = ub;
                        best_sq = c.sq;
                    }
                    continue;
                }
            }
            if ce.certainty == Certainty::Exact || (ce.depth >= min_hint_d && ce.selectivity >= 1) {
                let pred_cut = ce.upper < SCORE_INF && -ce.upper >= beta_c;
                let pred_fail_low = ce.lower > -SCORE_INF && -ce.lower < beta_c;
                let child_est = if ce.lower == ce.upper {
                    ce.lower
                } else if pred_cut {
                    ce.upper
                } else if ce.lower > -SCORE_INF {
                    ce.lower
                } else {
                    ce.upper
                };
                let child_val = -child_est;
                if pred_cut {
                    c.tt_bonus = 2_000_000 + (32 - ce.cost.min(32) as i32) * 8192 + child_val * 16;
                } else if pred_fail_low {
                    c.tt_bonus = -1_500_000 + child_val * 8;
                }
            }
        }
        if pre_etc && c.sq == tt_m0 {
            m0_live_idx = Some(live_n);
        }
        raw[live_n].write(c);
        live_n += 1;
    }

    // Post-ETC `tt_m0` fast-path for `e >= 13`: try `tt_m0` BEFORE computing mobility/pattern eval on siblings!
    if let Some(pos) = m0_live_idx {
        let c0 = unsafe { raw[pos].assume_init() };
        live_n -= 1;
        if pos < live_n {
            raw[pos].write(unsafe { raw[live_n].assume_init() });
        }
        let c0_me = opp ^ c0.flipped;
        let c0_opp = me | (1u64 << c0.sq) | c0.flipped;
        *nodes += 1;
        let sc = -if empties > EO_MIN_E
            && let (Some(eoe), Some((ev, esum))) = (eo, eo_in)
        {
            let nv = eo16_apply_move(*ev, is_black, c0.sq, c0.flipped);
            let nsum = eoe.diff_sum(esum, ev, &nv);
            solve_global_nws(
                c0_me,
                c0_opp,
                empty ^ (1u64 << c0.sq),
                empties - 1,
                n_turn,
                -beta,
                false,
                nodes,
                aborted,
                should_stop,
                local_tt,
                global_tt,
                order_eval,
                eo,
                Some((&nv, nsum)),
            )
        } else {
            solve_global_nws(
                c0_me,
                c0_opp,
                empty ^ (1u64 << c0.sq),
                empties - 1,
                n_turn,
                -beta,
                false,
                nodes,
                aborted,
                should_stop,
                local_tt,
                global_tt,
                order_eval,
                eo,
                None,
            )
        };
        if *aborted {
            return 0;
        }
        if sc > best {
            best = sc;
            best_sq = c0.sq;
            if best >= beta {
                let cost = (*nodes - start_nodes).max(1).ilog2() as u8;
                global_tt.store(
                    key,
                    Some(Move(c0.sq)),
                    best * 100,
                    empties as u8,
                    Bound::Lower,
                    Certainty::Exact,
                    SEL_EXACT,
                    cost,
                );
                return best;
            }
        }
    }

    // Pass 2B: Instant terminal check + LAZY L2 incremental EndOrderEval (`e >= EO_MIN_E`) or fallback (`e >= 14`)
    if live_n == 1 {
        let c = unsafe { raw[0].assume_init() };
        let c_me = opp ^ c.flipped;
        let c_opp = me | (1u64 << c.sq) | c.flipped;
        *nodes += 1;
        let sc = -if empties > EO_MIN_E
            && let (Some(eoe), Some((ev, esum))) = (eo, eo_in)
        {
            let nv = eo16_apply_move(*ev, is_black, c.sq, c.flipped);
            let nsum = eoe.diff_sum(esum, ev, &nv);
            solve_global_nws(
                c_me,
                c_opp,
                empty ^ (1u64 << c.sq),
                empties - 1,
                n_turn,
                -beta,
                false,
                nodes,
                aborted,
                should_stop,
                local_tt,
                global_tt,
                order_eval,
                eo,
                Some((&nv, nsum)),
            )
        } else {
            solve_global_nws(
                c_me,
                c_opp,
                empty ^ (1u64 << c.sq),
                empties - 1,
                n_turn,
                -beta,
                false,
                nodes,
                aborted,
                should_stop,
                local_tt,
                global_tt,
                order_eval,
                eo,
                None,
            )
        };
        if *aborted {
            return 0;
        }
        if sc > best {
            best = sc;
            best_sq = c.sq;
        }
        let cost = (*nodes - start_nodes).max(1).ilog2() as u8;
        let (bound, store_mv) = if best >= beta {
            (Bound::Lower, Some(Move(best_sq)))
        } else {
            (Bound::Upper, None)
        };
        global_tt.store(
            key,
            store_mv,
            best * 100,
            empties as u8,
            bound,
            Certainty::Exact,
            SEL_EXACT,
            cost,
        );
        return best;
    }

    let odd_mask = odd_quadrant_mask(empty);
    let use_eo = empties >= EO_MIN_E && eo.is_some();
    let keep_eo_child = empties > EO_MIN_E && eo.is_some();
    let use_val_order = !use_eo && empties >= 14 && order_eval.is_some();
    let child_ply = 60u16.saturating_sub(empties.saturating_sub(1) as u16);

    // Lazily materialize `(eo_v, eo_sum)` ONLY here (live_n >= 2, past TT/SC/ETC/tt_m0 cutoffs!).
    let mut lazy_v = Eo16Vec::default();
    let (eo_v, eo_sum) = if use_eo {
        if let Some((ev, esum)) = eo_in {
            (ev, esum)
        } else {
            let eoe = eo.unwrap();
            let (b, w) = if is_black { (me, opp) } else { (opp, me) };
            lazy_v = extract_eo16_features(b, w);
            (&lazy_v, eoe.full_sum(&lazy_v))
        }
    } else {
        (&lazy_v, 0)
    };

    #[derive(Clone, Copy)]
    struct ScoredGlobalMove {
        flipped: u64,
        score: i32,
        eo_sum: i32,
        sq: u8,
    }
    let mut list = [std::mem::MaybeUninit::<ScoredGlobalMove>::uninit(); 32];
    let mut n_moves = 0usize;

    for idx in 0..live_n {
        let c = unsafe { raw[idx].assume_init() };
        let sq = c.sq;
        let f = c.flipped;
        let n_me = opp ^ f;
        let n_opp = me | (1u64 << sq) | f;

        let opp_moves = legal_moves_bb(n_me, n_opp);
        if opp_moves == 0 && legal_moves_bb(n_opp, n_me) == 0 {
            let sc = -final_score_disc(n_me, n_opp);
            if sc >= beta {
                let cost = (*nodes - start_nodes).max(1).ilog2() as u8;
                global_tt.store(
                    key,
                    Some(Move(sq)),
                    sc * 100,
                    empties as u8,
                    Bound::Lower,
                    Certainty::Exact,
                    SEL_EXACT,
                    cost,
                );
                return sc;
            }
            if sc > best {
                best = sc;
                best_sq = sq;
            }
            continue;
        }

        let mut csum = eo_sum;
        let sc = if sq == tt_m1 {
            if keep_eo_child {
                let eoe = eo.unwrap();
                let nv = eo16_apply_move(*eo_v, is_black, sq, f);
                csum = eoe.diff_sum(eo_sum, eo_v, &nv);
            }
            1 << 28
        } else if use_eo {
            let eoe = eo.unwrap();
            let nv = eo16_apply_move(*eo_v, is_black, sq, f);
            csum = eoe.diff_sum(eo_sum, eo_v, &nv);
            let dd = (n_opp.count_ones() as i32) - (n_me.count_ones() as i32);
            let c16 = ((n_opp & CENTER16_MASK).count_ones() as i32)
                - ((n_me & CENTER16_MASK).count_ones() as i32);
            let pat = (if is_black { csum } else { -csum }) + eoe.w_dd * dd + eoe.w_c16 * c16;
            let opp_mob = (opp_moves.count_ones() + (opp_moves & CORNERS).count_ones()) as i32;
            let pot_mob = potential_mobility(n_me, n_opp);
            let c_stab = corner_stability(n_opp);
            let par = if ((odd_mask >> sq) & 1) != 0 { 128 } else { 0 };
            let mob_w = if empties >= 14 { 420 } else { 580 };
            c.tt_bonus
                + pat
                + (36 - opp_mob) * mob_w
                + c_stab * 120
                + (36 - pot_mob) * 20
                + par
                + SQ_PRIORITY[sq as usize] * 8
        } else if use_val_order {
            let pe = order_eval.unwrap();
            let opp_mob = (opp_moves.count_ones() + (opp_moves & CORNERS).count_ones()) as i32;
            let pot_mob = potential_mobility(n_me, n_opp);
            let c_stab = corner_stability(n_opp);
            let par = if ((odd_mask >> sq) & 1) != 0 { 128 } else { 0 };
            let pat = if opp_moves == 0 {
                pe.evaluate_endgame_order_fast(n_opp, n_me, child_ply)
            } else {
                -pe.evaluate_endgame_order_fast(n_me, n_opp, child_ply)
            };
            c.tt_bonus
                + pat
                + (36 - opp_mob) * 450
                + c_stab * 120
                + (36 - pot_mob) * 20
                + par
                + SQ_PRIORITY[sq as usize] * 8
        } else {
            let opp_mob = (opp_moves.count_ones() + (opp_moves & CORNERS).count_ones()) as i32;
            let pot_mob = potential_mobility(n_me, n_opp);
            let c_stab = corner_stability(n_opp);
            let par = if ((odd_mask >> sq) & 1) != 0 { 16 } else { 0 };
            c.tt_bonus
                + (36 - opp_mob) * 32768
                + c_stab * 2048
                + (36 - pot_mob) * 32
                + par
                + SQ_PRIORITY[sq as usize]
        };
        list[n_moves].write(ScoredGlobalMove {
            flipped: f,
            score: sc,
            eo_sum: csum,
            sq,
        });
        n_moves += 1;
    }

    for i in 0..n_moves {
        let mut bi = i;
        let mut bs = unsafe { list[i].assume_init_ref().score };
        for j in (i + 1)..n_moves {
            let js = unsafe { list[j].assume_init_ref().score };
            if js > bs {
                bs = js;
                bi = j;
            }
        }
        if bi != i {
            list.swap(i, bi);
        }
        let mv = unsafe { list[i].assume_init() };
        *nodes += 1;
        let sc = -if keep_eo_child {
            let nv = eo16_apply_move(*eo_v, is_black, mv.sq, mv.flipped);
            solve_global_nws(
                opp ^ mv.flipped,
                me | (1u64 << mv.sq) | mv.flipped,
                empty ^ (1u64 << mv.sq),
                empties - 1,
                n_turn,
                -beta,
                false,
                nodes,
                aborted,
                should_stop,
                local_tt,
                global_tt,
                order_eval,
                eo,
                Some((&nv, mv.eo_sum)),
            )
        } else {
            solve_global_nws(
                opp ^ mv.flipped,
                me | (1u64 << mv.sq) | mv.flipped,
                empty ^ (1u64 << mv.sq),
                empties - 1,
                n_turn,
                -beta,
                false,
                nodes,
                aborted,
                should_stop,
                local_tt,
                global_tt,
                order_eval,
                eo,
                None,
            )
        };
        if *aborted {
            return 0;
        }
        if sc > best {
            best = sc;
            best_sq = mv.sq;
            if best >= beta {
                break;
            }
        }
    }

    let cost = (*nodes - start_nodes).max(1).ilog2() as u8;
    if best >= beta {
        global_tt.store(
            key,
            if best_sq < 64 { Some(Move(best_sq)) } else { None },
            best * 100,
            empties as u8,
            Bound::Lower,
            Certainty::Exact,
            SEL_EXACT,
            cost,
        );
    } else {
        global_tt.store(
            key,
            None,
            best * 100,
            empties as u8,
            Bound::Upper,
            Certainty::Exact,
            SEL_EXACT,
            cost,
        );
    }
    best
}

/// Wide-window PVS wrapper over `solve_global_nws` backed by `TranspositionTable<Othello>`.
#[allow(clippy::too_many_arguments)]
fn solve_global_pvs(
    me: u64,
    opp: u64,
    empty: u64,
    empties: u32,
    turn: Side,
    mut alpha: i32,
    mut beta: i32,
    passed: bool,
    nodes: &mut u64,
    aborted: &mut bool,
    should_stop: &mut dyn FnMut(u64) -> bool,
    local_tt: &mut LocalTt,
    global_tt: &TranspositionTable<Othello>,
    order_eval: Option<&crate::pattern::PatternEval>,
) -> i32 {
    if beta <= alpha + 1 || (beta == alpha + 2 && (alpha & 1) == 0) {
        let eo = order_eval.and_then(|pe| pe.end_order.as_ref());
        return solve_global_nws(
            me, opp, empty, empties, turn, alpha, passed, nodes, aborted, should_stop, local_tt,
            global_tt, order_eval, eo, None,
        );
    }
    if empties < GLOBAL_TT_MIN_E {
        return solve_local_pvs(me, opp, empty, empties, alpha, beta, passed, nodes, local_tt);
    }
    if empties >= 11 && should_stop(*nodes) {
        *aborted = true;
        return 0;
    }

    let thr = SC_THRESHOLD[empties as usize];
    let occ = me | opp;
    if alpha >= thr {
        let ub = 64 - 2 * (stable_discs_mask(opp, occ).count_ones() as i32);
        if ub <= alpha {
            return ub;
        }
        if ub < beta {
            beta = ub;
        }
    }
    if beta <= -thr {
        let lb = 2 * (stable_discs_mask(me, occ).count_ones() as i32) - 64;
        if lb >= beta {
            return lb;
        }
        if lb > alpha {
            alpha = lb;
        }
    }
    if beta <= alpha + 1 || (beta == alpha + 2 && (alpha & 1) == 0) {
        let eo = order_eval.and_then(|pe| pe.end_order.as_ref());
        return solve_global_nws(
            me, opp, empty, empties, turn, alpha, passed, nodes, aborted, should_stop, local_tt,
            global_tt, order_eval, eo, None,
        );
    }

    let moves_bb = legal_moves_bb(me, opp);
    if moves_bb == 0 {
        if passed {
            return final_score_disc(me, opp);
        }
        *nodes += 1;
        return -solve_global_pvs(
            opp,
            me,
            empty,
            empties,
            turn.opp(),
            -beta,
            -alpha,
            true,
            nodes,
            aborted,
            should_stop,
            local_tt,
            global_tt,
            order_eval,
        );
    }

    let start_nodes = *nodes;
    let key = hash_planes(me, opp, turn);
    let mut tt_m0 = 255u8;
    let mut tt_m1 = 255u8;
    if let Some(e) = global_tt.probe(key) {
        if e.certainty == Certainty::Exact {
            let lo = e.lower.div_euclid(100).max(-64);
            let hi = (e.upper + 99).div_euclid(100).min(64);
            if e.lower >= beta * 100 {
                return lo;
            }
            if e.upper <= alpha * 100 {
                return hi;
            }
            if e.lower == e.upper {
                return (e.lower / 100).clamp(-64, 64);
            }
            if e.lower > -SCORE_INF && lo > alpha {
                alpha = lo;
            }
            if e.upper < SCORE_INF && hi < beta {
                beta = hi;
            }
            if alpha >= beta {
                return alpha;
            }
        }
        if e.has_move0 && e.move0.0 < 64 {
            tt_m0 = e.move0.0;
        }
        if e.has_move1 && e.move1.0 < 64 {
            tt_m1 = e.move1.0;
        }
    }

    // Record `orig_alpha` STRICTLY AFTER TT/stability bound tightening!
    let orig_alpha = alpha;

    let odd_mask = odd_quadrant_mask(empty);
    let mut list = [ScoredEndMove::default(); 32];
    let mut n_moves = 0usize;
    let mut rem = moves_bb;
    while rem != 0 {
        let sq = rem.trailing_zeros() as u8;
        rem &= rem - 1;
        let f = flips_bb_legal(me, opp, sq);
        if f == opp {
            global_tt.store(
                key,
                Some(Move(sq)),
                6400,
                empties as u8,
                Bound::Exact,
                Certainty::Exact,
                SEL_EXACT,
                0,
            );
            return 64;
        }
        let sc = if sq == tt_m0 {
            1 << 29
        } else if sq == tt_m1 {
            1 << 28
        } else {
            let n_me = opp ^ f;
            let n_opp = me | (1u64 << sq) | f;
            let opp_mob = weighted_mobility(n_me, n_opp);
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

    let n_turn = turn.opp();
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
            -solve_global_pvs(
                n_me, n_opp, n_emp, empties - 1, n_turn, -beta, -alpha, false, nodes, aborted,
                should_stop, local_tt, global_tt, order_eval,
            )
        } else {
            let eo = order_eval.and_then(|pe| pe.end_order.as_ref());
            let ps = -solve_global_nws(
                n_me, n_opp, n_emp, empties - 1, n_turn, -alpha - 1, false, nodes, aborted,
                should_stop, local_tt, global_tt, order_eval, eo, None,
            );
            if !*aborted && ps > alpha && ps < beta {
                -solve_global_pvs(
                    n_me, n_opp, n_emp, empties - 1, n_turn, -beta, -alpha, false, nodes, aborted,
                    should_stop, local_tt, global_tt, order_eval,
                )
            } else {
                ps
            }
        };
        if *aborted {
            return 0;
        }
        if sc > best {
            best = sc;
            best_sq = mv.sq;
            if best >= beta {
                let cost = (*nodes - start_nodes).max(1).ilog2() as u8;
                global_tt.store(
                    key,
                    Some(Move(best_sq)),
                    best * 100,
                    empties as u8,
                    Bound::Lower,
                    Certainty::Exact,
                    SEL_EXACT,
                    cost,
                );
                return best;
            }
            if best > alpha {
                alpha = best;
            }
        }
    }

    let cost = (*nodes - start_nodes).max(1).ilog2() as u8;
    if best > orig_alpha {
        global_tt.store(
            key,
            Some(Move(best_sq)),
            best * 100,
            empties as u8,
            Bound::Exact,
            Certainty::Exact,
            SEL_EXACT,
            cost,
        );
    } else {
        global_tt.store(
            key,
            None,
            best * 100,
            empties as u8,
            Bound::Upper,
            Certainty::Exact,
            SEL_EXACT,
            cost,
        );
    }
    best
}

/// Public entry point for fast exact endgame solving backed by the shared Global TT (`empties <= 15`).
/// Returns mathematically exact (or sound fail-low/fail-high) score in centi-discs (`[-6400, +6400]`).
#[inline]
#[allow(clippy::too_many_arguments)]
pub fn solve_endgame_exact_tt(
    me: u64,
    opp: u64,
    turn: Side,
    alpha_centi: Score,
    beta_centi: Score,
    global_tt: &TranspositionTable<Othello>,
    order_eval: Option<&crate::pattern::PatternEval>,
    nodes: &mut u64,
    aborted: &mut bool,
    should_stop: &mut dyn FnMut(u64) -> bool,
) -> Score {
    let empty = !(me | opp);
    let empties = empty.count_ones();
    if empties == 0 {
        return final_score_centi(me, opp);
    }

    let a_d = alpha_centi.div_euclid(100).clamp(-65, 64);
    let b_d = (beta_centi + 99).div_euclid(100).clamp(-64, 65);
    let is_nws = b_d <= a_d + 1 || (b_d == a_d + 2 && (a_d & 1) == 0);

    let sc = if is_nws && empties <= 6 {
        solve_shallow_nws(me, opp, empty, empties, a_d, false, nodes)
    } else {
        LOCAL_TT.with(|cell| {
            let mut local_tt = cell.borrow_mut();
            if is_nws {
                if empties >= GLOBAL_TT_MIN_E {
                    let eo = order_eval.and_then(|pe| pe.end_order.as_ref());
                    solve_global_nws(
                        me,
                        opp,
                        empty,
                        empties,
                        turn,
                        a_d,
                        false,
                        nodes,
                        aborted,
                        should_stop,
                        &mut local_tt,
                        global_tt,
                        order_eval,
                        eo,
                        None,
                    )
                } else {
                    solve_local_nws(me, opp, empty, empties, a_d, false, nodes, &mut local_tt)
                }
            } else if empties >= GLOBAL_TT_MIN_E {
                solve_global_pvs(
                    me,
                    opp,
                    empty,
                    empties,
                    turn,
                    a_d,
                    b_d,
                    false,
                    nodes,
                    aborted,
                    should_stop,
                    &mut local_tt,
                    global_tt,
                    order_eval,
                )
            } else {
                solve_local_pvs(me, opp, empty, empties, a_d, b_d, false, nodes, &mut local_tt)
            }
        })
    };
    sc * 100
}

/// Standalone fast exact endgame solving (`empties <= 12`, local TT only).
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

    #[test]
    fn global_tt_endgame_solver_matches_reference_and_respects_abort() {
        let mut rng = rand::rngs::StdRng::seed_from_u64(0x2026_1402);
        let tt = TranspositionTable::<Othello>::with_capacity(65_536);
        let mut tested = 0usize;
        for _ in 0..400 {
            let mut me = (1u64 << 28) | (1u64 << 35);
            let mut opp = (1u64 << 27) | (1u64 << 36);
            let mut turn = Side::Black;
            let target_empties = rng.gen_range(9..=11);
            while (!(me | opp)).count_ones() > target_empties {
                let m = legal_moves_bb(me, opp);
                if m == 0 {
                    if legal_moves_bb(opp, me) == 0 {
                        break;
                    }
                    core::mem::swap(&mut me, &mut opp);
                    turn = turn.opp();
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
                turn = turn.opp();
            }
            let e = (!(me | opp)).count_ones();
            if !(9..=11).contains(&e) {
                continue;
            }
            let mut n_ref = 0u64;
            let ref_sc = solve_endgame_exact(me, opp, -6400, 6400, &mut n_ref);

            let mut n_g = 0u64;
            let mut aborted = false;
            let mut never_stop = |_: u64| false;
            let got_sc = solve_endgame_exact_tt(
                me, opp, turn, -6400, 6400, &tt, None, &mut n_g, &mut aborted, &mut never_stop,
            );
            assert!(!aborted);
            assert_eq!(got_sc, ref_sc, "Global-TT full-window mismatch on e={e}");

            // NWS fail-high & fail-low soundness against Global TT (warm!)
            let mut n_hi = 0u64;
            let mut ab_hi = false;
            let hi_sc = solve_endgame_exact_tt(
                me, opp, turn, ref_sc - 1, ref_sc, &tt, None, &mut n_hi, &mut ab_hi, &mut never_stop,
            );
            assert!(!ab_hi && hi_sc >= ref_sc, "Global-TT NWS fail-high violated: {hi_sc} < {ref_sc}");

            let mut n_lo = 0u64;
            let mut ab_lo = false;
            let lo_sc = solve_endgame_exact_tt(
                me, opp, turn, ref_sc, ref_sc + 1, &tt, None, &mut n_lo, &mut ab_lo, &mut never_stop,
            );
            assert!(!ab_lo && lo_sc <= ref_sc, "Global-TT NWS fail-low violated: {lo_sc} > {ref_sc}");

            // Abort safety on e == 11: immediate abort must set `aborted = true` and not poison TT!
            if e == 11 {
                let tt_fresh = TranspositionTable::<Othello>::with_capacity(4096);
                let mut n_ab = 0u64;
                let mut ab = false;
                let mut stop_now = |_: u64| true;
                let _ = solve_endgame_exact_tt(
                    me, opp, turn, -6400, 6400, &tt_fresh, None, &mut n_ab, &mut ab, &mut stop_now,
                );
                assert!(ab, "expected immediate abort at e=11");
                assert!(
                    tt_fresh.probe(hash_planes(me, opp, turn)).is_none(),
                    "aborted Global-TT leaf must never store partial bounds"
                );
            }

            tested += 1;
            if tested >= 30 {
                break;
            }
        }
        assert!(tested >= 20, "expected >= 20 Global-TT random endgame tests");
    }

    #[test]
    fn ybwc_warm_interrupt_and_etc_envelope_regressions() {
        use crate::board::{Othello, OthelloState, Side};
        use crate::format::decode_pattern;
        use gamecore::{AlphaBetaEngine, Certainty, Game, SearchBudget};

        let wpath = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../weights/pattern.bin");
        if !wpath.exists() {
            return;
        }
        let eval = decode_pattern(&std::fs::read(&wpath).unwrap()).unwrap();
        let parse_pos = |s: &str, turn: Side| -> OthelloState {
            let mut black = 0u64;
            let mut white = 0u64;
            for (i, ch) in s.chars().enumerate() {
                match ch {
                    'X' => black |= 1u64 << i,
                    'O' => white |= 1u64 << i,
                    _ => {}
                }
            }
            OthelloState { black, white, turn }
        };

        // 1. Warm + 500-node interrupt + cached follow-up on both 14-empty witness/abort cases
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
        for (board_str, exp_score, opt_moves) in cases {
            let pos = parse_pos(board_str, Side::Black);
            for threads in [1usize, 4, 8] {
                for _ in 0..4 {
                    let mut ab = AlphaBetaEngine::<Othello>::new(8).with_mpc(false);
                    let _ = ab.search_parallel(&pos, SearchBudget::depth(4), &eval, threads);
                    let _ = ab.search_parallel(&pos, SearchBudget::depth(7), &eval, threads);
                    let _ = ab.search_parallel(
                        &pos,
                        SearchBudget {
                            max_depth: Some(14),
                            max_nodes: Some(500),
                            ..SearchBudget::depth(14)
                        },
                        &eval,
                        threads,
                    );
                    let full = ab.search_parallel(&pos, SearchBudget::depth(14), &eval, threads);
                    assert_eq!(full.certainty, Certainty::Exact, "full not Exact ({threads}T)");
                    assert_eq!(full.score, exp_score, "full score wrong ({threads}T)");
                    assert!(
                        opt_moves.contains(&full.best_action.to_algebraic().as_str()),
                        "full witness wrong ({threads}T): got {}",
                        full.best_action
                    );
                    let cached = ab.search_parallel(&pos, SearchBudget::depth(2), &eval, threads);
                    assert_eq!(cached.certainty, Certainty::Exact, "cached not Exact ({threads}T)");
                    assert_eq!(cached.score, exp_score, "cached score wrong ({threads}T)");
                    assert!(
                        opt_moves.contains(&cached.best_action.to_algebraic().as_str()),
                        "cached witness wrong ({threads}T): got {}",
                        cached.best_action
                    );
                }
            }
        }

        // 2. ETC upper-bound envelope preservation on 14-empty board (exact +24, unique a8)
        let pos90 = parse_pos(
            "-XX-OO--O-XX-OOOOOOXXXXXOOOOXX---OXXOXO-XOOXOOXOO-OOXXXX-XXXXX--",
            Side::Black,
        );
        let child_a8 = Othello::apply(&pos90, Move::parse("a8").unwrap());
        let mut ab_child = AlphaBetaEngine::<Othello>::new(16).with_mpc(false);
        let rc = ab_child.search_parallel(&child_a8, SearchBudget::depth(13), &eval, 4);
        assert_eq!((rc.certainty, rc.score, rc.best_action.to_algebraic().as_str()), (Certainty::Exact, -2400, "d1"));
        for threads in [4usize, 8] {
            for _ in 0..20 {
                let mut ab = AlphaBetaEngine::<Othello>::new(16).with_mpc(false);
                let r = ab.search_parallel(&pos90, SearchBudget::depth(14), &eval, threads);
                assert_eq!(r.certainty, Certainty::Exact);
                assert_eq!(r.score, 2400, "board90 score wrong ({threads}T)");
                assert_eq!(r.best_action.to_algebraic(), "a8");
            }
        }
    }

    #[test]
    fn ybwc_14e_exact_audit_matches_1t_oracle() {
        use crate::board::{Othello, OthelloState};
        use crate::format::decode_pattern;
        use gamecore::{ActionBuf, AlphaBetaEngine, Certainty, Game, SearchBudget};

        let wpath = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../weights/pattern.bin");
        if !wpath.exists() {
            return;
        }
        let bytes = std::fs::read(&wpath).expect("read weights");
        let eval = decode_pattern(&bytes).expect("decode pattern");

        let xot = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bench/xot.txt"),
        )
        .expect("read XOT openings");
        let openings = xot.lines().take(96).map(|line| {
            let line = line.trim();
            (0..line.len()).step_by(2).fold(OthelloState::INITIAL, |s, i| {
                Othello::apply(&s, Move::parse(&line[i..i + 2]).expect("XOT move"))
            })
        });
        let mut rng = rand::rngs::StdRng::seed_from_u64(0x14E0_2026);
        let mut buf = ActionBuf::new();
        let mut boards = Vec::new();
        for op in openings {
            let mut s = op;
            while s.empty_count() > 14 && Othello::terminal(&s).is_none() {
                Othello::legal_actions(&s, &mut buf);
                let acts = buf.as_slice();
                if acts.is_empty() {
                    break;
                }
                let mv = acts[rng.gen_range(0..acts.len())];
                s = Othello::apply(&s, mv);
            }
            if s.empty_count() == 14 && Othello::terminal(&s).is_none() {
                boards.push(s);
            }
        }
        assert!(boards.len() >= 40);

        for (i, &pos) in boards.iter().enumerate() {
            let mut ab1 = AlphaBetaEngine::<Othello>::new(16).with_mpc(true);
            let r1 = ab1.search(&pos, SearchBudget::depth(14), &eval);
            assert_eq!(r1.certainty, Certainty::Exact, "1T not exact on #{i}");

            for threads in [4usize, 8usize] {
                for mpc in [true, false] {
                    let mut abp = AlphaBetaEngine::<Othello>::new(16).with_mpc(mpc);
                    let rp = abp.search_parallel(&pos, SearchBudget::depth(14), &eval, threads);
                    assert_eq!(rp.certainty, Certainty::Exact, "{threads}T mpc={mpc} not exact on #{i}");
                    if rp.score != r1.score {
                        panic!(
                            "SCORE MISMATCH #{i} ({threads}T mpc={mpc}): 1T={} ({}) vs {threads}T={} ({}) board={}",
                            r1.score, r1.best_action, rp.score, rp.best_action, pos.to_edax_string()
                        );
                    }
                    let nxt = Othello::apply(&pos, rp.best_action);
                    let sign = if nxt.turn == pos.turn { 1 } else { -1 };
                    let mut n_chk = 0u64;
                    let (nme, nopp) = nxt.me_opp();
                    let child_true = sign * solve_endgame_exact(nme, nopp, -6400, 6400, &mut n_chk);
                    if child_true != r1.score {
                        panic!(
                            "WITNESS MISMATCH #{i} ({threads}T mpc={mpc}): score={} but chosen {} has true={child_true} (1T={} {}) board={}",
                            rp.score, rp.best_action, r1.score, r1.best_action, pos.to_edax_string()
                        );
                    }
                }
            }
        }
    }
}
