use crate::board::{Othello, OthelloState, transform_bb};
use crate::heuristic::HeuristicEval;
use gamecore::{ActionBuf, AlphaBetaEngine, Game, SearchBudget};
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use std::collections::HashSet;

/// Deterministic balanced 8-ply XOT opening suite for fair opening-book-free benchmarking.
///
/// Every generated opening is deduplicated across all 8 D4 symmetries and filtered
/// so that a shallow search rates it within `|score| <= 400` (±4 discs), ensuring
/// true out-of-distribution strategic fairness.
pub fn generate_xot_openings(count: usize, seed: u64) -> Vec<OthelloState> {
    let mut rng = StdRng::seed_from_u64(seed);
    let mut seen: HashSet<(u64, u64)> = HashSet::new();
    let mut out = Vec::with_capacity(count);
    let mut ab = AlphaBetaEngine::<Othello>::new(2);
    let mut buf = ActionBuf::new();

    while out.len() < count {
        let mut s = OthelloState::INITIAL;
        let mut ok = true;
        for _ in 0..8 {
            if Othello::terminal(&s).is_some() {
                ok = false;
                break;
            }
            Othello::legal_actions(&s, &mut buf);
            let slice = buf.as_slice();
            if slice.is_empty() {
                ok = false;
                break;
            }
            let act = slice[rng.gen_range(0..slice.len())];
            s = Othello::apply(&s, act);
        }
        if !ok || Othello::terminal(&s).is_some() {
            continue;
        }
        let (me, opp) = s.me_opp();
        let canonical = (0..8u8)
            .map(|sym| (transform_bb(me, sym), transform_bb(opp, sym)))
            .min()
            .unwrap();
        if !seen.insert(canonical) {
            continue;
        }
        let res = ab.search(&s, SearchBudget::depth(4), &HeuristicEval);
        if res.score.abs() <= 400 {
            out.push(s);
        }
    }
    out
}
