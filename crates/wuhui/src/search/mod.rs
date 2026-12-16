//! One recursion: iterative-deepening PVS over Othello positions with a shared table, Multi-ProbCut,
//! YBWC splitting, stability bounds, an exact endgame handoff and a bounded wipeout prover.
//!
//! A node runs, in order: budget poll, depth-0 leaf, terminal, PV extension to the end of the
//! game, exact handoff, depth-1/2 lazy evaluation, stability bounds, table probe, internal
//! iterative deepening, probcut, then the moves (ETC, table move first, ordering, PVS, YBWC).

mod bounds;
mod budget;
mod exact;
mod mpc;
mod order;
pub mod proof;
mod schedule;
mod tail;
mod tt;
#[cfg(not(target_arch = "wasm32"))]
mod ybwc;

#[cfg(all(test, not(target_arch = "wasm32")))]
pub(crate) mod tests;

use crate::evidence::{Certainty, Interval, MAX_SCORE, MoveEval};
use budget::{Counter, Limited};
pub use budget::{Limit, Pruning, SearchBudget, Stopwatch};

use crate::board::{Move, OthelloState, Score, final_score_centi, legal_moves_bb};
use crate::model::Model;
use order::{child_entry_credit, order_move_score, static_order_hint};
use schedule::{Coverage, Iteration};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use tt::{Bound, SEL_EXACT, TranspositionTable, TtEntry};
#[cfg(not(target_arch = "wasm32"))]
use ybwc::{YBWC_MIN_DEPTH, YBWC_MIN_MOVES, YbwcPool};

/// The root estimate and proof describe the position. Only completed
/// iterations count towards depth. Partial probes may constrain individual moves.
#[derive(Debug, Clone)]
pub struct SearchResult {
    pub best_action: Move,
    /// An earlier recommendation displaced by a stronger proof. Its
    /// prediction does not become a prediction for the replacement.
    pub displaced: Option<Move>,
    pub score: Score,
    pub interval: Interval,
    pub depth: u8,
    pub nodes: u64,
    pub elapsed_ms: f64,
    pub pv: Vec<Move>,
    pub move_evals: Vec<MoveEval>,
}

impl SearchResult {
    pub fn certainty(&self) -> Certainty {
        Certainty::point(self.interval.exact())
    }
}

/// A fail-soft result in the *parent's* score orientation. A search that reached
/// terminal positions can still return a one-sided bound, not the move's value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct WindowValue {
    score: Score,
    bound: Bound,
    solved: bool,
    depth: u8,
}

impl WindowValue {
    fn from_window(score: Score, solved: bool, alpha: Score, beta: Score, depth: u8) -> Self {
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
            depth,
        }
    }

    fn proof(self) -> Interval {
        if !self.solved {
            return Interval::UNKNOWN;
        }
        match self.bound {
            Bound::Exact => Certainty::Exact,
            Bound::Upper => Certainty::Upper,
            Bound::Lower => Certainty::Lower,
        }
        .interval(self.score)
    }

    fn estimate(self) -> Option<(Score, u8)> {
        (self.bound == Bound::Exact).then_some((self.score, self.depth))
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn witnesses_lower(self) -> bool {
        matches!(self.bound, Bound::Exact | Bound::Lower)
    }
}

/// Window bound beyond every score.
const SCORE_INF: Score = 30_000;
const MAX_PLY: usize = 128;
/// Poll on crossing a threshold, even when a leaf accounts for many nodes.
const POLL_STEP: u64 = 2048;

/// Legal moves of `state` in ascending square order; a forced pass is the single move `PASS`.
#[inline]
fn legal_moves(state: &OthelloState, out: &mut [Move; 64]) -> usize {
    let (me, opp) = state.me_opp();
    let mut mask = legal_moves_bb(me, opp);
    if mask == 0 {
        if legal_moves_bb(opp, me) != 0 {
            out[0] = Move::PASS;
            return 1;
        }
        return 0;
    }
    let mut n = 0;
    while mask != 0 {
        out[n] = Move(mask.trailing_zeros() as u8);
        mask &= mask - 1;
        n += 1;
    }
    n
}

/// Final score of a finished game from the mover's point of view.
#[inline]
fn terminal_score(state: &OthelloState) -> Option<Score> {
    let (me, opp) = state.me_opp();
    (legal_moves_bb(me, opp) == 0 && legal_moves_bb(opp, me) == 0)
        .then(|| final_score_centi(me, opp))
}

/// `log2` of the nodes spent since `start`.
#[inline]
fn cost(nodes: u64, start: u64) -> u8 {
    nodes.saturating_sub(start).max(1).ilog2() as u8
}

/// The search: one per thread, all sharing one table.
pub struct Search {
    tt: Arc<TranspositionTable>,
    local: Option<exact::LocalTt>,
    shared_nodes: Option<Arc<AtomicU64>>,
    next_poll: u64,
    killers: [[Option<Move>; 2]; MAX_PLY],
    history: [i32; 65],
    nodes: u64,
    aborted: bool,
    stopwatch: Stopwatch,
    max_time_ms: Option<f64>,
    max_nodes: Option<u64>,
    coverage: Coverage,
    mpc_level: u8,
    in_ordering: bool,
    in_iid: bool,
    external_stop: Option<Arc<AtomicBool>>,
    /// Raised from another thread to end the running search with what it has found so far.
    pub(crate) cancel: Arc<AtomicBool>,
    #[cfg(not(target_arch = "wasm32"))]
    local_stops: Vec<Arc<AtomicBool>>,
    #[cfg(not(target_arch = "wasm32"))]
    ybwc: Option<Arc<YbwcPool>>,
}

impl Search {
    /// A search with a fresh `tt_mb` table.
    pub fn new(tt_mb: usize) -> Self {
        Self::with_shared_tt(Arc::new(TranspositionTable::with_mb(tt_mb)))
    }

    fn with_shared_tt(tt: Arc<TranspositionTable>) -> Self {
        Self {
            tt,
            local: None,
            shared_nodes: None,
            next_poll: 0,
            killers: [[None; 2]; MAX_PLY],
            history: [0; 65],
            nodes: 0,
            aborted: false,
            stopwatch: Stopwatch::start_new(),
            max_time_ms: None,
            max_nodes: None,
            coverage: Coverage::Full,
            mpc_level: 0,
            in_ordering: false,
            in_iid: false,
            external_stop: None,
            cancel: Arc::new(AtomicBool::new(false)),
            #[cfg(not(target_arch = "wasm32"))]
            local_stops: Vec::new(),
            #[cfg(not(target_arch = "wasm32"))]
            ybwc: None,
        }
    }

    pub fn clear(&mut self) {
        // Only scoped search helpers hold a second reference. They have all
        // joined before another question can begin.
        Arc::get_mut(&mut self.tt)
            .expect("workers are scoped to one search")
            .clear();
        self.local = None;
        self.history.fill(0);
    }

    #[inline]
    fn cur_sel(&self) -> u8 {
        match self.coverage {
            Coverage::Solve => SEL_EXACT,
            Coverage::Full => tt::SEL_FULL_WIDTH,
            Coverage::Selective(sigma) => mpc::selectivity_level(sigma),
        }
    }

    #[inline]
    fn decay_history(&mut self) {
        for h in &mut self.history {
            *h >>= 2;
        }
    }

    #[inline]
    fn record_cutoff(&mut self, ply: usize, mv: Move, depth: u8) {
        if ply < MAX_PLY && self.killers[ply][0] != Some(mv) {
            self.killers[ply][1] = self.killers[ply][0];
            self.killers[ply][0] = Some(mv);
        }
        let code = mv.0 as usize;
        self.history[code] = (self.history[code] + (depth as i32) * (depth as i32)).min(2_000_000);
    }

    #[inline(always)]
    fn visit(&mut self) -> Option<()> {
        if let Some(cap) = self.max_nodes {
            Limited {
                nodes: &mut self.nodes,
                cap,
                shared: self.shared_nodes.as_deref(),
            }
            .visit()
        } else {
            self.nodes.visit()
        }
    }

    #[inline]
    fn check_budget(&mut self) -> bool {
        if self.aborted {
            return true;
        }
        if self.nodes >= self.next_poll {
            self.next_poll = self.nodes.saturating_add(POLL_STEP);
            if self.any_stopped() {
                self.aborted = true;
                return true;
            }
        }
        self.aborted = self.visit().is_none();
        self.aborted
    }

    #[inline]
    fn global_stopped(&self) -> bool {
        if self.cancel.load(Ordering::Relaxed) {
            return true;
        }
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

    /// Search `root` on this thread within `budget`.
    pub fn search(
        &mut self,
        root: &OthelloState,
        budget: SearchBudget,
        eval: &Model,
    ) -> SearchResult {
        self.search_inner(root, budget, eval, true)
    }

    fn search_inner(
        &mut self,
        root: &OthelloState,
        budget: SearchBudget,
        eval: &Model,
        bump_gen: bool,
    ) -> SearchResult {
        if bump_gen {
            self.tt.new_generation();
        }
        self.killers = [[None; 2]; MAX_PLY];
        self.decay_history();
        self.mpc_level = 0;
        self.in_ordering = false;
        self.nodes = 0;
        self.next_poll = 0;
        self.aborted = false;
        self.stopwatch = Stopwatch::start_new();
        self.max_time_ms = budget.limit.time_ms().map(|m| m as f64);
        self.max_nodes = budget.limit.nodes();

        let mut buf = [Move::PASS; 64];
        let n_root = legal_moves(root, &mut buf);
        let root_actions: Vec<Move> = buf[..n_root].to_vec();
        assert!(
            !root_actions.is_empty(),
            "search called on state with no legal actions"
        );
        if !budget.analyze_all_moves && budget.limit.time_ms().is_some() && root_actions.len() == 1
        {
            let only = root_actions[0];
            let next = root.apply_move(only);
            let (s, ex) = eval.evaluate_leaf(&next);
            let sc = -s;
            let interval = Certainty::point(ex).interval(sc);
            return SearchResult {
                best_action: only,
                displaced: None,
                score: sc,
                interval,
                depth: u8::from(!only.is_pass()),
                nodes: budget.limit.nodes().unwrap_or(1).min(1),
                elapsed_ms: self.stopwatch.elapsed_ms(),
                pv: vec![only],
                move_evals: vec![MoveEval {
                    action: only,
                    score: Some(sc),
                    depth: (!interval.exact()).then_some(u8::from(!only.is_pass())),
                    interval,
                }],
            };
        }

        let mut best_action = root_actions[0];
        let mut challenge = None;
        let mut best_score: Score = 0;
        let mut best_certainty = Certainty::Heuristic;
        let mut completed_depth: u8 = 0;
        let mut move_scores: Vec<(Move, WindowValue)> = Vec::new();
        let mut proofs = [Interval::UNKNOWN; 65];

        let max_depth = budget.limit.depth().unwrap_or(64);
        let empties = root.empty_count() as u8;
        let use_mpc = budget.pruning != Pruning::Full;
        let total_budget_ms = self.max_time_ms;

        if budget.analyze_all_moves
            && root_actions.len() > 1
            && let Some(ms) = total_budget_ms
        {
            self.max_time_ms = Some(ms * 0.70);
        }

        let mut ordered = root_actions.clone();
        ordered.sort_by_key(|&a| {
            let nxt = root.apply_move(a);
            -order_move_score(eval, root, a, &nxt, 5)
        });
        let mut warm_depth: u8 = 0;
        let mut warm_sel: u8 = 0;
        if let Some(entry) = self.tt.probe(root.hash()) {
            if let Some(m1) = entry.move1
                && let Some(pos) = ordered.iter().position(|&a| a == m1)
            {
                ordered.swap(0, pos);
            }
            if let Some(m0) = entry.move0
                && let Some(pos) = ordered.iter().position(|&a| a == m0)
            {
                ordered.swap(0, pos);
            }
            if !budget.analyze_all_moves
                && let Some(m0) = entry.move0
                && entry.lower == entry.upper
                && root_actions.contains(&m0)
            {
                best_action = m0;
                best_score = entry.lower;
                completed_depth = entry.depth.min(empties);
                if entry.certainty == Certainty::Exact {
                    let interval = Certainty::Exact.interval(best_score);
                    let pv = self.extract_pv(root, best_action, completed_depth);
                    let move_evals = vec![MoveEval {
                        action: best_action,
                        score: Some(best_score),
                        depth: None,
                        interval,
                    }];
                    return SearchResult {
                        best_action,
                        displaced: None,
                        score: best_score,
                        interval,
                        depth: completed_depth,
                        nodes: budget.limit.nodes().unwrap_or(1).min(1),
                        elapsed_ms: self.stopwatch.elapsed_ms(),
                        pv,
                        move_evals,
                    };
                }
                warm_depth = entry.depth;
                warm_sel = entry.selectivity;
            }
        }

        let plan = schedule::plan(
            empties,
            max_depth,
            budget.pruning,
            matches!(budget.limit, Limit::Time { .. }),
        );

        for Iteration { depth, coverage } in plan {
            self.coverage = coverage;
            let pass_sel = self.cur_sel();

            // Root table warm start: skip iterations the previous turn's PV already settled.
            if !budget.analyze_all_moves
                && warm_depth > 0
                && (depth < warm_depth || (depth == warm_depth && pass_sel <= warm_sel))
            {
                continue;
            }

            // A proved exact root result in the table ends the search.
            if !budget.analyze_all_moves
                && let Some(entry) = self.tt.probe(root.hash())
                && entry.certainty == Certainty::Exact
                && entry.lower == entry.upper
                && let Some(m0) = entry.move0
                && root_actions.contains(&m0)
            {
                best_action = m0;
                best_score = entry.lower;
                best_certainty = Certainty::Exact;
                completed_depth = completed_depth.max(entry.depth);
                move_scores.clear();
                break;
            }

            let use_exact_mtd = self.coverage == Coverage::Solve
                && !budget.analyze_all_moves
                && completed_depth >= 6;
            let mut asp_delta: Score = if completed_depth >= 8 {
                100
            } else if completed_depth >= 4 {
                200
            } else {
                SCORE_INF
            };
            let mut mtd_lb: Score = -MAX_SCORE;
            let mut mtd_ub: Score = MAX_SCORE;
            let mut mtd_proved_best: Option<Move> = None;
            let mut mtd_up_step: Score = 0;
            let mut mtd_dn_step: Score = 0;
            let mtd_guess: Score = best_score.clamp(-MAX_SCORE + 1, MAX_SCORE);

            let (mut win_alpha, mut win_beta) = if use_exact_mtd {
                let b = mtd_guess.clamp(mtd_lb + 1, mtd_ub);
                (b - 1, b)
            } else if asp_delta >= SCORE_INF {
                (-MAX_SCORE, MAX_SCORE)
            } else {
                (
                    (best_score - asp_delta).max(-MAX_SCORE),
                    (best_score + asp_delta).min(MAX_SCORE),
                )
            };

            let mut iter_best;
            let mut iter_score;
            let mut iter_best_exact;
            let mut iter_all_exact;
            let mut iter_move_scores = Vec::new();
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
                iter_move_scores.clear();

                // Move #0 always first (PVS and YBWC).
                let first_act = ordered[0];
                let first_next = root.apply_move(first_act);
                // A forced pass does not bring the end of the game closer.
                let first_d = if first_act.is_pass() {
                    depth
                } else {
                    depth - 1
                };
                let (s0, ex0) = self.negamax(&first_next, first_d, -beta, -alpha, 1, eval);
                if self.aborted {
                    break;
                }
                let sc0 = -s0;
                iter_move_scores.push((
                    first_act,
                    WindowValue::from_window(sc0, ex0, alpha, beta, depth),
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

                // Remaining root moves: YBWC split when parallel and deep.
                if alpha < beta && ordered.len() > 1 {
                    #[cfg(not(target_arch = "wasm32"))]
                    let used_ybwc = if depth >= YBWC_MIN_DEPTH
                        && ordered.len() >= 3
                        && let Some(pool) = self.ybwc.clone()
                        && pool.can_split()
                    {
                        let rem_moves: Vec<(Move, OthelloState)> = ordered[1..]
                            .iter()
                            .map(|&a| (a, root.apply_move(a)))
                            .collect();
                        let (sp_best_sc, sp_best_act, sp_best_ex, sp_all_ex, sp_recs) = self
                            .run_ybwc_split(
                                &pool, rem_moves, depth, 0, alpha, beta, root_is_pv, true, eval,
                            );
                        iter_move_scores.extend(sp_recs);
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
                            // Even on timeout, keep a newly found refutation strictly above alpha.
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
                            let next = root.apply_move(action);
                            let (probe_s, probe_ex) =
                                self.negamax(&next, depth - 1, -alpha - 1, -alpha, 1, eval);
                            let ps = -probe_s;
                            let (score, child_exact) = if !self.aborted && ps > alpha && ps < beta {
                                if probe_ex {
                                    proofs[action.0 as usize]
                                        .intersect(Certainty::Lower.interval(ps));
                                }
                                let (full_s, full_ex) =
                                    self.negamax(&next, depth - 1, -beta, -alpha, 1, eval);
                                (-full_s, full_ex)
                            } else {
                                (ps, probe_ex)
                            };
                            if self.aborted {
                                break;
                            }
                            iter_move_scores.push((
                                action,
                                WindowValue::from_window(score, child_exact, alpha, beta, depth),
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

                for &(action, window) in &iter_move_scores {
                    proofs[action.0 as usize].intersect(window.proof());
                }
                if self.aborted {
                    break;
                }

                if use_exact_mtd {
                    // Fail-soft exact zero-window convergence (MTD(f)): every probe is a null
                    // window. An exact lower bound needs its witness; an exact upper bound must
                    // cover every move. An incomplete or heuristic probe is never a theorem.
                    if (iter_score >= win_beta && !iter_best_exact)
                        || (iter_score < win_beta && !iter_all_exact)
                    {
                        self.aborted = true;
                        break;
                    }
                    let mut cur_beta = win_beta;
                    if iter_score >= cur_beta {
                        // Proved lower bound `>= iter_score` through `iter_best`.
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
                            let jump = (MAX_SCORE / 32).max(2);
                            mtd_up_step = if mtd_up_step < jump {
                                jump
                            } else {
                                (mtd_up_step.saturating_mul(2)).min(MAX_SCORE)
                            };
                        }
                        let next_b = if mtd_up_step == 1 || mtd_ub - mtd_lb <= mtd_up_step {
                            mtd_lb + 1
                        } else {
                            (mtd_lb + mtd_up_step).min((mtd_lb + mtd_ub + 1) / 2)
                        };
                        cur_beta = next_b.clamp(mtd_lb + 1, mtd_ub);
                    } else {
                        // Proved upper bound `<= iter_score <= win_alpha` over all root moves.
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
                            let jump = (MAX_SCORE / 32).max(2);
                            mtd_dn_step = if mtd_dn_step < jump {
                                jump
                            } else {
                                (mtd_dn_step.saturating_mul(2)).min(MAX_SCORE)
                            };
                        }
                        let next_b = if mtd_dn_step == 1 || mtd_ub - mtd_lb <= mtd_dn_step {
                            mtd_ub
                        } else {
                            (mtd_ub - mtd_dn_step + 1).max((mtd_lb + mtd_ub + 1) / 2)
                        };
                        cur_beta = next_b.clamp(mtd_lb + 1, mtd_ub);
                    }
                    win_alpha = cur_beta - 1;
                    win_beta = cur_beta;
                    continue;
                }

                // One-sided aspiration widening within `[-MAX_SCORE, MAX_SCORE]`.
                if iter_score <= win_alpha && win_alpha > -MAX_SCORE {
                    asp_retries += 1;
                    asp_delta = asp_delta.saturating_mul(2);
                    if asp_retries >= 3 || asp_delta > 1600 {
                        win_alpha = -MAX_SCORE;
                        win_beta = MAX_SCORE;
                    } else {
                        win_beta = (win_alpha + 100).min(win_beta);
                        win_alpha = (win_alpha - asp_delta).max(-MAX_SCORE);
                    }
                    continue;
                }
                if iter_score >= win_beta && win_beta < MAX_SCORE {
                    asp_retries += 1;
                    asp_delta = asp_delta.saturating_mul(2);
                    if asp_retries >= 3 || asp_delta > 1600 {
                        win_alpha = -MAX_SCORE;
                        win_beta = MAX_SCORE;
                    } else {
                        win_alpha = (win_beta - 100).max(win_alpha);
                        win_beta = (win_beta + asp_delta).min(MAX_SCORE);
                    }
                    if let Some(pos) = ordered.iter().position(|&a| a == iter_best) {
                        ordered.swap(0, pos);
                    }
                    continue;
                }
                break;
            }

            if self.aborted {
                // Keep the last complete horizon. If even the first iteration
                // was cut short, retain observations about individual children
                // without calling them the value or depth of the whole root.
                if completed_depth == 0 {
                    best_action = iter_best;
                    move_scores = iter_move_scores;
                } else if !iter_move_scores.is_empty()
                    && iter_best != best_action
                    && iter_score > win_alpha
                {
                    // A deeper probe can change the recommendation. It cannot
                    // complete the iteration, or turn a cutoff into a point.
                    challenge = Some(iter_best);
                    if let Some(&(_, probe)) =
                        iter_move_scores.iter().find(|(m, _)| *m == iter_best)
                        && probe.estimate().is_some()
                        && !move_scores.iter().any(|(m, v)| *m == iter_best && v.solved)
                    {
                        move_scores.retain(|(m, _)| *m != iter_best);
                        move_scores.push((iter_best, probe));
                    }
                }
                break;
            }

            best_action = iter_best;
            best_score = iter_score;
            completed_depth = depth.min(empties);
            let proved_exact = iter_all_exact || (iter_score >= MAX_SCORE && iter_best_exact);
            best_certainty = Certainty::point(proved_exact);
            move_scores = iter_move_scores;

            let iter_cost = cost(self.nodes, iter_start_nodes);
            self.tt.store(
                root.hash(),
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
                        .map(|x| -x.1.score)
                        .unwrap_or(0)
                }
            });

            if best_certainty == Certainty::Exact {
                break;
            }
        }

        // Intersect the proofs from every window, including the last partial
        // one. Only the completed horizon owns a full set of predictions.
        if best_certainty == Certainty::Exact {
            proofs[best_action.0 as usize].intersect(Certainty::Exact.interval(best_score));
        }
        let mut move_evals = Vec::with_capacity(n_root);
        let mut remaining = n_root - usize::from(completed_depth != 0);
        for &action in &root_actions {
            let known = &mut proofs[action.0 as usize];
            let principal = completed_depth != 0 && action == best_action;
            let mut estimate = if principal {
                Some((best_score, completed_depth))
            } else {
                move_scores
                    .iter()
                    .find(|(a, _)| *a == action)
                    .and_then(|(_, v)| v.estimate())
            };
            if completed_depth != 0 && !principal && budget.analyze_all_moves && !known.exact() {
                let now = self.stopwatch.elapsed_ms();
                self.max_time_ms =
                    total_budget_ms.map(|end| now + (end - now).max(0.0) / remaining as f64);
                let next = root.apply_move(action);
                for d in 1..=completed_depth {
                    if self.max_nodes.is_some_and(|n| self.nodes >= n)
                        || self
                            .max_time_ms
                            .is_some_and(|t| self.stopwatch.elapsed_ms() >= t)
                        || self.cancel.load(Ordering::Relaxed)
                    {
                        break;
                    }
                    self.aborted = false;
                    self.coverage = if d >= empties && best_certainty == Certainty::Exact {
                        Coverage::Solve
                    } else if use_mpc {
                        Coverage::Selective(1.15)
                    } else {
                        Coverage::Full
                    };
                    let (s, ex) = self.negamax(&next, d - 1, -SCORE_INF, SCORE_INF, 1, eval);
                    if self.aborted {
                        break;
                    }
                    estimate = Some((-s, d));
                    if ex {
                        known.intersect(Certainty::Exact.interval(-s));
                        break;
                    }
                }
            }
            if !principal {
                remaining -= 1;
            }
            if let Some(v) = MoveEval::observed(action, estimate, *known) {
                move_evals.push(v);
            }
        }
        self.coverage = Coverage::Full;
        self.max_time_ms = total_budget_ms;
        if completed_depth == 0 {
            best_score = eval.evaluate(root);
        } else if let Some(mv) = challenge {
            best_action = mv;
            if let Some(score) = move_evals
                .iter()
                .find(|m| m.action == mv)
                .and_then(|m| m.score)
            {
                best_score = score;
            }
        }

        // Maximize over all legal actions. An unvisited action has the
        // full range. A proof of the root also bounds each alternative.
        let bound = |m: Move| proofs[m.0 as usize];
        let mut interval = Interval::maximum(root_actions.iter().copied().map(bound));
        interval.intersect(best_certainty.interval(best_score));
        let proposed = best_action;
        if bound(best_action).upper < interval.lower
            || (interval.exact() && bound(best_action).lower < interval.lower)
        {
            best_action = *root_actions
                .iter()
                .find(|&&m| bound(m).lower == interval.lower)
                .expect("the lower bound of a maximum has a witness");
        }
        best_score = best_score.clamp(interval.lower, interval.upper);
        move_evals.sort_by_key(|m| std::cmp::Reverse(m.score.unwrap_or(m.interval.lower)));
        let pv = self.extract_pv(root, best_action, completed_depth);
        SearchResult {
            best_action,
            displaced: (best_action != proposed).then_some(proposed),
            score: best_score,
            interval,
            depth: completed_depth,
            nodes: self.nodes,
            elapsed_ms: self.stopwatch.elapsed_ms(),
            pv,
            move_evals,
        }
    }

    /// Fail-soft PVS negamax; returns `(score, exact)` where `exact` means the score is a proved
    /// bound on the same side of the window as it fell (or the value inside it).
    fn negamax(
        &mut self,
        state: &OthelloState,
        mut depth: u8,
        mut alpha: Score,
        mut beta: Score,
        ply: usize,
        eval: &Model,
    ) -> (Score, bool) {
        if self.check_budget() {
            return (0, false);
        }

        if depth == 0 {
            return eval.evaluate_leaf(state);
        }

        if let Some(term) = terminal_score(state) {
            return (term, true);
        }

        let empties = state.empty_count() as u8;
        let is_pv = beta - alpha > 1;
        if is_pv
            && !self.in_ordering
            && !self.in_iid
            && let Some(d) = schedule::pv_extension(depth, empties)
        {
            depth = d;
        }

        // Exact handoff: the endgame solver shares the table and the budget.
        #[cfg(not(target_arch = "wasm32"))]
        let can_split = !self.in_ordering && self.ybwc.as_ref().is_some_and(|p| p.can_split());
        #[cfg(target_arch = "wasm32")]
        let can_split = false;
        if exact::takes_over(empties as u32, depth, alpha, beta, can_split) {
            let result = {
                let max_time_ms = self.max_time_ms;
                let stopwatch = &self.stopwatch;
                let ext_stop = self.external_stop.as_deref();
                let cancel = &*self.cancel;
                #[cfg(not(target_arch = "wasm32"))]
                let local_stops = &self.local_stops;
                let mut next_stop_check = self.nodes.saturating_add(POLL_STEP);
                let mut should_stop = |n: u64| -> bool {
                    if n >= next_stop_check {
                        next_stop_check = n.saturating_add(POLL_STEP);
                        if cancel.load(Ordering::Relaxed) {
                            return true;
                        }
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
                let mut solver = exact::Solver {
                    global_tt: &self.tt,
                    local: &mut self.local,
                    eval,
                };
                if let Some(cap) = self.max_nodes {
                    let mut work = Limited {
                        nodes: &mut self.nodes,
                        cap,
                        shared: self.shared_nodes.as_deref(),
                    };
                    solver.solve(state, alpha, beta, &mut work, &mut should_stop)
                } else {
                    solver.solve(state, alpha, beta, &mut self.nodes, &mut should_stop)
                }
            };
            if let Some(score) = result {
                return (score, true);
            }
            self.aborted = true;
            return (0, false);
        }

        if depth <= 2 {
            // Ordering needs only the linear backbone. Both paths share
            // placement, pass, terminal and budget semantics.
            let result = if self.in_ordering {
                eval.shallow::<false>(state, depth, alpha, beta, || self.visit())
            } else {
                eval.shallow::<true>(state, depth, alpha, beta, || self.visit())
            };
            if let Some(value) = result {
                return value;
            }
            self.aborted = true;
            return (0, false);
        }

        // Window-gated stability bounds.
        let (me, opp) = state.me_opp();
        if let Some((lb, ub)) = bounds::stability_bounds_windowed(me, opp, alpha, beta) {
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

        let key = state.hash();
        let cur_sel = self.cur_sel();
        let mut tt_move0: Option<Move> = None;
        let mut tt_move1: Option<Move> = None;

        // Table probe. PV nodes only cut on proved entries; heuristic and MPC entries supply
        // moves only (as Edax's PVS_midgame).
        self.tt.prefetch(key);
        if let Some(entry) = self.tt.probe(key) {
            tt_move0 = entry.move0;
            tt_move1 = entry.move1;
            let is_exact = entry.certainty == Certainty::Exact;
            let usable = is_exact
                || (cur_sel != SEL_EXACT
                    && !is_pv
                    && entry.depth >= depth
                    && entry.selectivity >= cur_sel);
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
        // `orig_alpha` after the table tightened the window: a fail-low against a raised alpha is
        // an upper bound, never an exact score with a non-witness move.
        let orig_alpha = alpha;
        let is_endgame_solve = depth >= empties;

        // PV internal iterative deepening on a table miss: a reduced selective search with YBWC.
        if is_pv && depth >= 6 && tt_move0.is_none() && !self.in_ordering && !self.in_iid {
            let iid_d = schedule::iid_depth(depth, is_endgame_solve);
            if iid_d >= 3 {
                let previous = self.coverage;
                self.in_iid = true;
                if previous != Coverage::Full {
                    self.coverage = Coverage::Selective(1.10);
                }
                let _ = self.negamax(state, iid_d, -MAX_SCORE, MAX_SCORE, ply, eval);
                self.coverage = previous;
                self.in_iid = false;
                if self.aborted {
                    return (0, false);
                }
                if let Some(entry) = self.tt.probe(key) {
                    if entry.move0.is_some() {
                        tt_move0 = entry.move0;
                    }
                    if entry.move1.is_some() {
                        tt_move1 = entry.move1;
                    }
                }
            }
        }

        if let Some(bound) = self.probcut(state, depth, alpha, beta, is_pv, ply, eval) {
            return (bound, false);
        }

        let mut slice = [Move::PASS; 64];
        let mut n_acts = legal_moves(state, &mut slice);
        debug_assert!(n_acts > 0, "terminal positions return above");

        // A forced pass keeps the depth: it does not bring the end of the game closer.
        if n_acts == 1 && slice[0].is_pass() && ply + 1 < MAX_PLY {
            let next = state.apply_move(Move::PASS);
            let (s, ex) = self.negamax(&next, depth, -beta, -alpha, ply + 1, eval);
            if self.aborted {
                return (0, false);
            }
            return (-s, ex);
        }

        let start_nodes = self.nodes;
        let k0 = if ply < MAX_PLY {
            self.killers[ply][0]
        } else {
            None
        };
        let k1 = if ply < MAX_PLY {
            self.killers[ply][1]
        } else {
            None
        };

        let mut best_action = slice[0];
        let mut best_score = -SCORE_INF;
        let mut all_exact = true;
        let mut start_idx = 0usize;
        let req_child_d = depth - 1;

        // Deep exact solves pre-apply every child and run enhanced transposition cutoffs before
        // diving into the table move: a child proved `>= beta` cuts for free, and on null windows
        // a child proved `<= alpha` is pruned (it still bounds the fail-soft upper bound).
        let mut nexts = [std::mem::MaybeUninit::<OthelloState>::uninit(); 64];
        let mut etc_entries = [std::mem::MaybeUninit::<Option<TtEntry>>::uninit(); 64];
        let pre_etc = is_endgame_solve && depth >= 13 && n_acts > 1;
        if pre_etc {
            let mut hashes = [0u64; 64];
            for i in 0..n_acts {
                let nxt = state.apply_move(slice[i]);
                let h = nxt.hash();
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
                    let usable = ce.certainty == Certainty::Exact
                        || (cur_sel != SEL_EXACT
                            && ce.depth >= req_child_d
                            && ce.selectivity >= cur_sel);
                    if usable {
                        if ce.upper < SCORE_INF && -ce.upper >= beta {
                            let is_ex = ce.certainty == Certainty::Exact;
                            let c = cost(self.nodes, start_nodes);
                            self.tt.store(
                                key,
                                Some(a),
                                -ce.upper,
                                depth,
                                Bound::Lower,
                                ce.certainty,
                                cur_sel,
                                c,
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
                let c = cost(self.nodes, start_nodes);
                self.tt.store(
                    key,
                    None,
                    best_score,
                    depth,
                    Bound::Upper,
                    Certainty::point(all_exact),
                    cur_sel,
                    c,
                );
                return (best_score, all_exact);
            }
        }

        // The table move first, before any ordering work.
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
                state.apply_move(tm)
            };
            let (s0, ex0) = self.negamax(&next0, depth - 1, -beta, -alpha, ply + 1, eval);
            if self.aborted {
                return (0, false);
            }
            let sc0 = -s0;
            // ETC may already have bounded siblings above this fail-low: the parent's upper bound
            // is the maximum over all moves, pruned and searched.
            if sc0 > best_score {
                best_score = sc0;
                best_action = tm;
            }
            if sc0 >= beta {
                self.record_cutoff(ply, tm, depth);
                let c = cost(self.nodes, start_nodes);
                self.tt.store(
                    key,
                    Some(tm),
                    best_score,
                    depth,
                    Bound::Lower,
                    Certainty::point(ex0),
                    cur_sel,
                    c,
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

        // Shallow nodes (and a lone move after ETC): lazy selection sort, children applied lazily.
        if depth < 4 || n_acts <= 1 {
            let mut scores = [0i32; 64];
            let can_score = n_acts > 1;
            if can_score {
                for i in start_idx..n_acts {
                    let a = slice[i];
                    scores[i] = if Some(a) == tt_move0 {
                        10_000_000
                    } else if Some(a) == tt_move1 {
                        8_000_000
                    } else if Some(a) == k0 {
                        5_000_000
                    } else if Some(a) == k1 {
                        4_000_000
                    } else {
                        static_order_hint(state, a) + (self.history[a.0 as usize] >> 3)
                    };
                }
            }

            for idx in start_idx..n_acts {
                if can_score {
                    let best_i = idx + order::highest(&scores[idx..n_acts], |&s| s);
                    if best_i != idx {
                        slice.swap(idx, best_i);
                        scores.swap(idx, best_i);
                    }
                }
                let action = slice[idx];
                let next = state.apply_move(action);
                let child_d = depth - 1;

                let (score, child_exact) = if idx == 0 {
                    let (s, ex) = self.negamax(&next, child_d, -beta, -alpha, ply + 1, eval);
                    (-s, ex)
                } else {
                    let (ps_raw, pex) =
                        self.negamax(&next, child_d, -alpha - 1, -alpha, ply + 1, eval);
                    let ps = -ps_raw;
                    if !self.aborted && ps > alpha && ps < beta {
                        let (fs_raw, fex) =
                            self.negamax(&next, child_d, -beta, -alpha, ply + 1, eval);
                        (-fs_raw, fex)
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
                    self.record_cutoff(ply, action, depth);
                    let c = cost(self.nodes, start_nodes);
                    self.tt.store(
                        key,
                        Some(action),
                        best_score,
                        depth,
                        Bound::Lower,
                        Certainty::point(child_exact),
                        cur_sel,
                        c,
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

            self.store_all(
                key,
                best_action,
                best_score,
                orig_alpha,
                depth,
                all_exact,
                cur_sel,
                start_nodes,
            );
            return (best_score, all_exact);
        }

        // Deep nodes: table-entry credit, killers, shallow ordering searches, then PVS.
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

        let mut scores = [0i32; 64];
        for i in start_idx..n_acts {
            let a = slice[i];
            let nxt = if pre_etc {
                unsafe { nexts[i].assume_init() }
            } else {
                let n = state.apply_move(a);
                nexts[i].write(n);
                n
            };

            let probe_ce = if pre_etc {
                unsafe { etc_entries[i].assume_init() }
            } else {
                self.tt.probe(nxt.hash())
            };
            let mut credit: i32 = 0;
            if let Some(ce) = probe_ce {
                let usable = ce.certainty == Certainty::Exact
                    || (cur_sel != SEL_EXACT
                        && ce.depth >= req_child_d
                        && ce.selectivity >= cur_sel);
                if !pre_etc && usable && ce.upper < SCORE_INF && -ce.upper >= beta {
                    let is_ex = ce.certainty == Certainty::Exact;
                    let c = cost(self.nodes, start_nodes);
                    self.tt.store(
                        key,
                        Some(a),
                        -ce.upper,
                        depth,
                        Bound::Lower,
                        ce.certainty,
                        cur_sel,
                        c,
                    );
                    return (-ce.upper, is_ex);
                }
                credit = child_entry_credit(&ce, req_child_d, beta, is_endgame_solve);
            }

            scores[i] = if Some(a) == tt_move1 {
                10_000_000
            } else if is_endgame_solve {
                if use_shallow_sort && credit == 0 {
                    self.in_ordering = true;
                    let previous = self.coverage;
                    self.coverage = Coverage::Full;
                    let lo_w = (alpha - 1000).max(-MAX_SCORE);
                    let hi_w = (alpha + 1000).min(MAX_SCORE);
                    let (ss, _) = self.negamax(&nxt, sort_d, -hi_w, -lo_w, ply + 1, eval);
                    self.coverage = previous;
                    self.in_ordering = false;
                    if self.aborted {
                        return (0, false);
                    }
                    (-ss) * 4 + order_move_score(eval, state, a, &nxt, depth)
                } else {
                    credit + order_move_score(eval, state, a, &nxt, depth)
                }
            } else if credit != 0 {
                credit
            } else if Some(a) == k0 {
                1_500_000
            } else if Some(a) == k1 {
                1_200_000
            } else if use_shallow_sort {
                self.in_ordering = true;
                let previous = self.coverage;
                if matches!(previous, Coverage::Selective(_)) {
                    self.coverage = Coverage::Full;
                }
                let bound_hi = (-alpha + 800).min(MAX_SCORE);
                let (ss, _) = self.negamax(&nxt, sort_d, -MAX_SCORE, bound_hi, ply + 1, eval);
                self.coverage = previous;
                self.in_ordering = false;
                if self.aborted {
                    return (0, false);
                }
                (-ss) * 32 + order_move_score(eval, state, a, &nxt, depth)
            } else {
                order_move_score(eval, state, a, &nxt, depth) + (self.history[a.0 as usize] >> 2)
            };
        }

        // Insertion sort of `start_idx..n_acts`, keeping moves and children aligned.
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

        // Without a table move, move #0 completes before any split (YBWC).
        let mut loop_start = start_idx;
        if start_idx == 0 {
            let action0 = slice[0];
            let next0 = unsafe { nexts[0].assume_init() };
            let (s0, ex0) = self.negamax(&next0, depth - 1, -beta, -alpha, ply + 1, eval);
            if self.aborted {
                return (0, false);
            }
            let sc0 = -s0;
            // ETC may already have bounded siblings above this fail-low.
            if sc0 > best_score {
                best_score = sc0;
                best_action = action0;
            }
            if sc0 >= beta {
                self.record_cutoff(ply, action0, depth);
                let c = cost(self.nodes, start_nodes);
                self.tt.store(
                    key,
                    Some(action0),
                    best_score,
                    depth,
                    Bound::Lower,
                    Certainty::point(ex0),
                    cur_sel,
                    c,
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

        // Remaining siblings: a YBWC split when deep and parallel.
        #[cfg(not(target_arch = "wasm32"))]
        let used_ybwc = if depth >= YBWC_MIN_DEPTH
            && n_acts.saturating_sub(loop_start) >= YBWC_MIN_MOVES
            && !self.in_ordering
            && let Some(pool) = self.ybwc.clone()
            && pool.can_split()
        {
            let rem_moves: Vec<(Move, OthelloState)> = (loop_start..n_acts)
                .map(|i| (slice[i], unsafe { nexts[i].assume_init() }))
                .collect();
            let (sp_best_sc, sp_best_act, sp_best_ex, sp_all_ex, _) = self.run_ybwc_split(
                &pool, rem_moves, depth, ply, alpha, beta, is_pv, false, eval,
            );
            // An incomplete sibling set must not publish a bound.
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
                let c = cost(self.nodes, start_nodes);
                self.tt.store(
                    key,
                    Some(best_action),
                    best_score,
                    depth,
                    Bound::Lower,
                    Certainty::point(best_ex),
                    cur_sel,
                    c,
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
                let (ps_raw, pex) =
                    self.negamax(&next, depth - 1, -alpha - 1, -alpha, ply + 1, eval);
                let ps = -ps_raw;
                let (score, child_exact) = if !self.aborted && ps > alpha && ps < beta {
                    let (fs_raw, fex) =
                        self.negamax(&next, depth - 1, -beta, -alpha, ply + 1, eval);
                    (-fs_raw, fex)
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
                    self.record_cutoff(ply, action, depth);
                    let c = cost(self.nodes, start_nodes);
                    self.tt.store(
                        key,
                        Some(action),
                        best_score,
                        depth,
                        Bound::Lower,
                        Certainty::point(child_exact),
                        cur_sel,
                        c,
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

        self.store_all(
            key,
            best_action,
            best_score,
            orig_alpha,
            depth,
            all_exact,
            cur_sel,
            start_nodes,
        );
        (best_score, all_exact)
    }

    /// Store a node whose every move was searched: an upper bound when it failed low against
    /// `orig_alpha` (no witness move), the exact value otherwise.
    #[allow(clippy::too_many_arguments)]
    #[inline]
    fn store_all(
        &mut self,
        key: u64,
        best_action: Move,
        best_score: Score,
        orig_alpha: Score,
        depth: u8,
        all_exact: bool,
        cur_sel: u8,
        start_nodes: u64,
    ) {
        let bound = if best_score <= orig_alpha {
            Bound::Upper
        } else {
            Bound::Exact
        };
        let store_mv = if bound == Bound::Upper {
            None
        } else {
            Some(best_action)
        };
        let c = cost(self.nodes, start_nodes);
        self.tt.store(
            key,
            store_mv,
            best_score,
            depth,
            bound,
            Certainty::point(all_exact),
            cur_sel,
            c,
        );
    }

    fn extract_pv(&self, root: &OthelloState, first: Move, mut depth: u8) -> Vec<Move> {
        // Placements strictly decrease empties. The only other legal action,
        // a pass, must be followed by a placement. A line cannot cycle.
        let mut pv = Vec::with_capacity(depth as usize);
        let mut cur = *root;
        let mut action = first;
        while depth != 0 && cur.is_legal(action) {
            pv.push(action);
            depth -= u8::from(!action.is_pass());
            cur = cur.apply_move(action);
            let Some(next) = self.tt.probe(cur.hash()).and_then(|e| e.move0) else {
                break;
            };
            action = next;
        }
        pv
    }
}
