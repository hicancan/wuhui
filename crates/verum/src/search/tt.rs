//! Shared lock-free transposition table: four 16-byte slots per cache line, dual bounds,
//! two best moves, and a selectivity lattice that keeps MPC bounds out of exact queries.

use super::{Certainty, SCORE_INF};
use crate::board::{Move, Score};
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};

const NO_MOVE_U8: u8 = 0xff;
/// Selectivity of a full-width (no MPC) heuristic search.
pub const SEL_FULL_WIDTH: u8 = 5;
/// Selectivity of a proved bound.
pub const SEL_EXACT: u8 = 7;

/// Which side of the true value a stored score bounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bound {
    Exact,
    Lower,
    Upper,
}

#[derive(Debug, Clone, Copy)]
pub struct TtEntry {
    /// Witness of `lower` when one is known.
    pub move0: Option<Move>,
    pub move1: Option<Move>,
    pub lower: Score,
    pub upper: Score,
    pub depth: u8,
    pub certainty: Certainty,
    pub selectivity: u8,
    /// `log2` of the nodes spent on the stored search.
    pub cost: u8,
}

/// Lock-free 16-byte slot (`2 x AtomicU64`):
/// - `data`: `lower(i16) | upper(i16) | m0(u8) | m1(u8) | key_mid16(u16)`
/// - `tag_meta`: `meta32 (depth:8 | gen:8 | cost:8 | sel:3 | exact:1 | valid:1@31)` +
///   upper 32 bits `chk32 = key_fold32 ^ data_lo32 ^ data_hi32 ^ meta32`
///
/// Four slots pack into one exact 64-byte CPU cache line (`AtomicBucket`), doubling TT capacity
/// per MiB and halving L3/DRAM cache-line reads per probe across parallel threads!
#[repr(C)]
struct AtomicSlot {
    tag_meta: AtomicU64,
    data: AtomicU64,
}

#[repr(C, align(64))]
struct AtomicBucket {
    slots: [AtomicSlot; 4],
}

const _: () = assert!(std::mem::size_of::<AtomicBucket>() == 64);

/// Lock-free single-cache-line 4-way Dual-Bound & Dual-Move Selectivity-Stratified Transposition Table.
///
/// Same-level stores monotonically tighten `[lower, upper]` until `lower >= upper` (exact point
/// convergence!) while maintaining a 2-element move history `(move0, move1)`.
pub struct TranspositionTable {
    buckets: Vec<AtomicBucket>,
    mask: usize,
    generation: AtomicU8,
}

impl TranspositionTable {
    pub fn with_capacity(min_entries: usize) -> Self {
        let min_buckets = (min_entries.max(1024) / 4).max(256);
        let cap_buckets = min_buckets.next_power_of_two();
        let mut buckets = Vec::with_capacity(cap_buckets);
        for _ in 0..cap_buckets {
            buckets.push(AtomicBucket {
                slots: [
                    AtomicSlot {
                        tag_meta: AtomicU64::new(0),
                        data: AtomicU64::new(0),
                    },
                    AtomicSlot {
                        tag_meta: AtomicU64::new(0),
                        data: AtomicU64::new(0),
                    },
                    AtomicSlot {
                        tag_meta: AtomicU64::new(0),
                        data: AtomicU64::new(0),
                    },
                    AtomicSlot {
                        tag_meta: AtomicU64::new(0),
                        data: AtomicU64::new(0),
                    },
                ],
            });
        }
        Self {
            buckets,
            mask: cap_buckets - 1,
            generation: AtomicU8::new(1),
        }
    }

    pub fn with_mb(mb: usize) -> Self {
        let bytes = mb.max(1) * 1024 * 1024;
        let bucket_bytes = std::mem::size_of::<AtomicBucket>();
        let raw_buckets = (bytes / bucket_bytes).max(256);
        let pow2_buckets = 1usize << (usize::BITS - 1 - raw_buckets.leading_zeros());
        Self::with_capacity(pow2_buckets * 4)
    }

    pub fn new_generation(&self) {
        let prev = self.generation.fetch_add(1, Ordering::Relaxed);
        if prev == 255 {
            self.generation.store(1, Ordering::Relaxed);
        }
    }

    pub fn clear(&self) {
        for b in &self.buckets {
            for s in &b.slots {
                s.tag_meta.store(0, Ordering::Relaxed);
                s.data.store(0, Ordering::Relaxed);
            }
        }
        self.generation.store(1, Ordering::Relaxed);
    }

    #[inline]
    pub fn prefetch(&self, key: u64) {
        #[cfg(target_arch = "x86_64")]
        unsafe {
            let ptr = self.buckets.as_ptr().add((key as usize) & self.mask) as *const i8;
            std::arch::x86_64::_mm_prefetch(ptr, std::arch::x86_64::_MM_HINT_T0);
        }
        #[cfg(not(target_arch = "x86_64"))]
        let _ = key;
    }

    #[inline(always)]
    fn encode_m(a: Option<Move>) -> u8 {
        a.map_or(NO_MOVE_U8, |m| m.0)
    }

    #[inline(always)]
    fn key_fold32(key: u64) -> u32 {
        (key as u32) ^ ((key >> 32) as u32)
    }

    #[inline(always)]
    fn pack_data(lower: Score, upper: Score, m0: u8, m1: u8, key: u64) -> u64 {
        let lo = lower.clamp(-SCORE_INF, SCORE_INF) as i16 as u16 as u64;
        let hi = upper.clamp(-SCORE_INF, SCORE_INF) as i16 as u16 as u64;
        let key_mid16 = (key >> 16) & 0xffff;
        lo | (hi << 16) | ((m0 as u64) << 32) | ((m1 as u64) << 40) | (key_mid16 << 48)
    }

    #[inline(always)]
    fn pack_meta32(depth: u8, selectivity: u8, exact: bool, generation: u8, cost: u8) -> u32 {
        (depth as u32)
            | ((generation as u32) << 8)
            | ((cost as u32) << 16)
            | (((selectivity & 7) as u32) << 24)
            | ((exact as u32) << 27)
            | (1u32 << 31)
    }

    #[inline(always)]
    fn pack_tag_meta(key: u64, data: u64, meta32: u32) -> u64 {
        let chk32 = Self::key_fold32(key) ^ (data as u32) ^ ((data >> 32) as u32) ^ meta32;
        (meta32 as u64) | ((chk32 as u64) << 32)
    }

    #[inline(always)]
    fn matches_key(key: u64, tag_meta: u64, data: u64) -> bool {
        if (tag_meta & 0x8000_0000) == 0 {
            return false;
        }
        if ((data >> 48) & 0xffff) != ((key >> 16) & 0xffff) {
            return false;
        }
        let meta32 = tag_meta as u32;
        let chk32 = (tag_meta >> 32) as u32;
        chk32 == (Self::key_fold32(key) ^ (data as u32) ^ ((data >> 32) as u32) ^ meta32)
    }

    #[inline(always)]
    fn unpack(meta32: u32, data: u64) -> TtEntry {
        let lower = (data & 0xffff) as u16 as i16 as Score;
        let upper = ((data >> 16) & 0xffff) as u16 as i16 as Score;
        let m0 = ((data >> 32) & 0xff) as u8;
        let m1 = ((data >> 40) & 0xff) as u8;
        let depth = (meta32 & 0xff) as u8;
        let cost = ((meta32 >> 16) & 0xff) as u8;
        let sel = ((meta32 >> 24) & 7) as u8;
        let is_exact = ((meta32 >> 27) & 1) != 0;
        TtEntry {
            move0: (m0 != NO_MOVE_U8).then_some(Move(m0)),
            move1: (m1 != NO_MOVE_U8).then_some(Move(m1)),
            lower,
            upper,
            depth,
            certainty: if is_exact {
                Certainty::Exact
            } else {
                Certainty::Heuristic
            },
            selectivity: if is_exact { SEL_EXACT } else { sel },
            cost,
        }
    }

    #[inline]
    pub fn probe(&self, key: u64) -> Option<TtEntry> {
        let bucket = unsafe { self.buckets.get_unchecked((key as usize) & self.mask) };
        for slot in &bucket.slots {
            let tm = slot.tag_meta.load(Ordering::Relaxed);
            if (tm & 0x8000_0000) == 0 {
                continue;
            }
            let d = slot.data.load(Ordering::Relaxed);
            if Self::matches_key(key, tm, d) {
                return Some(Self::unpack(tm as u32, d));
            }
        }
        None
    }

    /// Store or tighten dual bounds `[lower, upper]` and `(move0, move1)` for `key`.
    #[inline]
    #[allow(clippy::too_many_arguments)]
    pub fn store(
        &self,
        key: u64,
        best_move: Option<Move>,
        score: Score,
        depth: u8,
        bound: Bound,
        certainty: Certainty,
        selectivity: u8,
        cost: u8,
    ) {
        let cur_gen = self.generation.load(Ordering::Relaxed);
        let bucket = unsafe { self.buckets.get_unchecked((key as usize) & self.mask) };
        let new_exact = certainty == Certainty::Exact;
        let eff_sel = if new_exact {
            SEL_EXACT
        } else {
            (selectivity & 7).min(SEL_FULL_WIDTH)
        };
        let new_m = Self::encode_m(best_move);
        let good_move = new_m != NO_MOVE_U8 && bound != Bound::Upper;

        let new_lo = match bound {
            Bound::Exact | Bound::Lower => score,
            Bound::Upper => -SCORE_INF,
        };
        let new_hi = match bound {
            Bound::Exact | Bound::Upper => score,
            Bound::Lower => SCORE_INF,
        };

        let new_prio = if new_exact { 1024 } else { 0 }
            + (depth as i32) * 16
            + (eff_sel as i32) * 4
            + (cost as i32)
            + if new_lo == new_hi { 2 } else { 0 };

        // 3+1 Hybrid 4-way replacement within one 64-byte cache line:
        // - Slots 0..3: depth/cost-protected 3-way associative cache (immune to shallow flood)
        // - Slot 3: always-replace recency slot (captures shallow transpositions + demoted victims)
        let mut prot_victim_idx = 0usize;
        let mut prot_victim_prio = i32::MAX;
        let mut prot_victim_tm = 0u64;
        let mut prot_victim_d = 0u64;
        let mut slot3_prio = i32::MIN;

        for (i, slot) in bucket.slots.iter().enumerate() {
            let old_tm = slot.tag_meta.load(Ordering::Relaxed);
            if (old_tm & 0x8000_0000) == 0 {
                let d = Self::pack_data(new_lo, new_hi, new_m, NO_MOVE_U8, key);
                let m32 = Self::pack_meta32(depth, eff_sel, new_exact, cur_gen, cost);
                slot.data.store(d, Ordering::Relaxed);
                slot.tag_meta
                    .store(Self::pack_tag_meta(key, d, m32), Ordering::Relaxed);
                return;
            }
            let old_d = slot.data.load(Ordering::Relaxed);
            let old_meta = old_tm as u32;
            let old_depth = (old_meta & 0xff) as u8;
            let old_gen = ((old_meta >> 8) & 0xff) as u8;
            let old_cost = ((old_meta >> 16) & 0xff) as u8;
            let old_exact = ((old_meta >> 27) & 1) != 0;
            let old_sel = if old_exact {
                SEL_EXACT
            } else {
                ((old_meta >> 24) & 7) as u8
            };

            if Self::matches_key(key, old_tm, old_d) {
                let old_lo = (old_d & 0xffff) as u16 as i16 as Score;
                let old_hi = ((old_d >> 16) & 0xffff) as u16 as i16 as Score;
                let old_m0 = ((old_d >> 32) & 0xff) as u8;
                let old_m1 = ((old_d >> 40) & 0xff) as u8;

                // Compare lattice dominance `(exact, depth, selectivity)`.
                // Mathematical invariant: any proved `Certainty::Exact` bound `[lower, upper]` is
                // depth-invariant (it bounds the true game-theoretic value regardless of remaining
                // search depth across forced-pass chains or budget offsets), so exact entries ALWAYS
                // tighten `[lo, hi]` monotonically instead of discarding the prior bound.
                let same_level = (new_exact && old_exact)
                    || (!new_exact && !old_exact && depth == old_depth && eff_sel == old_sel);
                let strictly_stronger = if new_exact {
                    !old_exact
                } else if old_exact {
                    false
                } else {
                    depth > old_depth || (depth == old_depth && eff_sel > old_sel)
                };

                if same_level {
                    // Tighten dual bounds `[lower, upper]` monotonically!
                    let mut lo = old_lo.max(new_lo);
                    let mut hi = old_hi.min(new_hi);
                    let conflict = lo > hi;
                    if conflict {
                        lo = new_lo;
                        hi = new_hi;
                    }
                    // Best-move witness invariant: `m0` MUST witness `>= lo`.
                    // A weaker lower bound (`new_lo < old_lo`) must NEVER hijack `m0` from the
                    // move that witnessed `old_lo` — demote it to `m1` only!
                    let (m0, m1) = if conflict {
                        if good_move {
                            (new_m, NO_MOVE_U8)
                        } else {
                            (NO_MOVE_U8, NO_MOVE_U8)
                        }
                    } else if good_move {
                        if new_lo > old_lo || old_m0 == NO_MOVE_U8 {
                            if new_m == old_m0 {
                                (old_m0, old_m1)
                            } else {
                                (new_m, old_m0)
                            }
                        } else if new_lo == old_lo {
                            if new_m == old_m0 {
                                (old_m0, old_m1)
                            } else {
                                (old_m0, new_m)
                            }
                        } else if new_m != old_m0 {
                            (old_m0, new_m)
                        } else {
                            (old_m0, old_m1)
                        }
                    } else {
                        (old_m0, old_m1)
                    };
                    let store_d = if new_exact {
                        depth.max(old_depth)
                    } else {
                        depth
                    };
                    let d = Self::pack_data(lo, hi, m0, m1, key);
                    let m32 =
                        Self::pack_meta32(store_d, eff_sel, new_exact, cur_gen, cost.max(old_cost));
                    slot.data.store(d, Ordering::Relaxed);
                    slot.tag_meta
                        .store(Self::pack_tag_meta(key, d, m32), Ordering::Relaxed);
                } else if strictly_stronger {
                    let (m0, m1) = if good_move {
                        if new_m == old_m0 {
                            (old_m0, old_m1)
                        } else {
                            (new_m, old_m0)
                        }
                    } else if old_m0 != NO_MOVE_U8 {
                        // Safe ordering hint only: `new_lo == -SCORE_INF` on Bound::Upper, so
                        // `lo == hi` cannot hold until a proven lower/exact bound overwrites `m0`.
                        (old_m0, old_m1)
                    } else {
                        (NO_MOVE_U8, old_m1)
                    };
                    let d = Self::pack_data(new_lo, new_hi, m0, m1, key);
                    let m32 =
                        Self::pack_meta32(depth, eff_sel, new_exact, cur_gen, cost.max(old_cost));
                    slot.data.store(d, Ordering::Relaxed);
                    slot.tag_meta
                        .store(Self::pack_tag_meta(key, d, m32), Ordering::Relaxed);
                } else if good_move {
                    // Weaker search result: NEVER overwrite an existing `old_m0` witness!
                    // Only populate empty `old_m0` (if no lower bound exists) or empty `old_m1`.
                    if old_m0 == NO_MOVE_U8 && old_lo <= -SCORE_INF {
                        let d = Self::pack_data(old_lo, old_hi, new_m, old_m1, key);
                        slot.data.store(d, Ordering::Relaxed);
                        slot.tag_meta
                            .store(Self::pack_tag_meta(key, d, old_meta), Ordering::Relaxed);
                    } else if old_m0 != NO_MOVE_U8 && old_m1 == NO_MOVE_U8 && new_m != old_m0 {
                        let d = Self::pack_data(old_lo, old_hi, old_m0, new_m, key);
                        slot.data.store(d, Ordering::Relaxed);
                        slot.tag_meta
                            .store(Self::pack_tag_meta(key, d, old_meta), Ordering::Relaxed);
                    }
                }
                return;
            }

            let old_lo = (old_d & 0xffff) as u16 as i16 as Score;
            let old_hi = ((old_d >> 16) & 0xffff) as u16 as i16 as Score;
            let prio = if old_gen == cur_gen { 0 } else { -2048 }
                + if old_exact { 1024 } else { 0 }
                + (old_depth as i32) * 16
                + (old_sel as i32) * 4
                + (old_cost as i32)
                + if old_lo == old_hi { 2 } else { 0 };
            if i < 3 {
                if prio < prot_victim_prio {
                    prot_victim_prio = prio;
                    prot_victim_idx = i;
                    prot_victim_tm = old_tm;
                    prot_victim_d = old_d;
                }
            } else {
                slot3_prio = prio;
            }
        }

        let d = Self::pack_data(new_lo, new_hi, new_m, NO_MOVE_U8, key);
        let m32 = Self::pack_meta32(depth, eff_sel, new_exact, cur_gen, cost);
        let tm = Self::pack_tag_meta(key, d, m32);
        if new_prio >= prot_victim_prio {
            if prot_victim_prio > slot3_prio {
                bucket.slots[3].data.store(prot_victim_d, Ordering::Relaxed);
                bucket.slots[3]
                    .tag_meta
                    .store(prot_victim_tm, Ordering::Relaxed);
            }
            let target = &bucket.slots[prot_victim_idx];
            target.data.store(d, Ordering::Relaxed);
            target.tag_meta.store(tm, Ordering::Relaxed);
        } else {
            let target = &bucket.slots[3];
            target.data.store(d, Ordering::Relaxed);
            target.tag_meta.store(tm, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_cache_line_tt_tightens_dual_bounds_and_tracks_dual_moves() {
        assert_eq!(std::mem::size_of::<AtomicBucket>(), 64);
        let tt = TranspositionTable::with_capacity(4096);
        let k = 0x1234_5678_9abc_def0u64;
        tt.store(
            k,
            Some(Move(7)),
            -200,
            10,
            Bound::Lower,
            Certainty::Heuristic,
            SEL_FULL_WIDTH,
            5,
        );
        tt.store(
            k,
            Some(Move(12)),
            400,
            10,
            Bound::Upper,
            Certainty::Heuristic,
            SEL_FULL_WIDTH,
            6,
        );
        let e = tt.probe(k).expect("hit");
        assert_eq!(e.lower, -200);
        assert_eq!(e.upper, 400);
        assert_eq!(e.move0, Some(Move(7)));
        assert!(e.move1.is_none());
        tt.store(
            k,
            Some(Move(19)),
            200,
            10,
            Bound::Lower,
            Certainty::Heuristic,
            SEL_FULL_WIDTH,
            7,
        );
        let e2 = tt.probe(k).expect("hit2");
        assert_eq!(e2.lower, 200);
        assert_eq!(e2.upper, 400);
        assert_eq!(e2.move0, Some(Move(19)));
        assert_eq!(e2.move1, Some(Move(7)));
        // Exact entry cannot be downgraded by heuristic entry of higher depth
        tt.store(
            k,
            Some(Move(3)),
            300,
            10,
            Bound::Exact,
            Certainty::Exact,
            SEL_EXACT,
            8,
        );
        tt.store(
            k,
            Some(Move(9)),
            -100,
            14,
            Bound::Lower,
            Certainty::Heuristic,
            SEL_FULL_WIDTH,
            9,
        );
        let e3 = tt.probe(k).expect("hit3");
        assert_eq!(e3.certainty, Certainty::Exact);
        assert_eq!(e3.lower, 300);
        assert_eq!(e3.upper, 300);
        assert_eq!(e3.move0, Some(Move(3)));

        // Regression guard for P0 m0-hijack bug (Game #38 / Edax 01w / Edax 06b):
        // 1. A weaker heuristic entry with empty m1 MUST NOT overwrite exact m0!
        let k2 = 0xfeed_face_cafe_babeu64;
        tt.store(
            k2,
            Some(Move(14)),
            0,
            19,
            Bound::Exact,
            Certainty::Exact,
            SEL_EXACT,
            12,
        );
        tt.store(
            k2,
            Some(Move(4)),
            -200,
            15,
            Bound::Lower,
            Certainty::Heuristic,
            0,
            8,
        );
        let e4 = tt.probe(k2).expect("hit4");
        assert_eq!(e4.certainty, Certainty::Exact);
        assert_eq!(e4.lower, 0);
        assert_eq!(e4.upper, 0);
        assert_eq!(
            e4.move0,
            Some(Move(14)),
            "weaker heuristic entry must never hijack exact m0"
        );
        assert_eq!(e4.move1, Some(Move(4)));

        // 2. A same-level weaker Bound::Lower (-200 < old_lo 0) MUST NOT hijack exact m0!
        tt.store(
            k2,
            Some(Move(5)),
            -200,
            19,
            Bound::Lower,
            Certainty::Exact,
            SEL_EXACT,
            10,
        );
        let e5 = tt.probe(k2).expect("hit5");
        assert_eq!(e5.lower, 0);
        assert_eq!(e5.upper, 0);
        assert_eq!(
            e5.move0,
            Some(Move(14)),
            "weaker lower bound must never hijack m0 witness"
        );
        assert_eq!(e5.move1, Some(Move(5)));

        // 3. 3+1 Hybrid replacement: shallow flood in the same bucket MUST NEVER evict 3 deep exact proofs!
        let base_bucket = 0x42u64;
        let k_deep = [
            base_bucket | (1u64 << 20),
            base_bucket | (2u64 << 20),
            base_bucket | (3u64 << 20),
        ];
        for (idx, &kd) in k_deep.iter().enumerate() {
            tt.store(
                kd,
                Some(Move(idx as u8)),
                200,
                20,
                Bound::Exact,
                Certainty::Exact,
                SEL_EXACT,
                15,
            );
        }
        for s in 10u64..40u64 {
            let ks = base_bucket | (s << 20);
            tt.store(
                ks,
                Some(Move(1)),
                0,
                10,
                Bound::Lower,
                Certainty::Exact,
                SEL_EXACT,
                2,
            );
        }
        for &kd in &k_deep {
            assert!(
                tt.probe(kd).is_some(),
                "3+1 TT replacement must protect deep exact entries from shallow eviction"
            );
        }
        assert!(
            tt.probe(base_bucket | (39u64 << 20)).is_some(),
            "slot 3 recency slot must retain the most recent shallow entry"
        );
    }
}
