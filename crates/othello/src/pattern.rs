use crate::board::{Move, Othello, OthelloState, legal_moves_bb, solve_tiny_empties, transform_sq};
use crate::heuristic::HeuristicEval;
use gamecore::{Evaluator, MpcParams, Score};
use std::sync::OnceLock;

/// Number of game-progress stages (`stage = (ply / 5).min(11)` covering plies 0..59).
pub const NUM_STAGES: usize = 12;

/// 11 classic Edax/Egaroucid D4-symmetric pattern families (46 symmetric instances per board).
pub const NUM_PATTERNS: usize = 11;

pub struct PatternSpec {
    pub name: &'static str,
    pub base_cells: &'static [u8],
    /// D4 symmetry indices producing distinct board instances.
    pub syms: &'static [u8],
    pub size: usize, // 3^len
}

pub const PATTERN_SPECS: [PatternSpec; NUM_PATTERNS] = [
    // 0: Edge + 2 X-squares (10 cells, 4 rotations: id, flip_v, transp, transp+flip_h)
    PatternSpec {
        name: "edge_2x",
        base_cells: &[0, 1, 2, 3, 4, 5, 6, 7, 9, 14],
        syms: &[0, 2, 4, 5],
        size: 59_049,
    },
    // 1: 3x3 Corner (9 cells, 4 corners)
    PatternSpec {
        name: "corner_3x3",
        base_cells: &[0, 1, 2, 8, 9, 10, 16, 17, 18],
        syms: &[0, 1, 2, 3],
        size: 19_683,
    },
    // 2: 2x5 Corner rectangle (10 cells, all 8 D4 symmetries)
    PatternSpec {
        name: "corner_2x5",
        base_cells: &[0, 1, 2, 3, 4, 8, 9, 10, 11, 12],
        syms: &[0, 1, 2, 3, 4, 5, 6, 7],
        size: 59_049,
    },
    // 3: Row/Col 2 (8 cells, 4 rotations)
    PatternSpec {
        name: "hv2",
        base_cells: &[8, 9, 10, 11, 12, 13, 14, 15],
        syms: &[0, 2, 4, 5],
        size: 6_561,
    },
    // 4: Row/Col 3 (8 cells, 4 rotations)
    PatternSpec {
        name: "hv3",
        base_cells: &[16, 17, 18, 19, 20, 21, 22, 23],
        syms: &[0, 2, 4, 5],
        size: 6_561,
    },
    // 5: Row/Col 4 (8 cells, 4 rotations)
    PatternSpec {
        name: "hv4",
        base_cells: &[24, 25, 26, 27, 28, 29, 30, 31],
        syms: &[0, 2, 4, 5],
        size: 6_561,
    },
    // 6: Main diagonal (8 cells, 2 diagonals)
    PatternSpec {
        name: "diag8",
        base_cells: &[0, 9, 18, 27, 36, 45, 54, 63],
        syms: &[0, 1],
        size: 6_561,
    },
    // 7: 7-cell diagonal (7 cells, 4 instances)
    PatternSpec {
        name: "diag7",
        base_cells: &[1, 10, 19, 28, 37, 46, 55],
        syms: &[0, 1, 2, 3],
        size: 2_187,
    },
    // 8: 6-cell diagonal (6 cells, 4 instances)
    PatternSpec {
        name: "diag6",
        base_cells: &[2, 11, 20, 29, 38, 47],
        syms: &[0, 1, 2, 3],
        size: 729,
    },
    // 9: 5-cell diagonal (5 cells, 4 instances)
    PatternSpec {
        name: "diag5",
        base_cells: &[3, 12, 21, 30, 39],
        syms: &[0, 1, 2, 3],
        size: 243,
    },
    // 10: 4-cell diagonal (4 cells, 4 instances)
    PatternSpec {
        name: "diag4",
        base_cells: &[4, 13, 22, 31],
        syms: &[0, 1, 2, 3],
        size: 81,
    },
];

/// Total weights per stage: sum(3^len) + 2 scalar terms (bias, mobility_diff).
pub const PATTERN_TABLE_STRIDE: usize =
    59_049 + 19_683 + 59_049 + 6_561 * 4 + 2_187 + 729 + 243 + 81;
pub const STAGE_STRIDE: usize = PATTERN_TABLE_STRIDE + 2;
pub const TOTAL_PATTERN_WEIGHTS: usize = STAGE_STRIDE * NUM_STAGES;
pub const NUM_INSTANCES: usize = 46;

pub struct CompiledInstance {
    pub offset: usize,
    pub len: usize,
    pub cells: [u8; 10],
}

fn compiled_instances() -> &'static [CompiledInstance; NUM_INSTANCES] {
    static CACHE: OnceLock<[CompiledInstance; NUM_INSTANCES]> = OnceLock::new();
    CACHE.get_or_init(|| {
        let mut out: Vec<CompiledInstance> = Vec::with_capacity(NUM_INSTANCES);
        let mut offset = 0usize;
        for spec in &PATTERN_SPECS {
            for &sym in spec.syms {
                let mut cells = [0u8; 10];
                for (i, &c) in spec.base_cells.iter().enumerate() {
                    cells[i] = transform_sq(c, sym);
                }
                out.push(CompiledInstance {
                    offset,
                    len: spec.base_cells.len(),
                    cells,
                });
            }
            offset += spec.size;
        }
        assert_eq!(offset, PATTERN_TABLE_STRIDE);
        assert_eq!(out.len(), NUM_INSTANCES);
        out.try_into().ok().expect("exact instance count")
    })
}

/// Extract all 46 flat feature indices (relative to a single stage table) for `(me, opp)`.
#[inline]
pub fn extract_pattern_indices(me: u64, opp: u64, out: &mut [u32; NUM_INSTANCES]) {
    let insts = compiled_instances();
    for (i, inst) in insts.iter().enumerate() {
        let mut idx = 0u32;
        for k in 0..inst.len {
            let sq = inst.cells[k];
            let my_bit = ((me >> sq) & 1) as u32;
            let opp_bit = ((opp >> sq) & 1) as u32;
            // 0 = empty, 1 = me, 2 = opp
            idx = idx * 3 + my_bit + (opp_bit << 1);
        }
        out[i] = (inst.offset as u32) + idx;
    }
}

/// Calibrated Multi-ProbCut table entry `(shallow_depth, a, b, sigma)` indexed by `(stage, depth)`.
#[derive(Debug, Clone, Copy, Default)]
pub struct MpcEntry {
    pub shallow_depth: u8,
    pub a: f32,
    pub b: f32,
    pub sigma: f32,
}

/// Multi-stage D4-symmetric Pattern Network Evaluator (Edax/Egaroucid architecture).
/// Weights are stored as fixed-point `i16` in centi-discs (`100 = 1.00 disc`).
#[derive(Clone)]
pub struct PatternEval {
    /// Length = `TOTAL_PATTERN_WEIGHTS` (`NUM_STAGES * STAGE_STRIDE`).
    pub weights: Vec<i16>,
    /// Optional calibrated MPC entries keyed by `(stage, depth)` for depths `4..=16`.
    pub mpc_table: Vec<(u8, u8, MpcEntry)>,
    pub mpc_t_sigma: f32,
}

impl PatternEval {
    pub fn new(weights: Vec<i16>, mpc_table: Vec<(u8, u8, MpcEntry)>) -> Self {
        assert_eq!(weights.len(), TOTAL_PATTERN_WEIGHTS);
        Self {
            weights,
            mpc_table,
            mpc_t_sigma: 1.75,
        }
    }

    #[inline]
    pub const fn stage_for_ply(ply: u16) -> usize {
        let s = (ply / 5) as usize;
        if s >= NUM_STAGES { NUM_STAGES - 1 } else { s }
    }

    #[inline]
    pub fn evaluate_planes(&self, me: u64, opp: u64, ply: u16) -> Score {
        let stage = Self::stage_for_ply(ply);
        let base = stage * STAGE_STRIDE;
        let table = &self.weights[base..base + STAGE_STRIDE];
        let mut idxs = [0u32; NUM_INSTANCES];
        extract_pattern_indices(me, opp, &mut idxs);

        let mut acc: i32 = table[PATTERN_TABLE_STRIDE] as i32; // bias
        for &idx in &idxs {
            acc += unsafe { *table.get_unchecked(idx as usize) } as i32;
        }
        let mob_w = table[PATTERN_TABLE_STRIDE + 1] as i32;
        if mob_w != 0 {
            let my_mob = legal_moves_bb(me, opp).count_ones() as i32;
            let opp_mob = legal_moves_bb(opp, me).count_ones() as i32;
            acc += (my_mob - opp_mob) * mob_w;
        }
        acc.clamp(-6350, 6350)
    }
}

impl Evaluator<Othello> for PatternEval {
    #[inline]
    fn evaluate(&self, state: &OthelloState) -> Score {
        let (me, opp) = state.me_opp();
        self.evaluate_planes(me, opp, state.ply())
    }

    fn policy(&self, state: &OthelloState, actions: &[Move], out_priors: &mut [f32]) {
        if actions.is_empty() {
            return;
        }
        if actions.len() == 1 {
            out_priors[0] = 1.0;
            return;
        }
        // Softmax over 1-ply child pattern evaluations (gives strong MCTS priors!)
        let mut max_s = f32::NEG_INFINITY;
        for (i, &act) in actions.iter().enumerate() {
            let next = state.apply_move(act);
            let s = if next.turn == state.turn {
                self.evaluate(&next)
            } else {
                -self.evaluate(&next)
            } as f32
                / 600.0;
            out_priors[i] = s;
            if s > max_s {
                max_s = s;
            }
        }
        let mut sum = 0.0f32;
        for p in out_priors.iter_mut().take(actions.len()) {
            *p = (*p - max_s).exp();
            sum += *p;
        }
        if sum > 0.0 {
            for p in out_priors.iter_mut().take(actions.len()) {
                *p /= sum;
            }
        }
    }

    #[inline]
    fn move_order_hint(&self, state: &OthelloState, action: Move) -> i32 {
        HeuristicEval.move_order_hint(state, action)
    }

    #[inline]
    fn mpc_params(&self, ply: u16, depth: u8) -> Option<MpcParams> {
        let stage = Self::stage_for_ply(ply) as u8;
        for &(st, d, e) in &self.mpc_table {
            if st == stage && d == depth && e.sigma > 1.0 && e.a > 0.2 {
                return Some(MpcParams {
                    shallow_depth: e.shallow_depth,
                    a: e.a,
                    b: e.b,
                    sigma: e.sigma,
                    t_sigma: self.mpc_t_sigma,
                });
            }
        }
        None
    }

    #[inline]
    fn fast_exact_leaf(
        &self,
        state: &OthelloState,
        alpha: Score,
        beta: Score,
        nodes: &mut u64,
    ) -> Option<Score> {
        if state.empty_count() <= 4 {
            let (me, opp) = state.me_opp();
            Some(solve_tiny_empties(me, opp, alpha, beta, false, nodes))
        } else {
            None
        }
    }
}
