use serde::{Deserialize, Serialize};
use std::fmt::Debug;
use std::hash::Hash;

/// Unified fixed-point score scale (e.g. centi-discs in [-6400, +6400] for Othello).
/// Positive favors `current_player(state)`; negative favors the opponent.
pub type Score = i32;

pub const SCORE_INF: Score = 30_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Certainty {
    Heuristic,
    Exact,
}

/// Stack-first action buffer: zero heap allocations for <= 65 legal actions
/// while spilling seamlessly to the heap for wider branching games.
pub struct ActionBuf<A: Copy + Default> {
    inline: [A; 65],
    len: usize,
    overflow: Vec<A>,
}

impl<A: Copy + Default> Default for ActionBuf<A> {
    fn default() -> Self {
        Self::new()
    }
}

impl<A: Copy + Default> ActionBuf<A> {
    #[inline]
    pub fn new() -> Self {
        Self {
            inline: [A::default(); 65],
            len: 0,
            overflow: Vec::new(),
        }
    }

    #[inline]
    pub fn clear(&mut self) {
        self.len = 0;
        self.overflow.clear();
    }

    #[inline]
    pub fn push(&mut self, action: A) {
        if self.overflow.is_empty() && self.len < 65 {
            self.inline[self.len] = action;
            self.len += 1;
        } else {
            if self.overflow.is_empty() {
                self.overflow.reserve(80);
                self.overflow.extend_from_slice(&self.inline[..self.len]);
            }
            self.overflow.push(action);
            self.len += 1;
        }
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.len
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    #[inline]
    pub fn as_slice(&self) -> &[A] {
        if self.overflow.is_empty() {
            &self.inline[..self.len]
        } else {
            &self.overflow
        }
    }

    #[inline]
    pub fn as_mut_slice(&mut self) -> &mut [A] {
        if self.overflow.is_empty() {
            &mut self.inline[..self.len]
        } else {
            &mut self.overflow
        }
    }
}

/// Core mathematical axioms of a sequential extensive-form game.
///
/// When `HAS_CHANCE == false`, all chance branches in `gamecore` are eliminated
/// at compile time via Rust monomorphization with zero runtime overhead.
pub trait Game: Sized + Send + Sync {
    const NUM_PLAYERS: usize = 2;
    const HAS_CHANCE: bool = false;
    const MAX_SCORE: Score;
    const SCORE_UNIT: Score = 100;

    type State: Copy + Eq + Hash + Send + Sync + Debug;
    type Action: Copy + Eq + Default + Send + Sync + Debug;

    fn initial_state() -> Self::State;

    /// Player index to act at `state` (`0` or `1` for two-player games).
    fn current_player(state: &Self::State) -> usize;

    /// Populate all legal actions at `state`.
    fn legal_actions(state: &Self::State, out: &mut ActionBuf<Self::Action>);

    /// Pure state transition.
    fn apply(state: &Self::State, action: Self::Action) -> Self::State;

    /// Exact game outcome from the perspective of `current_player(state)`.
    fn terminal(state: &Self::State) -> Option<Score>;

    /// Fast 64-bit state hash for lock-free transposition tables.
    fn hash(state: &Self::State) -> u64;

    /// Monotonic game progress (ply count), used by stage-aware evaluators and MPC.
    fn ply(state: &Self::State) -> u16;

    /// Compact 16-bit action encoding for lock-free atomic TT packing.
    fn encode_action(action: Self::Action) -> u16;

    /// Inverse of `encode_action`.
    fn decode_action(code: u16) -> Self::Action;

    /// Optional chance-node hook (dead-code eliminated when `HAS_CHANCE == false`).
    #[inline]
    fn is_chance(_state: &Self::State) -> bool {
        false
    }

    /// Optional chance transitions `(probability, next_state)`.
    #[inline]
    fn chance_transitions(_state: &Self::State, _out: &mut Vec<(f32, Self::State)>) {}
}
