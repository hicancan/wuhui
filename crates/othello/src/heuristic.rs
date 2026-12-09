use crate::board::{Move, Othello, OthelloState, legal_moves_bb};
use crate::endgame::{solve_endgame_exact_tt, stability_bounds_windowed};
use gamecore::{Evaluator, Score, TranspositionTable};

const CORNERS: u64 = 0x8100_0000_0000_0081;

// Classic static square priorities for fast move ordering (higher = better)
#[rustfmt::skip]
const ORDER_TABLE: [i32; 64] = [
    120, -25,  20,  10,  10,  20, -25, 120,
    -25, -45,  -5,  -5,  -5,  -5, -45, -25,
     20,  -5,  15,   3,   3,  15,  -5,  20,
     10,  -5,   3,   3,   3,   3,  -5,  10,
     10,  -5,   3,   3,   3,   3,  -5,  10,
     20,  -5,  15,   3,   3,  15,  -5,  20,
    -25, -45,  -5,  -5,  -5,  -5, -45, -25,
    120, -25,  20,  10,  10,  20, -25, 120,
];

/// Fast hand-crafted Othello baseline evaluator (mobility + corners + X/C danger + frontier).
/// Outputs expected disc difference in centi-discs `[-6400, +6400]`.
#[derive(Debug, Default, Clone, Copy)]
pub struct HeuristicEval;

impl HeuristicEval {
    #[inline]
    pub fn frontier_discs(discs: u64, empty: u64) -> i32 {
        const NOT_A: u64 = 0xfefe_fefe_fefe_fefe;
        const NOT_H: u64 = 0x7f7f_7f7f_7f7f_7f7f;
        let adj_empty = ((empty & NOT_H) << 1)
            | ((empty & NOT_A) >> 1)
            | (empty << 8)
            | (empty >> 8)
            | ((empty & NOT_H) << 9)
            | ((empty & NOT_A) >> 9)
            | ((empty & NOT_A) << 7)
            | ((empty & NOT_H) >> 7);
        (discs & adj_empty).count_ones() as i32
    }
}

impl Evaluator<Othello> for HeuristicEval {
    fn evaluate(&self, state: &OthelloState) -> Score {
        let (me, opp) = state.me_opp();
        let occ = me | opp;
        let empty = !occ;
        let empties = empty.count_ones() as i32;

        // 1. Corners
        let my_corners = (me & CORNERS).count_ones() as i32;
        let opp_corners = (opp & CORNERS).count_ones() as i32;
        let corner_score = (my_corners - opp_corners) * 750;

        // 2. X-square & C-square penalties only when the adjacent corner is still empty
        let mut danger = 0i32;
        const CORNER_ADJ: [(u64, u64, u64); 4] = [
            (1u64 << 0, 1u64 << 9, (1u64 << 1) | (1u64 << 8)),
            (1u64 << 7, 1u64 << 14, (1u64 << 6) | (1u64 << 15)),
            (1u64 << 56, 1u64 << 49, (1u64 << 48) | (1u64 << 57)),
            (1u64 << 63, 1u64 << 54, (1u64 << 55) | (1u64 << 62)),
        ];
        for (corner, x_sq, c_sqs) in CORNER_ADJ {
            if (occ & corner) == 0 {
                if (me & x_sq) != 0 {
                    danger -= 340;
                } else if (opp & x_sq) != 0 {
                    danger += 340;
                }
                let my_c = (me & c_sqs).count_ones() as i32;
                let opp_c = (opp & c_sqs).count_ones() as i32;
                danger -= (my_c - opp_c) * 140;
            }
        }

        // 3. Mobility (strongest midgame factor)
        let my_mob = legal_moves_bb(me, opp).count_ones() as i32;
        let opp_mob = legal_moves_bb(opp, me).count_ones() as i32;
        let mob_weight = if empties > 18 { 135 } else { 85 };
        let mob_score = (my_mob - opp_mob) * mob_weight;

        // 4. Frontier (fewer exposed discs = better)
        let my_front = Self::frontier_discs(me, empty);
        let opp_front = Self::frontier_discs(opp, empty);
        let front_score = (opp_front - my_front) * 35;

        // 5. Disc count matters progressively near endgame
        let disc_diff = (me.count_ones() as i32) - (opp.count_ones() as i32);
        let disc_score = if empties <= 16 {
            disc_diff * 70
        } else {
            disc_diff * 5
        };

        // 6. Parity bonus
        let parity = if (empties & 1) == 1 { 60 } else { -60 };

        (corner_score + danger + mob_score + front_score + disc_score + parity).clamp(-6300, 6300)
    }

    #[inline]
    fn move_order_hint(&self, state: &OthelloState, action: Move) -> i32 {
        if action.is_pass() {
            return -1000;
        }
        let sq = action.square();
        let occ = state.black | state.white;
        // If adjacent corner is already occupied, X/C squares are no longer dangerous
        let bonus = match sq {
            1 | 8 | 9 if (occ & (1u64 << 0)) != 0 => 65,
            6 | 14 | 15 if (occ & (1u64 << 7)) != 0 => 65,
            48 | 49 | 57 if (occ & (1u64 << 56)) != 0 => 65,
            54 | 55 | 62 if (occ & (1u64 << 63)) != 0 => 65,
            _ => 0,
        };
        ORDER_TABLE[sq] + bonus
    }

    #[inline]
    fn exact_bounds(&self, state: &OthelloState, alpha: Score, beta: Score) -> Option<(Score, Score)> {
        let (me, opp) = state.me_opp();
        stability_bounds_windowed(me, opp, alpha, beta)
    }

    #[inline]
    fn fast_exact_leaf(
        &self,
        state: &OthelloState,
        depth: u8,
        alpha: Score,
        beta: Score,
        tt: &TranspositionTable<Othello>,
        can_split: bool,
        nodes: &mut u64,
        aborted: &mut bool,
        should_stop: &mut dyn FnMut(u64) -> bool,
    ) -> Option<Score> {
        let e = state.empty_count();
        let is_nws = beta - alpha <= 100 || (beta - alpha <= 200 && (alpha.div_euclid(100) & 1) == 0);
        let max_e = if !is_nws || can_split { 12 } else { 15 };
        if e <= 6 || (e <= max_e && (depth as u32) >= e) {
            let (me, opp) = state.me_opp();
            Some(solve_endgame_exact_tt(
                me,
                opp,
                state.turn,
                alpha,
                beta,
                tt,
                None,
                nodes,
                aborted,
                should_stop,
            ))
        } else {
            None
        }
    }
}
