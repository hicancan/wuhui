//! Exact endgame solver: null-window and PVS searches over integer discs, with a thread-local
//! table for the last empties and the shared table above `GLOBAL_TT_MIN_E`.
//!
//! - `0..=6` empties: hash-free kernels (`tail`).
//! - `7..=9` empties: L2-resident 2-way thread-local table (zero atomics).
//! - `10..` empties: the search's lock-free table, inheriting its `move0/move1` hints and sharing
//!   exact bounds across YBWC threads.

use super::bounds::{sc_cutoff_nws, tighten_window};
use super::order::{
    CORNERS, SQ_PRIORITY, corner_stability, odd_quadrant_mask, potential_mobility,
    weighted_mobility,
};
use super::tail::{final_score_disc, solve_1, solve_shallow_nws};
use super::tt::{Bound, SEL_EXACT, TranspositionTable};
use super::{Certainty, SCORE_INF};
use crate::board::{
    Move, Score, Side, final_score_centi, flips_bb, flips_bb_legal, hash_planes, legal_moves_bb,
};
use crate::model::PatternEval;
use std::cell::RefCell;

/// Up to this many empties the exact solver always takes over.
const HANDOFF_ALWAYS: u32 = 6;
/// Largest exact handoff for wide windows or while idle threads could split the node.
const HANDOFF_WIDE: u32 = 12;
/// Largest exact handoff for a null window on a node nobody can help with.
const HANDOFF_NULL_WINDOW: u32 = 15;
const GLOBAL_TT_MIN_E: u32 = 10;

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
        let mut h =
            me.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ opp.wrapping_mul(0xbf58_476d_1ce4_e5b9);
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
        if do_etc && let Some(ce) = tt.probe(n_me, n_opp) {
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
        return solve_1(me, opp, empty.trailing_zeros() as u8, nodes);
    }

    // Window-gated symmetric exact stability bounds
    if let Some(sc) = tighten_window(me, opp, empties as usize, &mut alpha, &mut beta) {
        return sc;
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
            -solve_local_pvs(
                n_me,
                n_opp,
                n_emp,
                empties - 1,
                -beta,
                -alpha,
                false,
                nodes,
                tt,
            )
        } else {
            let ps = -solve_local_nws(
                n_me,
                n_opp,
                n_emp,
                empties - 1,
                -alpha - 1,
                false,
                nodes,
                tt,
            );
            if ps > alpha && ps < beta {
                -solve_local_pvs(
                    n_me,
                    n_opp,
                    n_emp,
                    empties - 1,
                    -beta,
                    -alpha,
                    false,
                    nodes,
                    tt,
                )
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
/// shared 4-way lock-free `TranspositionTable`.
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
    global_tt: &TranspositionTable,
    eval: &PatternEval,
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
            eval,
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
            eval,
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
        if let Some(m) = e.move0
            && m.0 < 64
        {
            tt_m0 = m.0;
        }
        if let Some(m) = e.move1
            && m.0 < 64
        {
            tt_m1 = m.0;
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
        let sc = -solve_global_nws(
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
            eval,
        );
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
        let sc = -solve_global_nws(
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
            eval,
        );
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

    // Pass 2B: instant terminal check + value-guided ordering (`e >= 14`) or fastest-first fallback
    if live_n == 1 {
        let c = unsafe { raw[0].assume_init() };
        let c_me = opp ^ c.flipped;
        let c_opp = me | (1u64 << c.sq) | c.flipped;
        *nodes += 1;
        let sc = -solve_global_nws(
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
            eval,
        );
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
    let use_val_order = empties >= 14;
    let child_ply = 60u16.saturating_sub(empties.saturating_sub(1) as u16);

    #[derive(Clone, Copy)]
    struct ScoredGlobalMove {
        flipped: u64,
        score: i32,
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

        let sc = if sq == tt_m1 {
            1 << 28
        } else if use_val_order {
            let pe = eval;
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
        let sc = -solve_global_nws(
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
            eval,
        );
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
            if best_sq < 64 {
                Some(Move(best_sq))
            } else {
                None
            },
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

/// Wide-window PVS wrapper over `solve_global_nws` backed by `TranspositionTable`.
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
    global_tt: &TranspositionTable,
    eval: &PatternEval,
) -> i32 {
    if beta <= alpha + 1 || (beta == alpha + 2 && (alpha & 1) == 0) {
        return solve_global_nws(
            me,
            opp,
            empty,
            empties,
            turn,
            alpha,
            passed,
            nodes,
            aborted,
            should_stop,
            local_tt,
            global_tt,
            eval,
        );
    }
    if empties < GLOBAL_TT_MIN_E {
        return solve_local_pvs(
            me, opp, empty, empties, alpha, beta, passed, nodes, local_tt,
        );
    }
    if empties >= 11 && should_stop(*nodes) {
        *aborted = true;
        return 0;
    }

    if let Some(sc) = tighten_window(me, opp, empties as usize, &mut alpha, &mut beta) {
        return sc;
    }
    if beta <= alpha + 1 || (beta == alpha + 2 && (alpha & 1) == 0) {
        return solve_global_nws(
            me,
            opp,
            empty,
            empties,
            turn,
            alpha,
            passed,
            nodes,
            aborted,
            should_stop,
            local_tt,
            global_tt,
            eval,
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
            eval,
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
        if let Some(m) = e.move0
            && m.0 < 64
        {
            tt_m0 = m.0;
        }
        if let Some(m) = e.move1
            && m.0 < 64
        {
            tt_m1 = m.0;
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
                n_me,
                n_opp,
                n_emp,
                empties - 1,
                n_turn,
                -beta,
                -alpha,
                false,
                nodes,
                aborted,
                should_stop,
                local_tt,
                global_tt,
                eval,
            )
        } else {
            let ps = -solve_global_nws(
                n_me,
                n_opp,
                n_emp,
                empties - 1,
                n_turn,
                -alpha - 1,
                false,
                nodes,
                aborted,
                should_stop,
                local_tt,
                global_tt,
                eval,
            );
            if !*aborted && ps > alpha && ps < beta {
                -solve_global_pvs(
                    n_me,
                    n_opp,
                    n_emp,
                    empties - 1,
                    n_turn,
                    -beta,
                    -alpha,
                    false,
                    nodes,
                    aborted,
                    should_stop,
                    local_tt,
                    global_tt,
                    eval,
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

/// Whether the exact solver takes over a `depth` search of a position with `empties` empties:
/// always at the last few empties, otherwise when the search already reaches the end of the
/// game and the window and parallel state keep the solve small.
#[inline]
pub(super) fn takes_over(
    empties: u32,
    depth: u8,
    alpha: Score,
    beta: Score,
    can_split: bool,
) -> bool {
    let is_nws = beta - alpha <= 100 || (beta - alpha <= 200 && (alpha.div_euclid(100) & 1) == 0);
    let max_e = if !is_nws || can_split {
        HANDOFF_WIDE
    } else {
        HANDOFF_NULL_WINDOW
    };
    empties <= HANDOFF_ALWAYS || (empties <= max_e && (depth as u32) >= empties)
}

/// Exact solve of `(me, opp)` with `turn` to move in the centi-disc window `(alpha, beta)`,
/// sharing `global_tt` with the search. Fail-soft: a result at or beyond a window edge is a
/// bound on the same side. Sets `aborted` (and returns a meaningless 0) when `should_stop` fires.
#[inline]
#[allow(clippy::too_many_arguments)]
pub(super) fn solve(
    me: u64,
    opp: u64,
    turn: Side,
    alpha_centi: Score,
    beta_centi: Score,
    global_tt: &TranspositionTable,
    eval: &PatternEval,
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
                        eval,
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
                    eval,
                )
            } else {
                solve_local_pvs(
                    me,
                    opp,
                    empty,
                    empties,
                    a_d,
                    b_d,
                    false,
                    nodes,
                    &mut local_tt,
                )
            }
        })
    };
    sc * 100
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::tests::{exact_value, random_position, zero_eval};
    use rand::{Rng, SeedableRng};

    fn run(
        s: &crate::board::OthelloState,
        alpha: Score,
        beta: Score,
        tt: &TranspositionTable,
        stop: bool,
    ) -> (Score, bool) {
        let (me, opp) = s.me_opp();
        let (mut nodes, mut aborted) = (0u64, false);
        let mut should_stop = |_: u64| stop;
        let eval = zero_eval();
        let sc = solve(
            me,
            opp,
            s.turn,
            alpha,
            beta,
            tt,
            &eval,
            &mut nodes,
            &mut aborted,
            &mut should_stop,
        );
        (sc, aborted)
    }

    /// Every window (wide, null, even-disc, off-grid centi-disc edges) on warm and cold tables:
    /// a result inside the window is the value, a result at an edge is a bound on that side.
    #[test]
    fn solver_returns_sound_fail_soft_bounds_against_minimax() {
        let mut rng = rand::rngs::StdRng::seed_from_u64(0x2026_1402);
        for i in 0..120 {
            let e = 4 + (i % 10) as u32; // 4..=13 empties: tail kernels, local and shared tables
            let s = random_position(&mut rng, e);
            let v = exact_value(&s);
            let tt = TranspositionTable::with_capacity(65_536);
            assert_eq!(
                run(&s, -6400, 6400, &tt, false),
                (v, false),
                "full window e={e}"
            );
            for _ in 0..12 {
                let alpha = rng.gen_range(-6500..=6400);
                let beta =
                    alpha + [1, 2, 100, 101, 200, rng.gen_range(1..3000)][rng.gen_range(0..6)];
                let (sc, aborted) = run(&s, alpha, beta, &tt, false);
                assert!(!aborted);
                if sc <= alpha {
                    assert!(
                        v <= sc,
                        "fail-low {sc} below value {v} in ({alpha},{beta}) e={e}"
                    );
                } else if sc >= beta {
                    assert!(
                        v >= sc,
                        "fail-high {sc} above value {v} in ({alpha},{beta}) e={e}"
                    );
                } else {
                    assert_eq!(sc, v, "inside ({alpha},{beta}) e={e}");
                }
            }
        }
    }

    #[test]
    fn aborted_solve_never_stores_a_bound() {
        let mut rng = rand::rngs::StdRng::seed_from_u64(0xab07);
        for _ in 0..20 {
            let s = random_position(&mut rng, 12);
            let tt = TranspositionTable::with_capacity(4096);
            let (_, aborted) = run(&s, -6400, 6400, &tt, true);
            assert!(aborted, "a stop request at e=12 must abort");
            assert!(
                tt.probe(s.hash()).is_none(),
                "aborted solve stored a partial bound"
            );
        }
    }
}
