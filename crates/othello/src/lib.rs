pub mod board;
pub mod format;
pub mod heuristic;
pub mod pattern;
pub mod resnet;
pub mod xot;

pub use board::{
    Move, Othello, OthelloState, Side, final_score_centi, flips_bb, hash_planes, inverse_sym,
    legal_moves_bb, perft, solve_tiny_empties, transform_bb, transform_sq,
};
pub use format::{
    FORMAT_VERSION, FormatError, KIND_PATTERN_V1, KIND_RESNET_V1, MAGIC, decode_pattern,
    decode_resnet, encode_pattern, peek_kind,
};
pub use heuristic::HeuristicEval;
pub use pattern::{
    MpcEntry, NUM_INSTANCES, NUM_PATTERNS, NUM_STAGES, PATTERN_SPECS, PATTERN_TABLE_STRIDE,
    PatternEval, STAGE_STRIDE, TOTAL_PATTERN_WEIGHTS, extract_pattern_indices,
};
pub use resnet::{ResNetEval, SeResBlock};
pub use xot::generate_xot_openings;
