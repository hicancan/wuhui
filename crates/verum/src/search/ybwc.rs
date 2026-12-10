//! Young Brothers Wait Concept: after a node's first move completes without a cutoff, its
//! remaining moves become a split point that idle threads steal from. Workers share the table,
//! every helper only steals strictly shallower splits while waiting (deadlock freedom), and a
//! cutoff cancels exactly the split's own descendants.

use super::budget::{SearchBudget, SearchResult, Stopwatch};
use super::tt::Bound;
use super::{SCORE_INF, Search};
use crate::board::{Move, OthelloState, Score};
use crate::model::Model;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};

/// Smallest remaining depth worth splitting, and fewest remaining moves.
pub(super) const YBWC_MIN_DEPTH: u8 = 8;
pub(super) const YBWC_MIN_MOVES: usize = 2;
const YBWC_MAX_HELPERS_PV: usize = 8;
const YBWC_MAX_HELPERS_NWS: usize = 4;

/// A fail-soft result in the *parent's* score orientation. A search that reached
/// terminal positions can still return a one-sided bound, not the move's value.
#[derive(Clone, Copy)]
struct SplitValue {
    score: Score,
    bound: Bound,
    solved: bool,
}

impl SplitValue {
    fn from_window(score: Score, solved: bool, alpha: Score, beta: Score) -> Self {
        let bound = if score <= alpha {
            Bound::Upper
        } else if score >= beta {
            Bound::Lower
        } else {
            Bound::Exact
        };
        Self {
            score,
            bound,
            solved,
        }
    }

    fn witnesses_lower(self) -> bool {
        matches!(self.bound, Bound::Exact | Bound::Lower)
    }
}

// Fail-soft score, move, solved lower witness, per-move records, best bound kind (meaningful once
// a move is recorded).
type SplitBest = (Score, Option<Move>, bool, Vec<(Move, Score, bool)>, Bound);

pub(super) struct SplitPoint {
    moves: Vec<(Move, OthelloState)>,
    next_idx: AtomicUsize,
    pending: AtomicUsize,
    active_helpers: AtomicUsize,
    max_helpers: usize,
    depth: u8,
    ply: usize,
    use_mpc: bool,
    mpc_t_override: Option<f32>,
    mpc_level: u8,
    exact_solve_pass: bool,
    in_iid: bool,
    alpha: AtomicI32,
    beta: Score,
    is_pv: bool,
    cutoff: Arc<AtomicBool>,
    parent_cutoffs: Vec<Arc<AtomicBool>>,
    had_abort: AtomicBool,
    all_exact: AtomicBool,
    best_mutex: Mutex<SplitBest>,
    record_all: bool,
}

impl SplitPoint {
    #[allow(clippy::too_many_arguments)]
    fn new(
        moves: Vec<(Move, OthelloState)>,
        depth: u8,
        ply: usize,
        use_mpc: bool,
        mpc_t_override: Option<f32>,
        mpc_level: u8,
        exact_solve_pass: bool,
        in_iid: bool,
        init_alpha: Score,
        beta: Score,
        is_pv: bool,
        record_all: bool,
        parent_cutoffs: Vec<Arc<AtomicBool>>,
    ) -> Self {
        let len = moves.len();
        Self {
            moves,
            next_idx: AtomicUsize::new(0),
            pending: AtomicUsize::new(len),
            active_helpers: AtomicUsize::new(0),
            max_helpers: if is_pv {
                YBWC_MAX_HELPERS_PV
            } else {
                YBWC_MAX_HELPERS_NWS
            },
            depth,
            ply,
            use_mpc,
            mpc_t_override,
            mpc_level,
            exact_solve_pass,
            in_iid,
            alpha: AtomicI32::new(init_alpha),
            beta,
            is_pv,
            cutoff: Arc::new(AtomicBool::new(false)),
            parent_cutoffs,
            had_abort: AtomicBool::new(false),
            all_exact: AtomicBool::new(true),
            best_mutex: Mutex::new((-SCORE_INF, None, false, Vec::new(), Bound::Upper)),
            record_all,
        }
    }

    #[inline]
    fn is_cancelled(&self) -> bool {
        if self.cutoff.load(Ordering::Relaxed) {
            return true;
        }
        for pc in &self.parent_cutoffs {
            if pc.load(Ordering::Relaxed) {
                return true;
            }
        }
        false
    }

    #[inline]
    fn claim_helper(&self) -> Option<usize> {
        if self.cutoff.load(Ordering::Relaxed) {
            return None;
        }
        let prev = self.active_helpers.fetch_add(1, Ordering::AcqRel);
        if prev >= self.max_helpers {
            self.active_helpers.fetch_sub(1, Ordering::Relaxed);
            return None;
        }
        let idx = self.next_idx.fetch_add(1, Ordering::AcqRel);
        if idx < self.moves.len() {
            Some(idx)
        } else {
            self.active_helpers.fetch_sub(1, Ordering::Relaxed);
            None
        }
    }

    #[inline]
    fn release_helper(&self) {
        self.active_helpers.fetch_sub(1, Ordering::Release);
    }

    #[inline]
    fn claim(&self) -> Option<usize> {
        if self.cutoff.load(Ordering::Relaxed) {
            return None;
        }
        let idx = self.next_idx.fetch_add(1, Ordering::AcqRel);
        if idx < self.moves.len() {
            Some(idx)
        } else {
            None
        }
    }

    fn finish_move(&self, action: Move, value: Option<SplitValue>) {
        if !self.is_cancelled() {
            if let Some(v) = value {
                if !v.solved {
                    self.all_exact.store(false, Ordering::Relaxed);
                }
                {
                    let mut result = self.best_mutex.lock().unwrap();
                    let (best, best_move, solved_witness, records, old_bound) = &mut *result;
                    if self.record_all {
                        records.push((action, v.score, v.solved && v.bound == Bound::Exact));
                    }
                    // If every sibling fails low, retain the largest upper bound for the
                    // caller's fail-soft return. It cannot displace a move that attained a
                    // lower bound, even if both searches returned the same numerical score.
                    let was_witness = matches!(old_bound, Bound::Exact | Bound::Lower);
                    if best_move.is_none() || (v.witnesses_lower(), v.score) > (was_witness, *best)
                    {
                        *best = v.score;
                        *best_move = Some(action);
                        *solved_witness = v.solved && v.witnesses_lower();
                        *old_bound = v.bound;
                    }
                }
                // The witness must already be visible under best_mutex before a sibling
                // can read the new alpha, fail low against it, or observe a beta cutoff.
                if v.witnesses_lower() {
                    self.alpha.fetch_max(v.score, Ordering::AcqRel);
                    if v.score >= self.beta {
                        self.cutoff.store(true, Ordering::Release);
                    }
                }
            } else {
                self.had_abort.store(true, Ordering::Release);
                self.all_exact.store(false, Ordering::Relaxed);
            }
        }
        self.pending.fetch_sub(1, Ordering::Release);
    }

    fn drain_unclaimed_on_cutoff(&self) {
        while let Some(_) = {
            let idx = self.next_idx.fetch_add(1, Ordering::AcqRel);
            if idx < self.moves.len() {
                Some(idx)
            } else {
                None
            }
        } {
            self.pending.fetch_sub(1, Ordering::Release);
        }
    }
}

pub(super) struct YbwcPool {
    splits: Mutex<Vec<Arc<SplitPoint>>>,
    cv: Condvar,
    active_count: AtomicUsize,
    max_active: usize,
    global_stop: Arc<AtomicBool>,
    stopwatch: Stopwatch,
    max_time_ms: Option<f64>,
}

impl YbwcPool {
    fn new(n_threads: usize, global_stop: Arc<AtomicBool>, max_time_ms: Option<f64>) -> Self {
        Self {
            splits: Mutex::new(Vec::with_capacity(n_threads * 4)),
            cv: Condvar::new(),
            active_count: AtomicUsize::new(0),
            max_active: (n_threads * 3).max(8),
            global_stop,
            stopwatch: Stopwatch::start_new(),
            max_time_ms,
        }
    }

    #[inline]
    pub(super) fn can_split(&self) -> bool {
        self.active_count.load(Ordering::Relaxed) < self.max_active
            && !self.global_stop.load(Ordering::Relaxed)
    }

    fn push_split(&self, sp: Arc<SplitPoint>) {
        let mut q = self.splits.lock().unwrap();
        q.push(sp);
        self.active_count.store(q.len(), Ordering::Relaxed);
        self.cv.notify_all();
    }

    fn remove_split(&self, sp: &Arc<SplitPoint>) {
        let mut q = self.splits.lock().unwrap();
        if let Some(pos) = q.iter().position(|x| Arc::ptr_eq(x, sp)) {
            q.swap_remove(pos);
        }
        self.active_count.store(q.len(), Ordering::Relaxed);
    }

    /// Steal one unclaimed move from an active split with `sp.depth < max_depth`.
    /// Strict depth monotonicity (`sp.depth < max_depth`) guarantees deadlock freedom!
    fn steal(&self, max_depth: u8) -> Option<(Arc<SplitPoint>, usize)> {
        if self.active_count.load(Ordering::Relaxed) == 0 {
            return None;
        }
        let q = self.splits.lock().unwrap();
        // Prefer highest-depth eligible split (largest subtree = minimum parallel overhead)
        let mut best_i: Option<usize> = None;
        let mut best_d: u8 = 0;
        for (i, sp) in q.iter().enumerate() {
            if sp.depth < max_depth
                && !sp.is_cancelled()
                && sp.active_helpers.load(Ordering::Relaxed) < sp.max_helpers
                && sp.next_idx.load(Ordering::Relaxed) < sp.moves.len()
                && (best_i.is_none() || sp.depth > best_d)
            {
                best_i = Some(i);
                best_d = sp.depth;
            }
        }
        if let Some(i) = best_i {
            let sp = Arc::clone(&q[i]);
            drop(q);
            if let Some(idx) = sp.claim_helper() {
                return Some((sp, idx));
            }
        }
        None
    }
}

impl Search {
    /// Cooperative YBWC multi-threaded search sharing this engine's lock-free selectivity-stratified TT.
    /// All worker threads cooperate on the exact same narrow `[alpha, beta]` window and selectivity
    /// level, splitting only after Move #0 completes without beta cutoff.
    pub fn search_parallel(
        &mut self,
        root: &OthelloState,
        budget: SearchBudget,
        eval: &Model,
        threads: usize,
    ) -> SearchResult<Move> {
        if threads.max(1) == 1 {
            return self.search(root, budget, eval);
        }
        let max_time_ms = budget.max_time_ms.map(|m| m as f64);
        let (mut res, helper_nodes) = self.with_workers(threads, max_time_ms, eval, |s| {
            s.search_inner(root, budget, eval, false)
        });
        res.nodes += helper_nodes;
        res
    }

    /// Run `f` on this thread while `threads - 1` helpers serve its split points; returns the
    /// result and the helpers' nodes.
    pub(super) fn with_workers<R>(
        &mut self,
        threads: usize,
        max_time_ms: Option<f64>,
        eval: &Model,
        f: impl FnOnce(&mut Self) -> R,
    ) -> (R, u64) {
        let n_threads = threads.max(1);
        self.tt.new_generation();
        let stop = Arc::new(AtomicBool::new(false));
        let extra_nodes = Arc::new(AtomicU64::new(0));
        let tt = Arc::clone(&self.tt);
        let cancel = Arc::clone(&self.cancel);
        let pool = Arc::new(YbwcPool::new(n_threads, Arc::clone(&stop), max_time_ms));

        let res = std::thread::scope(|s| {
            for _tid in 1..n_threads {
                let tt_c = Arc::clone(&tt);
                let stop_c = Arc::clone(&stop);
                let nodes_c = Arc::clone(&extra_nodes);
                let pool_c = Arc::clone(&pool);
                let cancel_c = Arc::clone(&cancel);
                s.spawn(move || {
                    let mut worker = Search::with_shared_tt(tt_c);
                    worker.cancel = cancel_c;
                    worker.external_stop = Some(Arc::clone(&stop_c));
                    worker.max_time_ms = pool_c.max_time_ms;
                    worker.stopwatch = pool_c.stopwatch;
                    worker.ybwc = Some(Arc::clone(&pool_c));
                    worker.run_ybwc_worker(&pool_c, eval);
                    nodes_c.fetch_add(worker.nodes, Ordering::Relaxed);
                });
            }

            self.external_stop = Some(Arc::clone(&stop));
            self.ybwc = Some(Arc::clone(&pool));
            let r = f(self);
            stop.store(true, Ordering::Release);
            pool.cv.notify_all();
            self.ybwc = None;
            self.external_stop = None;
            self.local_stops.clear();
            r
        });
        (res, extra_nodes.load(Ordering::Relaxed))
    }

    fn run_ybwc_worker(&mut self, pool: &Arc<YbwcPool>, eval: &Model) {
        let mut idle_spins = 0u32;
        while !pool.global_stop.load(Ordering::Relaxed) {
            if let Some((sp, idx)) = pool.steal(u8::MAX) {
                idle_spins = 0;
                self.execute_split_move(&sp, idx, eval);
                sp.release_helper();
            } else {
                idle_spins += 1;
                if idle_spins < 64 {
                    std::hint::spin_loop();
                } else {
                    let q = pool.splits.lock().unwrap();
                    if !pool.global_stop.load(Ordering::Relaxed) && q.is_empty() {
                        let _ = pool
                            .cv
                            .wait_timeout(q, std::time::Duration::from_micros(200))
                            .unwrap();
                    }
                    idle_spins = 0;
                }
            }
        }
    }

    fn execute_split_move(&mut self, sp: &Arc<SplitPoint>, idx: usize, eval: &Model) {
        let (action, next) = sp.moves[idx];

        let saved_use_mpc = self.use_mpc;
        let saved_t = self.mpc_t_override;
        let saved_mpc_lvl = self.mpc_level;
        let saved_exact_pass = self.exact_solve_pass;
        let saved_in_iid = self.in_iid;
        let saved_aborted = self.aborted;
        // CRITICAL INVARIANT (causal cancellation ownership):
        // Replace thread-local stop stack strictly with `sp`'s OWN causal ancestor chain + `sp.cutoff`.
        // A foreign split `A0` on the stealing worker's call stack must NEVER cancel an unrelated `B`!
        let saved_stops = std::mem::take(&mut self.local_stops);

        self.use_mpc = sp.use_mpc;
        self.mpc_t_override = sp.mpc_t_override;
        self.mpc_level = sp.mpc_level;
        self.exact_solve_pass = sp.exact_solve_pass;
        self.in_iid = sp.in_iid;
        self.aborted = false;

        // Check cancellation strictly under `sp`'s causal lineage + global budget
        if sp.is_cancelled() || self.global_stopped() {
            sp.finish_move(action, None);
            self.local_stops = saved_stops;
            self.use_mpc = saved_use_mpc;
            self.mpc_t_override = saved_t;
            self.mpc_level = saved_mpc_lvl;
            self.exact_solve_pass = saved_exact_pass;
            self.in_iid = saved_in_iid;
            self.aborted = saved_aborted;
            return;
        }

        self.local_stops.extend(sp.parent_cutoffs.iter().cloned());
        self.local_stops.push(Arc::clone(&sp.cutoff));

        let live_alpha = sp.alpha.load(Ordering::Acquire);
        let child_d = sp.depth - 1;
        let value = {
            let (ps_raw, pex) = self.negamax(
                &next,
                child_d,
                -live_alpha - 1,
                -live_alpha,
                sp.ply + 1,
                eval,
            );
            let ps = -ps_raw;
            if !self.aborted && !sp.is_cancelled() && sp.is_pv && ps > live_alpha && ps < sp.beta {
                let fresh_a = sp.alpha.load(Ordering::Acquire).max(live_alpha);
                if fresh_a < sp.beta {
                    let (fs_raw, fex) =
                        self.negamax(&next, child_d, -sp.beta, -fresh_a, sp.ply + 1, eval);
                    SplitValue::from_window(-fs_raw, fex, fresh_a, sp.beta)
                } else {
                    SplitValue::from_window(ps, pex, live_alpha, live_alpha + 1)
                }
            } else {
                SplitValue::from_window(ps, pex, live_alpha, live_alpha + 1)
            }
        };

        let was_aborted = self.aborted || sp.is_cancelled();
        sp.finish_move(action, (!was_aborted).then_some(value));

        self.local_stops = saved_stops;
        self.use_mpc = saved_use_mpc;
        self.mpc_t_override = saved_t;
        self.mpc_level = saved_mpc_lvl;
        self.exact_solve_pass = saved_exact_pass;
        self.in_iid = saved_in_iid;
        self.aborted = saved_aborted || self.any_stopped();
    }

    /// Execute remaining moves of a node cooperatively via YBWC, with master immediately
    /// joining the sibling loop and deadlock-free depth-ordered helping while waiting.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn run_ybwc_split(
        &mut self,
        pool: &Arc<YbwcPool>,
        moves: Vec<(Move, OthelloState)>,
        depth: u8,
        ply: usize,
        alpha: Score,
        beta: Score,
        is_pv: bool,
        record_all: bool,
        eval: &Model,
    ) -> (Score, Option<Move>, bool, bool, Vec<(Move, Score, bool)>) {
        let sp = Arc::new(SplitPoint::new(
            moves,
            depth,
            ply,
            self.use_mpc,
            self.mpc_t_override,
            self.mpc_level,
            self.exact_solve_pass,
            self.in_iid,
            alpha,
            beta,
            is_pv,
            record_all,
            self.local_stops.clone(),
        ));
        pool.push_split(Arc::clone(&sp));

        // Master immediately claims and searches siblings alongside workers!
        while let Some(idx) = sp.claim() {
            self.execute_split_move(&sp, idx, eval);
            if sp.is_cancelled() || self.any_stopped() {
                break;
            }
        }
        if sp.is_cancelled() || self.any_stopped() {
            sp.cutoff.store(true, Ordering::Release);
            sp.drain_unclaimed_on_cutoff();
        }

        // Deadlock-free helpful-master wait: only steal strictly shallower splits (`depth < sp.depth`)
        while sp.pending.load(Ordering::Acquire) > 0 {
            if self.any_stopped() {
                sp.cutoff.store(true, Ordering::Release);
                sp.drain_unclaimed_on_cutoff();
                std::hint::spin_loop();
                continue;
            }
            if let Some((sub_sp, sub_idx)) = pool.steal(depth) {
                self.execute_split_move(&sub_sp, sub_idx, eval);
                sub_sp.release_helper();
            } else {
                std::hint::spin_loop();
            }
        }

        pool.remove_split(&sp);
        if sp.had_abort.load(Ordering::Acquire) && !sp.cutoff.load(Ordering::Acquire) {
            self.aborted = true;
        }
        let all_ex = sp.all_exact.load(Ordering::Acquire);
        let mut g = sp.best_mutex.lock().unwrap();
        let best_sc = g.0;
        let best_act = g.1;
        let best_ex = g.2;
        let recorded = std::mem::take(&mut g.3);
        (best_sc, best_act, best_ex, all_ex, recorded)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::tests::{exact_value, random_position, zero_eval};
    use crate::search::{MAX_SCORE, legal_moves};
    use rand::SeedableRng;

    fn witness_split(n: u8, alpha: Score, beta: Score) -> Arc<SplitPoint> {
        let moves = (1..=n).map(|i| (Move(i), OthelloState::INITIAL)).collect();
        Arc::new(SplitPoint::new(
            moves,
            13,
            0,
            false,
            None,
            0,
            true,
            false,
            alpha,
            beta,
            true,
            true,
            vec![],
        ))
    }

    #[test]
    fn split_terminating_bounds_do_not_steal_a_witness() {
        for score in [-700, 700] {
            let point = SplitValue::from_window(score, true, score - 2, score + 2);
            let upper = SplitValue::from_window(score, true, score, score + 1);
            let lower = SplitValue::from_window(score, true, score - 1, score);
            // A window ending at the returned score proves a lower bound, not a point;
            // a window starting there proves only an upper bound.
            assert_eq!(
                (point.bound, upper.bound, lower.bound),
                (Bound::Exact, Bound::Upper, Bound::Lower)
            );
            for witness in [point, lower] {
                for upper_first in [false, true] {
                    let split = witness_split(3, score - 50, 1000);
                    let mut arrivals = [(Move(1), witness), (Move(2), upper)];
                    if upper_first {
                        arrivals.reverse();
                    }
                    for (a, v) in arrivals {
                        split.finish_move(a, Some(v));
                    }
                    split.finish_move(Move(3), Some(point)); // a genuinely attained tie
                    let result = split.best_mutex.lock().unwrap();
                    assert_eq!(result.1.map(|a| (result.0, a)), Some((score, Move(1))));
                    assert!(result.3.contains(&(Move(2), score, false)));
                    assert!(
                        result
                            .3
                            .contains(&(Move(1), score, witness.bound == Bound::Exact))
                    );
                    assert_eq!(split.alpha.load(Ordering::Acquire), score);
                    assert_eq!(split.pending.load(Ordering::Acquire), 0);
                }
            }
        }
    }

    #[test]
    fn split_fail_low_fallback_abort_and_cutoff() {
        let split = witness_split(3, 300, 600);
        for (a, val) in [(Move(1), 150), (Move(2), 250)] {
            split.finish_move(a, Some(SplitValue::from_window(val, true, 300, 301)));
        }
        split.finish_move(Move(3), None);
        let r = split.best_mutex.lock().unwrap();
        assert_eq!(
            r.1.map(|a| (r.0, r.4, a)),
            Some((250, Bound::Upper, Move(2)))
        );
        assert_eq!(split.alpha.load(Ordering::Acquire), 300);
        assert!(split.had_abort.load(Ordering::Acquire));
        assert!(!split.all_exact.load(Ordering::Acquire));
        assert!(!split.cutoff.load(Ordering::Acquire));
        assert_eq!(split.pending.load(Ordering::Acquire), 0);

        let split = witness_split(2, 300, 600);
        split.finish_move(Move(1), Some(SplitValue::from_window(600, true, 599, 600)));
        assert!(split.cutoff.load(Ordering::Acquire));
        split.finish_move(Move(2), None); // cancelled sibling is not a global abort
        let r = split.best_mutex.lock().unwrap();
        assert_eq!(
            r.1.map(|a| (r.0, r.4, a)),
            Some((600, Bound::Lower, Move(1)))
        );
        assert!(!split.had_abort.load(Ordering::Acquire));
        assert!(split.all_exact.load(Ordering::Acquire));
        assert_eq!(split.pending.load(Ordering::Acquire), 0);
    }

    /// A helper searching every move of a split agrees with the minimax reference and names a
    /// move attaining the maximum. A cutoff of an unrelated split the helper is nested in never
    /// cancels this split, never leaks into the helper's restored state, and is observed once
    /// the helper returns.
    #[test]
    fn split_moves_match_minimax_and_ignore_foreign_cutoffs() {
        let eval = zero_eval();
        let mut rng = rand::rngs::StdRng::seed_from_u64(0x5911_7000);
        let mut tested = 0;
        while tested < 40 {
            let root = random_position(&mut rng, 8);
            let mut buf = [Move::PASS; 64];
            let n = legal_moves(&root, &mut buf);
            if n < 2 {
                continue;
            }
            tested += 1;
            let moves: Vec<(Move, OthelloState)> =
                buf[..n].iter().map(|&m| (m, root.apply_move(m))).collect();
            let values: Vec<Score> = moves.iter().map(|(_, c)| -exact_value(c)).collect();
            let best = *values.iter().max().unwrap();
            let sp = Arc::new(SplitPoint::new(
                moves.clone(),
                20,
                3,
                false,
                None,
                0,
                true,
                true,
                -MAX_SCORE - 1,
                MAX_SCORE + 1,
                true,
                true,
                vec![],
            ));
            let foreign = Arc::new(AtomicBool::new(true));
            let mut helper = Search::new(1);
            helper.local_stops.push(Arc::clone(&foreign));
            for idx in (0..n).rev() {
                helper.execute_split_move(&sp, idx, eval);
            }
            assert!(
                !sp.had_abort.load(Ordering::Acquire),
                "foreign cutoff aborted the split"
            );
            assert!(sp.all_exact.load(Ordering::Acquire));
            assert_eq!(sp.pending.load(Ordering::Acquire), 0);
            let g = sp.best_mutex.lock().unwrap();
            assert_eq!(g.0, best);
            assert!(g.2, "the witness value is exact");
            let w = moves.iter().position(|&(m, _)| Some(m) == g.1).unwrap();
            assert_eq!(
                values[w], best,
                "witness {} does not attain the maximum",
                moves[w].0
            );
            assert_eq!(sp.alpha.load(Ordering::Acquire), best);
            assert_eq!(helper.local_stops.len(), 1);
            assert!(Arc::ptr_eq(&helper.local_stops[0], &foreign));
            assert!(
                !helper.in_iid && !helper.exact_solve_pass,
                "helper state restored"
            );
            assert!(
                helper.aborted,
                "the helper's own cancellation is observed after the split"
            );
        }
    }

    /// A node whose split was cut short by the budget publishes nothing: an incomplete sibling
    /// set proves no bound, exact or heuristic.
    #[test]
    fn aborted_split_never_publishes_the_parent() {
        let eval = zero_eval();
        let mut rng = rand::rngs::StdRng::seed_from_u64(0xab07_5911);
        let mut aborted_in_split = 0;
        for _ in 0..12 {
            let root = random_position(&mut rng, 16);
            for budget in (40..4000).step_by(160) {
                let mut s = Search::new(1);
                s.set_mpc(false);
                s.exact_solve_pass = true;
                s.max_nodes = Some(budget);
                s.ybwc = Some(Arc::new(YbwcPool::new(
                    4,
                    Arc::new(AtomicBool::new(false)),
                    None,
                )));
                let _ = s.negamax(&root, 16, -1, 0, 1, eval);
                if s.aborted {
                    aborted_in_split += 1;
                    assert!(
                        s.tt.probe(root.hash()).is_none(),
                        "unfinished node stored at budget {budget}"
                    );
                }
            }
        }
        assert!(aborted_in_split > 100);
    }
}
