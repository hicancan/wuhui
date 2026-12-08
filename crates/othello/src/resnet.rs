use crate::board::{Move, Othello, OthelloState, legal_moves_bb, solve_tiny_empties};
use crate::heuristic::HeuristicEval;
use gamecore::{Evaluator, Score, TranspositionTable};

/// Pure-Rust compact SE-ResNet (Policy + Value heads), zero external ML runtime deps.
///
/// Architecture (BatchNorm folded into Conv weights at export):
/// - Input: `3 x 8 x 8` (`me`, `opp`, `legal_moves`)
/// - Stem: `Conv2d(3 -> C, 3x3, pad=1)` + ReLU
/// - `B` Residual Blocks with Squeeze-Excitation (`C -> C/4 -> C`)
/// - Policy head: `Conv1x1(C -> 2)` + ReLU + `Linear(128 -> 65)` + masked Softmax
/// - Value head: `Conv1x1(C -> 1)` + ReLU + `Linear(64 -> 64)` + ReLU + `Linear(64 -> 1)` -> `6400 * tanh`
#[derive(Clone)]
pub struct SeResBlock {
    pub conv1_w: Vec<f32>, // [C, C, 3, 3]
    pub conv1_b: Vec<f32>, // [C]
    pub conv2_w: Vec<f32>, // [C, C, 3, 3]
    pub conv2_b: Vec<f32>, // [C]
    pub se_fc1_w: Vec<f32>, // [C_se, C]
    pub se_fc1_b: Vec<f32>, // [C_se]
    pub se_fc2_w: Vec<f32>, // [C, C_se]
    pub se_fc2_b: Vec<f32>, // [C]
}

#[derive(Clone)]
pub struct ResNetEval {
    pub channels: usize,
    pub se_channels: usize,
    pub stem_w: Vec<f32>, // [C, 3, 3, 3]
    pub stem_b: Vec<f32>, // [C]
    pub blocks: Vec<SeResBlock>,
    pub pol_conv_w: Vec<f32>, // [2, C]
    pub pol_conv_b: Vec<f32>, // [2]
    pub pol_fc_w: Vec<f32>,   // [65, 128]
    pub pol_fc_b: Vec<f32>,   // [65]
    pub val_conv_w: Vec<f32>, // [1, C]
    pub val_conv_b: Vec<f32>, // [1]
    pub val_fc1_w: Vec<f32>,  // [64, 64]
    pub val_fc1_b: Vec<f32>,  // [64]
    pub val_fc2_w: Vec<f32>,  // [64]
    pub val_fc2_b: f32,
}

impl ResNetEval {
    fn conv3x3(
        input: &[f32],
        in_c: usize,
        out_c: usize,
        w: &[f32],
        b: &[f32],
        out: &mut [f32],
    ) {
        for oc in 0..out_c {
            let bias = b[oc];
            let out_plane = &mut out[oc * 64..(oc + 1) * 64];
            out_plane.fill(bias);
            let w_oc = &w[oc * in_c * 9..(oc + 1) * in_c * 9];
            for ic in 0..in_c {
                let in_plane = &input[ic * 64..(ic + 1) * 64];
                let k = &w_oc[ic * 9..(ic + 1) * 9];
                for r in 0..8isize {
                    for c in 0..8isize {
                        let mut acc = 0.0f32;
                        for dr in -1..=1isize {
                            let nr = r + dr;
                            if !(0..8).contains(&nr) {
                                continue;
                            }
                            let row_off = (nr as usize) * 8;
                            let k_row = ((dr + 1) as usize) * 3;
                            for dc in -1..=1isize {
                                let nc = c + dc;
                                if !(0..8).contains(&nc) {
                                    continue;
                                }
                                acc += in_plane[row_off + (nc as usize)]
                                    * k[k_row + ((dc + 1) as usize)];
                            }
                        }
                        out_plane[(r as usize) * 8 + (c as usize)] += acc;
                    }
                }
            }
        }
    }

    pub fn forward(&self, state: &OthelloState) -> ([f32; 65], Score) {
        let c = self.channels;
        let (me, opp) = state.me_opp();
        let legal = legal_moves_bb(me, opp);

        let mut inp = [0.0f32; 3 * 64];
        for sq in 0..64 {
            let bit = 1u64 << sq;
            if (me & bit) != 0 {
                inp[sq] = 1.0;
            }
            if (opp & bit) != 0 {
                inp[64 + sq] = 1.0;
            }
            if (legal & bit) != 0 {
                inp[128 + sq] = 1.0;
            }
        }

        let mut cur = vec![0.0f32; c * 64];
        let mut tmp1 = vec![0.0f32; c * 64];
        let mut tmp2 = vec![0.0f32; c * 64];

        // Stem
        Self::conv3x3(&inp, 3, c, &self.stem_w, &self.stem_b, &mut cur);
        for x in &mut cur {
            if *x < 0.0 {
                *x = 0.0;
            }
        }

        // SE-ResBlocks
        let mut gap = vec![0.0f32; c];
        let mut se_mid = vec![0.0f32; self.se_channels];
        for blk in &self.blocks {
            Self::conv3x3(&cur, c, c, &blk.conv1_w, &blk.conv1_b, &mut tmp1);
            for x in &mut tmp1 {
                if *x < 0.0 {
                    *x = 0.0;
                }
            }
            Self::conv3x3(&tmp1, c, c, &blk.conv2_w, &blk.conv2_b, &mut tmp2);

            // Global average pooling
            for ch in 0..c {
                let s: f32 = tmp2[ch * 64..(ch + 1) * 64].iter().sum();
                gap[ch] = s * (1.0 / 64.0);
            }
            // SE FC1 + ReLU
            for i in 0..self.se_channels {
                let mut acc = blk.se_fc1_b[i];
                let row = &blk.se_fc1_w[i * c..(i + 1) * c];
                for j in 0..c {
                    acc += row[j] * gap[j];
                }
                se_mid[i] = acc.max(0.0);
            }
            // SE FC2 + Sigmoid + Scale + Residual + ReLU
            for ch in 0..c {
                let mut acc = blk.se_fc2_b[ch];
                let row = &blk.se_fc2_w[ch * self.se_channels..(ch + 1) * self.se_channels];
                for j in 0..self.se_channels {
                    acc += row[j] * se_mid[j];
                }
                let gate = 1.0 / (1.0 + (-acc).exp());
                let dst = &mut cur[ch * 64..(ch + 1) * 64];
                let src = &tmp2[ch * 64..(ch + 1) * 64];
                for k in 0..64 {
                    dst[k] = (dst[k] + src[k] * gate).max(0.0);
                }
            }
        }

        // Policy head: Conv1x1(C -> 2) + ReLU + Linear(128 -> 65)
        let mut pol_feat = [0.0f32; 128];
        for oc in 0..2 {
            let bias = self.pol_conv_b[oc];
            let w_row = &self.pol_conv_w[oc * c..(oc + 1) * c];
            for sq in 0..64 {
                let mut acc = bias;
                for ch in 0..c {
                    acc += cur[ch * 64 + sq] * w_row[ch];
                }
                pol_feat[oc * 64 + sq] = acc.max(0.0);
            }
        }
        let mut logits = [0.0f32; 65];
        for o in 0..65 {
            let mut acc = self.pol_fc_b[o];
            let row = &self.pol_fc_w[o * 128..(o + 1) * 128];
            for i in 0..128 {
                acc += row[i] * pol_feat[i];
            }
            logits[o] = acc;
        }

        // Value head: Conv1x1(C -> 1) + ReLU + Linear(64 -> 64) + ReLU + Linear(64 -> 1)
        let mut val_feat = [0.0f32; 64];
        for sq in 0..64 {
            let mut acc = self.val_conv_b[0];
            for ch in 0..c {
                acc += cur[ch * 64 + sq] * self.val_conv_w[ch];
            }
            val_feat[sq] = acc.max(0.0);
        }
        let mut vh = [0.0f32; 64];
        for i in 0..64 {
            let mut acc = self.val_fc1_b[i];
            let row = &self.val_fc1_w[i * 64..(i + 1) * 64];
            for j in 0..64 {
                acc += row[j] * val_feat[j];
            }
            vh[i] = acc.max(0.0);
        }
        let mut v_out = self.val_fc2_b;
        for i in 0..64 {
            v_out += self.val_fc2_w[i] * vh[i];
        }
        let score = (v_out.tanh() * 6400.0).round() as Score;
        (logits, score.clamp(-6350, 6350))
    }
}

impl Evaluator<Othello> for ResNetEval {
    fn evaluate(&self, state: &OthelloState) -> Score {
        self.forward(state).1
    }

    fn evaluate_with_policy(
        &self,
        state: &OthelloState,
        actions: &[Move],
        out_priors: &mut [f32],
    ) -> Score {
        let (logits, score) = self.forward(state);
        if actions.is_empty() {
            return score;
        }
        let mut max_l = f32::NEG_INFINITY;
        for (i, &act) in actions.iter().enumerate() {
            let l = logits[act.0.min(64) as usize];
            out_priors[i] = l;
            if l > max_l {
                max_l = l;
            }
        }
        let mut sum = 0.0f32;
        for p in out_priors.iter_mut().take(actions.len()) {
            *p = (*p - max_l).exp();
            sum += *p;
        }
        if sum > 0.0 {
            for p in out_priors.iter_mut().take(actions.len()) {
                *p /= sum;
            }
        }
        score
    }

    fn policy(&self, state: &OthelloState, actions: &[Move], out_priors: &mut [f32]) {
        let _ = self.evaluate_with_policy(state, actions, out_priors);
    }

    #[inline]
    fn move_order_hint(&self, state: &OthelloState, action: Move) -> i32 {
        HeuristicEval.move_order_hint(state, action)
    }

    #[inline]
    fn budget_check_mask(&self) -> u64 {
        3
    }

    #[inline]
    fn fast_exact_leaf(
        &self,
        state: &OthelloState,
        _depth: u8,
        alpha: Score,
        beta: Score,
        _tt: &TranspositionTable<Othello>,
        _can_split: bool,
        nodes: &mut u64,
        _aborted: &mut bool,
        _should_stop: &mut dyn FnMut(u64) -> bool,
    ) -> Option<Score> {
        if state.empty_count() <= 4 {
            let (me, opp) = state.me_opp();
            Some(solve_tiny_empties(me, opp, alpha, beta, false, nodes))
        } else {
            None
        }
    }
}
