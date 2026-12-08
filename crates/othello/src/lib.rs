pub mod board;
pub mod endgame;
pub mod format;
pub mod heuristic;
pub mod pattern;
pub mod resnet;
pub mod wipeout;
pub mod xot;

pub use board::{
    Move, Othello, OthelloState, Side, count_last_flip, final_score_centi, flips_bb, hash_planes,
    inverse_sym, legal_moves_bb, odd_quadrant_mask, perft, solve_tiny_empties, stability_bounds,
    stable_discs_mask, transform_bb, transform_sq, transpose,
};
pub use endgame::{
    corner_stability, potential_mobility, solve_endgame_exact, solve_endgame_exact_tt,
    stability_bounds_windowed, weighted_mobility,
};
pub use format::{
    FORMAT_VERSION, FormatError, KIND_PATTERN_NNUE_V3, KIND_PATTERN_NNUE_V4, KIND_PATTERN_V2,
    KIND_RESNET_V1, MAGIC, decode_pattern, decode_resnet, encode_pattern, peek_kind,
};
pub use heuristic::HeuristicEval;
pub use pattern::{
    DEFAULT_STAGES, MAX_STAGES, MpcEntry, NUM_INSTANCES, NUM_PATTERNS, NnueL2, NnueResidual,
    PATTERN_SPECS, PATTERN_TABLE_STRIDE, PatternEval, STAGE_STRIDE, extract_pattern_indices,
};
pub use resnet::{ResNetEval, SeResBlock};
pub use xot::generate_xot_openings;
