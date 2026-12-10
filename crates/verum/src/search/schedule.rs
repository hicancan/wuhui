//! Iterative-deepening plan and the depth adjustments inside the tree. Every constant here is
//! an Othello parameter measured in empties or plies.

/// One iteration of the plan: depth, Multi-ProbCut on or off, and its confidence.
#[derive(Clone, Copy)]
pub(super) struct Iteration {
    pub depth: u8,
    pub mpc: bool,
    pub t: Option<f32>,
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
/// climbing the selectivity ladder up to the exact pass, or up to `sel_cap` when given.
/// Otherwise the depths step by two with the parity of `max_depth`.
pub(super) fn plan(
    empties: u8,
    max_depth: u8,
    use_mpc: bool,
    timed: bool,
    sel_cap: Option<f32>,
) -> Vec<Iteration> {
    let mut plan = Vec::with_capacity(48);
    let mut push = |depth: u8, mpc: bool, t: Option<f32>| plan.push(Iteration { depth, mpc, t });
    let midgame = |d: u8| use_mpc && d >= MPC_MIN_DEPTH;
    let h = empties;
    if max_depth >= h {
        if h <= EXACT_ROOT_EMPTIES {
            push(h, false, None);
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
                push(d, midgame(d), midgame(d).then_some(MIDGAME_T));
                d = d.saturating_add(2);
            }
        }
        if let Some(t_cap) = sel_cap
            && use_mpc
        {
            for &t in &LADDER {
                if t <= t_cap + 1e-4 {
                    push(h, true, Some(t));
                }
            }
            if plan
                .last()
                .is_none_or(|it| it.depth != h || !it.mpc || it.t.unwrap_or(0.0) + 0.05 < t_cap)
            {
                plan.push(Iteration {
                    depth: h,
                    mpc: true,
                    t: Some(t_cap),
                });
            }
        } else {
            if use_mpc {
                for &t in &LADDER[..ladder_rungs(h)] {
                    push(h, true, Some(t));
                }
            }
            push(h, false, None);
        }
    } else {
        let mut d = if max_depth <= 4 {
            1
        } else {
            2 + (max_depth & 1)
        };
        while d <= max_depth {
            push(d, midgame(d), midgame(d).then_some(MIDGAME_T));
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
