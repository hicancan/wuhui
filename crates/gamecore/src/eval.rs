use crate::game::{Game, Score};

/// Statistically calibrated Multi-ProbCut (MPC) parameters for a given `(ply, depth)`.
///
/// Models `v_deep = a * v_shallow + b + Normal(0, sigma)`.
#[derive(Debug, Clone, Copy)]
pub struct MpcParams {
    pub shallow_depth: u8,
    pub a: f32,
    pub b: f32,
    pub sigma: f32,
    /// Confidence multiplier (e.g. 1.5 ~ 2.0 standard deviations).
    pub t_sigma: f32,
}

/// Evaluation interface mapping non-terminal states to the same unified score
/// space as `Game::terminal`, plus optional policy priors and move ordering hints.
pub trait Evaluator<G: Game>: Send + Sync {
    /// Expected final score from the perspective of `G::current_player(state)`.
    fn evaluate(&self, state: &G::State) -> Score;

    /// Optional action prior probabilities (must sum to ~1.0 over `actions`).
    fn policy(&self, _state: &G::State, actions: &[G::Action], out_priors: &mut [f32]) {
        if actions.is_empty() {
            return;
        }
        let p = 1.0 / (actions.len() as f32);
        for slot in out_priors.iter_mut().take(actions.len()) {
            *slot = p;
        }
    }

    /// Combined evaluation for dual-head neural networks (single forward pass).
    fn evaluate_with_policy(
        &self,
        state: &G::State,
        actions: &[G::Action],
        out_priors: &mut [f32],
    ) -> Score {
        self.policy(state, actions, out_priors);
        self.evaluate(state)
    }

    /// Fast static move-ordering priority (higher is searched earlier).
    #[inline]
    fn move_order_hint(&self, _state: &G::State, _action: G::Action) -> i32 {
        0
    }

    /// Optional calibrated Multi-ProbCut parameters.
    #[inline]
    fn mpc_params(&self, _ply: u16, _depth: u8) -> Option<MpcParams> {
        None
    }

    /// Bitmask controlling how often time budget is polled (`(nodes & mask) == 0`).
    /// Fast evaluators poll every 2048 nodes; heavy neural evaluators override to e.g. `3`.
    #[inline]
    fn budget_check_mask(&self) -> u64 {
        2047
    }

    /// Optional fast exact leaf solver hook (e.g. bitboard last-4-empties micro-kernel).
    /// Returns `None` if this state is not handled by a specialized base case.
    #[inline]
    fn fast_exact_leaf(
        &self,
        _state: &G::State,
        _alpha: Score,
        _beta: Score,
        _nodes: &mut u64,
    ) -> Option<Score> {
        None
    }
}
