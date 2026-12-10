use crate::budget::{MoveEval, SearchBudget, SearchResult, Stopwatch};
use crate::eval::Evaluator;
use crate::game::{ActionBuf, Certainty, Game, SCORE_INF, Score};
use crate::tt::{Bound, SEL_EXACT, SEL_FULL_WIDTH, TranspositionTable};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::{AtomicI32, AtomicU64, AtomicUsize};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::{Condvar, Mutex};

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "numeric_proof_tests.rs"]
mod numeric_proof_tests;

/// A completed shallower bound is only a move-order hint, never a proof at
/// the requested depth. Negation swaps interval endpoints on an opponent turn.
#[inline]
fn shallow_order_endpoint(lo: Score, hi: Score, same: bool, alpha: Score, beta: Score) -> Option<Score> {
    if lo > hi { return None; }
    let (lower, upper) = if same { (lo, hi) } else { (-hi, -lo) };
    if lower > -SCORE_INF && lower >= beta { Some(lower) }
    else if upper < SCORE_INF && upper <= alpha { Some(upper) }
    else { None }
}

#[cfg(test)]
#[test]
fn shallow_order_hint_obeys_perspective_and_open_endpoints() {
    assert_eq!(shallow_order_endpoint(240, SCORE_INF, true, 199, 200), Some(240));
    assert_eq!(shallow_order_endpoint(-SCORE_INF, -240, false, 199, 200), Some(240));
    assert_eq!(shallow_order_endpoint(-SCORE_INF, 199, true, 199, 200), Some(199));
    assert_eq!(shallow_order_endpoint(-199, SCORE_INF, false, 199, 200), Some(199));
    assert_eq!(shallow_order_endpoint(190, 220, true, 199, 200), None);
    assert_eq!(shallow_order_endpoint(-SCORE_INF, SCORE_INF, false, -1, 0), None);
    assert_eq!(shallow_order_endpoint(3, 2, false, -1, 0), None);
}

const MAX_PLY: usize = 128;
#[cfg(not(target_arch = "wasm32"))]
const YBWC_MIN_DEPTH: u8 = 8;
#[cfg(not(target_arch = "wasm32"))]
const YBWC_MIN_MOVES: usize = 2;
#[cfg(not(target_arch = "wasm32"))]
const YBWC_MAX_HELPERS_PV: usize = 8;
#[cfg(not(target_arch = "wasm32"))]
const YBWC_MAX_HELPERS_NWS: usize = 4;

/// Map active MPC confidence `t_sigma` to compact 3-bit selectivity level (`0..=5`).
/// Strict lattice invariant: a TT entry with selectivity `s_e` may satisfy a query at `s_q`
/// IF AND ONLY IF `s_e >= s_q` (or `entry.certainty == Exact`).
#[inline(always)]
fn selectivity_level(use_mpc: bool, t_override: Option<f32>) -> u8 {
    if !use_mpc {
        return SEL_FULL_WIDTH;
    }
    let t = t_override.unwrap_or(1.15);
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

/// A fail-soft result in the *parent's* score orientation. A search that reached
/// terminal positions can still return a one-sided bound, not the move's value.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy)]
struct SplitValue {
    score: Score,
    bound: Bound,
    solved: bool,
}

#[cfg(not(target_arch = "wasm32"))]
impl SplitValue {
    fn from_window(score: Score, solved: bool, alpha: Score, beta: Score) -> Self {
        let bound = if score <= alpha {
            Bound::Upper
        } else if score >= beta {
            Bound::Lower
        } else {
            Bound::Exact
        };
        Self { score, bound, solved }
    }

    fn witnesses_lower(self) -> bool {
        matches!(self.bound, Bound::Exact | Bound::Lower)
    }
}

#[cfg(not(target_arch = "wasm32"))]
// Fail-soft score, move, solved lower witness, per-move records, best bound kind.
type SplitBest<A> = (Score, Option<A>, bool, Vec<(A, Score, bool)>, Bound);

#[cfg(not(target_arch = "wasm32"))]
struct SplitPoint<G: Game> {
    moves: Vec<(G::Action, G::State)>,
    next_idx: AtomicUsize,
    pending: AtomicUsize,
    active_helpers: AtomicUsize,
    max_helpers: usize,
    cur_player: usize,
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
    best_mutex: Mutex<SplitBest<G::Action>>,
    record_all: bool,
}

#[cfg(not(target_arch = "wasm32"))]
impl<G: Game> SplitPoint<G> {
    #[allow(clippy::too_many_arguments)]
    fn new(
        moves: Vec<(G::Action, G::State)>,
        cur_player: usize,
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
            max_helpers: if is_pv { YBWC_MAX_HELPERS_PV } else { YBWC_MAX_HELPERS_NWS },
            cur_player,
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
            best_mutex: Mutex::new((-SCORE_INF, None, false, Vec::new(), Bound::None)),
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

    fn finish_move(&self, action: G::Action, value: Option<SplitValue>) {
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
                    if best_move.is_none() || (v.witnesses_lower(), v.score) > (was_witness, *best) {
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
            if idx < self.moves.len() { Some(idx) } else { None }
        } {
            self.pending.fetch_sub(1, Ordering::Release);
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
struct YbwcPool<G: Game> {
    splits: Mutex<Vec<Arc<SplitPoint<G>>>>,
    cv: Condvar,
    active_count: AtomicUsize,
    max_active: usize,
    global_stop: Arc<AtomicBool>,
    stopwatch: Stopwatch,
    max_time_ms: Option<f64>,
}

#[cfg(not(target_arch = "wasm32"))]
impl<G: Game> YbwcPool<G> {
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
    fn can_split(&self) -> bool {
        self.active_count.load(Ordering::Relaxed) < self.max_active
            && !self.global_stop.load(Ordering::Relaxed)
    }

    fn push_split(&self, sp: Arc<SplitPoint<G>>) {
        let mut q = self.splits.lock().unwrap();
        q.push(sp);
        self.active_count.store(q.len(), Ordering::Relaxed);
        self.cv.notify_all();
    }

    fn remove_split(&self, sp: &Arc<SplitPoint<G>>) {
        let mut q = self.splits.lock().unwrap();
        if let Some(pos) = q.iter().position(|x| Arc::ptr_eq(x, sp)) {
            q.swap_remove(pos);
        }
        self.active_count.store(q.len(), Ordering::Relaxed);
    }

    /// Steal one unclaimed move from an active split with `sp.depth < max_depth`.
    /// Strict depth monotonicity (`sp.depth < max_depth`) guarantees deadlock freedom!
    fn steal(&self, max_depth: u8) -> Option<(Arc<SplitPoint<G>>, usize)> {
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

/// Budget-driven Iterative Deepening PVS Alpha-Beta engine with:
/// - Selectivity-stratified 4-way 64B cache-line-aligned Lock-Free Atomic Transposition Table
/// - Direct Midgame->Endgame Horizon Jump + Multi-Stage Selectivity Widening Ladder
/// - Cooperative Deadlock-Free YBWC Parallel Tree Splitting (strict depth-DAG work stealing)
/// - Root One-Sided Aspiration Windows + Partial Deep Refutation Preservation
/// - Enhanced Transposition Cutoff (ETC) + TT/killer/history/shallow-search interior ordering
/// - Window-gated symmetric exact stability bounds + fast specialized leaf/endgame hooks
/// - Non-PV Bayesian pre-gated Multi-ProbCut (strictly selectivity-stratified, zero TT poisoning)
pub struct AlphaBetaEngine<G: Game> {
    tt: Arc<TranspositionTable<G>>,
    killers: [[Option<G::Action>; 2]; MAX_PLY],
    history: [i32; 128],
    nodes: u64,
    aborted: bool,
    stopwatch: Stopwatch,
    max_time_ms: Option<f64>,
    max_nodes: Option<u64>,
    use_mpc: bool,
    mpc_t_override: Option<f32>,
    mpc_level: u8,
    exact_solve_pass: bool,
    in_ordering: bool,
    in_iid: bool,
    external_stop: Option<Arc<AtomicBool>>,
    #[cfg(not(target_arch = "wasm32"))]
    local_stops: Vec<Arc<AtomicBool>>,
    #[cfg(not(target_arch = "wasm32"))]
    ybwc: Option<Arc<YbwcPool<G>>>,
}

impl<G: Game> AlphaBetaEngine<G> {
    pub fn new(tt_mb: usize) -> Self {
        Self::with_shared_tt(Arc::new(TranspositionTable::with_mb(tt_mb)))
    }

    pub fn with_shared_tt(tt: Arc<TranspositionTable<G>>) -> Self {
        Self {
            tt,
            killers: [[None; 2]; MAX_PLY],
            history: [0; 128],
            nodes: 0,
            aborted: false,
            stopwatch: Stopwatch::start_new(),
            max_time_ms: None,
            max_nodes: None,
            use_mpc: true,
            mpc_t_override: None,
            mpc_level: 0,
            exact_solve_pass: false,
            in_ordering: false,
            in_iid: false,
            external_stop: None,
            #[cfg(not(target_arch = "wasm32"))]
            local_stops: Vec::new(),
            #[cfg(not(target_arch = "wasm32"))]
            ybwc: None,
        }
    }

    pub fn shared_tt(&self) -> Arc<TranspositionTable<G>> {
        Arc::clone(&self.tt)
    }

    pub fn with_mpc(mut self, enabled: bool) -> Self {
        self.use_mpc = enabled;
        self
    }

    pub fn set_mpc(&mut self, enabled: bool) {
        self.use_mpc = enabled;
    }

    pub fn clear_tt(&self) {
        self.tt.clear();
    }

    #[inline]
    fn cur_sel(&self) -> u8 {
        if self.exact_solve_pass && !self.use_mpc {
            SEL_EXACT
        } else {
            selectivity_level(self.use_mpc, self.mpc_t_override)
        }
    }

    #[inline]
    fn decay_history(&mut self) {
        for h in &mut self.history {
            *h >>= 2;
        }
    }

    #[inline]
    fn check_budget(&mut self, check_mask: u64) -> bool {
        if self.aborted {
            return true;
        }
        if let Some(limit) = self.max_nodes
            && self.nodes >= limit
        {
            self.aborted = true;
            return true;
        }
        if (self.nodes & check_mask) == 0 {
            if let Some(ref stop) = self.external_stop
                && stop.load(Ordering::Relaxed)
            {
                self.aborted = true;
                return true;
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                for ls in &self.local_stops {
                    if ls.load(Ordering::Relaxed) {
                        self.aborted = true;
                        return true;
                    }
                }
            }
            if let Some(limit_ms) = self.max_time_ms
                && self.stopwatch.elapsed_ms() >= limit_ms
            {
                self.aborted = true;
                if let Some(ref stop) = self.external_stop {
                    stop.store(true, Ordering::Relaxed);
                }
                return true;
            }
        }
        false
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[inline]
    fn global_stopped(&self) -> bool {
        if let Some(ref s) = self.external_stop
            && s.load(Ordering::Relaxed)
        {
            return true;
        }
        if let Some(limit_ms) = self.max_time_ms
            && self.stopwatch.elapsed_ms() >= limit_ms
        {
            if let Some(ref s) = self.external_stop {
                s.store(true, Ordering::Relaxed);
            }
            return true;
        }
        false
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[inline]
    fn any_stopped(&self) -> bool {
        if self.global_stopped() {
            return true;
        }
        #[cfg(not(target_arch = "wasm32"))]
        for ls in &self.local_stops {
            if ls.load(Ordering::Relaxed) {
                return true;
            }
        }
        false
    }

    /// Cooperative YBWC multi-threaded search sharing this engine's lock-free selectivity-stratified TT.
    /// All worker threads cooperate on the exact same narrow `[alpha, beta]` window and selectivity
    /// level, splitting only after Move #0 completes without beta cutoff.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn search_parallel<E: Evaluator<G>>(
        &mut self,
        root: &G::State,
        budget: SearchBudget,
        eval: &E,
        threads: usize,
    ) -> SearchResult<G::Action> {
        let n_threads = threads.max(1);
        if n_threads == 1 {
            return self.search(root, budget, eval);
        }

        self.tt.new_generation();
        let stop = Arc::new(AtomicBool::new(false));
        let extra_nodes = Arc::new(AtomicU64::new(0));
        let tt = Arc::clone(&self.tt);
        let pool = Arc::new(YbwcPool::new(
            n_threads,
            Arc::clone(&stop),
            budget.max_time_ms.map(|m| m as f64),
        ));

        let mut res = std::thread::scope(|s| {
            for _tid in 1..n_threads {
                let tt_c = Arc::clone(&tt);
                let stop_c = Arc::clone(&stop);
                let nodes_c = Arc::clone(&extra_nodes);
                let pool_c = Arc::clone(&pool);
                s.spawn(move || {
                    let mut worker = AlphaBetaEngine::with_shared_tt(tt_c);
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
            let r = self.search_inner(root, budget, eval, false);
            stop.store(true, Ordering::Release);
            pool.cv.notify_all();
            self.ybwc = None;
            self.external_stop = None;
            self.local_stops.clear();
            r
        });

        res.nodes += extra_nodes.load(Ordering::Relaxed);
        res
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn run_ybwc_worker<E: Evaluator<G>>(&mut self, pool: &Arc<YbwcPool<G>>, eval: &E) {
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

    #[cfg(not(target_arch = "wasm32"))]
    fn execute_split_move<E: Evaluator<G>>(
        &mut self,
        sp: &Arc<SplitPoint<G>>,
        idx: usize,
        eval: &E,
    ) {
        let (action, next) = sp.moves[idx];
        let sign = if G::current_player(&next) == sp.cur_player {
            1
        } else {
            -1
        };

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
            let (ps_raw, pex) = if sign == -1 {
                self.negamax(&next, child_d, -live_alpha - 1, -live_alpha, sp.ply + 1, eval)
            } else {
                self.negamax(&next, child_d, live_alpha, live_alpha + 1, sp.ply + 1, eval)
            };
            let ps = sign * ps_raw;
            if !self.aborted && !sp.is_cancelled() && sp.is_pv && ps > live_alpha && ps < sp.beta {
                let fresh_a = sp.alpha.load(Ordering::Acquire).max(live_alpha);
                if fresh_a < sp.beta {
                    let (fs_raw, fex) = if sign == -1 {
                        self.negamax(&next, child_d, -sp.beta, -fresh_a, sp.ply + 1, eval)
                    } else {
                        self.negamax(&next, child_d, fresh_a, sp.beta, sp.ply + 1, eval)
                    };
                    SplitValue::from_window(sign * fs_raw, fex, fresh_a, sp.beta)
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
    #[cfg(not(target_arch = "wasm32"))]
    #[allow(clippy::too_many_arguments)]
    fn run_ybwc_split<E: Evaluator<G>>(
        &mut self,
        pool: &Arc<YbwcPool<G>>,
        moves: Vec<(G::Action, G::State)>,
        cur_player: usize,
        depth: u8,
        ply: usize,
        alpha: Score,
        beta: Score,
        is_pv: bool,
        record_all: bool,
        eval: &E,
    ) -> (Score, Option<G::Action>, bool, bool, Vec<(G::Action, Score, bool)>) {
        let sp = Arc::new(SplitPoint::new(
            moves,
            cur_player,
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

    pub fn search<E: Evaluator<G>>(
        &mut self,
        root: &G::State,
        budget: SearchBudget,
        eval: &E,
    ) -> SearchResult<G::Action> {
        self.search_inner(root, budget, eval, true)
    }

    fn search_inner<E: Evaluator<G>>(
        &mut self,
        root: &G::State,
        budget: SearchBudget,
        eval: &E,
        bump_gen: bool,
    ) -> SearchResult<G::Action> {
        if bump_gen {
            self.tt.new_generation();
        }
        self.killers = [[None; 2]; MAX_PLY];
        self.decay_history();
        self.mpc_level = 0;
        self.in_ordering = false;
        self.nodes = 0;
        self.aborted = false;
        self.stopwatch = Stopwatch::start_new();
        self.max_time_ms = budget.max_time_ms.map(|m| m as f64);
        self.max_nodes = budget.max_nodes;

        let mut actions = ActionBuf::new();
        G::legal_actions(root, &mut actions);
        let root_actions: Vec<G::Action> = actions.as_slice().to_vec();
        assert!(
            !root_actions.is_empty(),
            "search called on state with no legal actions"
        );
        if !budget.analyze_all_moves && budget.max_time_ms.is_some() && root_actions.len() == 1 {
            let only = root_actions[0];
            let next = G::apply(root, only);
            let sign = if G::current_player(&next) == G::current_player(root) {
                1
            } else {
                -1
            };
            let (s, ex) = eval.evaluate_leaf(&next);
            let sc = sign * s;
            let cert = if ex {
                Certainty::Exact
            } else {
                Certainty::Heuristic
            };
            return SearchResult {
                best_action: only,
                score: sc,
                certainty: cert,
                depth: 1,
                nodes: 1,
                elapsed_ms: self.stopwatch.elapsed_ms(),
                pv: vec![only],
                move_evals: vec![MoveEval {
                    action: only,
                    score: sc,
                    certainty: cert,
                    visits: 0,
                    prior: 1.0,
                }],
            };
        }

        let mut best_action = root_actions[0];
        let mut best_score: Score = 0;
        let mut best_certainty = Certainty::Heuristic;
        let mut completed_depth: u8 = 0;
        let mut move_scores: Vec<(G::Action, Score, Certainty)> = root_actions
            .iter()
            .map(|&a| (a, 0, Certainty::Heuristic))
            .collect();

        let max_depth = budget.max_depth.unwrap_or(64);
        let horizon = eval.exact_horizon(root);
        let saved_use_mpc = self.use_mpc;
        let total_budget_ms = self.max_time_ms;

        if budget.analyze_all_moves && root_actions.len() > 1 {
            if let Some(ms) = total_budget_ms {
                self.max_time_ms = Some((ms * 0.70).max(15.0));
            }
        }

        let mut ordered = root_actions.clone();
        ordered.sort_by_key(|&a| {
            let nxt = G::apply(root, a);
            -eval.order_move_score(root, a, &nxt, 5)
        });
        let mut warm_depth: u8 = 0;
        let mut warm_sel: u8 = 0;
        if let Some(entry) = self.tt.probe(G::hash(root)) {
            if entry.has_move1
                && let Some(pos) = ordered.iter().position(|&a| a == entry.move1)
            {
                ordered.swap(0, pos);
            }
            if entry.has_move0
                && let Some(pos) = ordered.iter().position(|&a| a == entry.move0)
            {
                ordered.swap(0, pos);
            }
            if !budget.analyze_all_moves
                && entry.has_move0
                && entry.lower == entry.upper
                && root_actions.contains(&entry.move0)
            {
                best_action = entry.move0;
                best_score = entry.lower;
                completed_depth = if let Some(h) = horizon {
                    entry.depth.min(h)
                } else {
                    entry.depth
                };
                if entry.certainty == Certainty::Exact {
                    best_certainty = Certainty::Exact;
                    if let Some(slot) = move_scores.iter_mut().find(|s| s.0 == best_action) {
                        slot.1 = best_score;
                        slot.2 = Certainty::Exact;
                    }
                    let pv = self.extract_pv(root, completed_depth.max(1) as usize);
                    let move_evals = move_scores
                        .into_iter()
                        .map(|(action, score, certainty)| MoveEval {
                            action,
                            score,
                            certainty,
                            visits: 0,
                            prior: 0.0,
                        })
                        .collect();
                    return SearchResult {
                        best_action,
                        score: best_score,
                        certainty: best_certainty,
                        depth: completed_depth,
                        nodes: 1,
                        elapsed_ms: self.stopwatch.elapsed_ms(),
                        pv,
                        move_evals,
                    };
                }
                warm_depth = entry.depth;
                warm_sel = entry.selectivity;
            }
        }

        // Build optimal search schedule `(depth, mpc_enabled, t_override)`:
        //   - When exact terminal horizon `h` is reachable (`max_depth >= h`):
        //     * Midgame stops cleanly at `mid_end = h - 8` (never wastes time evaluating
        //       slow noisy heuristic leaves 2..6 plies before the exact game end!).
        //     * Jumps straight to `depth = h` with selectivity-stratified ladder
        //       (`1.10 -> 1.50 -> 2.00 -> 2.60 -> 3.30 -> Exact`), scaled to `h`!
        //   - Otherwise (midgame or fixed-depth): parity-aligned +2 steps matching target parity.
        let mut schedule: Vec<(u8, bool, Option<f32>)> = Vec::with_capacity(48);

        if let Some(h) = horizon {
            if max_depth >= h {
                if h <= 12 {
                    schedule.push((h, false, None));
                } else {
                    // Never run redundant midgame passes at `d >= h - 4` (where `fast_exact_leaf`
                    // already solves to exact terminal anyway!). For unbounded exact solves
                    // (`total_budget_ms.is_none()`), stop midgame at `(h - 8).min(18)` so the
                    // selectivity-stratified endgame ladder takes over cleanly after priming TT.
                    let mid_end = if total_budget_ms.is_none() {
                        h.saturating_sub(8).min(18)
                    } else {
                        h.saturating_sub(6)
                    };
                    if mid_end >= 2 {
                        let mut d = if mid_end <= 6 {
                            2 - (mid_end & 1)
                        } else {
                            4 + (mid_end & 1)
                        };
                        while d <= mid_end {
                            let use_m = saved_use_mpc && d >= 8;
                            schedule.push((d, use_m, if use_m { Some(1.20) } else { None }));
                            d = d.saturating_add(2);
                        }
                    }
                    // Selectivity-stratified endgame solve ladder (`sel = 0 -> 1 -> 2 -> 3 -> Exact`)
                    if let Some(t_cap) = budget.max_selectivity_t
                        && saved_use_mpc
                    {
                        for &t in &[1.20f32, 1.60, 2.20, 2.90] {
                            if t <= t_cap + 1e-4 {
                                schedule.push((h, true, Some(t)));
                            }
                        }
                        if schedule
                            .last()
                            .is_none_or(|&(d, m, t)| d != h || !m || t.unwrap_or(0.0) + 0.05 < t_cap)
                        {
                            schedule.push((h, true, Some(t_cap)));
                        }
                    } else if !saved_use_mpc || h <= 16 {
                        schedule.push((h, false, None));
                    } else if h <= 20 {
                        schedule.push((h, true, Some(1.20)));
                        schedule.push((h, false, None));
                    } else if h <= 23 {
                        schedule.push((h, true, Some(1.20)));
                        schedule.push((h, true, Some(1.60)));
                        schedule.push((h, false, None));
                    } else if h <= 26 {
                        schedule.push((h, true, Some(1.20)));
                        schedule.push((h, true, Some(1.60)));
                        schedule.push((h, true, Some(2.20)));
                        schedule.push((h, false, None));
                    } else {
                        schedule.push((h, true, Some(1.20)));
                        schedule.push((h, true, Some(1.60)));
                        schedule.push((h, true, Some(2.20)));
                        schedule.push((h, true, Some(2.90)));
                        schedule.push((h, false, None));
                    }
                }
            } else {
                // Fixed-depth midgame cap (`max_depth < h`)
                let mut d = if max_depth <= 4 {
                    1
                } else {
                    2 + (max_depth & 1)
                };
                while d <= max_depth {
                    let use_m = saved_use_mpc && d >= 8;
                    schedule.push((d, use_m, if use_m { Some(1.20) } else { None }));
                    d = if max_depth <= 4 {
                        d + 1
                    } else {
                        d.saturating_add(2)
                    };
                }
            }
        } else {
            for d in 1..=max_depth {
                schedule.push((d, saved_use_mpc, None));
            }
        }

        let cur_player = G::current_player(root);

        for (depth, pass_mpc, pass_t) in schedule {
            let is_solving = horizon.is_some_and(|h| depth >= h);
            self.use_mpc = pass_mpc;
            self.mpc_t_override = pass_t;
            self.exact_solve_pass = is_solving && !pass_mpc;
            let pass_sel = self.cur_sel();

            // Root TT warm-start: skip redundant iterations already solved in previous turn's PV!
            if !budget.analyze_all_moves
                && warm_depth > 0
                && (depth < warm_depth || (depth == warm_depth && pass_sel <= warm_sel))
            {
                continue;
            }

            // Check if TT already holds a proved exact root result
            if !budget.analyze_all_moves
                && let Some(entry) = self.tt.probe(G::hash(root))
                && entry.certainty == Certainty::Exact
                && entry.lower == entry.upper
                && entry.has_move0
                && root_actions.contains(&entry.move0)
            {
                best_action = entry.move0;
                best_score = entry.lower;
                best_certainty = Certainty::Exact;
                completed_depth = completed_depth.max(entry.depth);
                if let Some(slot) = move_scores.iter_mut().find(|s| s.0 == best_action) {
                    slot.1 = best_score;
                    slot.2 = Certainty::Exact;
                }
                break;
            }

            let max_sc = G::MAX_SCORE;
            let use_exact_mtd = self.exact_solve_pass
                && !budget.analyze_all_moves
                && completed_depth >= 6;
            let mut asp_delta: Score = if completed_depth >= 8 {
                100
            } else if completed_depth >= 4 {
                200
            } else {
                SCORE_INF
            };
            let mut mtd_lb: Score = -max_sc;
            let mut mtd_ub: Score = max_sc;
            let mut mtd_proved_best: Option<G::Action> = None;
            let mut mtd_up_step: Score = 0;
            let mut mtd_dn_step: Score = 0;
            let mut mtd_guess: Score = best_score.clamp(-max_sc + 1, max_sc);

            let (mut win_alpha, mut win_beta) = if use_exact_mtd {
                let b = mtd_guess.clamp(mtd_lb + 1, mtd_ub);
                (b - 1, b)
            } else if asp_delta >= SCORE_INF {
                (-max_sc, max_sc)
            } else {
                (
                    (best_score - asp_delta).max(-max_sc),
                    (best_score + asp_delta).min(max_sc),
                )
            };

            let mut iter_best;
            let mut iter_score;
            let mut iter_best_exact;
            let mut iter_all_exact;
            let mut first_move_done;
            let mut iter_move_scores: Vec<(G::Action, Score, Certainty)> = Vec::new();
            let iter_start_nodes = self.nodes;
            let mut asp_retries: u32 = 0;

            loop {
                self.aborted = false;
                let mut alpha = win_alpha;
                let beta = win_beta;
                #[cfg_attr(target_arch = "wasm32", allow(unused_variables))]
                let root_is_pv = beta - alpha > 1;
                iter_best = ordered[0];
                iter_score = -SCORE_INF;
                iter_best_exact = false;
                iter_all_exact = true;
                first_move_done = false;
                iter_move_scores.clear();

                // Always search Move #0 first (PVS & YBWC primary principle)
                let first_act = ordered[0];
                let first_next = G::apply(root, first_act);
                let first_sign = if G::current_player(&first_next) == cur_player {
                    1
                } else {
                    -1
                };
                let first_d = if ordered.len() == 1
                    && horizon.is_some()
                    && eval.exact_horizon(&first_next) == horizon
                {
                    depth
                } else {
                    depth - 1
                };
                let (s0, ex0) = if first_sign == -1 {
                    self.negamax(&first_next, first_d, -beta, -alpha, 1, eval)
                } else {
                    self.negamax(&first_next, first_d, alpha, beta, 1, eval)
                };
                if self.aborted {
                    break;
                }
                let sc0 = first_sign * s0;
                first_move_done = true;
                iter_move_scores.push((
                    first_act,
                    sc0,
                    if ex0 {
                        Certainty::Exact
                    } else {
                        Certainty::Heuristic
                    },
                ));
                if !ex0 {
                    iter_all_exact = false;
                }
                iter_score = sc0;
                iter_best = first_act;
                iter_best_exact = ex0;
                if sc0 > alpha {
                    alpha = sc0;
                }

                // Remaining root moves: cooperative YBWC split when parallel & deep!
                if alpha < beta && ordered.len() > 1 {
                    #[cfg(not(target_arch = "wasm32"))]
                    let used_ybwc = if depth >= YBWC_MIN_DEPTH
                        && ordered.len() >= 3
                        && let Some(pool) = self.ybwc.clone()
                        && pool.can_split()
                    {
                        let rem_moves: Vec<(G::Action, G::State)> = ordered[1..]
                            .iter()
                            .map(|&a| (a, G::apply(root, a)))
                            .collect();
                        let (sp_best_sc, sp_best_act, sp_best_ex, sp_all_ex, sp_recs) = self.run_ybwc_split(
                            &pool,
                            rem_moves,
                            cur_player,
                            depth,
                            0,
                            alpha,
                            beta,
                            root_is_pv,
                            true,
                            eval,
                        );
                        for (a, sc, ex) in sp_recs {
                            iter_move_scores.push((
                                a,
                                sc,
                                if ex {
                                    Certainty::Exact
                                } else {
                                    Certainty::Heuristic
                                },
                            ));
                        }
                        if !self.aborted && !self.global_stopped() {
                            if !sp_all_ex {
                                iter_all_exact = false;
                            }
                            if let Some(a) = sp_best_act
                                && sp_best_sc > iter_score
                            {
                                iter_score = sp_best_sc;
                                iter_best = a;
                                iter_best_exact = sp_best_ex;
                            }
                        } else {
                            // Even on timeout, keep a newly discovered refutation if strictly > alpha!
                            if let Some(a) = sp_best_act
                                && sp_best_sc > iter_score
                                && sp_best_sc > win_alpha
                            {
                                iter_score = sp_best_sc;
                                iter_best = a;
                                iter_best_exact = sp_best_ex;
                            }
                            self.aborted = true;
                        }
                        true
                    } else {
                        false
                    };
                    #[cfg(target_arch = "wasm32")]
                    let used_ybwc = false;

                    if !used_ybwc {
                        for &action in &ordered[1..] {
                            let next = G::apply(root, action);
                            let sign = if G::current_player(&next) == cur_player {
                                1
                            } else {
                                -1
                            };
                            let (probe_s, probe_ex) = if sign == -1 {
                                self.negamax(&next, depth - 1, -alpha - 1, -alpha, 1, eval)
                            } else {
                                self.negamax(&next, depth - 1, alpha, alpha + 1, 1, eval)
                            };
                            let ps = sign * probe_s;
                            let (score, child_exact) = if !self.aborted && ps > alpha {
                                let (full_s, full_ex) = if sign == -1 {
                                    self.negamax(&next, depth - 1, -beta, -alpha, 1, eval)
                                } else {
                                    self.negamax(&next, depth - 1, alpha, beta, 1, eval)
                                };
                                (sign * full_s, full_ex)
                            } else {
                                (ps, probe_ex)
                            };
                            if self.aborted {
                                break;
                            }
                            iter_move_scores.push((
                                action,
                                score,
                                if child_exact {
                                    Certainty::Exact
                                } else {
                                    Certainty::Heuristic
                                },
                            ));
                            if !child_exact {
                                iter_all_exact = false;
                            }
                            if score > iter_score {
                                iter_score = score;
                                iter_best = action;
                                iter_best_exact = child_exact;
                            }
                            if score > alpha {
                                alpha = score;
                            }
                            if alpha >= beta {
                                break;
                            }
                        }
                    }
                }

                if self.aborted {
                    break;
                }

                if use_exact_mtd {
                    // Fail-soft exact zero-window convergence (`MTD(f)`):
                    // every probe runs strictly with `beta == alpha + 1` (100% pure NWS!).
                    // An exact lower needs its witness; an exact upper must cover every move.
                    // Do not promote an incomplete or heuristic probe into a theorem.
                    if (iter_score >= win_beta && !iter_best_exact)
                        || (iter_score < win_beta && !iter_all_exact)
                    {
                        self.aborted = true;
                        break;
                    }
                    let mut cur_beta = win_beta;
                    if iter_score >= cur_beta {
                        // Proved exact lower bound `>= iter_score` via `iter_best`!
                        let new_lb = iter_score.clamp(cur_beta, mtd_ub);
                        let jumped = new_lb > cur_beta;
                        mtd_lb = mtd_lb.max(new_lb);
                        mtd_proved_best = Some(iter_best);
                        if let Some(pos) = ordered.iter().position(|&a| a == iter_best) {
                            ordered.swap(0, pos);
                        }
                        if mtd_lb >= mtd_ub {
                            iter_score = mtd_lb;
                            iter_best = mtd_proved_best.unwrap_or(iter_best);
                            iter_best_exact = true;
                            iter_all_exact = true;
                            break;
                        }
                        if jumped || mtd_up_step == 0 {
                            mtd_up_step = 1;
                        } else {
                            let jump = (max_sc / 32).max(2);
                            mtd_up_step = if mtd_up_step < jump {
                                jump
                            } else {
                                (mtd_up_step.saturating_mul(2)).min(max_sc)
                            };
                        }
                        let next_b = if mtd_up_step == 1 || mtd_ub - mtd_lb <= mtd_up_step {
                            mtd_lb + 1
                        } else {
                            (mtd_lb + mtd_up_step).min((mtd_lb + mtd_ub + 1) / 2)
                        };
                        cur_beta = next_b.clamp(mtd_lb + 1, mtd_ub);
                    } else {
                        // Proved exact upper bound `<= iter_score <= win_alpha` across all root moves!
                        let new_ub = iter_score.clamp(mtd_lb, win_alpha);
                        let jumped = new_ub < win_alpha;
                        mtd_ub = mtd_ub.min(new_ub);
                        if mtd_lb >= mtd_ub {
                            iter_score = mtd_ub;
                            iter_best = mtd_proved_best.unwrap_or(iter_best);
                            iter_best_exact = true;
                            iter_all_exact = true;
                            break;
                        }
                        if jumped || mtd_dn_step == 0 {
                            mtd_dn_step = 1;
                        } else {
                            let jump = (max_sc / 32).max(2);
                            mtd_dn_step = if mtd_dn_step < jump {
                                jump
                            } else {
                                (mtd_dn_step.saturating_mul(2)).min(max_sc)
                            };
                        }
                        let next_b = if mtd_dn_step == 1 || mtd_ub - mtd_lb <= mtd_dn_step {
                            mtd_ub
                        } else {
                            (mtd_ub - mtd_dn_step + 1).max((mtd_lb + mtd_ub + 1) / 2)
                        };
                        cur_beta = next_b.clamp(mtd_lb + 1, mtd_ub);
                    }
                    mtd_guess = cur_beta;
                    win_alpha = cur_beta - 1;
                    win_beta = cur_beta;
                    continue;
                }

                // One-sided aspiration widening clamped strictly to `[-G::MAX_SCORE, +G::MAX_SCORE]`
                if iter_score <= win_alpha && win_alpha > -max_sc {
                    asp_retries += 1;
                    asp_delta = asp_delta.saturating_mul(2);
                    if asp_retries >= 3 || asp_delta > 1600 {
                        win_alpha = -max_sc;
                        win_beta = max_sc;
                    } else {
                        win_beta = (win_alpha + 100).min(win_beta);
                        win_alpha = (win_alpha - asp_delta).max(-max_sc);
                    }
                    continue;
                }
                if iter_score >= win_beta && win_beta < max_sc {
                    asp_retries += 1;
                    asp_delta = asp_delta.saturating_mul(2);
                    if asp_retries >= 3 || asp_delta > 1600 {
                        win_alpha = -max_sc;
                        win_beta = max_sc;
                    } else {
                        win_alpha = (win_beta - 100).max(win_alpha);
                        win_beta = (win_beta + asp_delta).min(max_sc);
                    }
                    if let Some(pos) = ordered.iter().position(|&a| a == iter_best) {
                        ordered.swap(0, pos);
                    }
                    continue;
                }
                break;
            }

            if self.aborted {
                if completed_depth == 0 && !iter_move_scores.is_empty() {
                    best_action = iter_best;
                    best_score = iter_score;
                    move_scores = iter_move_scores;
                    completed_depth = 1;
                } else if first_move_done
                    && iter_best != best_action
                    && iter_score > win_alpha
                {
                    // Preserve a strictly proved deeper PV refutation instead of throwing it away!
                    best_action = iter_best;
                    best_score = iter_score;
                }
                break;
            }

            best_action = iter_best;
            best_score = iter_score;
            completed_depth = if let Some(h) = horizon {
                depth.min(h)
            } else {
                depth
            };
            let proved_exact = iter_all_exact || (iter_score >= max_sc && iter_best_exact);
            best_certainty = if proved_exact {
                Certainty::Exact
            } else {
                Certainty::Heuristic
            };
            move_scores = iter_move_scores;

            let iter_cost = self.nodes.saturating_sub(iter_start_nodes).max(1).ilog2() as u8;
            self.tt.store(
                G::hash(root),
                Some(best_action),
                best_score,
                depth,
                Bound::Exact,
                best_certainty,
                pass_sel,
                iter_cost,
            );

            ordered.sort_by_key(|&a| {
                if a == best_action {
                    i32::MIN
                } else {
                    move_scores
                        .iter()
                        .find(|x| x.0 == a)
                        .map(|x| -x.1)
                        .unwrap_or(0)
                }
            });

            if best_certainty == Certainty::Exact {
                break;
            }
        }
        self.use_mpc = saved_use_mpc;
        self.mpc_t_override = None;
        self.exact_solve_pass = false;

        // Full-width per-move budget-sliced iterative deepening for UI Multi-PV heatmap
        if budget.analyze_all_moves && root_actions.len() > 1 {
            let non_pv_count = move_scores.len().saturating_sub(1).max(1) as f64;
            let cap_depth = if best_certainty == Certainty::Exact {
                completed_depth
            } else {
                completed_depth.max(2)
            };

            let mut done_non_pv = 0usize;
            for slot in &mut move_scores {
                if slot.0 == best_action {
                    continue;
                }
                let rem_moves = (non_pv_count as usize).saturating_sub(done_non_pv).max(1) as f64;
                done_non_pv += 1;
                let now_ms = self.stopwatch.elapsed_ms();
                let per_move_deadline = total_budget_ms.map(|tot| {
                    let rem = (tot - now_ms).max(8.0);
                    now_ms + (rem / rem_moves).max(8.0)
                });
                self.max_time_ms = per_move_deadline;

                let next = G::apply(root, slot.0);
                let sign = if G::current_player(&next) == cur_player {
                    1
                } else {
                    -1
                };

                let mut last_score = slot.1;
                let mut last_cert = Certainty::Heuristic;
                for d in 1..=cap_depth {
                    self.aborted = false;
                    let (s, ex) = self.negamax(
                        &next,
                        d.saturating_sub(1),
                        -SCORE_INF,
                        SCORE_INF,
                        1,
                        eval,
                    );
                    if self.aborted {
                        break;
                    }
                    last_score = sign * s;
                    last_cert = if ex {
                        Certainty::Exact
                    } else {
                        Certainty::Heuristic
                    };
                    if ex {
                        break;
                    }
                }
                slot.1 = last_score;
                slot.2 = last_cert;
            }
        }

        move_scores.sort_by(|a, b| b.1.cmp(&a.1));
        let pv = self.extract_pv(root, completed_depth.max(1) as usize);

        let move_evals = move_scores
            .into_iter()
            .map(|(action, score, certainty)| MoveEval {
                action,
                score,
                certainty,
                visits: 0,
                prior: 0.0,
            })
            .collect();

        SearchResult {
            best_action,
            score: best_score,
            certainty: best_certainty,
            depth: completed_depth,
            nodes: self.nodes,
            elapsed_ms: self.stopwatch.elapsed_ms(),
            pv,
            move_evals,
        }
    }

    fn negamax<E: Evaluator<G>>(
        &mut self,
        state: &G::State,
        mut depth: u8,
        mut alpha: Score,
        mut beta: Score,
        ply: usize,
        eval: &E,
    ) -> (Score, bool) {
        self.nodes += 1;
        if self.check_budget(eval.budget_check_mask()) {
            return (0, false);
        }

        // 0. Fast fused leaf evaluation at depth 0
        if depth == 0 {
            return eval.evaluate_leaf(state);
        }

        // 1. Exact terminal check
        if let Some(term) = G::terminal(state) {
            return (term, true);
        }

        // 2. Optional chance node (dead-code eliminated when G::HAS_CHANCE == false)
        if G::HAS_CHANCE && G::is_chance(state) {
            return self.expectimax_chance(state, depth, ply, eval);
        }

        // 2b. Endgame PV Extension: solve PV branches directly to terminal when close to horizon!
        let is_pv = beta - alpha > 1;
        if is_pv
            && !self.in_ordering
            && !self.in_iid
            && depth >= 10
            && let Some(h) = eval.exact_horizon(state)
            && h > depth
            && h <= depth.saturating_add(4).min(18)
        {
            depth = h;
        }

        // 3. Specialized fast exact leaf / endgame micro-solver (e.g. bitboard Global-TT endgame!)
        #[cfg(not(target_arch = "wasm32"))]
        let can_split = !self.in_ordering && self.ybwc.as_ref().is_some_and(|p| p.can_split());
        #[cfg(target_arch = "wasm32")]
        let can_split = false;
        let check_mask = eval.budget_check_mask();
        let mut leaf_nodes = self.nodes;
        let mut leaf_aborted = false;
        let leaf_res = {
            let max_nodes = self.max_nodes;
            let max_time_ms = self.max_time_ms;
            let stopwatch = &self.stopwatch;
            let ext_stop = self.external_stop.as_deref();
            #[cfg(not(target_arch = "wasm32"))]
            let local_stops = &self.local_stops;
            let mut next_stop_check = leaf_nodes.saturating_add(check_mask + 1);
            let mut should_stop = |n: u64| -> bool {
                if let Some(lim) = max_nodes
                    && n >= lim
                {
                    return true;
                }
                if n >= next_stop_check {
                    next_stop_check = n.saturating_add(check_mask + 1);
                    if let Some(st) = ext_stop
                        && st.load(Ordering::Relaxed)
                    {
                        return true;
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    for ls in local_stops {
                        if ls.load(Ordering::Relaxed) {
                            return true;
                        }
                    }
                    if let Some(lim_ms) = max_time_ms
                        && stopwatch.elapsed_ms() >= lim_ms
                    {
                        if let Some(st) = ext_stop {
                            st.store(true, Ordering::Relaxed);
                        }
                        return true;
                    }
                }
                false
            };
            eval.fast_exact_leaf(
                state,
                depth,
                alpha,
                beta,
                &self.tt,
                can_split,
                &mut leaf_nodes,
                &mut leaf_aborted,
                &mut should_stop,
            )
        };
        self.nodes = leaf_nodes;
        if leaf_aborted {
            self.aborted = true;
            return (0, false);
        }
        if let Some(exact_score) = leaf_res {
            return (exact_score, true);
        }

        // 4. Optional fast shallow heuristic leaf solver (depth 1..2 incremental SIMD eval)
        if depth <= 2 {
            if self.in_ordering
                && let Some(res) = eval.fast_order_shallow(state, depth, alpha, beta, &mut self.nodes)
            {
                return res;
            }
            if let Some(res) = eval.fast_shallow_leaf(state, depth, alpha, beta, &mut self.nodes) {
                return res;
            }
        }

        // 5. Window-gated sound symmetric exact bounds (e.g. Othello stability bounds)
        if depth >= 3
            && let Some((lb, ub)) = eval.exact_bounds(state, alpha, beta)
        {
            if ub <= alpha {
                return (ub, true);
            }
            if lb >= beta {
                return (lb, true);
            }
            if lb > alpha {
                alpha = lb;
            }
            if ub < beta {
                beta = ub;
            }
            if alpha >= beta {
                return (alpha, true);
            }
        }

        let key = G::hash(state);
        let cur_sel = self.cur_sel();
        let mut tt_move0: Option<G::Action> = None;
        let mut tt_move1: Option<G::Action> = None;

        // 6. Selectivity-stratified 4-way Dual-Bound Lock-Free TT probe (skip at depth == 1)
        //    PV purity invariant (matches Edax PVS_midgame): PV nodes ONLY cut off on 100%-proved
        //    `Certainty::Exact` entries; heuristic/MPC entries supply `(tt_move0, tt_move1)` ONLY!
        if depth >= 2 {
            self.tt.prefetch(key);
            if let Some(entry) = self.tt.probe(key) {
                if entry.has_move0 {
                    tt_move0 = Some(entry.move0);
                }
                if entry.has_move1 {
                    tt_move1 = Some(entry.move1);
                }
                let is_exact = entry.certainty == Certainty::Exact;
                let usable = is_exact
                    || (cur_sel != SEL_EXACT && !is_pv && entry.depth >= depth && entry.selectivity >= cur_sel);
                if usable {
                    if entry.lower >= beta {
                        return (entry.lower, is_exact);
                    }
                    if entry.upper <= alpha {
                        return (entry.upper, is_exact);
                    }
                    if entry.lower == entry.upper {
                        return (entry.lower, is_exact);
                    }
                    if entry.lower > alpha {
                        alpha = entry.lower;
                    }
                    if entry.upper < beta {
                        beta = entry.upper;
                    }
                    if alpha >= beta {
                        return (alpha, is_exact);
                    }
                }
            }
        }
        // Record `orig_alpha` AFTER TT bound tightening so a fail-low against a TT-raised `alpha`
        // is stored strictly as `Bound::Upper` (never misclassified as `Bound::Exact` with a
        // non-witness move!).
        let orig_alpha = alpha;

        // 6b. PV Internal Iterative Deepening (IID): if a deep PV node misses TT (`tt_move0.is_none()`),
        //     run a fast reduced-depth search WITH MPC (`sel=0`) AND YBWC ENABLED (matches Edax `PVS_midgame`!).
        //     CRITICAL: NEVER set `in_ordering = true` here — that would disable MPC & all 11 worker threads!
        if is_pv
            && depth >= 6
            && tt_move0.is_none()
            && !self.in_ordering
            && !self.in_iid
        {
            let iid_d = if eval.exact_horizon(state).is_some_and(|h| depth >= h) {
                depth.saturating_sub(8)
            } else {
                depth.saturating_sub(2)
            };
            if iid_d >= 3 {
                let saved_mpc = self.use_mpc;
                let saved_t = self.mpc_t_override;
                let saved_ex = self.exact_solve_pass;
                self.in_iid = true;
                if saved_ex {
                    self.use_mpc = true;
                    self.exact_solve_pass = false;
                }
                if self.use_mpc {
                    self.mpc_t_override = Some(1.10);
                }
                let _ = self.negamax(state, iid_d, -G::MAX_SCORE, G::MAX_SCORE, ply, eval);
                self.use_mpc = saved_mpc;
                self.mpc_t_override = saved_t;
                self.exact_solve_pass = saved_ex;
                self.in_iid = false;
                if self.aborted {
                    return (0, false);
                }
                if let Some(entry) = self.tt.probe(key) {
                    if entry.has_move0 {
                        tt_move0 = Some(entry.move0);
                    }
                    if entry.has_move1 {
                        tt_move1 = Some(entry.move1);
                    }
                }
            }
        }

        // 7. Non-PV Bayesian pre-gated Multi-ProbCut (matches Edax `search_probcut` invariants!):
        //    - Strictly `mpc_level < 2` (never chain 3 noisy cuts!)
        //    - NEVER store MPC cutoffs into the TT (zero false-bound poisoning of Dual-Bound TT or PV!)
        //    - Exact Bayesian pre-gate `0.5 * t * (sigma(d, 0) + sigma(d, sd))`
        if self.use_mpc
            && !is_pv
            && !self.in_ordering
            && self.mpc_level < 2
            && depth >= 4
            && beta < G::MAX_SCORE
            && alpha > -G::MAX_SCORE
            && let Some(mpc) = eval.mpc_params(G::ply(state), depth)
        {
            let t_sig = self.mpc_t_override.unwrap_or(mpc.t_sigma);
            if mpc.shallow_depth == 0 {
                let static_v = eval.evaluate(state);
                let bound_hi =
                    ((t_sig * mpc.sigma + (beta as f32) - mpc.b) / mpc.a).ceil() as Score;
                if bound_hi < G::MAX_SCORE && static_v >= bound_hi {
                    return (beta, false);
                }
                let bound_lo =
                    ((-t_sig * mpc.sigma + (alpha as f32) - mpc.b) / mpc.a).floor() as Score;
                if bound_lo > -G::MAX_SCORE && static_v <= bound_lo {
                    return (alpha, false);
                }
            } else {
                let (pre_v, slack) = eval.evaluate_mpc_pregate(state);
                let sig0 = (320.0 + 18.0 * depth as f32).max(mpc.sigma);
                let eval_err: Score = ((t_sig * 0.5 * (sig0 + mpc.sigma)).max(150.0) as Score)
                    .saturating_add(slack);
                if pre_v >= beta.saturating_sub(eval_err) {
                    let bound_hi =
                        ((t_sig * mpc.sigma + (beta as f32) - mpc.b) / mpc.a).ceil() as Score;
                    if bound_hi < G::MAX_SCORE {
                        self.mpc_level += 1;
                        let (s, _) =
                            self.negamax(state, mpc.shallow_depth, bound_hi - 1, bound_hi, ply, eval);
                        self.mpc_level -= 1;
                        if !self.aborted && s >= bound_hi {
                            return (beta, false);
                        }
                    }
                }
                if pre_v <= alpha.saturating_add(eval_err) {
                    let bound_lo =
                        ((-t_sig * mpc.sigma + (alpha as f32) - mpc.b) / mpc.a).floor() as Score;
                    if bound_lo > -G::MAX_SCORE {
                        self.mpc_level += 1;
                        let (s, _) =
                            self.negamax(state, mpc.shallow_depth, bound_lo, bound_lo + 1, ply, eval);
                        self.mpc_level -= 1;
                        if !self.aborted && s <= bound_lo {
                            return (alpha, false);
                        }
                    }
                }
            }
        }

        // 8. Generate legal actions
        let mut actions = ActionBuf::new();
        G::legal_actions(state, &mut actions);
        let slice = actions.as_mut_slice();
        let mut n_acts = slice.len();
        if n_acts == 0 {
            return (eval.evaluate(state), false);
        }

        // Pass move preservation: if there is a single legal action that does NOT advance `ply`
        // (e.g. Othello Pass), do NOT decrement `depth`! Keeps `depth >= empties` exact invariant!
        if n_acts == 1 {
            let only = slice[0];
            let next = G::apply(state, only);
            if G::ply(&next) == G::ply(state) && ply + 1 < MAX_PLY {
                let sign = if G::current_player(&next) == G::current_player(state) {
                    1
                } else {
                    -1
                };
                let (s, ex) = if sign == -1 {
                    self.negamax(&next, depth, -beta, -alpha, ply + 1, eval)
                } else {
                    self.negamax(&next, depth, alpha, beta, ply + 1, eval)
                };
                if self.aborted {
                    return (0, false);
                }
                return (sign * s, ex);
            }
        }

        let start_nodes = self.nodes;
        let cur_player = G::current_player(state);
        let k0 = if ply < MAX_PLY { self.killers[ply][0] } else { None };
        let k1 = if ply < MAX_PLY { self.killers[ply][1] } else { None };

        let mut best_action = slice[0];
        let mut best_score = -SCORE_INF;
        let mut all_exact = true;
        let mut start_idx = 0usize;

        let is_endgame_solve = eval
            .exact_horizon(state)
            .is_some_and(|h| depth >= h);
        let req_child_d = depth - 1;

        // Pre-apply children & run zero-node Enhanced Transposition Cutoff (ETC) BEFORE diving
        // into `tt_move0` on deep exact endgames (`depth >= 13`):
        //   1. Any child already in TT with score >= beta yields an instant 0-node beta cutoff.
        //   2. On NWS (`!is_pv`), any child already proven <= alpha in TT is soundly pruned before
        //      ordering/recursion (updating fail-soft `best_score` and `all_exact`).
        let mut nexts = [std::mem::MaybeUninit::<G::State>::uninit(); 65];
        let mut etc_entries = [std::mem::MaybeUninit::<Option<crate::tt::TtEntry<G::Action>>>::uninit(); 65];
        let pre_etc = is_endgame_solve && depth >= 13 && n_acts > 1 && n_acts <= 65;
        if pre_etc {
            let mut hashes = [0u64; 65];
            for i in 0..n_acts {
                let nxt = G::apply(state, slice[i]);
                let h = G::hash(&nxt);
                self.tt.prefetch(h);
                nexts[i].write(nxt);
                hashes[i] = h;
            }
            let mut live = 0usize;
            for i in 0..n_acts {
                let a = slice[i];
                let nxt = unsafe { nexts[i].assume_init() };
                let mut ce_opt = self.tt.probe(hashes[i]);
                if let Some(ce) = ce_opt {
                    let same_player = G::current_player(&nxt) == cur_player;
                    let usable = ce.certainty == Certainty::Exact
                        || (cur_sel != SEL_EXACT && ce.depth >= req_child_d && ce.selectivity >= cur_sel);
                    if usable {
                        if !same_player {
                            if ce.upper < SCORE_INF && -ce.upper >= beta {
                                let is_ex = ce.certainty == Certainty::Exact;
                                let cost = self.nodes.saturating_sub(start_nodes).max(1).ilog2() as u8;
                                self.tt.store(
                                    key,
                                    Some(a),
                                    -ce.upper,
                                    depth,
                                    Bound::Lower,
                                    ce.certainty,
                                    cur_sel,
                                    cost,
                                );
                                return (-ce.upper, is_ex);
                            }
                            if !is_pv && ce.lower > -SCORE_INF && -ce.lower <= alpha {
                                let child_ub = -ce.lower;
                                if child_ub > best_score {
                                    best_score = child_ub;
                                    best_action = a;
                                }
                                if ce.certainty != Certainty::Exact {
                                    all_exact = false;
                                }
                                continue;
                            }
                        } else {
                            if ce.lower > -SCORE_INF && ce.lower >= beta {
                                let is_ex = ce.certainty == Certainty::Exact;
                                let cost = self.nodes.saturating_sub(start_nodes).max(1).ilog2() as u8;
                                self.tt.store(
                                    key,
                                    Some(a),
                                    ce.lower,
                                    depth,
                                    Bound::Lower,
                                    ce.certainty,
                                    cur_sel,
                                    cost,
                                );
                                return (ce.lower, is_ex);
                            }
                            if !is_pv && ce.upper < SCORE_INF && ce.upper <= alpha {
                                if ce.upper > best_score {
                                    best_score = ce.upper;
                                    best_action = a;
                                }
                                if ce.certainty != Certainty::Exact {
                                    all_exact = false;
                                }
                                continue;
                            }
                        }
                    }
                    ce_opt = Some(ce);
                }
                slice[live] = a;
                nexts[live].write(nxt);
                etc_entries[live].write(ce_opt);
                live += 1;
            }
            n_acts = live;
            if n_acts == 0 {
                let cert = if all_exact {
                    Certainty::Exact
                } else {
                    Certainty::Heuristic
                };
                let cost = self.nodes.saturating_sub(start_nodes).max(1).ilog2() as u8;
                self.tt
                    .store(key, None, best_score, depth, Bound::Upper, cert, cur_sel, cost);
                return (best_score, all_exact);
            }
        }

        // Fast path: if `tt_move0` is legal at `depth >= 4`, search it FIRST before full ordering/eval
        if depth >= 4
            && n_acts > 1
            && let Some(tm) = tt_move0
            && let Some(pos) = slice[..n_acts].iter().position(|&a| a == tm)
        {
            slice.swap(0, pos);
            if pre_etc {
                nexts.swap(0, pos);
                etc_entries.swap(0, pos);
            }
            let next0 = if pre_etc {
                unsafe { nexts[0].assume_init() }
            } else {
                G::apply(state, tm)
            };
            let sign0 = if G::current_player(&next0) == cur_player {
                1
            } else {
                -1
            };
            let (s0, ex0) = if sign0 == -1 {
                self.negamax(&next0, depth - 1, -beta, -alpha, ply + 1, eval)
            } else {
                self.negamax(&next0, depth - 1, alpha, beta, ply + 1, eval)
            };
            if self.aborted {
                return (0, false);
            }
            let sc0 = sign0 * s0;
            // ETC may already have bounded siblings above this fail-low.
            // The parent upper is the maximum across *all* moves, pruned and searched.
            if sc0 > best_score {
                best_score = sc0;
                best_action = tm;
            }
            if sc0 >= beta {
                if ply < MAX_PLY && self.killers[ply][0] != Some(tm) {
                    self.killers[ply][1] = self.killers[ply][0];
                    self.killers[ply][0] = Some(tm);
                }
                let code = (G::encode_action(tm) as usize) & 127;
                self.history[code] =
                    (self.history[code] + (depth as i32) * (depth as i32)).min(2_000_000);
                let cert = if ex0 {
                    Certainty::Exact
                } else {
                    Certainty::Heuristic
                };
                let cost = self.nodes.saturating_sub(start_nodes).max(1).ilog2() as u8;
                self.tt.store(
                    key,
                    Some(tm),
                    best_score,
                    depth,
                    Bound::Lower,
                    cert,
                    cur_sel,
                    cost,
                );
                return (best_score, ex0);
            }
            if !ex0 {
                all_exact = false;
            }
            if sc0 > alpha {
                alpha = sc0;
            }
            start_idx = 1;
        }

        // Shallow path (`depth < 4`): lazy partial selection sort, zero eager `G::apply`
        if depth < 4 || n_acts <= 1 || n_acts > 65 {
            let mut scores = [0i32; 65];
            let can_score = n_acts > 1 && n_acts <= 65;
            if can_score {
                for i in start_idx..n_acts {
                    let a = slice[i];
                    let code = (G::encode_action(a) as usize) & 127;
                    scores[i] = if Some(a) == tt_move0 {
                        10_000_000
                    } else if Some(a) == tt_move1 {
                        8_000_000
                    } else if Some(a) == k0 {
                        5_000_000
                    } else if Some(a) == k1 {
                        4_000_000
                    } else {
                        eval.move_order_hint(state, a) + (self.history[code] >> 3)
                    };
                }
            }

            for idx in start_idx..n_acts {
                if can_score {
                    let mut best_i = idx;
                    let mut best_s = scores[idx];
                    for j in (idx + 1)..n_acts {
                        if scores[j] > best_s {
                            best_s = scores[j];
                            best_i = j;
                        }
                    }
                    if best_i != idx {
                        slice.swap(idx, best_i);
                        scores.swap(idx, best_i);
                    }
                }
                let action = slice[idx];
                let next = G::apply(state, action);
                let sign = if G::current_player(&next) == cur_player {
                    1
                } else {
                    -1
                };
                // A forced pass does not shrink the exact horizon (`empties`); preserve `depth`
                // so `depth >= exact_horizon(state)` stays invariant across arbitrary pass chains!
                let child_d = if n_acts == 1
                    && ply + 4 < MAX_PLY
                    && eval.exact_horizon(state).is_some()
                    && eval.exact_horizon(&next) == eval.exact_horizon(state)
                {
                    depth
                } else {
                    depth - 1
                };

                let (score, child_exact) = if idx == 0 {
                    let (s, ex) = if sign == -1 {
                        self.negamax(&next, child_d, -beta, -alpha, ply + 1, eval)
                    } else {
                        self.negamax(&next, child_d, alpha, beta, ply + 1, eval)
                    };
                    (sign * s, ex)
                } else {
                    let (ps_raw, pex) = if sign == -1 {
                        self.negamax(&next, child_d, -alpha - 1, -alpha, ply + 1, eval)
                    } else {
                        self.negamax(&next, child_d, alpha, alpha + 1, ply + 1, eval)
                    };
                    let ps = sign * ps_raw;
                    if !self.aborted && ps > alpha && ps < beta {
                        let (fs_raw, fex) = if sign == -1 {
                            self.negamax(&next, child_d, -beta, -alpha, ply + 1, eval)
                        } else {
                            self.negamax(&next, child_d, alpha, beta, ply + 1, eval)
                        };
                        (sign * fs_raw, fex)
                    } else {
                        (ps, pex)
                    }
                };

                if self.aborted {
                    return (0, false);
                }

                if score > best_score {
                    best_score = score;
                    best_action = action;
                }
                if score >= beta {
                    if ply < MAX_PLY && self.killers[ply][0] != Some(action) {
                        self.killers[ply][1] = self.killers[ply][0];
                        self.killers[ply][0] = Some(action);
                    }
                    let code = (G::encode_action(action) as usize) & 127;
                    self.history[code] =
                        (self.history[code] + (depth as i32) * (depth as i32)).min(2_000_000);
                    if depth >= 2 {
                        let cert = if child_exact {
                            Certainty::Exact
                        } else {
                            Certainty::Heuristic
                        };
                        let cost = self.nodes.saturating_sub(start_nodes).max(1).ilog2() as u8;
                        self.tt.store(
                            key,
                            Some(action),
                            best_score,
                            depth,
                            Bound::Lower,
                            cert,
                            cur_sel,
                            cost,
                        );
                    }
                    return (best_score, child_exact);
                }
                if !child_exact {
                    all_exact = false;
                }
                if score > alpha {
                    alpha = score;
                }
            }

            if depth >= 2 {
                let bound = if best_score <= orig_alpha {
                    Bound::Upper
                } else {
                    Bound::Exact
                };
                let cert = if all_exact {
                    Certainty::Exact
                } else {
                    Certainty::Heuristic
                };
                let cost = self.nodes.saturating_sub(start_nodes).max(1).ilog2() as u8;
                let store_mv = if bound == Bound::Upper {
                    None
                } else {
                    Some(best_action)
                };
                self.tt
                    .store(key, store_mv, best_score, depth, bound, cert, cur_sel, cost);
            }
            return (best_score, all_exact);
        }

        // Deep path (`depth >= 4`): Selectivity-safe ETC + optimal p_i / c_i proof-tree ordering
        let use_shallow_sort = !self.in_ordering
            && (n_acts - start_idx) >= 2
            && if is_endgame_solve {
                depth >= 18
            } else {
                depth >= 13
            };
        let sort_d: u8 = if is_endgame_solve {
            if depth >= 29 {
                4
            } else if depth >= 23 {
                2
            } else {
                1
            }
        } else if depth >= 18 {
            2
        } else {
            1
        };

        let mut scores = [0i32; 65];
        for i in start_idx..n_acts {
            let a = slice[i];
            let nxt = if pre_etc {
                unsafe { nexts[i].assume_init() }
            } else {
                let n = G::apply(state, a);
                nexts[i].write(n);
                n
            };

            let mut tt_child_bonus: i32 = 0;
            let mut tt_endgame_tier: i32 = 0;
            let probe_ce = if pre_etc {
                unsafe { etc_entries[i].assume_init() }
            } else {
                self.tt.probe(G::hash(&nxt))
            };
            if let Some(ce) = probe_ce {
                let same_player = G::current_player(&nxt) == cur_player;
                let usable = ce.certainty == Certainty::Exact
                    || (cur_sel != SEL_EXACT && ce.depth >= req_child_d && ce.selectivity >= cur_sel);
                if !pre_etc && usable {
                    if !same_player {
                        if ce.upper < SCORE_INF && -ce.upper >= beta {
                            let is_ex = ce.certainty == Certainty::Exact;
                            let cost = self.nodes.saturating_sub(start_nodes).max(1).ilog2() as u8;
                            self.tt.store(
                                key,
                                Some(a),
                                -ce.upper,
                                depth,
                                Bound::Lower,
                                ce.certainty,
                                cur_sel,
                                cost,
                            );
                            return (-ce.upper, is_ex);
                        }
                    } else if ce.lower > -SCORE_INF && ce.lower >= beta {
                        let is_ex = ce.certainty == Certainty::Exact;
                        let cost = self.nodes.saturating_sub(start_nodes).max(1).ilog2() as u8;
                        self.tt.store(
                            key,
                            Some(a),
                            ce.lower,
                            depth,
                            Bound::Lower,
                            ce.certainty,
                            cur_sel,
                            cost,
                        );
                        return (ce.lower, is_ex);
                    }
                }
                // Proof-tree `p_i / c_i` tiering from TT child bounds:
                // Prefer CHEAPER predicted cutoffs (smaller `ce.cost`) and higher score margins!
                let pred_cut = (!same_player && ce.upper < SCORE_INF && -ce.upper >= beta)
                    || (same_player && ce.lower > -SCORE_INF && ce.lower >= beta);
                let pred_fail_low = (!same_player && ce.lower > -SCORE_INF && -ce.lower < beta)
                    || (same_player && ce.upper < SCORE_INF && ce.upper < beta);
                let child_est = if ce.lower == ce.upper {
                    ce.lower
                } else if pred_cut {
                    if same_player { ce.lower } else { ce.upper }
                } else if ce.lower > -SCORE_INF {
                    ce.lower
                } else {
                    ce.upper
                };
                let child_val = if same_player { child_est } else { -child_est };
                if is_endgame_solve {
                    if ce.depth >= req_child_d.saturating_sub(6) || ce.certainty == Certainty::Exact
                    {
                        tt_endgame_tier = if pred_cut {
                            3_000_000 + (32 - ce.cost.min(32) as i32) * 8192 + child_val * 16
                        } else if pred_fail_low {
                            -2_000_000 + child_val * 8
                        } else {
                            200_000 + child_val * 16
                        };
                    }
                } else if ce.depth >= req_child_d.saturating_sub(2)
                    || ce.certainty == Certainty::Exact
                {
                    tt_child_bonus = if pred_cut {
                        4_000_000 + child_val * 32
                    } else if pred_fail_low {
                        -1_000_000 + child_val * 32
                    } else {
                        2_000_000 + child_val * 32
                    };
                }
            }

            let code = (G::encode_action(a) as usize) & 127;
            scores[i] = if Some(a) == tt_move1 {
                10_000_000
            } else if is_endgame_solve {
                if use_shallow_sort && tt_endgame_tier == 0 && !is_pv
                    && let Some(ce) = probe_ce
                    && ce.depth >= sort_d && ce.selectivity >= SEL_FULL_WIDTH
                    && let Some(hint) = shallow_order_endpoint(ce.lower, ce.upper,
                        G::current_player(&nxt) == cur_player, alpha, beta)
                {
                    // Reuse supporting full-width shallow evidence *only* in
                    // this ordering slot. ETC, gates, returned values, and TT writes stay unchanged.
                    hint * 4 + eval.order_move_score(state, a, &nxt, depth)
                } else if use_shallow_sort && tt_endgame_tier == 0 {
                    let sign = if G::current_player(&nxt) == cur_player {
                        1
                    } else {
                        -1
                    };
                    self.in_ordering = true;
                    let saved_mpc = self.use_mpc;
                    self.use_mpc = false;
                    let lo_w = (alpha - 1000).max(-G::MAX_SCORE);
                    let hi_w = (alpha + 1000).min(G::MAX_SCORE);
                    let (ss, _) = if sign == -1 {
                        self.negamax(&nxt, sort_d, -hi_w, -lo_w, ply + 1, eval)
                    } else {
                        self.negamax(&nxt, sort_d, lo_w, hi_w, ply + 1, eval)
                    };
                    self.use_mpc = saved_mpc;
                    self.in_ordering = false;
                    if self.aborted {
                        return (0, false);
                    }
                    (sign * ss) * 4 + eval.order_move_score(state, a, &nxt, depth)
                } else {
                    tt_endgame_tier + eval.order_move_score(state, a, &nxt, depth)
                }
            } else if tt_child_bonus != 0 {
                tt_child_bonus
            } else if Some(a) == k0 {
                1_500_000
            } else if Some(a) == k1 {
                1_200_000
            } else if use_shallow_sort {
                let sign = if G::current_player(&nxt) == cur_player {
                    1
                } else {
                    -1
                };
                self.in_ordering = true;
                let saved_mpc = self.use_mpc;
                self.use_mpc = false;
                let bound_hi = (-alpha + 800).min(G::MAX_SCORE);
                let (ss, _) = if sign == -1 {
                    self.negamax(&nxt, sort_d, -G::MAX_SCORE, bound_hi, ply + 1, eval)
                } else {
                    self.negamax(&nxt, sort_d, -bound_hi, G::MAX_SCORE, ply + 1, eval)
                };
                self.use_mpc = saved_mpc;
                self.in_ordering = false;
                if self.aborted {
                    return (0, false);
                }
                (sign * ss) * 32 + eval.order_move_score(state, a, &nxt, depth)
            } else {
                eval.order_move_score(state, a, &nxt, depth) + (self.history[code] >> 2)
            };
        }

        // Insertion sort remaining `start_idx..n_acts` keeping `slice` and `nexts` synchronized
        for i in (start_idx + 1)..n_acts {
            let ka = slice[i];
            let ks = scores[i];
            let kn = unsafe { nexts[i].assume_init() };
            let mut j = i;
            while j > start_idx && scores[j - 1] < ks {
                slice[j] = slice[j - 1];
                scores[j] = scores[j - 1];
                nexts[j].write(unsafe { nexts[j - 1].assume_init() });
                j -= 1;
            }
            slice[j] = ka;
            scores[j] = ks;
            nexts[j].write(kn);
        }

        // If `start_idx == 0`, search Move #0 first (YBWC: never split before first move completes!)
        let mut loop_start = start_idx;
        if start_idx == 0 {
            let action0 = slice[0];
            let next0 = unsafe { nexts[0].assume_init() };
            let sign0 = if G::current_player(&next0) == cur_player {
                1
            } else {
                -1
            };
            let (s0, ex0) = if sign0 == -1 {
                self.negamax(&next0, depth - 1, -beta, -alpha, ply + 1, eval)
            } else {
                self.negamax(&next0, depth - 1, alpha, beta, ply + 1, eval)
            };
            if self.aborted {
                return (0, false);
            }
            let sc0 = sign0 * s0;
            // ETC may already have bounded siblings above this fail-low.
            // The parent upper is the maximum across *all* moves, pruned and searched.
            if sc0 > best_score {
                best_score = sc0;
                best_action = action0;
            }
            if sc0 >= beta {
                if ply < MAX_PLY && self.killers[ply][0] != Some(action0) {
                    self.killers[ply][1] = self.killers[ply][0];
                    self.killers[ply][0] = Some(action0);
                }
                let code = (G::encode_action(action0) as usize) & 127;
                self.history[code] =
                    (self.history[code] + (depth as i32) * (depth as i32)).min(2_000_000);
                let cert = if ex0 {
                    Certainty::Exact
                } else {
                    Certainty::Heuristic
                };
                let cost = self.nodes.saturating_sub(start_nodes).max(1).ilog2() as u8;
                self.tt.store(
                    key,
                    Some(action0),
                    best_score,
                    depth,
                    Bound::Lower,
                    cert,
                    cur_sel,
                    cost,
                );
                return (best_score, ex0);
            }
            if !ex0 {
                all_exact = false;
            }
            if sc0 > alpha {
                alpha = sc0;
            }
            loop_start = 1;
        }

        // Remaining siblings (`loop_start..n_acts`): cooperative YBWC split when deep & parallel!
        #[cfg(not(target_arch = "wasm32"))]
        let remaining = n_acts.saturating_sub(loop_start);
        #[cfg(not(target_arch = "wasm32"))]
        let used_ybwc = if depth >= YBWC_MIN_DEPTH
            && remaining >= YBWC_MIN_MOVES
            && !self.in_ordering
            && let Some(pool) = self.ybwc.clone()
            && pool.can_split()
        {
            let rem_moves: Vec<(G::Action, G::State)> = (loop_start..n_acts)
                .map(|i| (slice[i], unsafe { nexts[i].assume_init() }))
                .collect();
            let (sp_best_sc, sp_best_act, sp_best_ex, sp_all_ex, _) = self.run_ybwc_split(
                &pool,
                rem_moves,
                cur_player,
                depth,
                ply,
                alpha,
                beta,
                is_pv,
                false,
                eval,
            );
            // A node-budget abort is local to the search, not a global/external stop.
            // Nothing below may publish a bound from an incomplete sibling set.
            if self.aborted || self.any_stopped() {
                self.aborted = true;
                return (0, false);
            }
            if !sp_all_ex {
                all_exact = false;
            }
            let mut best_ex = all_exact;
            if let Some(a) = sp_best_act
                && sp_best_sc > best_score
            {
                best_score = sp_best_sc;
                best_action = a;
                best_ex = sp_best_ex;
            }
            if best_score >= beta {
                let cert = if best_ex {
                    Certainty::Exact
                } else {
                    Certainty::Heuristic
                };
                let cost = self.nodes.saturating_sub(start_nodes).max(1).ilog2() as u8;
                self.tt.store(
                    key,
                    Some(best_action),
                    best_score,
                    depth,
                    Bound::Lower,
                    cert,
                    cur_sel,
                    cost,
                );
                return (best_score, best_ex);
            }
            true
        } else {
            false
        };
        #[cfg(target_arch = "wasm32")]
        let used_ybwc = false;

        if !used_ybwc {
            for idx in loop_start..n_acts {
                let action = slice[idx];
                let next = unsafe { nexts[idx].assume_init() };
                let sign = if G::current_player(&next) == cur_player {
                    1
                } else {
                    -1
                };

                let (ps_raw, pex) = if sign == -1 {
                    self.negamax(&next, depth - 1, -alpha - 1, -alpha, ply + 1, eval)
                } else {
                    self.negamax(&next, depth - 1, alpha, alpha + 1, ply + 1, eval)
                };
                let ps = sign * ps_raw;
                let (score, child_exact) = if !self.aborted && ps > alpha && ps < beta {
                    let (fs_raw, fex) = if sign == -1 {
                        self.negamax(&next, depth - 1, -beta, -alpha, ply + 1, eval)
                    } else {
                        self.negamax(&next, depth - 1, alpha, beta, ply + 1, eval)
                    };
                    (sign * fs_raw, fex)
                } else {
                    (ps, pex)
                };

                if self.aborted {
                    return (0, false);
                }

                if score > best_score {
                    best_score = score;
                    best_action = action;
                }

                if score >= beta {
                    if ply < MAX_PLY && self.killers[ply][0] != Some(action) {
                        self.killers[ply][1] = self.killers[ply][0];
                        self.killers[ply][0] = Some(action);
                    }
                    let code = (G::encode_action(action) as usize) & 127;
                    self.history[code] =
                        (self.history[code] + (depth as i32) * (depth as i32)).min(2_000_000);
                    let cert = if child_exact {
                        Certainty::Exact
                    } else {
                        Certainty::Heuristic
                    };
                    let cost = self.nodes.saturating_sub(start_nodes).max(1).ilog2() as u8;
                    self.tt.store(
                        key,
                        Some(action),
                        best_score,
                        depth,
                        Bound::Lower,
                        cert,
                        cur_sel,
                        cost,
                    );
                    return (best_score, child_exact);
                }

                if !child_exact {
                    all_exact = false;
                }
                if score > alpha {
                    alpha = score;
                }
            }
        }

        let bound = if best_score <= orig_alpha {
            Bound::Upper
        } else {
            Bound::Exact
        };
        let cert = if all_exact {
            Certainty::Exact
        } else {
            Certainty::Heuristic
        };
        let cost = self.nodes.saturating_sub(start_nodes).max(1).ilog2() as u8;
        let store_mv = if bound == Bound::Upper {
            None
        } else {
            Some(best_action)
        };
        self.tt
            .store(key, store_mv, best_score, depth, bound, cert, cur_sel, cost);
        (best_score, all_exact)
    }

    fn expectimax_chance<E: Evaluator<G>>(
        &mut self,
        state: &G::State,
        depth: u8,
        ply: usize,
        eval: &E,
    ) -> (Score, bool) {
        if depth == 0 {
            return (eval.evaluate(state), false);
        }
        let mut outcomes = Vec::new();
        G::chance_transitions(state, &mut outcomes);
        if outcomes.is_empty() {
            return (eval.evaluate(state), false);
        }
        let mut expected = 0.0f64;
        let mut all_exact = true;
        for (prob, next) in outcomes {
            let (s, ex) = self.negamax(&next, depth - 1, -SCORE_INF, SCORE_INF, ply + 1, eval);
            if self.aborted {
                return (0, false);
            }
            expected += (prob as f64) * (s as f64);
            all_exact &= ex;
        }
        (expected.round() as Score, all_exact)
    }

    fn extract_pv(&self, root: &G::State, max_len: usize) -> Vec<G::Action> {
        let mut pv = Vec::with_capacity(max_len.min(32));
        let mut cur = *root;
        let mut seen = Vec::with_capacity(32);
        for _ in 0..max_len.min(64) {
            if G::terminal(&cur).is_some() {
                break;
            }
            let h = G::hash(&cur);
            if seen.contains(&h) {
                break;
            }
            seen.push(h);
            if let Some(entry) = self.tt.probe(h)
                && entry.has_move0
            {
                let mut actions = ActionBuf::new();
                G::legal_actions(&cur, &mut actions);
                if actions.as_slice().contains(&entry.move0) {
                    pv.push(entry.move0);
                    cur = G::apply(&cur, entry.move0);
                } else {
                    break;
                }
            } else {
                break;
            }
        }
        pv
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod ybwc_tests {
    use super::*;

    /// Deterministic toy game with forced 15-ply alternating chains to terminal payoffs `+300/+400/+700`.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    struct ToyState {
        branch: u8,
        ply: u8,
    }

    struct ToyGame;
    impl Game for ToyGame {
        type State = ToyState;
        type Action = u8;
        const MAX_SCORE: Score = 1000;

        fn initial_state() -> ToyState {
            ToyState { branch: 0, ply: 0 }
        }
        fn current_player(s: &ToyState) -> usize {
            (s.ply & 1) as usize
        }
        fn legal_actions(s: &ToyState, out: &mut ActionBuf<u8>) {
            out.clear();
            if s.ply >= 15 {
                return;
            }
            if s.ply == 0 {
                out.push(0);
                out.push(1);
                out.push(2);
            } else {
                out.push(0);
            }
        }
        fn apply(s: &ToyState, a: u8) -> ToyState {
            ToyState {
                branch: if s.ply == 0 { a } else { s.branch },
                ply: s.ply + 1,
            }
        }
        fn terminal(s: &ToyState) -> Option<Score> {
            if s.ply < 15 {
                return None;
            }
            let p0_val = match s.branch {
                0 => 300,
                1 => 700,
                _ => 400,
            };
            Some(if (s.ply & 1) == 0 { p0_val } else { -p0_val })
        }
        fn ply(s: &ToyState) -> u16 {
            s.ply as u16
        }
        fn hash(s: &ToyState) -> u64 {
            (((s.branch as u64) << 8) | (s.ply as u64)).wrapping_mul(0x9e37_79b9_7f4a_7c15)
        }
        fn encode_action(a: u8) -> u16 {
            a as u16
        }
        fn decode_action(c: u16) -> u8 {
            c as u8
        }
    }

    struct FiringEval {
        foreign_cutoff: Arc<AtomicBool>,
    }
    impl Evaluator<ToyGame> for FiringEval {
        fn evaluate(&self, _state: &ToyState) -> Score {
            0
        }
        fn budget_check_mask(&self) -> u64 {
            // Force check_budget on every single node so a leaked foreign flag fires immediately!
            0
        }
        fn exact_bounds(&self, state: &ToyState, _a: Score, _b: Score) -> Option<(Score, Score)> {
            // Mid-search inside branch 1 (winning +700), fire the unrelated foreign split A0 cutoff!
            if state.branch == 1 && state.ply == 5 {
                self.foreign_cutoff.store(true, Ordering::Release);
            }
            None
        }
    }

    fn witness_split(n: usize, player: usize, alpha: Score, beta: Score) -> Arc<SplitPoint<ToyGame>> {
        Arc::new(SplitPoint::new(
            (0..n).map(|i| {
                let a = (i + 1) as u8;
                (a, ToyState { branch: a, ply: 1 })
            }).collect(),
            player, 13, 0, false, None, 0, true, false, alpha, beta, true, true, vec![],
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
            assert_eq!((point.bound, upper.bound, lower.bound), (Bound::Exact, Bound::Upper, Bound::Lower));
            for witness in [point, lower] {
                for upper_first in [false, true] {
                    let split = witness_split(3, 0, score - 50, 1000);
                    let mut arrivals = [(1, witness), (2, upper)];
                    if upper_first { arrivals.reverse(); }
                    for (a, v) in arrivals { split.finish_move(a, Some(v)); }
                    split.finish_move(3, Some(point)); // a genuinely attained tie
                    let result = split.best_mutex.lock().unwrap();
                    assert_eq!(result.1.map(|a| (result.0, a)), Some((score, 1)));
                    assert!(result.3.contains(&(2, score, false)));
                    assert!(result.3.contains(&(1, score, witness.bound == Bound::Exact)));
                    assert_eq!(split.alpha.load(Ordering::Acquire), score);
                    assert_eq!(split.pending.load(Ordering::Acquire), 0);
                }
            }
        }
    }

    #[test]
    fn split_bound_orientation_for_alternating_and_same_player_edges() {
        // Clamp to the search window: the losing sibling returns the *same number*
        // as the winner, while its true value differs. Both results are terminal-backed.
        struct ClippedLeaf;
        impl Evaluator<ToyGame> for ClippedLeaf {
            fn evaluate(&self, _: &ToyState) -> Score { unreachable!() }
            fn fast_exact_leaf(
                &self, s: &ToyState, _: u8, a: Score, b: Score,
                _: &TranspositionTable<ToyGame>, _: bool, _: &mut u64, _: &mut bool,
                _: &mut dyn FnMut(u64) -> bool,
            ) -> Option<Score> {
                let value_to_move: Score = if s.branch == 1 { -700 } else { -400 };
                Some(value_to_move.clamp(a, b))
            }
        }
        // Both child states have player 1 to move; the split parent is 0 or 1.
        for (parent, first, value) in [(0, 0, 700), (1, 1, -400)] {
            let split = witness_split(2, parent, -1000, 1000);
            let mut engine = AlphaBetaEngine::<ToyGame>::new(1);
            engine.execute_split_move(&split, first, &ClippedLeaf);
            engine.execute_split_move(&split, 1 - first, &ClippedLeaf);
            let result = split.best_mutex.lock().unwrap();
            assert_eq!(result.1.map(|a| (result.0, a)), Some((value, (first + 1) as u8)));
            assert_eq!(result.3, vec![((first + 1) as u8, value, true), ((2 - first) as u8, value, false)]);
        }
    }

    #[test]
    fn split_fail_low_fallback_abort_and_cutoff() {
        let split = witness_split(3, 0, 300, 600);
        for (a, val) in [(1, 150), (2, 250)] {
            split.finish_move(a, Some(SplitValue::from_window(val, true, 300, 301)));
        }
        split.finish_move(3, None);
        let r = split.best_mutex.lock().unwrap();
        assert_eq!(r.1.map(|a| (r.0, r.4, a)), Some((250, Bound::Upper, 2)));
        assert_eq!(split.alpha.load(Ordering::Acquire), 300);
        assert!(split.had_abort.load(Ordering::Acquire));
        assert!(!split.all_exact.load(Ordering::Acquire));
        assert!(!split.cutoff.load(Ordering::Acquire));
        assert_eq!(split.pending.load(Ordering::Acquire), 0);

        let split = witness_split(2, 0, 300, 600);
        split.finish_move(1, Some(SplitValue::from_window(600, true, 599, 600)));
        assert!(split.cutoff.load(Ordering::Acquire));
        split.finish_move(2, None); // cancelled sibling is not a global abort
        let r = split.best_mutex.lock().unwrap();
        assert_eq!(r.1.map(|a| (r.0, r.4, a)), Some((600, Bound::Lower, 1)));
        assert!(!split.had_abort.load(Ordering::Acquire));
        assert!(split.all_exact.load(Ordering::Acquire));
        assert_eq!(split.pending.load(Ordering::Acquire), 0);
    }

    #[test]
    fn ybwc_foreign_split_cutoff_never_cancels_unrelated_split_and_propagates_in_iid() {
        let foreign_a0_cutoff = Arc::new(AtomicBool::new(false));
        let eval = FiringEval {
            foreign_cutoff: Arc::clone(&foreign_a0_cutoff),
        };
        let tt = Arc::new(TranspositionTable::<ToyGame>::with_capacity(1024));
        let mut helper = AlphaBetaEngine::with_shared_tt(tt);
        // Simulate helper thread currently residing inside unrelated ancestor split A0 (`local_stops`).
        helper.local_stops.push(Arc::clone(&foreign_a0_cutoff));
        helper.in_iid = false;

        // Unrelated SplitPoint B (`parent_cutoffs = empty`, `in_iid = true`) holding moves 1 (+700) and 2 (+400).
        let sp_b = Arc::new(SplitPoint::<ToyGame>::new(
            vec![
                (1u8, ToyState { branch: 1, ply: 1 }),
                (2u8, ToyState { branch: 2, ply: 1 }),
            ],
            0,
            15,
            0,
            false,
            None,
            0,
            true,
            true, // in_iid = true on B!
            300,
            1000,
            true,
            false,
            Vec::new(), // B is NOT a descendant of A0!
        ));

        // First execute move 2 (+400), then move 1 (+700) during which foreign A0 cuts off!
        helper.execute_split_move(&sp_b, 1, &eval);
        helper.execute_split_move(&sp_b, 0, &eval);

        assert!(foreign_a0_cutoff.load(Ordering::Acquire), "foreign A0 cutoff must have fired");
        assert!(!sp_b.had_abort.load(Ordering::Acquire), "unrelated B must not record an abort");
        assert!(sp_b.all_exact.load(Ordering::Acquire), "unrelated B must remain exact");
        let g = sp_b.best_mutex.lock().unwrap();
        assert_eq!(g.0, 700, "foreign A0 cutoff must never drop B's +700 winning move");
        assert_eq!(g.1, Some(1));
        assert!(g.2);
        // Helper's own stack & in_iid flag must be restored cleanly after stealing B!
        assert_eq!(helper.local_stops.len(), 1);
        assert!(Arc::ptr_eq(&helper.local_stops[0], &foreign_a0_cutoff));
        assert!(!helper.in_iid);
        assert!(helper.aborted, "helper's own A0 cancellation must still be observed after returning from B");
    }
}
