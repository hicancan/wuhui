//! Multi-ProbCut: a shallow search predicts the deep value through the calibrated regression
//! `v_deep = a * v_shallow + b + N(0, sigma)` (the table is model data); a prediction outside
//! the window by `t` standard deviations cuts the node. Cuts are never stored in the table, and
//! the selectivity lattice keeps their bounds out of every less selective query.

use super::MAX_SCORE;
use super::Search;
use super::tt::SEL_FULL_WIDTH;
use crate::board::{OthelloState, Score};
use crate::model::PatternEval;

/// Confidence of a cut, in standard deviations, when the iteration names none.
const DEFAULT_T: f32 = 1.15;
/// Largest gap between the linear backbone and the full evaluation used by the pre-gate.
const LINEAR_SLACK: Score = 200;
/// Never chain more probcuts than this inside one another.
const MAX_LEVEL: u8 = 2;
const MIN_DEPTH: u8 = 4;

/// Compact selectivity level (`0..=4`, or `SEL_FULL_WIDTH` without MPC) of a confidence.
/// A table entry with selectivity `s_e` may answer a query at `s_q` iff `s_e >= s_q`.
#[inline(always)]
pub(super) fn selectivity_level(use_mpc: bool, t_override: Option<f32>) -> u8 {
    if !use_mpc {
        return SEL_FULL_WIDTH;
    }
    let t = t_override.unwrap_or(DEFAULT_T);
    if t <= 1.25 {
        0
    } else if t <= 1.65 {
        1
    } else if t <= 2.25 {
        2
    } else if t <= 2.95 {
        3
    } else {
        4
    }
}

impl Search {
    /// Probe a non-PV node; `Some(bound)` when it is cut.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn probcut(
        &mut self,
        state: &OthelloState,
        depth: u8,
        alpha: Score,
        beta: Score,
        is_pv: bool,
        ply: usize,
        eval: &PatternEval,
    ) -> Option<Score> {
        if !self.use_mpc
            || is_pv
            || self.in_ordering
            || self.mpc_level >= MAX_LEVEL
            || depth < MIN_DEPTH
            || beta >= MAX_SCORE
            || alpha <= -MAX_SCORE
        {
            return None;
        }
        let mpc = eval.mpc(state.ply(), depth)?;
        let t_sig = self.mpc_t_override.unwrap_or(DEFAULT_T);
        if mpc.shallow_depth == 0 {
            let static_v = eval.evaluate(state);
            let bound_hi = ((t_sig * mpc.sigma + (beta as f32) - mpc.b) / mpc.a).ceil() as Score;
            if bound_hi < MAX_SCORE && static_v >= bound_hi {
                return Some(beta);
            }
            let bound_lo = ((-t_sig * mpc.sigma + (alpha as f32) - mpc.b) / mpc.a).floor() as Score;
            if bound_lo > -MAX_SCORE && static_v <= bound_lo {
                return Some(alpha);
            }
            return None;
        }
        // Pre-gate on the linear backbone: only probe when the shallow search can plausibly cut,
        // `0.5 * t * (sigma(d, 0) + sigma(d, shallow))` away from the window.
        let pre_v = eval.evaluate_linear(state);
        let sig0 = (320.0 + 18.0 * depth as f32).max(mpc.sigma);
        let eval_err: Score =
            ((t_sig * 0.5 * (sig0 + mpc.sigma)).max(150.0) as Score).saturating_add(LINEAR_SLACK);
        if pre_v >= beta.saturating_sub(eval_err) {
            let bound_hi = ((t_sig * mpc.sigma + (beta as f32) - mpc.b) / mpc.a).ceil() as Score;
            if bound_hi < MAX_SCORE {
                self.mpc_level += 1;
                let (s, _) =
                    self.negamax(state, mpc.shallow_depth, bound_hi - 1, bound_hi, ply, eval);
                self.mpc_level -= 1;
                if !self.aborted && s >= bound_hi {
                    return Some(beta);
                }
            }
        }
        if pre_v <= alpha.saturating_add(eval_err) {
            let bound_lo = ((-t_sig * mpc.sigma + (alpha as f32) - mpc.b) / mpc.a).floor() as Score;
            if bound_lo > -MAX_SCORE {
                self.mpc_level += 1;
                let (s, _) =
                    self.negamax(state, mpc.shallow_depth, bound_lo, bound_lo + 1, ply, eval);
                self.mpc_level -= 1;
                if !self.aborted && s <= bound_lo {
                    return Some(alpha);
                }
            }
        }
        None
    }
}
