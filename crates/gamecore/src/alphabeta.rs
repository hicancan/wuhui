use crate::budget::{MoveEval, SearchBudget, SearchResult, Stopwatch};
use crate::eval::Evaluator;
use crate::game::{ActionBuf, Certainty, Game, SCORE_INF, Score};
use crate::tt::{Bound, TranspositionTable};

const MAX_PLY: usize = 128;

/// Budget-driven Iterative Deepening PVS Alpha-Beta engine.
///
/// Unified mechanism:
/// - Midgame heuristic search and exact endgame solving share the same loop and score space.
/// - Whenever a full iteration proves `Certainty::Exact` (every determining branch reached
///   `Game::terminal`), deepening stops automatically with zero hardcoded endgame move thresholds.
/// - Supports optional statistically calibrated Multi-ProbCut (MPC) and optional chance nodes
///   (`G::HAS_CHANCE`, compiled out at zero cost for deterministic games).
pub struct AlphaBetaEngine<G: Game> {
    tt: TranspositionTable<G::Action>,
    killers: [[Option<G::Action>; 2]; MAX_PLY],
    nodes: u64,
    aborted: bool,
    stopwatch: Stopwatch,
    max_time_ms: Option<f64>,
    max_nodes: Option<u64>,
    use_mpc: bool,
}

impl<G: Game> AlphaBetaEngine<G> {
    pub fn new(tt_mb: usize) -> Self {
        Self {
            tt: TranspositionTable::with_mb(tt_mb),
            killers: [[None; 2]; MAX_PLY],
            nodes: 0,
            aborted: false,
            stopwatch: Stopwatch::start_new(),
            max_time_ms: None,
            max_nodes: None,
            use_mpc: true,
        }
    }

    pub fn with_mpc(mut self, enabled: bool) -> Self {
        self.use_mpc = enabled;
        self
    }

    pub fn clear_tt(&mut self) {
        self.tt.clear();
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
        if (self.nodes & check_mask) == 0
            && let Some(limit_ms) = self.max_time_ms
            && self.stopwatch.elapsed_ms() >= limit_ms
        {
            self.aborted = true;
            return true;
        }
        false
    }

    pub fn search<E: Evaluator<G>>(
        &mut self,
        root: &G::State,
        budget: SearchBudget,
        eval: &E,
    ) -> SearchResult<G::Action> {
        self.tt.new_generation();
        self.killers = [[None; 2]; MAX_PLY];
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

        let mut best_action = root_actions[0];
        let mut best_score: Score = 0;
        let mut best_certainty = Certainty::Heuristic;
        let mut completed_depth: u8 = 0;
        let mut move_scores: Vec<(G::Action, Score, Certainty)> = root_actions
            .iter()
            .map(|&a| (a, 0, Certainty::Heuristic))
            .collect();

        // Single forced action: if analysis isn't needed and no exact score requested, still do a quick
        // shallow search (or full budget if analyze_all_moves) so the UI always gets an accurate eval.
        let max_depth = budget.max_depth.unwrap_or(64);
        let total_budget_ms = self.max_time_ms;

        // If analyzing all moves, reserve up to 70% budget for main search and 30% for full-width move scoring
        // (unless main search solves exact early, in which case remaining time solves other moves too).
        if budget.analyze_all_moves && root_actions.len() > 1 {
            if let Some(ms) = total_budget_ms {
                self.max_time_ms = Some((ms * 0.72).max(15.0));
            }
        }

        let mut ordered = root_actions.clone();
        // Initial static ordering
        ordered.sort_by_key(|&a| -eval.move_order_hint(root, a));

        for depth in 1..=max_depth {
            self.aborted = false;
            let mut alpha = -SCORE_INF;
            let beta = SCORE_INF;
            let mut iter_best = ordered[0];
            let mut iter_score = -SCORE_INF;
            let mut iter_all_exact = true;
            let mut iter_move_scores: Vec<(G::Action, Score, Certainty)> =
                Vec::with_capacity(ordered.len());

            for (idx, &action) in ordered.iter().enumerate() {
                let next = G::apply(root, action);
                let sign = if G::current_player(&next) == G::current_player(root) {
                    1
                } else {
                    -1
                };

                let (score, child_exact) = if idx == 0 {
                    let (s, ex) = if sign == -1 {
                        self.negamax(&next, depth - 1, -beta, -alpha, 1, eval)
                    } else {
                        self.negamax(&next, depth - 1, alpha, beta, 1, eval)
                    };
                    (sign * s, ex)
                } else {
                    // PVS zero-window probe
                    let (probe_s, probe_ex) = if sign == -1 {
                        self.negamax(&next, depth - 1, -alpha - 1, -alpha, 1, eval)
                    } else {
                        self.negamax(&next, depth - 1, alpha, alpha + 1, 1, eval)
                    };
                    let ps = sign * probe_s;
                    if !self.aborted && ps > alpha {
                        let (full_s, full_ex) = if sign == -1 {
                            self.negamax(&next, depth - 1, -beta, -alpha, 1, eval)
                        } else {
                            self.negamax(&next, depth - 1, alpha, beta, 1, eval)
                        };
                        (sign * full_s, full_ex)
                    } else {
                        (ps, probe_ex)
                    }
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
                }
                if score > alpha {
                    alpha = score;
                }
            }

            if self.aborted {
                // Keep partial improvement only if depth == 1 had no prior completed depth.
                if completed_depth == 0 && !iter_move_scores.is_empty() {
                    best_action = iter_best;
                    best_score = iter_score;
                    move_scores = iter_move_scores;
                    completed_depth = 1;
                }
                break;
            }

            best_action = iter_best;
            best_score = iter_score;
            completed_depth = depth;
            best_certainty = if iter_all_exact {
                Certainty::Exact
            } else {
                Certainty::Heuristic
            };
            move_scores = iter_move_scores;

            // Store root entry in TT for PV extraction
            self.tt.store(
                G::hash(root),
                best_action,
                best_score,
                depth,
                Bound::Exact,
                best_certainty,
            );

            // Re-order root moves so best move is searched first next iteration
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

            // Natural termination: the entire root search proved exact to terminal leaves!
            if best_certainty == Certainty::Exact {
                break;
            }
        }

        // Full-width root move evaluation for UI heatmap: give each non-PV move a fair share
        // of the remaining time budget using iterative deepening so every legal square receives
        // its true distinct score (never left at a PVS zero-window upper bound).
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
                let sign = if G::current_player(&next) == G::current_player(root) {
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

        // Sort move_evals descending by score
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
        depth: u8,
        mut alpha: Score,
        beta: Score,
        ply: usize,
        eval: &E,
    ) -> (Score, bool) {
        self.nodes += 1;
        if self.check_budget(eval.budget_check_mask()) {
            return (0, false);
        }

        // 1. Exact terminal check (always exact!)
        if let Some(term) = G::terminal(state) {
            return (term, true);
        }

        // 2. Chance node support (dead-code eliminated when G::HAS_CHANCE == false)
        if G::HAS_CHANCE && G::is_chance(state) {
            return self.expectimax_chance(state, depth, ply, eval);
        }

        // 3. Optional specialized fast exact leaf kernel (e.g. bitboard <= 4 empties)
        if let Some(exact_score) = eval.fast_exact_leaf(state, alpha, beta, &mut self.nodes) {
            return (exact_score, true);
        }

        // 4. Depth limit -> heuristic evaluation
        if depth == 0 {
            return (eval.evaluate(state), false);
        }

        let key = G::hash(state);
        let orig_alpha = alpha;
        let mut tt_move: Option<G::Action> = None;

        // 5. Transposition Table probe
        if let Some(entry) = self.tt.probe(key) {
            tt_move = Some(entry.best_move);
            let usable = entry.certainty == Certainty::Exact || entry.depth >= depth;
            if usable {
                let is_exact = entry.certainty == Certainty::Exact;
                match entry.bound {
                    Bound::Exact => return (entry.score, is_exact),
                    Bound::Lower => {
                        if entry.score >= beta {
                            return (entry.score, is_exact);
                        }
                        if entry.score > alpha {
                            alpha = entry.score;
                        }
                    }
                    Bound::Upper => {
                        if entry.score <= alpha {
                            return (entry.score, is_exact);
                        }
                    }
                    Bound::None => {}
                }
            }
        }

        // 6. Optional statistically calibrated Multi-ProbCut (only on heuristic interior nodes)
        if self.use_mpc
            && depth >= 4
            && beta < G::MAX_SCORE
            && alpha > -G::MAX_SCORE
            && let Some(mpc) = eval.mpc_params(G::ply(state), depth)
        {
            // Upper bound cutoff test
            let bound_hi = ((mpc.t_sigma * mpc.sigma + (beta as f32) - mpc.b) / mpc.a).ceil() as Score;
            if bound_hi < G::MAX_SCORE {
                let (s, _) = self.negamax(state, mpc.shallow_depth, bound_hi - 1, bound_hi, ply, eval);
                if !self.aborted && s >= bound_hi {
                    return (beta, false);
                }
            }
            // Lower bound cutoff test
            let bound_lo = ((-mpc.t_sigma * mpc.sigma + (alpha as f32) - mpc.b) / mpc.a).floor() as Score;
            if bound_lo > -G::MAX_SCORE {
                let (s, _) = self.negamax(state, mpc.shallow_depth, bound_lo, bound_lo + 1, ply, eval);
                if !self.aborted && s <= bound_lo {
                    return (alpha, false);
                }
            }
        }

        // 7. Generate and order legal actions
        let mut actions = ActionBuf::new();
        G::legal_actions(state, &mut actions);
        let slice = actions.as_mut_slice();
        if slice.is_empty() {
            return (eval.evaluate(state), false);
        }

        let k0 = if ply < MAX_PLY { self.killers[ply][0] } else { None };
        let k1 = if ply < MAX_PLY { self.killers[ply][1] } else { None };

        // Fast insertion sort on small action slices (typical Othello branching factor 6..12)
        let mut scores = [0i32; 65];
        let use_stack = slice.len() <= 65;
        if use_stack {
            for (i, &a) in slice.iter().enumerate() {
                scores[i] = if Some(a) == tt_move {
                    1_000_000
                } else if Some(a) == k0 {
                    500_000
                } else if Some(a) == k1 {
                    400_000
                } else {
                    eval.move_order_hint(state, a)
                };
            }
            for i in 1..slice.len() {
                let key_a = slice[i];
                let key_s = scores[i];
                let mut j = i;
                while j > 0 && scores[j - 1] < key_s {
                    slice[j] = slice[j - 1];
                    scores[j] = scores[j - 1];
                    j -= 1;
                }
                slice[j] = key_a;
                scores[j] = key_s;
            }
        }

        let mut best_action = slice[0];
        let mut best_score = -SCORE_INF;
        let mut all_exact = true;
        let cur_player = G::current_player(state);

        for (idx, &action) in slice.iter().enumerate() {
            let next = G::apply(state, action);
            let sign = if G::current_player(&next) == cur_player {
                1
            } else {
                -1
            };

            let (score, child_exact) = if idx == 0 {
                let (s, ex) = if sign == -1 {
                    self.negamax(&next, depth - 1, -beta, -alpha, ply + 1, eval)
                } else {
                    self.negamax(&next, depth - 1, alpha, beta, ply + 1, eval)
                };
                (sign * s, ex)
            } else {
                let (ps_raw, pex) = if sign == -1 {
                    self.negamax(&next, depth - 1, -alpha - 1, -alpha, ply + 1, eval)
                } else {
                    self.negamax(&next, depth - 1, alpha, alpha + 1, ply + 1, eval)
                };
                let ps = sign * ps_raw;
                if !self.aborted && ps > alpha && ps < beta {
                    let (fs_raw, fex) = if sign == -1 {
                        self.negamax(&next, depth - 1, -beta, -alpha, ply + 1, eval)
                    } else {
                        self.negamax(&next, depth - 1, alpha, beta, ply + 1, eval)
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
                let cert = if child_exact {
                    Certainty::Exact
                } else {
                    Certainty::Heuristic
                };
                self.tt.store(key, action, best_score, depth, Bound::Lower, cert);
                return (best_score, child_exact);
            }

            if !child_exact {
                all_exact = false;
            }
            if score > alpha {
                alpha = score;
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
        self.tt.store(key, best_action, best_score, depth, bound, cert);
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
            if let Some(entry) = self.tt.probe(h) {
                let mut actions = ActionBuf::new();
                G::legal_actions(&cur, &mut actions);
                if actions.as_slice().contains(&entry.best_move) {
                    pv.push(entry.best_move);
                    cur = G::apply(&cur, entry.best_move);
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
