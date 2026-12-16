//! Iterative-deepening plan and the depth adjustments inside the tree. Every constant here is
//! an Othello parameter measured in empties or plies.

use super::Pruning;

/// Coverage of one search pass, also inherited by every helper.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Coverage {
    Selective(f32),
    Full,
    Solve,
}

#[derive(Clone, Copy)]
pub(super) struct Iteration {
    pub depth: u8,
    pub coverage: Coverage,
}

/// Up to this many empties the root is solved by one full-width exact pass.
const EXACT_ROOT_EMPTIES: u8 = 12;
/// Timed searches stop the midgame iterations this many plies short of the end of the game.
const MIDGAME_GAP_TIMED: u8 = 6;
/// Untimed exact solves stop them this many plies short, and never above `MIDGAME_CAP_UNTIMED`.
const MIDGAME_GAP_UNTIMED: u8 = 8;
const MIDGAME_CAP_UNTIMED: u8 = 18;
/// Midgame iterations use MPC from this depth on, at confidence `MIDGAME_T`.
const MPC_MIN_DEPTH: u8 = 8;
const MIDGAME_T: f32 = 1.20;
/// Endgame selectivity ladder: MPC confidences tried at full depth before the exact pass.
const LADDER: [f32; 4] = [1.20, 1.60, 2.20, 2.90];

/// Rungs of `LADDER` worth climbing before the exact pass at `empties`.
fn ladder_rungs(empties: u8) -> usize {
    match empties {
        ..=16 => 0,
        17..=20 => 1,
        21..=23 => 2,
        24..=26 => 3,
        _ => 4,
    }
}

/// Plan for a root with `empties` empties searched to at most `max_depth`.
///
/// When the end of the game is in reach the midgame iterations stop short of it (heuristic
/// leaves a few plies before the end are slow and noisy) and the search jumps to full depth,
/// climbing the selectivity ladder up to the exact pass or the specified cap.
/// Otherwise the depths step by two with the parity of `max_depth`.
pub(super) fn plan(empties: u8, max_depth: u8, pruning: Pruning, timed: bool) -> Vec<Iteration> {
    let mut plan = Vec::with_capacity(48);
    let mut push = |depth, coverage| plan.push(Iteration { depth, coverage });
    let use_mpc = pruning != Pruning::Full;
    let midgame = |d: u8| {
        if use_mpc && d >= MPC_MIN_DEPTH {
            Coverage::Selective(MIDGAME_T)
        } else {
            Coverage::Full
        }
    };
    let h = empties;
    if max_depth >= h {
        if h <= EXACT_ROOT_EMPTIES {
            push(h, Coverage::Solve);
            return plan;
        }
        let mid_end = if timed {
            h.saturating_sub(MIDGAME_GAP_TIMED)
        } else {
            h.saturating_sub(MIDGAME_GAP_UNTIMED)
                .min(MIDGAME_CAP_UNTIMED)
        };
        if mid_end >= 2 {
            let mut d = if mid_end <= 6 {
                2 - (mid_end & 1)
            } else {
                4 + (mid_end & 1)
            };
            while d <= mid_end {
                push(d, midgame(d));
                d = d.saturating_add(2);
            }
        }
        if let Pruning::Capped { sigma: t_cap } = pruning {
            for &t in &LADDER {
                if t <= t_cap + 1e-4 {
                    push(h, Coverage::Selective(t));
                }
            }
            if !matches!(plan.last(), Some(Iteration { depth, coverage: Coverage::Selective(t) }) if *depth == h && *t + 0.05 >= t_cap)
            {
                plan.push(Iteration {
                    depth: h,
                    coverage: Coverage::Selective(t_cap),
                });
            }
        } else {
            if use_mpc {
                for &t in &LADDER[..ladder_rungs(h)] {
                    push(h, Coverage::Selective(t));
                }
            }
            push(h, Coverage::Solve);
        }
    } else {
        let mut d = if max_depth <= 4 {
            1
        } else {
            2 + (max_depth & 1)
        };
        while d <= max_depth {
            push(d, midgame(d));
            d = if max_depth <= 4 {
                d + 1
            } else {
                d.saturating_add(2)
            };
        }
    }
    plan
}

/// PV nodes at least `PV_EXTENSION_MIN_DEPTH` deep search straight to the end of the game when
/// it is at most `PV_EXTENSION_REACH` plies further and at most `PV_EXTENSION_MAX_EMPTIES` away.
const PV_EXTENSION_MIN_DEPTH: u8 = 10;
const PV_EXTENSION_REACH: u8 = 4;
const PV_EXTENSION_MAX_EMPTIES: u8 = 18;

pub(super) fn pv_extension(depth: u8, empties: u8) -> Option<u8> {
    (depth >= PV_EXTENSION_MIN_DEPTH
        && empties > depth
        && empties
            <= depth
                .saturating_add(PV_EXTENSION_REACH)
                .min(PV_EXTENSION_MAX_EMPTIES))
    .then_some(empties)
}

/// Internal iterative deepening depth for a PV node without a table move: a cheap selective
/// search, much shallower when the node is being solved exactly.
pub(super) fn iid_depth(depth: u8, solving: bool) -> u8 {
    if solving {
        depth.saturating_sub(8)
    } else {
        depth.saturating_sub(2)
    }
}
