//! Move ordering: static square tables, mobility and parity features, the interior ordering
//! score and the credit a child's table entry earns.

use super::tt::TtEntry;
use super::{Certainty, SCORE_INF};
use crate::board::{Move, OthelloState, Score, legal_moves_bb};
use crate::model::Model;

pub(super) const CORNERS: u64 = 0x8100_0000_0000_0081;
const NOT_A: u64 = 0xfefe_fefe_fefe_fefe;
const NOT_H: u64 = 0x7f7f_7f7f_7f7f_7f7f;

/// Select lazily, keeping the first move on ties. A cutoff saves sorting the tail.
#[inline(always)]
pub(super) fn highest<T>(moves: &[T], score: impl Fn(&T) -> i32) -> usize {
    let mut best = 0;
    let mut high = score(&moves[0]);
    for (j, candidate) in moves.iter().enumerate().skip(1) {
        let value = score(candidate);
        if value > high {
            high = value;
            best = j;
        }
    }
    best
}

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

/// Square static quality for fast tie-breaking in shallow endgame move ordering.
#[rustfmt::skip]
pub(super) const SQ_PRIORITY: [i32; 64] = [
    18,  4, 16, 12, 12, 16,  4, 18,
     4,  2,  6,  8,  8,  6,  2,  4,
    16,  6, 14, 10, 10, 14,  6, 16,
    12,  8, 10,  0,  0, 10,  8, 12,
    12,  8, 10,  0,  0, 10,  8, 12,
    16,  6, 14, 10, 10, 14,  6, 16,
     4,  2,  6,  8,  8,  6,  2,  4,
    18,  4, 16, 12, 12, 16,  4, 18,
];

/// Fast weighted mobility: legal move count with corner moves counted double.
#[inline(always)]
pub(super) fn weighted_mobility(me: u64, opp: u64) -> i32 {
    let m = legal_moves_bb(me, opp);
    (m.count_ones() + (m & CORNERS).count_ones()) as i32
}

/// Fast potential mobility: empty squares adjacent to opponent discs (corners double).
#[inline(always)]
pub(super) fn potential_mobility(me: u64, opp: u64) -> i32 {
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
pub(super) fn corner_stability(discs: u64) -> i32 {
    let c = discs & CORNERS;
    let s = c
        | (((c & 0x0100_0000_0000_0001) << 1) & discs)
        | (((c & 0x8000_0000_0000_0080) >> 1) & discs)
        | (((c & 0x0000_0000_0000_0081) << 8) & discs)
        | (((c & 0x8100_0000_0000_0000) >> 8) & discs);
    s.count_ones() as i32
}

/// Quadrant bitmasks for exact endgame parity ordering.
const QUADRANTS: [u64; 4] = [
    0x0000_0000_0f0f_0f0f, // top-left
    0x0000_0000_f0f0_f0f0, // top-right
    0x0f0f_0f0f_0000_0000, // bottom-left
    0xf0f0_f0f0_0000_0000, // bottom-right
];

/// Mask of all empty squares sitting inside odd-parity quadrants (strongly preferred in endgames!).
#[inline(always)]
pub(super) const fn odd_quadrant_mask(empty: u64) -> u64 {
    let mut m = 0u64;
    if ((empty & QUADRANTS[0]).count_ones() & 1) != 0 {
        m |= QUADRANTS[0];
    }
    if ((empty & QUADRANTS[1]).count_ones() & 1) != 0 {
        m |= QUADRANTS[1];
    }
    if ((empty & QUADRANTS[2]).count_ones() & 1) != 0 {
        m |= QUADRANTS[2];
    }
    if ((empty & QUADRANTS[3]).count_ones() & 1) != 0 {
        m |= QUADRANTS[3];
    }
    m
}

/// Static square-priority move-ordering hint; X/C squares lose their penalty once the adjacent
/// corner is occupied.
#[inline]
pub(super) fn static_order_hint(state: &OthelloState, action: Move) -> i32 {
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

/// Interior ordering score of `action` (leading to `next`) in a `depth` search: fastest-first
/// in small exact trees, evaluation-balanced proof ordering near the horizon, linear evaluation
/// plus mobility in deep midgame searches, the static table otherwise.
#[inline]
pub(super) fn order_move_score(
    eval: &Model,
    state: &OthelloState,
    action: Move,
    next: &OthelloState,
    depth: u8,
) -> i32 {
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
            (36 - opp_mob) * 32768 + c_stab * 2048 + (36 - pot_mob) * 32 + parity_bonus + hint
        } else {
            // Balanced proof-tree ordering (`p_i / c_i`): evaluation distinguishes real
            // cutoffs from blunders while opponent mobility minimizes subtree cost.
            let pat = -eval.evaluate_endgame_order_fast(n_me, n_opp, next.ply());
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
        let opp_mob = weighted_mobility(n_me, n_opp);
        let c_stab = corner_stability(n_opp);
        -eval.evaluate_linear_planes(n_me, n_opp, next.ply())
            + (24 - opp_mob) * 55
            + c_stab * 70
            + if is_corner { 350 } else { 0 }
    } else {
        static_order_hint(state, action)
    }
}

/// Ordering credit of a child whose table entry `ce` is deep enough to trust: predicted
/// cutoffs first (cheapest proof first in exact solves), predicted fail-lows last.
/// `0` when the entry is too shallow. Scores are from the child's point of view.
#[inline]
pub(super) fn child_entry_credit(ce: &TtEntry, child_depth: u8, beta: Score, solving: bool) -> i32 {
    let exact = ce.certainty == Certainty::Exact;
    let pred_cut = ce.upper < SCORE_INF && -ce.upper >= beta;
    let pred_fail_low = ce.lower > -SCORE_INF && -ce.lower < beta;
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
    if solving {
        if ce.depth >= child_depth.saturating_sub(6) || exact {
            if pred_cut {
                3_000_000 + (32 - ce.cost.min(32) as i32) * 8192 + child_val * 16
            } else if pred_fail_low {
                -2_000_000 + child_val * 8
            } else {
                200_000 + child_val * 16
            }
        } else {
            0
        }
    } else if ce.depth >= child_depth.saturating_sub(2) || exact {
        if pred_cut {
            4_000_000 + child_val * 32
        } else if pred_fail_low {
            -1_000_000 + child_val * 32
        } else {
            2_000_000 + child_val * 32
        }
    } else {
        0
    }
}
