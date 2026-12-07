use crate::budget::{MoveEval, SearchBudget, SearchResult, Stopwatch};
use crate::eval::Evaluator;
use crate::game::{ActionBuf, Certainty, Game, Score};
use rand::Rng;

/// AlphaZero-style PUCT MCTS with MCTS-Solver exact terminal propagation.
///
/// Unified with `AlphaBetaEngine`: consumes `SearchBudget`, evaluates in the same
/// centi-unit score space, and naturally emits `Certainty::Exact` whenever all root
/// branches prove out to terminal leaves.
pub struct MctsEngine<G: Game> {
    pub c_puct: f32,
    pub dirichlet_alpha: f32,
    pub dirichlet_eps: f32,
    _marker: std::marker::PhantomData<G>,
}

struct Node<G: Game> {
    state: G::State,
    action: G::Action,
    parent: Option<usize>,
    first_child: usize,
    num_children: u16,
    prior: f32,
    visits: u32,
    value_sum: f64,
    /// Exact minimax value from `current_player(state)`'s perspective once proven.
    solved: Option<Score>,
    expanded: bool,
}

impl<G: Game> MctsEngine<G> {
    pub fn new() -> Self {
        Self {
            c_puct: 1.5,
            dirichlet_alpha: 0.3,
            dirichlet_eps: 0.0,
            _marker: std::marker::PhantomData,
        }
    }

    pub fn with_c_puct(mut self, c_puct: f32) -> Self {
        self.c_puct = c_puct;
        self
    }

    pub fn with_root_noise(mut self, alpha: f32, eps: f32) -> Self {
        self.dirichlet_alpha = alpha;
        self.dirichlet_eps = eps;
        self
    }

    #[inline]
    fn score_to_q(score: Score) -> f64 {
        (score as f64) / (G::MAX_SCORE.max(1) as f64)
    }

    #[inline]
    fn q_to_score(q: f64) -> Score {
        (q * (G::MAX_SCORE as f64)).round() as Score
    }

    pub fn search<E: Evaluator<G>>(
        &self,
        root: &G::State,
        budget: SearchBudget,
        eval: &E,
    ) -> SearchResult<G::Action> {
        let sw = Stopwatch::start_new();
        let max_time_ms = budget.max_time_ms.map(|m| m as f64);
        let max_sims = budget.max_nodes.unwrap_or(if max_time_ms.is_some() {
            10_000_000
        } else {
            800
        });

        let mut nodes: Vec<Node<G>> = Vec::with_capacity(4096);
        nodes.push(Node {
            state: *root,
            action: G::Action::default(),
            parent: None,
            first_child: 0,
            num_children: 0,
            prior: 1.0,
            visits: 0,
            value_sum: 0.0,
            solved: G::terminal(root),
            expanded: false,
        });

        let mut actions = ActionBuf::new();
        let mut priors = [0.0f32; 65];

        // Expand root immediately
        self.expand(&mut nodes, 0, eval, &mut actions, &mut priors);

        // Optional Dirichlet-like exploration noise at root (used during self-play)
        if self.dirichlet_eps > 0.0 && nodes[0].num_children > 1 {
            let mut rng = rand::thread_rng();
            let fc = nodes[0].first_child;
            let nc = nodes[0].num_children as usize;
            let mut noise = vec![0.0f32; nc];
            let mut sum = 0.0f32;
            for x in &mut noise {
                // Gamma-like sample via inverse transform approximation
                let u: f32 = rng.gen_range(1e-4..1.0);
                let g = (-u.ln()).powf(1.0 / self.dirichlet_alpha.max(0.05));
                *x = g;
                sum += g;
            }
            if sum > 0.0 {
                for i in 0..nc {
                    let old_p = nodes[fc + i].prior;
                    nodes[fc + i].prior =
                        (1.0 - self.dirichlet_eps) * old_p + self.dirichlet_eps * (noise[i] / sum);
                }
            }
        }

        let mut sims: u64 = 0;
        let mut max_depth_reached: usize = 1;

        let check_mask = eval.budget_check_mask() & 63;
        while sims < max_sims {
            if nodes[0].solved.is_some() {
                break;
            }
            if (sims & check_mask) == 0
                && let Some(ms) = max_time_ms
                && sw.elapsed_ms() >= ms
            {
                break;
            }

            // 1. Selection
            let mut cur = 0usize;
            let mut depth = 0usize;
            while nodes[cur].expanded && nodes[cur].num_children > 0 && nodes[cur].solved.is_none() {
                let fc = nodes[cur].first_child;
                let nc = nodes[cur].num_children as usize;
                let parent_sqrt = ((nodes[cur].visits.max(1)) as f64).sqrt();
                let parent_player = G::current_player(&nodes[cur].state);

                let mut best_child = fc;
                let mut best_ucb = f64::NEG_INFINITY;
                for i in 0..nc {
                    let c_idx = fc + i;
                    let c = &nodes[c_idx];
                    let sign = if G::current_player(&c.state) == parent_player {
                        1.0
                    } else {
                        -1.0
                    };
                    let q = if let Some(exact_s) = c.solved {
                        sign * Self::score_to_q(exact_s)
                    } else if c.visits > 0 {
                        sign * (c.value_sum / (c.visits as f64))
                    } else {
                        0.0
                    };
                    let u = (self.c_puct as f64) * (c.prior as f64) * parent_sqrt
                        / (1.0 + c.visits as f64);
                    let score = q + u;
                    if score > best_ucb {
                        best_ucb = score;
                        best_child = c_idx;
                    }
                }
                cur = best_child;
                depth += 1;
            }
            if depth > max_depth_reached {
                max_depth_reached = depth;
            }

            // 2. Expansion & Evaluation
            let leaf_val_q = if let Some(exact_s) = nodes[cur].solved {
                Self::score_to_q(exact_s)
            } else {
                let score = self.expand(&mut nodes, cur, eval, &mut actions, &mut priors);
                Self::score_to_q(score)
            };

            // 3. Backup + MCTS-Solver exact propagation
            let mut v = leaf_val_q;
            let mut idx = cur;
            loop {
                nodes[idx].visits += 1;
                nodes[idx].value_sum += v;

                // Try propagating exact minimax value if all children are solved
                if nodes[idx].solved.is_none() && nodes[idx].expanded && nodes[idx].num_children > 0 {
                    let fc = nodes[idx].first_child;
                    let nc = nodes[idx].num_children as usize;
                    let p = G::current_player(&nodes[idx].state);
                    let mut all_solved = true;
                    let mut best_exact = -G::MAX_SCORE - 1;
                    for i in 0..nc {
                        let c = &nodes[fc + i];
                        if let Some(cs) = c.solved {
                            let sign = if G::current_player(&c.state) == p {
                                1
                            } else {
                                -1
                            };
                            let val = sign * cs;
                            if val > best_exact {
                                best_exact = val;
                            }
                        } else {
                            all_solved = false;
                            break;
                        }
                    }
                    if all_solved {
                        nodes[idx].solved = Some(best_exact);
                    }
                }

                if let Some(parent) = nodes[idx].parent {
                    let same_player =
                        G::current_player(&nodes[parent].state) == G::current_player(&nodes[idx].state);
                    if !same_player {
                        v = -v;
                    }
                    idx = parent;
                } else {
                    break;
                }
            }

            sims += 1;
        }

        // Collect root children statistics
        let fc = nodes[0].first_child;
        let nc = nodes[0].num_children as usize;
        let root_player = G::current_player(root);

        let mut move_evals = Vec::with_capacity(nc);
        for i in 0..nc {
            let c = &nodes[fc + i];
            let sign = if G::current_player(&c.state) == root_player {
                1
            } else {
                -1
            };
            let (score, certainty) = if let Some(es) = c.solved {
                (sign * es, Certainty::Exact)
            } else if c.visits > 0 {
                (Self::q_to_score((sign as f64) * (c.value_sum / (c.visits as f64))), Certainty::Heuristic)
            } else {
                (0, Certainty::Heuristic)
            };
            move_evals.push(MoveEval {
                action: c.action,
                score,
                certainty,
                visits: c.visits,
                prior: c.prior,
            });
        }

        // Sort: if root solved exact, sort by exact score; else sort by visits then score
        let root_certainty = if nodes[0].solved.is_some() {
            Certainty::Exact
        } else {
            Certainty::Heuristic
        };
        if root_certainty == Certainty::Exact {
            move_evals.sort_by(|a, b| b.score.cmp(&a.score).then(b.visits.cmp(&a.visits)));
        } else {
            move_evals.sort_by(|a, b| b.visits.cmp(&a.visits).then(b.score.cmp(&a.score)));
        }

        let best = &move_evals[0];
        let best_action = best.action;
        let best_score = nodes[0].solved.unwrap_or(best.score);

        // Extract PV by following most-visited (or best exact) child
        let mut pv = Vec::new();
        let mut cur = 0usize;
        for _ in 0..32 {
            if !nodes[cur].expanded || nodes[cur].num_children == 0 {
                break;
            }
            let c_start = nodes[cur].first_child;
            let c_len = nodes[cur].num_children as usize;
            let p = G::current_player(&nodes[cur].state);
            let best_idx = (c_start..c_start + c_len).max_by_key(|&i| {
                let c = &nodes[i];
                let exact_key = c.solved.map(|s| {
                    let sign = if G::current_player(&c.state) == p { 1 } else { -1 };
                    (1, sign * s)
                }).unwrap_or((0, 0));
                (if nodes[cur].solved.is_some() { exact_key.0 } else { 0 }, exact_key.1, c.visits)
            });
            if let Some(next_idx) = best_idx {
                if nodes[next_idx].visits == 0 && nodes[next_idx].solved.is_none() {
                    break;
                }
                pv.push(nodes[next_idx].action);
                cur = next_idx;
            } else {
                break;
            }
        }

        SearchResult {
            best_action,
            score: best_score,
            certainty: root_certainty,
            depth: max_depth_reached.min(255) as u8,
            nodes: sims,
            elapsed_ms: sw.elapsed_ms(),
            pv,
            move_evals,
        }
    }

    fn expand<E: Evaluator<G>>(
        &self,
        nodes: &mut Vec<Node<G>>,
        idx: usize,
        eval: &E,
        actions: &mut ActionBuf<G::Action>,
        priors: &mut [f32; 65],
    ) -> Score {
        let state = nodes[idx].state;
        if let Some(term) = G::terminal(&state) {
            nodes[idx].solved = Some(term);
            nodes[idx].expanded = true;
            return term;
        }

        actions.clear();
        G::legal_actions(&state, actions);
        let slice = actions.as_slice();
        let n = slice.len();

        let mut heap_priors;
        let prior_slice = if n <= 65 {
            &mut priors[..n]
        } else {
            heap_priors = vec![0.0f32; n];
            &mut heap_priors[..n]
        };

        let val = eval.evaluate_with_policy(&state, slice, prior_slice);

        let first_child = nodes.len();
        nodes[idx].first_child = first_child;
        nodes[idx].num_children = n as u16;
        nodes[idx].expanded = true;

        for (i, &act) in slice.iter().enumerate() {
            let next_state = G::apply(&state, act);
            let solved = G::terminal(&next_state);
            nodes.push(Node {
                state: next_state,
                action: act,
                parent: Some(idx),
                first_child: 0,
                num_children: 0,
                prior: prior_slice[i].max(1e-4),
                visits: 0,
                value_sum: 0.0,
                solved,
                expanded: solved.is_some(),
            });
        }

        val
    }
}

impl<G: Game> Default for MctsEngine<G> {
    fn default() -> Self {
        Self::new()
    }
}
