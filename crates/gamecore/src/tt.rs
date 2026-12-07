use crate::game::{Certainty, Game, SCORE_INF, Score};
use std::marker::PhantomData;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};

pub const NO_MOVE_CODE: u16 = 0xffff;
pub const SEL_FULL_WIDTH: u8 = 5;
pub const SEL_EXACT: u8 = 7;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Bound {
    None = 0,
    Exact = 1,
    Lower = 2,
    Upper = 3,
}

#[derive(Debug, Clone, Copy)]
pub struct TtEntry<A: Copy + Default> {
    pub key: u64,
    pub move0: A,
    pub has_move0: bool,
    pub move1: A,
    pub has_move1: bool,
    pub lower: Score,
    pub upper: Score,
    pub depth: u8,
    pub certainty: Certainty,
    pub selectivity: u8,
    pub generation: u8,
    pub cost: u8,
}

/// Lock-free 24-byte slot (`3 x AtomicU64`) verified via 64-bit XOR checksum (`key ^ w1 ^ w2`).
///
/// Stores FULL-PRECISION `i16` dual bounds `[lower, upper]` + TWO best moves `(move0, move1)` +
/// strict `(depth, selectivity, is_exact, generation, log2_cost)` metadata — zero spinlocks!
struct AtomicSlot {
    key_xor: AtomicU64,
    w1: AtomicU64, // lower(i16) | upper(i16) | move0(u16) | move1(u16)
    w2: AtomicU64, // depth(u8) | sel(u8) | exact(u8) | gen(u8) | cost(u8) | valid(u8)
}

#[repr(align(64))]
struct AtomicBucket {
    slots: [AtomicSlot; 4],
}

/// Lock-free XOR-verified 4-way Dual-Bound & Dual-Move Selectivity-Stratified Transposition Table.
///
/// Same-level stores monotonically tighten `[lower, upper]` until `lower >= upper` (exact point
/// convergence!) while maintaining a 2-element move history `(move0, move1)`.
pub struct TranspositionTable<G: Game> {
    buckets: Vec<AtomicBucket>,
    mask: usize,
    generation: AtomicU8,
    _marker: PhantomData<G>,
}

impl<G: Game> TranspositionTable<G> {
    pub fn with_capacity(min_entries: usize) -> Self {
        let min_buckets = (min_entries.max(1024) / 4).max(256);
        let cap_buckets = min_buckets.next_power_of_two();
        let mut buckets = Vec::with_capacity(cap_buckets);
        for _ in 0..cap_buckets {
            buckets.push(AtomicBucket {
                slots: [
                    AtomicSlot {
                        key_xor: AtomicU64::new(0),
                        w1: AtomicU64::new(0),
                        w2: AtomicU64::new(0),
                    },
                    AtomicSlot {
                        key_xor: AtomicU64::new(0),
                        w1: AtomicU64::new(0),
                        w2: AtomicU64::new(0),
                    },
                    AtomicSlot {
                        key_xor: AtomicU64::new(0),
                        w1: AtomicU64::new(0),
                        w2: AtomicU64::new(0),
                    },
                    AtomicSlot {
                        key_xor: AtomicU64::new(0),
                        w1: AtomicU64::new(0),
                        w2: AtomicU64::new(0),
                    },
                ],
            });
        }
        Self {
            buckets,
            mask: cap_buckets - 1,
            generation: AtomicU8::new(1),
            _marker: PhantomData,
        }
    }

    pub fn with_mb(mb: usize) -> Self {
        let bytes = mb.max(1) * 1024 * 1024;
        let bucket_bytes = std::mem::size_of::<AtomicBucket>().max(96);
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
                s.w2.store(0, Ordering::Relaxed);
                s.w1.store(0, Ordering::Relaxed);
                s.key_xor.store(0, Ordering::Relaxed);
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

    #[inline]
    fn pack_w1(lower: Score, upper: Score, m0: u16, m1: u16) -> u64 {
        let lo = lower.clamp(-SCORE_INF, SCORE_INF) as i16 as u16 as u64;
        let hi = upper.clamp(-SCORE_INF, SCORE_INF) as i16 as u16 as u64;
        lo | (hi << 16) | ((m0 as u64) << 32) | ((m1 as u64) << 48)
    }

    #[inline]
    fn pack_w2(depth: u8, selectivity: u8, exact: bool, generation: u8, cost: u8) -> u64 {
        (depth as u64)
            | (((selectivity & 7) as u64) << 8)
            | ((exact as u64) << 16)
            | ((generation as u64) << 24)
            | ((cost as u64) << 32)
            | (1u64 << 40) // valid bit
    }

    #[inline]
    fn unpack(key: u64, w1: u64, w2: u64) -> TtEntry<G::Action> {
        let lower = (w1 & 0xffff) as u16 as i16 as Score;
        let upper = ((w1 >> 16) & 0xffff) as u16 as i16 as Score;
        let m0 = ((w1 >> 32) & 0xffff) as u16;
        let m1 = ((w1 >> 48) & 0xffff) as u16;
        let depth = (w2 & 0xff) as u8;
        let sel = ((w2 >> 8) & 7) as u8;
        let is_exact = ((w2 >> 16) & 1) != 0;
        let generation = ((w2 >> 24) & 0xff) as u8;
        let cost = ((w2 >> 32) & 0xff) as u8;
        TtEntry {
            key,
            move0: G::decode_action(m0),
            has_move0: m0 != NO_MOVE_CODE,
            move1: G::decode_action(m1),
            has_move1: m1 != NO_MOVE_CODE,
            lower,
            upper,
            depth,
            certainty: if is_exact {
                Certainty::Exact
            } else {
                Certainty::Heuristic
            },
            selectivity: if is_exact { SEL_EXACT } else { sel },
            generation,
            cost,
        }
    }

    #[inline]
    pub fn probe(&self, key: u64) -> Option<TtEntry<G::Action>> {
        let bucket = unsafe { self.buckets.get_unchecked((key as usize) & self.mask) };
        for slot in &bucket.slots {
            let w2 = slot.w2.load(Ordering::Relaxed);
            if w2 == 0 {
                continue;
            }
            let w1 = slot.w1.load(Ordering::Relaxed);
            let kx = slot.key_xor.load(Ordering::Relaxed);
            if (kx ^ w1 ^ w2) == key {
                return Some(Self::unpack(key, w1, w2));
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
        best_move: Option<G::Action>,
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
        let eff_sel = if new_exact { SEL_EXACT } else { selectivity & 7 };
        let new_m = best_move.map(G::encode_action).unwrap_or(NO_MOVE_CODE);
        let good_move = new_m != NO_MOVE_CODE && bound != Bound::Upper;

        let new_lo = match bound {
            Bound::Exact | Bound::Lower => score,
            Bound::Upper | Bound::None => -SCORE_INF,
        };
        let new_hi = match bound {
            Bound::Exact | Bound::Upper => score,
            Bound::Lower | Bound::None => SCORE_INF,
        };

        let mut victim_idx = 0usize;
        let mut victim_prio = i32::MAX;

        for (i, slot) in bucket.slots.iter().enumerate() {
            let old_w2 = slot.w2.load(Ordering::Relaxed);
            if old_w2 == 0 {
                let w1 = Self::pack_w1(new_lo, new_hi, new_m, NO_MOVE_CODE);
                let w2 = Self::pack_w2(depth, eff_sel, new_exact, cur_gen, cost);
                slot.w1.store(w1, Ordering::Relaxed);
                slot.w2.store(w2, Ordering::Relaxed);
                slot.key_xor.store(key ^ w1 ^ w2, Ordering::Relaxed);
                return;
            }
            let old_w1 = slot.w1.load(Ordering::Relaxed);
            let old_kx = slot.key_xor.load(Ordering::Relaxed);
            let old_key = old_kx ^ old_w1 ^ old_w2;

            let old_depth = (old_w2 & 0xff) as u8;
            let old_exact = ((old_w2 >> 16) & 1) != 0;
            let old_sel = if old_exact {
                SEL_EXACT
            } else {
                ((old_w2 >> 8) & 7) as u8
            };
            let old_gen = ((old_w2 >> 24) & 0xff) as u8;
            let old_cost = ((old_w2 >> 32) & 0xff) as u8;

            if old_key == key {
                let old_lo = (old_w1 & 0xffff) as u16 as i16 as Score;
                let old_hi = ((old_w1 >> 16) & 0xffff) as u16 as i16 as Score;
                let old_m0 = ((old_w1 >> 32) & 0xffff) as u16;
                let old_m1 = ((old_w1 >> 48) & 0xffff) as u16;

                let (m0, m1) = if good_move {
                    if new_m == old_m0 {
                        (old_m0, old_m1)
                    } else {
                        (new_m, old_m0)
                    }
                } else if old_m0 != NO_MOVE_CODE {
                    (old_m0, old_m1)
                } else {
                    (new_m, old_m1)
                };

                // Compare lattice dominance `(exact, depth, selectivity)`
                let same_level = (new_exact && old_exact && depth == old_depth)
                    || (!new_exact && !old_exact && depth == old_depth && eff_sel == old_sel);
                let strictly_stronger = if new_exact {
                    !old_exact || depth > old_depth
                } else if old_exact {
                    false
                } else {
                    depth > old_depth || (depth == old_depth && eff_sel > old_sel)
                };

                if same_level {
                    // Tighten dual bounds `[lower, upper]` monotonically!
                    let mut lo = old_lo.max(new_lo);
                    let mut hi = old_hi.min(new_hi);
                    // Guard against mild MPC oscillation crossing bounds
                    if lo > hi {
                        lo = new_lo;
                        hi = new_hi;
                    }
                    let w1 = Self::pack_w1(lo, hi, m0, m1);
                    let w2 = Self::pack_w2(depth, eff_sel, new_exact, cur_gen, cost.max(old_cost));
                    slot.w1.store(w1, Ordering::Relaxed);
                    slot.w2.store(w2, Ordering::Relaxed);
                    slot.key_xor.store(key ^ w1 ^ w2, Ordering::Relaxed);
                } else if strictly_stronger {
                    // Upgrade depth/selectivity cleanly while preserving `(m0, m1)`!
                    let w1 = Self::pack_w1(new_lo, new_hi, m0, m1);
                    let w2 = Self::pack_w2(depth, eff_sel, new_exact, cur_gen, cost.max(old_cost));
                    slot.w1.store(w1, Ordering::Relaxed);
                    slot.w2.store(w2, Ordering::Relaxed);
                    slot.key_xor.store(key ^ w1 ^ w2, Ordering::Relaxed);
                } else if good_move && (old_m0 == NO_MOVE_CODE || (old_m1 == NO_MOVE_CODE && new_m != old_m0)) {
                    // Preserve stronger bounds while recording newly discovered good move
                    let w1 = Self::pack_w1(old_lo, old_hi, m0, m1);
                    slot.w1.store(w1, Ordering::Relaxed);
                    slot.key_xor.store(key ^ w1 ^ old_w2, Ordering::Relaxed);
                }
                return;
            }

            let old_lo = (old_w1 & 0xffff) as u16 as i16 as Score;
            let old_hi = ((old_w1 >> 16) & 0xffff) as u16 as i16 as Score;
            let prio = if old_gen == cur_gen { 0 } else { -2048 }
                + if old_exact { 1024 } else { 0 }
                + (old_depth as i32) * 16
                + (old_sel as i32) * 4
                + (old_cost as i32)
                + if old_lo == old_hi { 2 } else { 0 };
            if prio < victim_prio {
                victim_prio = prio;
                victim_idx = i;
            }
        }

        let target = &bucket.slots[victim_idx];
        let w1 = Self::pack_w1(new_lo, new_hi, new_m, NO_MOVE_CODE);
        let w2 = Self::pack_w2(depth, eff_sel, new_exact, cur_gen, cost);
        target.w1.store(w1, Ordering::Relaxed);
        target.w2.store(w2, Ordering::Relaxed);
        target.key_xor.store(key ^ w1 ^ w2, Ordering::Relaxed);
    }
}
