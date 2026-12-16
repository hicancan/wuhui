//! What a search is asked (budget) and what it answers (result), plus the clock both share.

use serde::{Deserialize, Serialize};

use std::sync::atomic::{AtomicU64, Ordering};

/// A node is charged before it is searched. The same counter reaches the
/// last placement. Running out propagates as None, never as a score.
pub(crate) trait Counter {
    fn visit(&mut self) -> Option<()>;
    fn total(&self) -> u64;
}

/// No ceiling on work in a depth or time search. Specialization removes
/// the per-node limit check and all atomic operations from those kernels.
impl Counter for u64 {
    #[inline(always)]
    fn visit(&mut self) -> Option<()> {
        *self += 1;
        Some(())
    }
    #[inline(always)]
    fn total(&self) -> u64 {
        *self
    }
}

pub(super) struct Limited<'a> {
    pub nodes: &'a mut u64,
    pub cap: u64,
    pub shared: Option<&'a AtomicU64>,
}

impl Counter for Limited<'_> {
    #[inline(always)]
    fn visit(&mut self) -> Option<()> {
        if *self.nodes >= self.cap {
            return None;
        }
        if let Some(left) = self.shared {
            left.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1))
                .ok()?;
        }
        self.nodes.visit()
    }
    #[inline(always)]
    fn total(&self) -> u64 {
        *self.nodes
    }
}

/// A seat may ask for a horizon or a node allowance. The clock can cut that
/// work short, never increase it. With no target the clock is the only limit.
/// Depth counts placements, so passes are free.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Limit {
    Time {
        ms: u64,
    },
    Nodes {
        count: u64,
        clock_ms: Option<u64>,
    },
    Depth {
        placements: u8,
        clock_ms: Option<u64>,
    },
}

impl Limit {
    pub fn time_ms(self) -> Option<u64> {
        match self {
            Self::Time { ms } => Some(ms),
            Self::Nodes { clock_ms, .. } | Self::Depth { clock_ms, .. } => clock_ms,
        }
    }
    pub fn nodes(self) -> Option<u64> {
        match self {
            Self::Nodes { count, .. } => Some(count),
            _ => None,
        }
    }
    pub fn depth(self) -> Option<u8> {
        match self {
            Self::Depth { placements, .. } => Some(placements),
            _ => None,
        }
    }

    pub fn exhausted(self) -> bool {
        self.time_ms() == Some(0) || self.nodes() == Some(0) || self.depth() == Some(0)
    }

    /// Only time and nodes are shared, the horizon is the same for every line.
    pub(crate) fn allocate(
        mut self,
        time: impl FnOnce(u64) -> u64,
        nodes: impl FnOnce(u64) -> u64,
    ) -> Self {
        if let Self::Nodes { count, .. } = &mut self {
            *count = nodes(*count);
        }
        match &mut self {
            Self::Time { ms } => *ms = time(*ms),
            Self::Depth { clock_ms, .. } | Self::Nodes { clock_ms, .. } => {
                *clock_ms = clock_ms.map(time)
            }
        }
        self
    }
}

/// Full width, the usual ladder finishing at full width, or a fixed
/// strength level stopping on a selective pass.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Pruning {
    Full,
    Adaptive,
    Capped { sigma: f32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SearchBudget {
    pub limit: Limit,
    pub pruning: Pruning,
    /// Spend remaining work on the alternatives, within the same limit.
    pub analyze_all_moves: bool,
}

impl SearchBudget {
    pub fn new(limit: Limit) -> Self {
        Self {
            limit,
            pruning: Pruning::Adaptive,
            analyze_all_moves: false,
        }
    }
    pub fn time_ms(ms: u64) -> Self {
        Self::new(Limit::Time { ms })
    }
    pub fn nodes(count: u64) -> Self {
        Self::new(Limit::Nodes {
            count,
            clock_ms: None,
        })
    }
    pub fn depth(placements: u8) -> Self {
        Self::new(Limit::Depth {
            placements,
            clock_ms: None,
        })
    }

    pub fn within(mut self, ms: u64) -> Self {
        let cap = self.limit.time_ms().map_or(ms, |t| t.min(ms));
        match &mut self.limit {
            Limit::Time { ms } => *ms = cap,
            Limit::Depth { clock_ms, .. } | Limit::Nodes { clock_ms, .. } => *clock_ms = Some(cap),
        }
        self
    }

    pub fn with_analysis(mut self) -> Self {
        self.analyze_all_moves = true;
        self
    }

    pub fn with_pruning(mut self, pruning: Pruning) -> Self {
        self.pruning = pruning;
        self
    }
}

#[cfg(target_arch = "wasm32")]
use wasm_bindgen::prelude::wasm_bindgen;

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = performance, js_name = now)]
    fn monotonic_ms() -> f64;
}

/// Elapsed time never depends on a system clock adjustment.
#[derive(Debug, Clone, Copy)]
pub struct Stopwatch {
    #[cfg(not(target_arch = "wasm32"))]
    start: std::time::Instant,
    #[cfg(target_arch = "wasm32")]
    start_ms: f64,
}

impl Stopwatch {
    #[inline]
    pub fn start_new() -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        {
            Self {
                start: std::time::Instant::now(),
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            Self {
                start_ms: monotonic_ms(),
            }
        }
    }

    #[inline]
    pub fn elapsed_ms(&self) -> f64 {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.start.elapsed().as_secs_f64() * 1000.0
        }
        #[cfg(target_arch = "wasm32")]
        {
            monotonic_ms() - self.start_ms
        }
    }
}
