use crate::game::{Certainty, Score};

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
    pub best_move: A,
    pub score: Score,
    pub depth: u8,
    pub bound: Bound,
    pub certainty: Certainty,
    pub generation: u8,
}

impl<A: Copy + Default> Default for TtEntry<A> {
    fn default() -> Self {
        Self {
            key: 0,
            best_move: A::default(),
            score: 0,
            depth: 0,
            bound: Bound::None,
            certainty: Certainty::Heuristic,
            generation: 0,
        }
    }
}

pub struct TranspositionTable<A: Copy + Default> {
    entries: Vec<TtEntry<A>>,
    mask: usize,
    generation: u8,
}

impl<A: Copy + Default> TranspositionTable<A> {
    /// Allocate a power-of-two table with at least `min_entries` slots.
    pub fn with_capacity(min_entries: usize) -> Self {
        let cap = min_entries.max(1024).next_power_of_two();
        Self {
            entries: vec![TtEntry::default(); cap],
            mask: cap - 1,
            generation: 1,
        }
    }

    /// Allocate by approximate megabytes.
    pub fn with_mb(mb: usize) -> Self {
        let bytes = mb.max(1) * 1024 * 1024;
        let entry_size = std::mem::size_of::<TtEntry<A>>().max(16);
        let raw = bytes / entry_size;
        let cap = raw.max(1024).next_power_of_two() >> 1;
        Self::with_capacity(cap.max(1024))
    }

    pub fn new_generation(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        if self.generation == 0 {
            self.generation = 1;
        }
    }

    pub fn clear(&mut self) {
        for e in &mut self.entries {
            e.bound = Bound::None;
            e.key = 0;
        }
        self.generation = 1;
    }

    #[inline]
    pub fn probe(&self, key: u64) -> Option<TtEntry<A>> {
        let idx = (key as usize) & self.mask;
        let e = self.entries[idx];
        if e.bound != Bound::None && e.key == key {
            Some(e)
        } else {
            None
        }
    }

    #[inline]
    pub fn store(
        &mut self,
        key: u64,
        best_move: A,
        score: Score,
        depth: u8,
        bound: Bound,
        certainty: Certainty,
    ) {
        let idx = (key as usize) & self.mask;
        let old = self.entries[idx];
        let replace = old.bound == Bound::None
            || old.key == key && (certainty == Certainty::Exact || old.certainty == Certainty::Heuristic && depth >= old.depth)
            || old.key != key
                && (old.generation != self.generation
                    || certainty == Certainty::Exact
                    || (old.certainty == Certainty::Heuristic && depth >= old.depth));
        if replace {
            self.entries[idx] = TtEntry {
                key,
                best_move,
                score,
                depth,
                bound,
                certainty,
                generation: self.generation,
            };
        }
    }
}
