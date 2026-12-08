use crate::game::{Game, Score};
use crate::tt::TranspositionTable;

/// Statistically calibrated Multi-ProbCut (MPC) parameters for a given `(ply, depth)`.
///
/// Models `v_deep = a * v_shallow + b + Normal(0, sigma)`.
#[derive(Debug, Clone, Copy)]
pub struct MpcParams {
    pub shallow_depth: u8,
    pub a: f32,
    pub b: f32,
    pub sigma: f32,
    /// Confidence multiplier (e.g. 1.6 ~ 2.1 standard deviations).
    pub t_sigma: f32,
}

/// Evaluation interface mapping non-terminal states to the same unified score
/// space as `Game::terminal`, plus optional policy priors, ordering, and exact bounds.
pub trait Evaluator<G: Game>: Send + Sync {
    /// Expected final score from the perspective of `G::current_player(state)`.
    fn evaluate(&self, state: &G::State) -> Score;

    /// Fast approximate static score `(approx_score, max_error_slack)` for MPC pre-gating
    /// when `shallow_depth >= 1`. Evaluators with a fast linear base + expensive neural residual
    /// can override this to skip neural gathers on nodes far outside the `[alpha, beta]` window.
    #[inline]
    fn evaluate_mpc_pregate(&self, state: &G::State) -> (Score, Score) {
        (self.evaluate(state), 0)
    }

    /// Fused `depth == 0` leaf check returning `(score, is_exact_terminal)`.
    /// Evaluators that also compute mobility inside `evaluate` can override this to avoid
    /// running duplicate terminal move-generation on every search leaf.
    #[inline]
    fn evaluate_leaf(&self, state: &G::State) -> (Score, bool) {
        if let Some(term) = G::terminal(state) {
            (term, true)
        } else {
            (self.evaluate(state), false)
        }
    }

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

    /// Rich interior move ordering using both parent state and already-computed `next` state.
    /// Defaults to static `move_order_hint`.
    #[inline]
    fn order_move_score(
        &self,
        state: &G::State,
        action: G::Action,
        _next: &G::State,
        _depth: u8,
    ) -> i32 {
        self.move_order_hint(state, action)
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

    /// Optional mathematically sound exact score bounds `(lb, ub)` achievable from `state`
    /// given the active search window `[alpha, beta]` (so evaluators can skip stability checks
    /// that cannot possibly cause a cutoff).
    /// Must satisfy `lb <= true_value(state) <= ub`.
    #[inline]
    fn exact_bounds(&self, _state: &G::State, _alpha: Score, _beta: Score) -> Option<(Score, Score)> {
        None
    }

    /// Optional exact ply horizon remaining until terminal from `state` (e.g. Othello empty count).
    /// Enables midgame->endgame direct jump and selectivity-stratified iterative widening without
    /// any game-specific logic in `gamecore`.
    #[inline]
    fn exact_horizon(&self, _state: &G::State) -> Option<u8> {
        None
    }

    /// Optional specialized fast exact solver hook (e.g. bitboard small-empties endgame solver).
    /// Receives the shared lock-free `TranspositionTable<G>`, whether idle parallel workers can
    /// currently split this node (`can_split`), a node counter, an `aborted` out-flag, and a
    /// budget/cancellation predicate `should_stop(nodes)` so deep bitboard leaves stay responsive
    /// to timeouts and YBWC sibling cutoffs without any game-specific code in `gamecore`.
    #[inline]
    #[allow(clippy::too_many_arguments)]
    fn fast_exact_leaf(
        &self,
        _state: &G::State,
        _depth: u8,
        _alpha: Score,
        _beta: Score,
        _tt: &TranspositionTable<G>,
        _can_split: bool,
        _nodes: &mut u64,
        _aborted: &mut bool,
        _should_stop: &mut dyn FnMut(u64) -> bool,
    ) -> Option<Score> {
        None
    }

    /// Optional specialized fast shallow heuristic search hook for `depth == 1` or `depth == 2`
    /// (e.g. incremental SIMD pattern evaluation without full state copying).
    #[inline]
    fn fast_shallow_leaf(
        &self,
        _state: &G::State,
        _depth: u8,
        _alpha: Score,
        _beta: Score,
        _nodes: &mut u64,
    ) -> Option<(Score, bool)> {
        None
    }

    /// Optional ultra-fast move-ordering-only shallow search hook (e.g. pure linear without NNUE
    /// gathers) used strictly when `in_ordering == true` so move ordering never pollutes L3 cache
    /// or drags exact endgame NPS. Never used for leaf evaluation or exact bounds!
    #[inline]
    fn fast_order_shallow(
        &self,
        _state: &G::State,
        _depth: u8,
        _alpha: Score,
        _beta: Score,
        _nodes: &mut u64,
    ) -> Option<(Score, bool)> {
        None
    }
}
