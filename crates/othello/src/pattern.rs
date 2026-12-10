use crate::board::{
    Move, Othello, OthelloState, Side, final_score_centi, flips_bb, legal_moves_bb,
    odd_quadrant_mask, transform_sq, transpose,
};
use crate::endgame::{
    corner_stability, potential_mobility, solve_endgame_exact_tt, stability_bounds_windowed,
    weighted_mobility,
};
use gamecore::{Evaluator, MpcParams, Score, TranspositionTable};
use std::sync::OnceLock;

/// Parity-stratified 30-stage manifold (`stage = 2*(ply/4) + (ply%2)`):
/// zero even/odd parity smearing, 2x samples/stage, compact 8.2 MB canonical disk footprint.
pub const DEFAULT_STAGES: usize = 30;
pub const MAX_STAGES: usize = 60;
pub const MAX_MPC_DEPTH: usize = 32;

/// 12 D4-symmetric pattern families (50 instances per board — strict superset of Edax 4.7).
pub const NUM_PATTERNS: usize = 12;

pub struct PatternSpec {
    pub name: &'static str,
    pub base_cells: &'static [u8],
    pub syms: &'static [u8],
    pub size: usize, // 3^len
    pub mirror_perm: Option<&'static [usize]>,
}

pub const PATTERN_SPECS: [PatternSpec; NUM_PATTERNS] = [
    PatternSpec {
        name: "edge_2x",
        base_cells: &[0, 1, 2, 3, 4, 5, 6, 7, 9, 14],
        syms: &[0, 2, 4, 6],
        size: 59_049,
        mirror_perm: Some(&[7, 6, 5, 4, 3, 2, 1, 0, 9, 8]),
    },
    PatternSpec {
        name: "corner_3x3",
        base_cells: &[0, 1, 2, 8, 9, 10, 16, 17, 18],
        syms: &[0, 1, 2, 3],
        size: 19_683,
        mirror_perm: Some(&[0, 3, 6, 1, 4, 7, 2, 5, 8]),
    },
    PatternSpec {
        name: "corner_2x5",
        base_cells: &[0, 1, 2, 3, 4, 8, 9, 10, 11, 12],
        syms: &[0, 1, 2, 3, 4, 5, 6, 7],
        size: 59_049,
        mirror_perm: None,
    },
    PatternSpec {
        name: "hv2",
        base_cells: &[8, 9, 10, 11, 12, 13, 14, 15],
        syms: &[0, 2, 4, 6],
        size: 6_561,
        mirror_perm: Some(&[7, 6, 5, 4, 3, 2, 1, 0]),
    },
    PatternSpec {
        name: "hv3",
        base_cells: &[16, 17, 18, 19, 20, 21, 22, 23],
        syms: &[0, 2, 4, 6],
        size: 6_561,
        mirror_perm: Some(&[7, 6, 5, 4, 3, 2, 1, 0]),
    },
    PatternSpec {
        name: "hv4",
        base_cells: &[24, 25, 26, 27, 28, 29, 30, 31],
        syms: &[0, 2, 4, 6],
        size: 6_561,
        mirror_perm: Some(&[7, 6, 5, 4, 3, 2, 1, 0]),
    },
    PatternSpec {
        name: "diag8",
        base_cells: &[0, 9, 18, 27, 36, 45, 54, 63],
        syms: &[0, 1],
        size: 6_561,
        mirror_perm: Some(&[7, 6, 5, 4, 3, 2, 1, 0]),
    },
    PatternSpec {
        name: "diag7",
        base_cells: &[1, 10, 19, 28, 37, 46, 55],
        syms: &[0, 1, 2, 3],
        size: 2_187,
        mirror_perm: Some(&[6, 5, 4, 3, 2, 1, 0]),
    },
    PatternSpec {
        name: "diag6",
        base_cells: &[2, 11, 20, 29, 38, 47],
        syms: &[0, 1, 2, 3],
        size: 729,
        mirror_perm: Some(&[5, 4, 3, 2, 1, 0]),
    },
    PatternSpec {
        name: "diag5",
        base_cells: &[3, 12, 21, 30, 39],
        syms: &[0, 1, 2, 3],
        size: 243,
        mirror_perm: Some(&[4, 3, 2, 1, 0]),
    },
    PatternSpec {
        name: "diag4",
        base_cells: &[4, 13, 22, 31],
        syms: &[0, 1, 2, 3],
        size: 81,
        mirror_perm: Some(&[3, 2, 1, 0]),
    },
    PatternSpec {
        name: "edge_block_10",
        base_cells: &[0, 2, 3, 4, 5, 7, 10, 11, 12, 13],
        syms: &[0, 2, 4, 6],
        size: 59_049,
        mirror_perm: Some(&[5, 4, 3, 2, 1, 0, 9, 8, 7, 6]),
    },
];

pub const PATTERN_TABLE_STRIDE: usize =
    59_049 + 19_683 + 59_049 + 6_561 * 4 + 2_187 + 729 + 243 + 81 + 59_049; // 226,314
pub const MOB_BINS: usize = 32;
pub const OFF_MY_MOB: usize = PATTERN_TABLE_STRIDE;
pub const OFF_OPP_MOB: usize = PATTERN_TABLE_STRIDE + MOB_BINS;
pub const OFF_BIAS: usize = PATTERN_TABLE_STRIDE + 2 * MOB_BINS;
pub const STAGE_STRIDE: usize = PATTERN_TABLE_STRIDE + 2 * MOB_BINS + 1; // 226,379
pub const NUM_INSTANCES: usize = 50;

// Pattern offsets inside one stage
const OFF_EDGE_2X: u32 = 0;
const OFF_CORNER_3X3: u32 = 59_049;
const OFF_CORNER_2X5: u32 = 59_049 + 19_683;
const OFF_HV2: u32 = 59_049 + 19_683 + 59_049;
const OFF_HV3: u32 = OFF_HV2 + 6_561;
const OFF_HV4: u32 = OFF_HV3 + 6_561;
const OFF_DIAG8: u32 = OFF_HV4 + 6_561;
const OFF_DIAG7: u32 = OFF_DIAG8 + 6_561;
const OFF_DIAG6: u32 = OFF_DIAG7 + 2_187;
const OFF_DIAG5: u32 = OFF_DIAG6 + 729;
const OFF_DIAG4: u32 = OFF_DIAG5 + 243;
const OFF_EDGE_BLOCK: u32 = OFF_DIAG4 + 81;

const fn diag_mask(spec_idx: usize, sym: u8) -> u64 {
    let cells = PATTERN_SPECS[spec_idx].base_cells;
    let mut m = 0u64;
    let mut i = 0;
    while i < cells.len() {
        m |= 1u64 << transform_sq(cells[i], sym);
        i += 1;
    }
    m
}

const DIAG_MASKS: [u64; 18] = [
    diag_mask(6, 0), diag_mask(6, 1),
    diag_mask(7, 0), diag_mask(7, 1), diag_mask(7, 2), diag_mask(7, 3),
    diag_mask(8, 0), diag_mask(8, 1), diag_mask(8, 2), diag_mask(8, 3),
    diag_mask(9, 0), diag_mask(9, 1), diag_mask(9, 2), diag_mask(9, 3),
    diag_mask(10, 0), diag_mask(10, 1), diag_mask(10, 2), diag_mask(10, 3),
];

/// Canonical D4-mirror mapping table: `canon_map[idx] -> packed_slot` in `0..PACKED_STAGE_STRIDE`.
/// Enables lossless ~37% disk compression for `AOTH` PatternV2 while keeping flat O(1) runtime LUTs.
pub struct CanonicalPacking {
    pub packed_stage_stride: usize,
    pub expand_from_packed: Vec<u32>, // length = STAGE_STRIDE
    pub packed_sources: Vec<u32>,     // length = packed_stage_stride (indices into STAGE_STRIDE)
}

pub fn canonical_packing() -> &'static CanonicalPacking {
    static PACK: OnceLock<CanonicalPacking> = OnceLock::new();
    PACK.get_or_init(|| {
        let mut canon = vec![0usize; PATTERN_TABLE_STRIDE];
        let mut offset = 0usize;
        for spec in &PATTERN_SPECS {
            let k = spec.base_cells.len();
            let mut pows = [1usize; 10];
            for i in (0..k.saturating_sub(1)).rev() {
                pows[i] = pows[i + 1] * 3;
            }
            for idx in 0..spec.size {
                if let Some(mperm) = spec.mirror_perm {
                    let mut digits = [0usize; 10];
                    let mut rem = idx;
                    for pos in (0..k).rev() {
                        digits[pos] = rem % 3;
                        rem /= 3;
                    }
                    let mut midx = 0usize;
                    for pos in 0..k {
                        midx += digits[mperm[pos]] * pows[pos];
                    }
                    canon[offset + idx] = offset + idx.min(midx);
                } else {
                    canon[offset + idx] = offset + idx;
                }
            }
            offset += spec.size;
        }
        assert_eq!(offset, PATTERN_TABLE_STRIDE);

        let mut packed_sources = Vec::with_capacity(145_000);
        let mut rep_to_packed = vec![u32::MAX; PATTERN_TABLE_STRIDE];
        for i in 0..PATTERN_TABLE_STRIDE {
            if canon[i] == i {
                let p_idx = packed_sources.len() as u32;
                rep_to_packed[i] = p_idx;
                packed_sources.push(i as u32);
            }
        }
        let mut expand_from_packed = vec![0u32; STAGE_STRIDE];
        for i in 0..PATTERN_TABLE_STRIDE {
            expand_from_packed[i] = rep_to_packed[canon[i]];
        }
        // Append 64 nonlinear mobility bins + 1 bias verbatim
        for tail in PATTERN_TABLE_STRIDE..STAGE_STRIDE {
            let p_idx = packed_sources.len() as u32;
            expand_from_packed[tail] = p_idx;
            packed_sources.push(tail as u32);
        }
        CanonicalPacking {
            packed_stage_stride: packed_sources.len(),
            expand_from_packed,
            packed_sources,
        }
    })
}

/// Precomputed byte-level base-3 lookup tables for zero-loop extraction of all 50 instances.
struct RowLuts {
    fwd: [u16; 256],    // bit 0 -> MSB (3^7), bit 7 -> LSB (3^0)
    rev: [u16; 256],    // bit 7 -> MSB (3^7), bit 0 -> LSB (3^0)
    c3: [u8; 8],        // 3-bit low nibble -> base-3 (bit0*9 + bit1*3 + bit2)
    c3_rev: [u8; 8],    // 3-bit reversed
    c5: [u16; 32],      // 5-bit low -> base-3 (bit0*81 + ... + bit4)
    c5_rev: [u16; 32],
    eb6: [u16; 256],    // edge_block_10 outer bits [0, 2, 3, 4, 5, 7] -> base-3 (0..729)
    eb4: [u8; 256],     // edge_block_10 inner bits [2, 3, 4, 5] -> base-3 (0..81)
}

fn row_luts() -> &'static RowLuts {
    static LUTS: OnceLock<RowLuts> = OnceLock::new();
    LUTS.get_or_init(|| {
        let mut fwd = [0u16; 256];
        let mut rev = [0u16; 256];
        let mut eb6 = [0u16; 256];
        let mut eb4 = [0u8; 256];
        for b in 0..256usize {
            let mut vf = 0u16;
            let mut vr = 0u16;
            for i in 0..8 {
                vf = vf * 3 + (((b >> i) & 1) as u16);
                vr = vr * 3 + (((b >> (7 - i)) & 1) as u16);
            }
            fwd[b] = vf;
            rev[b] = vr;

            let mut v6 = 0u16;
            for &bit in &[0usize, 2, 3, 4, 5, 7] {
                v6 = v6 * 3 + (((b >> bit) & 1) as u16);
            }
            eb6[b] = v6;

            let mut v4 = 0u8;
            for &bit in &[2usize, 3, 4, 5] {
                v4 = v4 * 3 + (((b >> bit) & 1) as u8);
            }
            eb4[b] = v4;
        }
        let mut c3 = [0u8; 8];
        let mut c3_rev = [0u8; 8];
        for b in 0..8usize {
            c3[b] = (((b & 1) * 9) + (((b >> 1) & 1) * 3) + ((b >> 2) & 1)) as u8;
            c3_rev[b] = ((((b >> 2) & 1) * 9) + (((b >> 1) & 1) * 3) + (b & 1)) as u8;
        }
        let mut c5 = [0u16; 32];
        let mut c5_rev = [0u16; 32];
        for b in 0..32usize {
            let mut vf = 0u16;
            let mut vr = 0u16;
            for i in 0..5 {
                vf = vf * 3 + (((b >> i) & 1) as u16);
                vr = vr * 3 + (((b >> (4 - i)) & 1) as u16);
            }
            c5[b] = vf;
            c5_rev[b] = vr;
        }
        RowLuts {
            fwd,
            rev,
            c3,
            c3_rev,
            c5,
            c5_rev,
            eb6,
            eb4,
        }
    })
}

#[cfg(test)]
pub struct CompiledInstance {
    pub offset: usize,
    pub len: usize,
    pub cells: [u8; 10],
}

#[cfg(test)]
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

#[inline(always)]
fn cell_val(me: u64, opp: u64, sq: u8) -> u32 {
    (((me >> sq) & 1) as u32) + ((((opp >> sq) & 1) as u32) << 1)
}

/// Zero-loop byte-LUT + magic-diagonal extraction of all 50 pattern indices.
#[inline]
pub fn extract_pattern_indices(me: u64, opp: u64, out: &mut [u32; NUM_INSTANCES]) {
    let luts = row_luts();
    let t_me = transpose(me);
    let t_opp = transpose(opp);

    let rm = me.to_le_bytes();
    let ro = opp.to_le_bytes();
    let cm = t_me.to_le_bytes();
    let co = t_opp.to_le_bytes();

    #[inline(always)]
    fn line8(luts: &RowLuts, bm: u8, bo: u8) -> u32 {
        (luts.fwd[bm as usize] as u32) + ((luts.fwd[bo as usize] as u32) << 1)
    }
    #[inline(always)]
    fn c3_lo(luts: &RowLuts, bm: u8, bo: u8) -> u32 {
        (luts.c3[(bm & 7) as usize] as u32) + ((luts.c3[(bo & 7) as usize] as u32) << 1)
    }
    #[inline(always)]
    fn c3_hi(luts: &RowLuts, bm: u8, bo: u8) -> u32 {
        (luts.c3_rev[(bm >> 5) as usize] as u32) + ((luts.c3_rev[(bo >> 5) as usize] as u32) << 1)
    }
    #[inline(always)]
    fn c5_lo(luts: &RowLuts, bm: u8, bo: u8) -> u32 {
        (luts.c5[(bm & 31) as usize] as u32) + ((luts.c5[(bo & 31) as usize] as u32) << 1)
    }
    #[inline(always)]
    fn c5_hi(luts: &RowLuts, bm: u8, bo: u8) -> u32 {
        (luts.c5_rev[(bm >> 3) as usize] as u32) + ((luts.c5_rev[(bo >> 3) as usize] as u32) << 1)
    }
    #[inline(always)]
    fn diag_fwd(luts: &RowLuts, me: u64, opp: u64, mask: u64) -> u32 {
        let bm = (((me & mask).wrapping_mul(0x0101_0101_0101_0101)) >> 56) as usize;
        let bo = (((opp & mask).wrapping_mul(0x0101_0101_0101_0101)) >> 56) as usize;
        (luts.fwd[bm] as u32) + ((luts.fwd[bo] as u32) << 1)
    }
    #[inline(always)]
    fn diag_rev(luts: &RowLuts, me: u64, opp: u64, mask: u64) -> u32 {
        let bm = (((me & mask).wrapping_mul(0x0101_0101_0101_0101)) >> 56) as usize;
        let bo = (((opp & mask).wrapping_mul(0x0101_0101_0101_0101)) >> 56) as usize;
        (luts.rev[bm] as u32) + ((luts.rev[bo] as u32) << 1)
    }
    #[inline(always)]
    fn edge_blk(luts: &RowLuts, r0m: u8, r0o: u8, r1m: u8, r1o: u8) -> u32 {
        let hi = (luts.eb6[r0m as usize] as u32) + ((luts.eb6[r0o as usize] as u32) << 1);
        let lo = (luts.eb4[r1m as usize] as u32) + ((luts.eb4[r1o as usize] as u32) << 1);
        hi * 81 + lo
    }

    // 0..4: edge_2x (syms 0=top, 2=bottom, 4=left, 6=right)
    out[0] = OFF_EDGE_2X + line8(luts, rm[0], ro[0]) * 9 + cell_val(me, opp, 9) * 3 + cell_val(me, opp, 14);
    out[1] = OFF_EDGE_2X + line8(luts, rm[7], ro[7]) * 9 + cell_val(me, opp, 49) * 3 + cell_val(me, opp, 54);
    out[2] = OFF_EDGE_2X + line8(luts, cm[0], co[0]) * 9 + cell_val(me, opp, 9) * 3 + cell_val(me, opp, 49);
    out[3] = OFF_EDGE_2X + line8(luts, cm[7], co[7]) * 9 + cell_val(me, opp, 14) * 3 + cell_val(me, opp, 54);

    // 4..8: corner_3x3 (syms 0, 1, 2, 3)
    out[4] = OFF_CORNER_3X3 + c3_lo(luts, rm[0], ro[0]) * 729 + c3_lo(luts, rm[1], ro[1]) * 27 + c3_lo(luts, rm[2], ro[2]);
    out[5] = OFF_CORNER_3X3 + c3_hi(luts, rm[0], ro[0]) * 729 + c3_hi(luts, rm[1], ro[1]) * 27 + c3_hi(luts, rm[2], ro[2]);
    out[6] = OFF_CORNER_3X3 + c3_lo(luts, rm[7], ro[7]) * 729 + c3_lo(luts, rm[6], ro[6]) * 27 + c3_lo(luts, rm[5], ro[5]);
    out[7] = OFF_CORNER_3X3 + c3_hi(luts, rm[7], ro[7]) * 729 + c3_hi(luts, rm[6], ro[6]) * 27 + c3_hi(luts, rm[5], ro[5]);

    // 8..16: corner_2x5 (syms 0..7)
    out[8] = OFF_CORNER_2X5 + c5_lo(luts, rm[0], ro[0]) * 243 + c5_lo(luts, rm[1], ro[1]);
    out[9] = OFF_CORNER_2X5 + c5_hi(luts, rm[0], ro[0]) * 243 + c5_hi(luts, rm[1], ro[1]);
    out[10] = OFF_CORNER_2X5 + c5_lo(luts, rm[7], ro[7]) * 243 + c5_lo(luts, rm[6], ro[6]);
    out[11] = OFF_CORNER_2X5 + c5_hi(luts, rm[7], ro[7]) * 243 + c5_hi(luts, rm[6], ro[6]);
    out[12] = OFF_CORNER_2X5 + c5_lo(luts, cm[0], co[0]) * 243 + c5_lo(luts, cm[1], co[1]);
    out[13] = OFF_CORNER_2X5 + c5_hi(luts, cm[0], co[0]) * 243 + c5_hi(luts, cm[1], co[1]);
    out[14] = OFF_CORNER_2X5 + c5_lo(luts, cm[7], co[7]) * 243 + c5_lo(luts, cm[6], co[6]);
    out[15] = OFF_CORNER_2X5 + c5_hi(luts, cm[7], co[7]) * 243 + c5_hi(luts, cm[6], co[6]);

    // 16..28: hv2, hv3, hv4 (syms 0, 2, 4, 6)
    out[16] = OFF_HV2 + line8(luts, rm[1], ro[1]);
    out[17] = OFF_HV2 + line8(luts, rm[6], ro[6]);
    out[18] = OFF_HV2 + line8(luts, cm[1], co[1]);
    out[19] = OFF_HV2 + line8(luts, cm[6], co[6]);

    out[20] = OFF_HV3 + line8(luts, rm[2], ro[2]);
    out[21] = OFF_HV3 + line8(luts, rm[5], ro[5]);
    out[22] = OFF_HV3 + line8(luts, cm[2], co[2]);
    out[23] = OFF_HV3 + line8(luts, cm[5], co[5]);

    out[24] = OFF_HV4 + line8(luts, rm[3], ro[3]);
    out[25] = OFF_HV4 + line8(luts, rm[4], ro[4]);
    out[26] = OFF_HV4 + line8(luts, cm[3], co[3]);
    out[27] = OFF_HV4 + line8(luts, cm[4], co[4]);

    // 28..46: all 18 diagonals via zero-loop 3-cycle magic multiply
    out[28] = OFF_DIAG8 + diag_fwd(luts, me, opp, DIAG_MASKS[0]);
    out[29] = OFF_DIAG8 + diag_rev(luts, me, opp, DIAG_MASKS[1]);

    out[30] = OFF_DIAG7 + diag_fwd(luts, me, opp, DIAG_MASKS[2]);
    out[31] = OFF_DIAG7 + diag_rev(luts, me, opp, DIAG_MASKS[3]);
    out[32] = OFF_DIAG7 + diag_fwd(luts, me, opp, DIAG_MASKS[4]);
    out[33] = OFF_DIAG7 + diag_rev(luts, me, opp, DIAG_MASKS[5]);

    out[34] = OFF_DIAG6 + diag_fwd(luts, me, opp, DIAG_MASKS[6]);
    out[35] = OFF_DIAG6 + diag_rev(luts, me, opp, DIAG_MASKS[7]);
    out[36] = OFF_DIAG6 + diag_fwd(luts, me, opp, DIAG_MASKS[8]);
    out[37] = OFF_DIAG6 + diag_rev(luts, me, opp, DIAG_MASKS[9]);

    out[38] = OFF_DIAG5 + diag_fwd(luts, me, opp, DIAG_MASKS[10]);
    out[39] = OFF_DIAG5 + diag_rev(luts, me, opp, DIAG_MASKS[11]);
    out[40] = OFF_DIAG5 + diag_fwd(luts, me, opp, DIAG_MASKS[12]);
    out[41] = OFF_DIAG5 + diag_rev(luts, me, opp, DIAG_MASKS[13]);

    out[42] = OFF_DIAG4 + diag_fwd(luts, me, opp, DIAG_MASKS[14]);
    out[43] = OFF_DIAG4 + diag_rev(luts, me, opp, DIAG_MASKS[15]);
    out[44] = OFF_DIAG4 + diag_fwd(luts, me, opp, DIAG_MASKS[16]);
    out[45] = OFF_DIAG4 + diag_rev(luts, me, opp, DIAG_MASKS[17]);

    // 46..50: edge_block_10 (syms 0=top, 2=bottom, 4=left, 6=right)
    out[46] = OFF_EDGE_BLOCK + edge_blk(luts, rm[0], ro[0], rm[1], ro[1]);
    out[47] = OFF_EDGE_BLOCK + edge_blk(luts, rm[7], ro[7], rm[6], ro[6]);
    out[48] = OFF_EDGE_BLOCK + edge_blk(luts, cm[0], co[0], cm[1], co[1]);
    out[49] = OFF_EDGE_BLOCK + edge_blk(luts, cm[7], co[7], cm[6], co[6]);
}

/// 32-byte aligned 64-lane balanced-ternary feature vector (`Black=0, Empty=1, White=2`).
/// Lanes `0..50` hold all 50 pattern indices (`<= 59,048 < u16::MAX`); lanes `50..64` are 0.
#[repr(align(32))]
#[derive(Clone, Copy)]
struct BtVec([u16; 64]);

struct BtTables {
    delta1: [BtVec; 64],
    delta2: [BtVec; 64],
    max_idx: BtVec,
    inst_offsets: [usize; NUM_INSTANCES],
}

fn bt_tables() -> &'static BtTables {
    static TABLES: OnceLock<BtTables> = OnceLock::new();
    TABLES.get_or_init(|| {
        let mut delta1 = [BtVec([0u16; 64]); 64];
        let mut delta2 = [BtVec([0u16; 64]); 64];
        let mut max_idx = BtVec([0u16; 64]);
        let mut inst_offsets = [0usize; NUM_INSTANCES];

        let mut inst_i = 0usize;
        let mut offset = 0usize;
        for spec in &PATTERN_SPECS {
            let k = spec.base_cells.len();
            let mut pows = [1u16; 10];
            for p in (0..k.saturating_sub(1)).rev() {
                pows[p] = pows[p + 1] * 3;
            }
            let mx = (spec.size - 1) as u16;
            for &sym in spec.syms {
                inst_offsets[inst_i] = offset;
                max_idx.0[inst_i] = mx;
                for (pos, &base_sq) in spec.base_cells.iter().enumerate() {
                    let sq = transform_sq(base_sq, sym) as usize;
                    delta1[sq].0[inst_i] += pows[pos];
                    delta2[sq].0[inst_i] += pows[pos] * 2;
                }
                inst_i += 1;
            }
            offset += spec.size;
        }
        assert_eq!(inst_i, NUM_INSTANCES);
        assert_eq!(offset, PATTERN_TABLE_STRIDE);

        BtTables {
            delta1,
            delta2,
            max_idx,
            inst_offsets,
        }
    })
}

/// Zero-loop balanced-ternary (`Black=0, Empty=1, White=2`) feature extraction via the exact
/// linear identity `F_bt = F_empty + base3(white) - base3(black)`.
#[inline]
fn extract_bt_features(black: u64, white: u64) -> BtVec {
    let luts = row_luts();
    let t_b = transpose(black);
    let t_w = transpose(white);

    let rb = black.to_le_bytes();
    let rw = white.to_le_bytes();
    let cb = t_b.to_le_bytes();
    let cw = t_w.to_le_bytes();

    #[inline(always)]
    fn cell_bt(black: u64, white: u64, sq: u8) -> i32 {
        1 + (((white >> sq) & 1) as i32) - (((black >> sq) & 1) as i32)
    }
    #[inline(always)]
    fn line8_bt(luts: &RowLuts, bb: u8, bw: u8) -> i32 {
        3280 + (luts.fwd[bw as usize] as i32) - (luts.fwd[bb as usize] as i32)
    }
    #[inline(always)]
    fn c3_lo_bt(luts: &RowLuts, bb: u8, bw: u8) -> i32 {
        13 + (luts.c3[(bw & 7) as usize] as i32) - (luts.c3[(bb & 7) as usize] as i32)
    }
    #[inline(always)]
    fn c3_hi_bt(luts: &RowLuts, bb: u8, bw: u8) -> i32 {
        13 + (luts.c3_rev[(bw >> 5) as usize] as i32) - (luts.c3_rev[(bb >> 5) as usize] as i32)
    }
    #[inline(always)]
    fn c5_lo_bt(luts: &RowLuts, bb: u8, bw: u8) -> i32 {
        121 + (luts.c5[(bw & 31) as usize] as i32) - (luts.c5[(bb & 31) as usize] as i32)
    }
    #[inline(always)]
    fn c5_hi_bt(luts: &RowLuts, bb: u8, bw: u8) -> i32 {
        121 + (luts.c5_rev[(bw >> 3) as usize] as i32) - (luts.c5_rev[(bb >> 3) as usize] as i32)
    }
    #[inline(always)]
    fn diag_fwd_bt(luts: &RowLuts, black: u64, white: u64, mask: u64, mid: i32) -> u16 {
        let bb = (((black & mask).wrapping_mul(0x0101_0101_0101_0101)) >> 56) as usize;
        let bw = (((white & mask).wrapping_mul(0x0101_0101_0101_0101)) >> 56) as usize;
        (mid + (luts.fwd[bw] as i32) - (luts.fwd[bb] as i32)) as u16
    }
    #[inline(always)]
    fn diag_rev_bt(luts: &RowLuts, black: u64, white: u64, mask: u64, mid: i32) -> u16 {
        let bb = (((black & mask).wrapping_mul(0x0101_0101_0101_0101)) >> 56) as usize;
        let bw = (((white & mask).wrapping_mul(0x0101_0101_0101_0101)) >> 56) as usize;
        (mid + (luts.rev[bw] as i32) - (luts.rev[bb] as i32)) as u16
    }
    #[inline(always)]
    fn edge_blk_bt(luts: &RowLuts, r0b: u8, r0w: u8, r1b: u8, r1w: u8) -> u16 {
        let hi = 364 + (luts.eb6[r0w as usize] as i32) - (luts.eb6[r0b as usize] as i32);
        let lo = 40 + (luts.eb4[r1w as usize] as i32) - (luts.eb4[r1b as usize] as i32);
        (hi * 81 + lo) as u16
    }

    let mut f = [0u16; 64];
    // 0..4: edge_2x
    f[0] = (line8_bt(luts, rb[0], rw[0]) * 9 + cell_bt(black, white, 9) * 3 + cell_bt(black, white, 14)) as u16;
    f[1] = (line8_bt(luts, rb[7], rw[7]) * 9 + cell_bt(black, white, 49) * 3 + cell_bt(black, white, 54)) as u16;
    f[2] = (line8_bt(luts, cb[0], cw[0]) * 9 + cell_bt(black, white, 9) * 3 + cell_bt(black, white, 49)) as u16;
    f[3] = (line8_bt(luts, cb[7], cw[7]) * 9 + cell_bt(black, white, 14) * 3 + cell_bt(black, white, 54)) as u16;

    // 4..8: corner_3x3
    f[4] = (c3_lo_bt(luts, rb[0], rw[0]) * 729 + c3_lo_bt(luts, rb[1], rw[1]) * 27 + c3_lo_bt(luts, rb[2], rw[2])) as u16;
    f[5] = (c3_hi_bt(luts, rb[0], rw[0]) * 729 + c3_hi_bt(luts, rb[1], rw[1]) * 27 + c3_hi_bt(luts, rb[2], rw[2])) as u16;
    f[6] = (c3_lo_bt(luts, rb[7], rw[7]) * 729 + c3_lo_bt(luts, rb[6], rw[6]) * 27 + c3_lo_bt(luts, rb[5], rw[5])) as u16;
    f[7] = (c3_hi_bt(luts, rb[7], rw[7]) * 729 + c3_hi_bt(luts, rb[6], rw[6]) * 27 + c3_hi_bt(luts, rb[5], rw[5])) as u16;

    // 8..16: corner_2x5
    f[8] = (c5_lo_bt(luts, rb[0], rw[0]) * 243 + c5_lo_bt(luts, rb[1], rw[1])) as u16;
    f[9] = (c5_hi_bt(luts, rb[0], rw[0]) * 243 + c5_hi_bt(luts, rb[1], rw[1])) as u16;
    f[10] = (c5_lo_bt(luts, rb[7], rw[7]) * 243 + c5_lo_bt(luts, rb[6], rw[6])) as u16;
    f[11] = (c5_hi_bt(luts, rb[7], rw[7]) * 243 + c5_hi_bt(luts, rb[6], rw[6])) as u16;
    f[12] = (c5_lo_bt(luts, cb[0], cw[0]) * 243 + c5_lo_bt(luts, cb[1], cw[1])) as u16;
    f[13] = (c5_hi_bt(luts, cb[0], cw[0]) * 243 + c5_hi_bt(luts, cb[1], cw[1])) as u16;
    f[14] = (c5_lo_bt(luts, cb[7], cw[7]) * 243 + c5_lo_bt(luts, cb[6], cw[6])) as u16;
    f[15] = (c5_hi_bt(luts, cb[7], cw[7]) * 243 + c5_hi_bt(luts, cb[6], cw[6])) as u16;

    // 16..28: hv2, hv3, hv4
    f[16] = line8_bt(luts, rb[1], rw[1]) as u16;
    f[17] = line8_bt(luts, rb[6], rw[6]) as u16;
    f[18] = line8_bt(luts, cb[1], cw[1]) as u16;
    f[19] = line8_bt(luts, cb[6], cw[6]) as u16;

    f[20] = line8_bt(luts, rb[2], rw[2]) as u16;
    f[21] = line8_bt(luts, rb[5], rw[5]) as u16;
    f[22] = line8_bt(luts, cb[2], cw[2]) as u16;
    f[23] = line8_bt(luts, cb[5], cw[5]) as u16;

    f[24] = line8_bt(luts, rb[3], rw[3]) as u16;
    f[25] = line8_bt(luts, rb[4], rw[4]) as u16;
    f[26] = line8_bt(luts, cb[3], cw[3]) as u16;
    f[27] = line8_bt(luts, cb[4], cw[4]) as u16;

    // 28..46: diagonals (note: diag_fwd/rev on shorter diagonals occupy bits 0..len or 8-len..8;
    // Wait: check bit positions! `fwd` multiplies bit0*3^7 + ... + bit7*3^0, so for diag7 (len 7),
    // bits 1..7 give exact index in 0..2186 when bit 0 == 0! Let's check: mid for diag7 = 1093!)
    f[28] = diag_fwd_bt(luts, black, white, DIAG_MASKS[0], 3280);
    f[29] = diag_rev_bt(luts, black, white, DIAG_MASKS[1], 3280);

    f[30] = diag_fwd_bt(luts, black, white, DIAG_MASKS[2], 1093);
    f[31] = diag_rev_bt(luts, black, white, DIAG_MASKS[3], 1093);
    f[32] = diag_fwd_bt(luts, black, white, DIAG_MASKS[4], 1093);
    f[33] = diag_rev_bt(luts, black, white, DIAG_MASKS[5], 1093);

    f[34] = diag_fwd_bt(luts, black, white, DIAG_MASKS[6], 364);
    f[35] = diag_rev_bt(luts, black, white, DIAG_MASKS[7], 364);
    f[36] = diag_fwd_bt(luts, black, white, DIAG_MASKS[8], 364);
    f[37] = diag_rev_bt(luts, black, white, DIAG_MASKS[9], 364);

    f[38] = diag_fwd_bt(luts, black, white, DIAG_MASKS[10], 121);
    f[39] = diag_rev_bt(luts, black, white, DIAG_MASKS[11], 121);
    f[40] = diag_fwd_bt(luts, black, white, DIAG_MASKS[12], 121);
    f[41] = diag_rev_bt(luts, black, white, DIAG_MASKS[13], 121);

    f[42] = diag_fwd_bt(luts, black, white, DIAG_MASKS[14], 40);
    f[43] = diag_rev_bt(luts, black, white, DIAG_MASKS[15], 40);
    f[44] = diag_fwd_bt(luts, black, white, DIAG_MASKS[16], 40);
    f[45] = diag_rev_bt(luts, black, white, DIAG_MASKS[17], 40);

    // 46..50: edge_block_10
    f[46] = edge_blk_bt(luts, rb[0], rw[0], rb[1], rw[1]);
    f[47] = edge_blk_bt(luts, rb[7], rw[7], rb[6], rw[6]);
    f[48] = edge_blk_bt(luts, cb[0], cw[0], cb[1], cw[1]);
    f[49] = edge_blk_bt(luts, cb[7], cw[7], cb[6], cw[6]);

    BtVec(f)
}

/// Incremental AVX2/SIMD balanced-ternary move update (~5 cycles for 3 flipped discs!).
#[inline(always)]
fn bt_apply_move(f: &BtVec, is_black: bool, sq: u8, mut flips: u64, bt: &BtTables) -> BtVec {
    #[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
    unsafe {
        use std::arch::x86_64::*;
        let p = f.0.as_ptr() as *const __m256i;
        let mut v0 = _mm256_load_si256(p);
        let mut v1 = _mm256_load_si256(p.add(1));
        let mut v2 = _mm256_load_si256(p.add(2));
        let mut v3 = _mm256_load_si256(p.add(3));
        let d1 = bt.delta1.get_unchecked(sq as usize).0.as_ptr() as *const __m256i;
        if is_black {
            v0 = _mm256_sub_epi16(v0, _mm256_load_si256(d1));
            v1 = _mm256_sub_epi16(v1, _mm256_load_si256(d1.add(1)));
            v2 = _mm256_sub_epi16(v2, _mm256_load_si256(d1.add(2)));
            v3 = _mm256_sub_epi16(v3, _mm256_load_si256(d1.add(3)));
            while flips != 0 {
                let x = flips.trailing_zeros() as usize;
                flips &= flips - 1;
                let d2 = bt.delta2.get_unchecked(x).0.as_ptr() as *const __m256i;
                v0 = _mm256_sub_epi16(v0, _mm256_load_si256(d2));
                v1 = _mm256_sub_epi16(v1, _mm256_load_si256(d2.add(1)));
                v2 = _mm256_sub_epi16(v2, _mm256_load_si256(d2.add(2)));
                v3 = _mm256_sub_epi16(v3, _mm256_load_si256(d2.add(3)));
            }
        } else {
            v0 = _mm256_add_epi16(v0, _mm256_load_si256(d1));
            v1 = _mm256_add_epi16(v1, _mm256_load_si256(d1.add(1)));
            v2 = _mm256_add_epi16(v2, _mm256_load_si256(d1.add(2)));
            v3 = _mm256_add_epi16(v3, _mm256_load_si256(d1.add(3)));
            while flips != 0 {
                let x = flips.trailing_zeros() as usize;
                flips &= flips - 1;
                let d2 = bt.delta2.get_unchecked(x).0.as_ptr() as *const __m256i;
                v0 = _mm256_add_epi16(v0, _mm256_load_si256(d2));
                v1 = _mm256_add_epi16(v1, _mm256_load_si256(d2.add(1)));
                v2 = _mm256_add_epi16(v2, _mm256_load_si256(d2.add(2)));
                v3 = _mm256_add_epi16(v3, _mm256_load_si256(d2.add(3)));
            }
        }
        let mut out = BtVec([0u16; 64]);
        let op = out.0.as_mut_ptr() as *mut __m256i;
        _mm256_store_si256(op, v0);
        _mm256_store_si256(op.add(1), v1);
        _mm256_store_si256(op.add(2), v2);
        _mm256_store_si256(op.add(3), v3);
        out
    }
    #[cfg(not(all(target_arch = "x86_64", target_feature = "avx2")))]
    {
        let mut out = *f;
        let d1 = &bt.delta1[sq as usize].0;
        if is_black {
            for i in 0..NUM_INSTANCES {
                out.0[i] = out.0[i].wrapping_sub(d1[i]);
            }
            while flips != 0 {
                let x = flips.trailing_zeros() as usize;
                flips &= flips - 1;
                let d2 = &bt.delta2[x].0;
                for i in 0..NUM_INSTANCES {
                    out.0[i] = out.0[i].wrapping_sub(d2[i]);
                }
            }
        } else {
            for i in 0..NUM_INSTANCES {
                out.0[i] = out.0[i].wrapping_add(d1[i]);
            }
            while flips != 0 {
                let x = flips.trailing_zeros() as usize;
                flips &= flips - 1;
                let d2 = &bt.delta2[x].0;
                for i in 0..NUM_INSTANCES {
                    out.0[i] = out.0[i].wrapping_add(d2[i]);
                }
            }
        }
        out
    }
}

/// 1-cycle color swap for White-to-move: `F_white = (3^L - 1) - F_black`.
#[inline(always)]
fn bt_swap_color(f: &BtVec, bt: &BtTables) -> BtVec {
    #[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
    unsafe {
        use std::arch::x86_64::*;
        let p = f.0.as_ptr() as *const __m256i;
        let m = bt.max_idx.0.as_ptr() as *const __m256i;
        let mut out = BtVec([0u16; 64]);
        let op = out.0.as_mut_ptr() as *mut __m256i;
        _mm256_store_si256(op, _mm256_sub_epi16(_mm256_load_si256(m), _mm256_load_si256(p)));
        _mm256_store_si256(op.add(1), _mm256_sub_epi16(_mm256_load_si256(m.add(1)), _mm256_load_si256(p.add(1))));
        _mm256_store_si256(op.add(2), _mm256_sub_epi16(_mm256_load_si256(m.add(2)), _mm256_load_si256(p.add(2))));
        _mm256_store_si256(op.add(3), _mm256_sub_epi16(_mm256_load_si256(m.add(3)), _mm256_load_si256(p.add(3))));
        out
    }
    #[cfg(not(all(target_arch = "x86_64", target_feature = "avx2")))]
    {
        let mut out = BtVec([0u16; 64]);
        for i in 0..NUM_INSTANCES {
            out.0[i] = bt.max_idx.0[i] - f.0[i];
        }
        out
    }
}

/// Precompute balanced-ternary index remap `bt_to_old[bt_idx] = old_idx`.
/// Note: because the per-cell digit permutation swaps `0 <-> 1` and fixes `2`,
/// this table is an exact involution (`bt_to_old[bt_to_old[i]] == i`).
pub(crate) fn bt_to_old_table() -> &'static [usize] {
    static MAP: OnceLock<Vec<usize>> = OnceLock::new();
    MAP.get_or_init(|| {
        let mut bt_to_old = vec![0usize; PATTERN_TABLE_STRIDE];
        let mut offset = 0usize;
        for spec in &PATTERN_SPECS {
            let k = spec.base_cells.len();
            let mut pows = [1usize; 10];
            for p in (0..k.saturating_sub(1)).rev() {
                pows[p] = pows[p + 1] * 3;
            }
            for bt_idx in 0..spec.size {
                let mut rem = bt_idx;
                let mut old_idx = 0usize;
                for pos in (0..k).rev() {
                    let d_bt = rem % 3; // 0 = Me, 1 = Empty, 2 = Opp
                    rem /= 3;
                    let d_old = match d_bt {
                        0 => 1, // Me -> 1
                        1 => 0, // Empty -> 0
                        _ => 2, // Opp -> 2
                    };
                    old_idx += d_old * pows[pos];
                }
                bt_to_old[offset + bt_idx] = offset + old_idx;
            }
            offset += spec.size;
        }
        bt_to_old
    })
}

/// Build single-copy balanced-ternary remapped weight table (`Me=0, Empty=1, Opp=2`)
/// from canonical `weights` (`Empty=0, Me=1, Opp=2`). Uses identical memory to one table
/// while enabling 1-cycle color-swapped AVX2 incremental evaluation!
fn build_bt_weights(weights: &[i16], num_stages: usize) -> Vec<i16> {
    let bt_to_old = bt_to_old_table();
    let mut out = vec![0i16; num_stages * PATTERN_TABLE_STRIDE];
    for st in 0..num_stages {
        let src = &weights[st * STAGE_STRIDE..st * STAGE_STRIDE + PATTERN_TABLE_STRIDE];
        let dst = &mut out[st * PATTERN_TABLE_STRIDE..(st + 1) * PATTERN_TABLE_STRIDE];
        for i in 0..PATTERN_TABLE_STRIDE {
            dst[i] = src[bt_to_old[i]];
        }
    }
    out
}

/// Optional per-stage Layer 2 (`H -> L2 -> 1`) micro-MLP for `KIND_PATTERN_NNUE_V4` (`H=64, L2=16`).
#[derive(Clone)]
pub struct NnueL2 {
    pub l2_dim: usize,
    pub l2_w: Vec<i8>,      // num_stages * l2_dim * hidden, strictly in [-127, 127] (zero maddubs overflow!)
    pub l2_b: Vec<i16>,     // num_stages * l2_dim (scale 128)
    pub l2_out_w: Vec<i16>, // num_stages * l2_dim (scale 3200 -> dot >> 12 = centi-discs)
}

/// Stage-shared quantized `int8/int16` nonlinear residual head (Othello-NNUE V3 1L-SCReLU & V4 2L-vpmaddubsw).
#[derive(Clone)]
pub struct NnueResidual {
    pub hidden: usize,
    pub emb_bt: Vec<i8>,   // PATTERN_TABLE_STRIDE * hidden
    pub emb_mob: Vec<i8>,  // (2 * MOB_BINS) * hidden
    pub st_bias: Vec<i16>, // num_stages * hidden (V3: scale 64; V4: scale 128)
    pub out_w: Vec<i16>,   // num_stages * hidden (V3: SCReLU scale 400; V4: CReLU skip scale 3200)
    pub out_b: Vec<i16>,   // num_stages (centi-discs)
    pub l2: Option<NnueL2>,
}

impl NnueResidual {
    pub fn new(
        hidden: usize,
        num_stages: usize,
        emb_old: Vec<i8>,
        st_bias: Vec<i16>,
        out_w: Vec<i16>,
        out_b: Vec<i16>,
    ) -> Self {
        Self::new_with_l2(hidden, num_stages, emb_old, st_bias, out_w, out_b, None)
    }

    pub fn new_with_l2(
        hidden: usize,
        num_stages: usize,
        emb_old: Vec<i8>,
        st_bias: Vec<i16>,
        out_w: Vec<i16>,
        out_b: Vec<i16>,
        l2: Option<NnueL2>,
    ) -> Self {
        let feat_space = PATTERN_TABLE_STRIDE + 2 * MOB_BINS;
        assert_eq!(emb_old.len(), feat_space * hidden);
        let bt_to_old = bt_to_old_table();
        let mut emb_bt = vec![0i8; PATTERN_TABLE_STRIDE * hidden];
        for i in 0..PATTERN_TABLE_STRIDE {
            let src_off = bt_to_old[i] * hidden;
            let dst_off = i * hidden;
            emb_bt[dst_off..dst_off + hidden].copy_from_slice(&emb_old[src_off..src_off + hidden]);
        }
        let emb_mob = emb_old[PATTERN_TABLE_STRIDE * hidden..].to_vec();
        Self::from_bt(hidden, num_stages, emb_bt, emb_mob, st_bias, out_w, out_b, l2)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn from_bt(
        hidden: usize,
        num_stages: usize,
        emb_bt: Vec<i8>,
        emb_mob: Vec<i8>,
        st_bias: Vec<i16>,
        out_w: Vec<i16>,
        out_b: Vec<i16>,
        l2: Option<NnueL2>,
    ) -> Self {
        assert!(hidden == 32 || hidden == 64, "NNUE hidden must be 32 or 64");
        assert_eq!(emb_bt.len(), PATTERN_TABLE_STRIDE * hidden);
        assert_eq!(emb_mob.len(), 2 * MOB_BINS * hidden);
        assert_eq!(st_bias.len(), num_stages * hidden);
        assert_eq!(out_w.len(), num_stages * hidden);
        assert_eq!(out_b.len(), num_stages);
        if let Some(ref layer2) = l2 {
            assert_eq!(hidden, 64, "NNUE V4 2-layer requires hidden == 64");
            assert_eq!(layer2.l2_dim, 16, "NNUE V4 2-layer requires l2_dim == 16");
            assert_eq!(layer2.l2_w.len(), num_stages * layer2.l2_dim * hidden);
            assert_eq!(layer2.l2_b.len(), num_stages * layer2.l2_dim);
            assert_eq!(layer2.l2_out_w.len(), num_stages * layer2.l2_dim);
            debug_assert!(
                layer2.l2_w.iter().all(|&v| v != i8::MIN),
                "l2_w must stay in [-127, 127] so vpmaddubsw never saturates"
            );
        }
        Self {
            hidden,
            emb_bt,
            emb_mob,
            st_bias,
            out_w,
            out_b,
            l2,
        }
    }

    /// Read the canonical old-indexed embedding row without retaining a duplicate `emb_old` table.
    #[inline]
    pub(crate) fn emb_old_row(&self, old_idx: usize) -> &[i8] {
        let h = self.hidden;
        if old_idx < PATTERN_TABLE_STRIDE {
            let bt_idx = bt_to_old_table()[old_idx];
            &self.emb_bt[bt_idx * h..(bt_idx + 1) * h]
        } else {
            let mob_idx = old_idx - PATTERN_TABLE_STRIDE;
            &self.emb_mob[mob_idx * h..(mob_idx + 1) * h]
        }
    }

    #[inline(always)]
    fn add_i8_row<const H: usize>(acc: &mut [i16; H], row: *const i8) {
        #[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
        unsafe {
            use std::arch::x86_64::*;
            let ap = acc.as_mut_ptr() as *mut __m256i;
            let chunks = H / 16;
            for k in 0..chunks {
                let e = _mm256_cvtepi8_epi16(_mm_loadu_si128(row.add(k * 16) as *const __m128i));
                let cur = _mm256_loadu_si256(ap.add(k));
                _mm256_storeu_si256(ap.add(k), _mm256_add_epi16(cur, e));
            }
        }
        #[cfg(not(all(target_arch = "x86_64", target_feature = "avx2")))]
        unsafe {
            for j in 0..H {
                acc[j] = acc[j].wrapping_add(*row.add(j) as i16);
            }
        }
    }

    #[inline(always)]
    fn delta_i8_rows<const H: usize>(acc: &mut [i16; H], new_row: *const i8, old_row: *const i8) {
        #[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
        unsafe {
            use std::arch::x86_64::*;
            let ap = acc.as_mut_ptr() as *mut __m256i;
            let chunks = H / 16;
            for k in 0..chunks {
                let en = _mm256_cvtepi8_epi16(_mm_loadu_si128(new_row.add(k * 16) as *const __m128i));
                let eo = _mm256_cvtepi8_epi16(_mm_loadu_si128(old_row.add(k * 16) as *const __m128i));
                let cur = _mm256_loadu_si256(ap.add(k));
                let upd = _mm256_add_epi16(_mm256_sub_epi16(cur, eo), en);
                _mm256_storeu_si256(ap.add(k), upd);
            }
        }
        #[cfg(not(all(target_arch = "x86_64", target_feature = "avx2")))]
        unsafe {
            for j in 0..H {
                acc[j] = acc[j]
                    .wrapping_sub(*old_row.add(j) as i16)
                    .wrapping_add(*new_row.add(j) as i16);
            }
        }
    }

    /// Overflow-proof 13-cycle AVX2 SCReLU + dot product head (identical bit-for-bit to scalar!).
    #[inline(always)]
    fn screlu_head<const H: usize>(&self, acc: &[i16; H], stage: usize) -> i32 {
        let base = stage * H;
        let sb = &self.st_bias[base..base + H];
        let ow = &self.out_w[base..base + H];
        let ob = self.out_b[stage] as i32;

        #[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
        let dot_i64: i64 = unsafe {
            use std::arch::x86_64::*;
            let zero = _mm256_setzero_si256();
            let v127 = _mm256_set1_epi16(127);
            let ap = acc.as_ptr() as *const __m256i;
            let bp = sb.as_ptr() as *const __m256i;
            let wp = ow.as_ptr() as *const __m256i;

            let mut total: i64 = 0;
            let chunks = H / 16;
            for k in 0..chunks {
                let h = _mm256_add_epi16(_mm256_loadu_si256(ap.add(k)), _mm256_loadu_si256(bp.add(k)));
                let c = _mm256_min_epi16(_mm256_max_epi16(h, zero), v127);
                let sq = _mm256_mullo_epi16(c, c);
                let prod = _mm256_madd_epi16(sq, _mm256_loadu_si256(wp.add(k)));
                let mut lanes = [0i32; 8];
                _mm256_storeu_si256(lanes.as_mut_ptr() as *mut __m256i, prod);
                total += (lanes[0] as i64)
                    + (lanes[1] as i64)
                    + (lanes[2] as i64)
                    + (lanes[3] as i64)
                    + (lanes[4] as i64)
                    + (lanes[5] as i64)
                    + (lanes[6] as i64)
                    + (lanes[7] as i64);
            }
            total
        };

        #[cfg(not(all(target_arch = "x86_64", target_feature = "avx2")))]
        let dot_i64: i64 = {
            let mut total: i64 = 0;
            for j in 0..H {
                let h = (acc[j] as i32 + sb[j] as i32).clamp(0, 127);
                let sq = (h * h) as i64;
                total += sq * (ow[j] as i64);
            }
            total
        };

        ((dot_i64 >> 16) as i32) + ob
    }

    /// Reference portable scalar 2-layer `SCReLU-Skip + 64 -> 16 -> 1` head (`V4`, strict superset of `V3`).
    #[cfg(any(test, not(all(target_arch = "x86_64", target_feature = "avx2"))))]
    #[inline(always)]
    fn two_layer_head_scalar(&self, acc: &[i16], stage: usize, l2: &NnueL2) -> i32 {
        let base = stage * 64;
        let sb = &self.st_bias[base..base + 64];
        let ow = &self.out_w[base..base + 64];
        let ob = self.out_b[stage] as i32;

        let mut c1 = [0u8; 64];
        let mut dot1_i64: i64 = 0;
        for k in 0..64 {
            let ck = (acc[k] as i32 + sb[k] as i32).clamp(0, 127);
            c1[k] = ck as u8;
            dot1_i64 += ((ck * ck) as i64) * (ow[k] as i64);
        }
        let res1 = (dot1_i64 >> 16) as i32;

        let l2_w_stage = &l2.l2_w[stage * (16 * 64)..(stage + 1) * (16 * 64)];
        let l2_b_stage = &l2.l2_b[stage * 16..(stage + 1) * 16];
        let l2_ow_stage = &l2.l2_out_w[stage * 16..(stage + 1) * 16];

        let mut dot2_out: i32 = 0;
        for m in 0..16 {
            let row = &l2_w_stage[m * 64..(m + 1) * 64];
            let mut dot_m: i32 = 0;
            for k in 0..64 {
                dot_m += (c1[k] as i32) * (row[k] as i32);
            }
            let z2 = ((dot_m >> 4) + (l2_b_stage[m] as i32)).clamp(0, 127);
            dot2_out += z2 * (l2_ow_stage[m] as i32);
        }
        let res2 = dot2_out >> 12;
        res1 + res2 + ob
    }

    /// Overflow-proof ~24-cycle AVX2 `SCReLU-Skip + vpmaddubsw 64 -> 16 -> 1` head (`V4`).
    /// Strict superset of `V3` (`l2_out_w = 0` is bit-for-bit identical to `screlu_head`) and
    /// bit-for-bit identical to `two_layer_head_scalar` (max `maddubs` pair `127*127*2 = 32,258 <= 32,767`).
    #[inline(always)]
    fn two_layer_head(&self, acc: &[i16], stage: usize, l2: &NnueL2) -> i32 {
        #[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
        unsafe {
            use std::arch::x86_64::*;
            let base = stage * 64;
            let ap = acc.as_ptr() as *const __m256i;
            let bp = self.st_bias.as_ptr().add(base) as *const __m256i;
            let wp = self.out_w.as_ptr().add(base) as *const __m256i;

            let zero = _mm256_setzero_si256();
            let v127_16 = _mm256_set1_epi16(127);
            let ones_16 = _mm256_set1_epi16(1);

            let c0 = _mm256_min_epi16(_mm256_max_epi16(_mm256_add_epi16(_mm256_loadu_si256(ap), _mm256_loadu_si256(bp)), zero), v127_16);
            let c1 = _mm256_min_epi16(_mm256_max_epi16(_mm256_add_epi16(_mm256_loadu_si256(ap.add(1)), _mm256_loadu_si256(bp.add(1))), zero), v127_16);
            let c2 = _mm256_min_epi16(_mm256_max_epi16(_mm256_add_epi16(_mm256_loadu_si256(ap.add(2)), _mm256_loadu_si256(bp.add(2))), zero), v127_16);
            let c3 = _mm256_min_epi16(_mm256_max_epi16(_mm256_add_epi16(_mm256_loadu_si256(ap.add(3)), _mm256_loadu_si256(bp.add(3))), zero), v127_16);

            // 1L SCReLU skip (`c^2 · out_w >> 16`, exact match to `screlu_head`!)
            let mut dot1_i64: i64 = 0;
            for (c_vec, k) in [(c0, 0usize), (c1, 1), (c2, 2), (c3, 3)] {
                let sq = _mm256_mullo_epi16(c_vec, c_vec);
                let prod = _mm256_madd_epi16(sq, _mm256_loadu_si256(wp.add(k)));
                let mut lanes = [0i32; 8];
                _mm256_storeu_si256(lanes.as_mut_ptr() as *mut __m256i, prod);
                dot1_i64 += (lanes[0] as i64)
                    + (lanes[1] as i64)
                    + (lanes[2] as i64)
                    + (lanes[3] as i64)
                    + (lanes[4] as i64)
                    + (lanes[5] as i64)
                    + (lanes[6] as i64)
                    + (lanes[7] as i64);
            }
            let res1 = (dot1_i64 >> 16) as i32;

            // Pack `c0..c3` (`i16 ∈ [0,127]`) into sequential `u8` `[0..31]` and `[32..63]`
            let u_lo = _mm256_permute4x64_epi64(_mm256_packus_epi16(c0, c1), 0b11_01_10_00);
            let u_hi = _mm256_permute4x64_epi64(_mm256_packus_epi16(c2, c3), 0b11_01_10_00);

            // 4-row batched `vpmaddubsw` across all 16 L2 neurons
            let w2_base = l2.l2_w.as_ptr().add(stage * (16 * 64));
            let mut dots16 = [0i32; 16];
            for g in 0..4usize {
                let r_ptr = w2_base.add(g * 4 * 64);
                let p0 = _mm256_add_epi32(
                    _mm256_madd_epi16(_mm256_maddubs_epi16(u_lo, _mm256_loadu_si256(r_ptr as *const __m256i)), ones_16),
                    _mm256_madd_epi16(_mm256_maddubs_epi16(u_hi, _mm256_loadu_si256(r_ptr.add(32) as *const __m256i)), ones_16),
                );
                let p1 = _mm256_add_epi32(
                    _mm256_madd_epi16(_mm256_maddubs_epi16(u_lo, _mm256_loadu_si256(r_ptr.add(64) as *const __m256i)), ones_16),
                    _mm256_madd_epi16(_mm256_maddubs_epi16(u_hi, _mm256_loadu_si256(r_ptr.add(96) as *const __m256i)), ones_16),
                );
                let p2 = _mm256_add_epi32(
                    _mm256_madd_epi16(_mm256_maddubs_epi16(u_lo, _mm256_loadu_si256(r_ptr.add(128) as *const __m256i)), ones_16),
                    _mm256_madd_epi16(_mm256_maddubs_epi16(u_hi, _mm256_loadu_si256(r_ptr.add(160) as *const __m256i)), ones_16),
                );
                let p3 = _mm256_add_epi32(
                    _mm256_madd_epi16(_mm256_maddubs_epi16(u_lo, _mm256_loadu_si256(r_ptr.add(192) as *const __m256i)), ones_16),
                    _mm256_madd_epi16(_mm256_maddubs_epi16(u_hi, _mm256_loadu_si256(r_ptr.add(224) as *const __m256i)), ones_16),
                );
                let h01 = _mm256_hadd_epi32(p0, p1);
                let h23 = _mm256_hadd_epi32(p2, p3);
                let h0123 = _mm256_hadd_epi32(h01, h23);
                let sum4 = _mm_add_epi32(_mm256_castsi256_si128(h0123), _mm256_extracti128_si256(h0123, 1));
                _mm_storeu_si128(dots16.as_mut_ptr().add(g * 4) as *mut __m128i, _mm_srai_epi32(sum4, 4));
            }

            let d_lo = _mm256_loadu_si256(dots16.as_ptr() as *const __m256i);
            let d_hi = _mm256_loadu_si256(dots16.as_ptr().add(8) as *const __m256i);
            let b_ptr = l2.l2_b.as_ptr().add(stage * 16) as *const __m128i;
            let b_lo = _mm256_cvtepi16_epi32(_mm_loadu_si128(b_ptr));
            let b_hi = _mm256_cvtepi16_epi32(_mm_loadu_si128(b_ptr.add(1)));
            let v127_32 = _mm256_set1_epi32(127);
            let z_lo = _mm256_min_epi32(_mm256_max_epi32(_mm256_add_epi32(d_lo, b_lo), zero), v127_32);
            let z_hi = _mm256_min_epi32(_mm256_max_epi32(_mm256_add_epi32(d_hi, b_hi), zero), v127_32);
            let z16 = _mm256_permute4x64_epi64(_mm256_packs_epi32(z_lo, z_hi), 0b11_01_10_00);
            let ow2 = _mm256_loadu_si256(l2.l2_out_w.as_ptr().add(stage * 16) as *const __m256i);
            let s2 = _mm256_madd_epi16(z16, ow2);
            let s2_128 = _mm_add_epi32(_mm256_castsi256_si128(s2), _mm256_extracti128_si256(s2, 1));
            let s2_h = _mm_hadd_epi32(s2_128, s2_128);
            let dot2_out = _mm_cvtsi128_si32(_mm_hadd_epi32(s2_h, s2_h));
            let res2 = dot2_out >> 12;

            res1 + res2 + (self.out_b[stage] as i32)
        }
        #[cfg(not(all(target_arch = "x86_64", target_feature = "avx2")))]
        {
            self.two_layer_head_scalar(acc, stage, l2)
        }
    }

    #[inline(always)]
    fn eval_head<const H: usize>(&self, acc: &[i16; H], stage: usize) -> i32 {
        if let Some(ref l2) = self.l2 {
            self.two_layer_head(acc, stage, l2)
        } else {
            self.screlu_head::<H>(acc, stage)
        }
    }

    #[cfg(test)]
    #[inline(always)]
    fn eval_old_indices<const H: usize>(
        &self,
        idxs: &[u32; NUM_INSTANCES],
        my_mob: usize,
        opp_mob: usize,
        stage: usize,
    ) -> i32 {
        let mut acc = [0i16; H];
        for &idx in idxs {
            Self::add_i8_row::<H>(&mut acc, self.emb_old_row(idx as usize).as_ptr());
        }
        let mob_ptr = self.emb_mob.as_ptr();
        Self::add_i8_row::<H>(&mut acc, unsafe { mob_ptr.add(my_mob * H) });
        Self::add_i8_row::<H>(&mut acc, unsafe { mob_ptr.add((MOB_BINS + opp_mob) * H) });
        self.eval_head::<H>(&acc, stage)
    }

    #[inline(always)]
    fn accumulate_bt<const H: usize>(&self, v: &BtVec, bt: &BtTables) -> [i16; H] {
        let mut acc = [0i16; H];
        let offs = &bt.inst_offsets;
        let base_ptr = self.emb_bt.as_ptr();
        for i in 0..NUM_INSTANCES {
            let idx = offs[i] + v.0[i] as usize;
            Self::add_i8_row::<H>(&mut acc, unsafe { base_ptr.add(idx * H) });
        }
        acc
    }

    /// Differential update of ONLY the ~15 changed pattern linear weights (`i16`, ~8 cycles!).
    #[inline(always)]
    fn diff_lin_only(base_lin: i32, base_v: &BtVec, child_v: &BtVec, w_bt: &[i16], bt: &BtTables) -> i32 {
        let mut lin = base_lin;
        let offs = &bt.inst_offsets;
        let w_ptr = w_bt.as_ptr();

        #[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
        unsafe {
            use std::arch::x86_64::*;
            let bp = base_v.0.as_ptr() as *const __m256i;
            let cp = child_v.0.as_ptr() as *const __m256i;
            for chunk in 0..4usize {
                let eq = _mm256_cmpeq_epi16(
                    _mm256_load_si256(bp.add(chunk)),
                    _mm256_load_si256(cp.add(chunk)),
                );
                let mut m = (!(_mm256_movemask_epi8(eq) as u32))
                    & if chunk == 3 { 0x0000_0005 } else { 0x5555_5555 };
                let base_i = chunk * 16;
                while m != 0 {
                    let i = base_i + (m.trailing_zeros() >> 1) as usize;
                    m &= m - 1;
                    let o = offs[i];
                    let new_idx = o + child_v.0[i] as usize;
                    let old_idx = o + base_v.0[i] as usize;
                    lin += (*w_ptr.add(new_idx) as i32) - (*w_ptr.add(old_idx) as i32);
                }
            }
        }

        #[cfg(not(all(target_arch = "x86_64", target_feature = "avx2")))]
        unsafe {
            for i in 0..NUM_INSTANCES {
                let nv = child_v.0[i];
                let ov = base_v.0[i];
                if nv != ov {
                    let o = offs[i];
                    lin += (*w_ptr.add(o + nv as usize) as i32) - (*w_ptr.add(o + ov as usize) as i32);
                }
            }
        }

        lin
    }

    /// Differential update of ONLY the ~15 changed NNUE embedding rows (`i8 -> i16` AVX2).
    #[inline(always)]
    fn diff_h_only<const H: usize>(
        &self,
        base_h: &[i16; H],
        base_v: &BtVec,
        child_v: &BtVec,
        bt: &BtTables,
    ) -> [i16; H] {
        let mut acc = *base_h;
        let offs = &bt.inst_offsets;
        let emb_ptr = self.emb_bt.as_ptr();

        #[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
        unsafe {
            use std::arch::x86_64::*;
            let bp = base_v.0.as_ptr() as *const __m256i;
            let cp = child_v.0.as_ptr() as *const __m256i;
            for chunk in 0..4usize {
                let eq = _mm256_cmpeq_epi16(
                    _mm256_load_si256(bp.add(chunk)),
                    _mm256_load_si256(cp.add(chunk)),
                );
                let mut m = (!(_mm256_movemask_epi8(eq) as u32))
                    & if chunk == 3 { 0x0000_0005 } else { 0x5555_5555 };
                let base_i = chunk * 16;
                while m != 0 {
                    let i = base_i + (m.trailing_zeros() >> 1) as usize;
                    m &= m - 1;
                    let o = offs[i];
                    let new_idx = o + child_v.0[i] as usize;
                    let old_idx = o + base_v.0[i] as usize;
                    Self::delta_i8_rows::<H>(
                        &mut acc,
                        emb_ptr.add(new_idx * H),
                        emb_ptr.add(old_idx * H),
                    );
                }
            }
        }

        #[cfg(not(all(target_arch = "x86_64", target_feature = "avx2")))]
        unsafe {
            for i in 0..NUM_INSTANCES {
                let nv = child_v.0[i];
                let ov = base_v.0[i];
                if nv != ov {
                    let o = offs[i];
                    Self::delta_i8_rows::<H>(
                        &mut acc,
                        emb_ptr.add((o + nv as usize) * H),
                        emb_ptr.add((o + ov as usize) * H),
                    );
                }
            }
        }

        acc
    }

    #[inline(always)]
    fn finish_leaf_from_lin<const H: usize>(
        &self,
        mut acc: [i16; H],
        lin_total: i32,
        my_mob: usize,
        opp_mob: usize,
        stage: usize,
    ) -> Score {
        let mob_ptr = self.emb_mob.as_ptr();
        Self::add_i8_row::<H>(&mut acc, unsafe { mob_ptr.add(my_mob * H) });
        Self::add_i8_row::<H>(&mut acc, unsafe { mob_ptr.add((MOB_BINS + opp_mob) * H) });
        quantize_leaf_disc(lin_total + self.eval_head::<H>(&acc, stage))
    }

    #[inline(always)]
    fn eval_bt_full<const H: usize>(
        &self,
        v: &BtVec,
        my_mob: usize,
        opp_mob: usize,
        stage: usize,
        bt: &BtTables,
    ) -> i32 {
        let mut acc = self.accumulate_bt::<H>(v, bt);
        let mob_ptr = self.emb_mob.as_ptr();
        Self::add_i8_row::<H>(&mut acc, unsafe { mob_ptr.add(my_mob * H) });
        Self::add_i8_row::<H>(&mut acc, unsafe { mob_ptr.add((MOB_BINS + opp_mob) * H) });
        self.eval_head::<H>(&acc, stage)
    }
}

/// L2-resident (`269.1 KiB`) standalone single-stage 16-instance (1 AVX2 YMM register)
/// anti-symmetric endgame move-ordering evaluator (`edge_2x` + `corner_3x3` + `corner_2x5`,
/// matching `PATTERN_SPECS[0..3]` / first 16 lanes of `BtVec`).
pub const EO16_NUM_INSTANCES: usize = 16;
pub const EO16_TABLE_LEN: usize = 59_049 + 19_683 + 59_049; // 137,781 (269.1 KiB in i16)

/// Single 256-bit AVX2 YMM register holding all 16 `EndOrderEval` balanced-ternary feature indices
/// (`Black = 0, Empty = 1, White = 2`).
#[repr(C, align(32))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Eo16Vec(pub [u16; EO16_NUM_INSTANCES]);

impl Default for Eo16Vec {
    #[inline(always)]
    fn default() -> Self {
        Self([0u16; EO16_NUM_INSTANCES])
    }
}

struct Eo16Tables {
    delta1: [Eo16Vec; 64],
    delta2: [Eo16Vec; 64],
    inst_offsets: [usize; EO16_NUM_INSTANCES],
}

fn eo16_tables() -> &'static Eo16Tables {
    static TABLES: OnceLock<Eo16Tables> = OnceLock::new();
    TABLES.get_or_init(|| {
        let mut delta1 = [Eo16Vec([0u16; EO16_NUM_INSTANCES]); 64];
        let mut delta2 = [Eo16Vec([0u16; EO16_NUM_INSTANCES]); 64];
        let mut inst_offsets = [0usize; EO16_NUM_INSTANCES];

        let mut inst_i = 0usize;
        let mut offset = 0usize;
        for spec in &PATTERN_SPECS[..3] {
            let k = spec.base_cells.len();
            let mut pows = [1u16; 10];
            for p in (0..k.saturating_sub(1)).rev() {
                pows[p] = pows[p + 1] * 3;
            }
            for &sym in spec.syms {
                inst_offsets[inst_i] = offset;
                for (pos, &base_sq) in spec.base_cells.iter().enumerate() {
                    let sq = transform_sq(base_sq, sym) as usize;
                    delta1[sq].0[inst_i] += pows[pos];
                    delta2[sq].0[inst_i] += pows[pos] * 2;
                }
                inst_i += 1;
            }
            offset += spec.size;
        }
        assert_eq!(inst_i, EO16_NUM_INSTANCES);
        assert_eq!(offset, EO16_TABLE_LEN);
        Eo16Tables {
            delta1,
            delta2,
            inst_offsets,
        }
    })
}

/// Zero-loop balanced-ternary (`Black=0, Empty=1, White=2`) extraction of the 16 `EndOrderEval`
/// instances (`edge_2x` 0..4, `corner_3x3` 4..8, `corner_2x5` 8..16) via byte LUTs (~18 cycles,
/// 10x faster than a 50-disc bit-scan loop!). Called lazily ONLY on Pass 2B multi-sibling nodes.
#[inline]
pub fn extract_eo16_features(black: u64, white: u64) -> Eo16Vec {
    let luts = row_luts();
    let t_b = transpose(black);
    let t_w = transpose(white);
    let rb = black.to_le_bytes();
    let rw = white.to_le_bytes();
    let cb = t_b.to_le_bytes();
    let cw = t_w.to_le_bytes();

    #[inline(always)]
    fn cell_bt(black: u64, white: u64, sq: u8) -> i32 {
        1 + (((white >> sq) & 1) as i32) - (((black >> sq) & 1) as i32)
    }
    #[inline(always)]
    fn line8_bt(luts: &RowLuts, bb: u8, bw: u8) -> i32 {
        3280 + (luts.fwd[bw as usize] as i32) - (luts.fwd[bb as usize] as i32)
    }
    #[inline(always)]
    fn c3_lo_bt(luts: &RowLuts, bb: u8, bw: u8) -> i32 {
        13 + (luts.c3[(bw & 7) as usize] as i32) - (luts.c3[(bb & 7) as usize] as i32)
    }
    #[inline(always)]
    fn c3_hi_bt(luts: &RowLuts, bb: u8, bw: u8) -> i32 {
        13 + (luts.c3_rev[(bw >> 5) as usize] as i32) - (luts.c3_rev[(bb >> 5) as usize] as i32)
    }
    #[inline(always)]
    fn c5_lo_bt(luts: &RowLuts, bb: u8, bw: u8) -> i32 {
        121 + (luts.c5[(bw & 31) as usize] as i32) - (luts.c5[(bb & 31) as usize] as i32)
    }
    #[inline(always)]
    fn c5_hi_bt(luts: &RowLuts, bb: u8, bw: u8) -> i32 {
        121 + (luts.c5_rev[(bw >> 3) as usize] as i32) - (luts.c5_rev[(bb >> 3) as usize] as i32)
    }

    let mut out = Eo16Vec::default();
    let v = &mut out.0;
    // 0..4: edge_2x (syms 0, 2, 4, 6)
    v[0] = (line8_bt(luts, rb[0], rw[0]) * 9 + cell_bt(black, white, 9) * 3 + cell_bt(black, white, 14)) as u16;
    v[1] = (line8_bt(luts, rb[7], rw[7]) * 9 + cell_bt(black, white, 49) * 3 + cell_bt(black, white, 54)) as u16;
    v[2] = (line8_bt(luts, cb[0], cw[0]) * 9 + cell_bt(black, white, 9) * 3 + cell_bt(black, white, 49)) as u16;
    v[3] = (line8_bt(luts, cb[7], cw[7]) * 9 + cell_bt(black, white, 14) * 3 + cell_bt(black, white, 54)) as u16;
    // 4..8: corner_3x3 (syms 0, 1, 2, 3)
    v[4] = (c3_lo_bt(luts, rb[0], rw[0]) * 729 + c3_lo_bt(luts, rb[1], rw[1]) * 27 + c3_lo_bt(luts, rb[2], rw[2])) as u16;
    v[5] = (c3_hi_bt(luts, rb[0], rw[0]) * 729 + c3_hi_bt(luts, rb[1], rw[1]) * 27 + c3_hi_bt(luts, rb[2], rw[2])) as u16;
    v[6] = (c3_lo_bt(luts, rb[7], rw[7]) * 729 + c3_lo_bt(luts, rb[6], rw[6]) * 27 + c3_lo_bt(luts, rb[5], rw[5])) as u16;
    v[7] = (c3_hi_bt(luts, rb[7], rw[7]) * 729 + c3_hi_bt(luts, rb[6], rw[6]) * 27 + c3_hi_bt(luts, rb[5], rw[5])) as u16;
    // 8..16: corner_2x5 (syms 0..8)
    v[8] = (c5_lo_bt(luts, rb[0], rw[0]) * 243 + c5_lo_bt(luts, rb[1], rw[1])) as u16;
    v[9] = (c5_hi_bt(luts, rb[0], rw[0]) * 243 + c5_hi_bt(luts, rb[1], rw[1])) as u16;
    v[10] = (c5_lo_bt(luts, rb[7], rw[7]) * 243 + c5_lo_bt(luts, rb[6], rw[6])) as u16;
    v[11] = (c5_hi_bt(luts, rb[7], rw[7]) * 243 + c5_hi_bt(luts, rb[6], rw[6])) as u16;
    v[12] = (c5_lo_bt(luts, cb[0], cw[0]) * 243 + c5_lo_bt(luts, cb[1], cw[1])) as u16;
    v[13] = (c5_hi_bt(luts, cb[0], cw[0]) * 243 + c5_hi_bt(luts, cb[1], cw[1])) as u16;
    v[14] = (c5_lo_bt(luts, cb[7], cw[7]) * 243 + c5_lo_bt(luts, cb[6], cw[6])) as u16;
    v[15] = (c5_hi_bt(luts, cb[7], cw[7]) * 243 + c5_hi_bt(luts, cb[6], cw[6])) as u16;
    out
}

/// 1-YMM-register (~3 cycles) incremental Black-POV move update for `Eo16Vec`.
#[inline(always)]
pub fn eo16_apply_move(v: Eo16Vec, is_black: bool, sq: u8, mut flips: u64) -> Eo16Vec {
    let tbl = eo16_tables();
    #[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
    unsafe {
        use std::arch::x86_64::*;
        let mut acc = _mm256_load_si256(v.0.as_ptr() as *const __m256i);
        let d1 = _mm256_load_si256(
            tbl.delta1.get_unchecked(sq as usize).0.as_ptr() as *const __m256i,
        );
        if is_black {
            acc = _mm256_sub_epi16(acc, d1);
            while flips != 0 {
                let f = flips.trailing_zeros() as usize;
                flips &= flips - 1;
                let d2 = _mm256_load_si256(tbl.delta2.get_unchecked(f).0.as_ptr() as *const __m256i);
                acc = _mm256_sub_epi16(acc, d2);
            }
        } else {
            acc = _mm256_add_epi16(acc, d1);
            while flips != 0 {
                let f = flips.trailing_zeros() as usize;
                flips &= flips - 1;
                let d2 = _mm256_load_si256(tbl.delta2.get_unchecked(f).0.as_ptr() as *const __m256i);
                acc = _mm256_add_epi16(acc, d2);
            }
        }
        let mut out = Eo16Vec::default();
        _mm256_store_si256(out.0.as_mut_ptr() as *mut __m256i, acc);
        out
    }

    #[cfg(not(all(target_arch = "x86_64", target_feature = "avx2")))]
    {
        let mut out = v;
        let d1 = &tbl.delta1[sq as usize].0;
        if is_black {
            for i in 0..EO16_NUM_INSTANCES {
                out.0[i] = out.0[i].wrapping_sub(d1[i]);
            }
            while flips != 0 {
                let f = flips.trailing_zeros() as usize;
                flips &= flips - 1;
                let d2 = &tbl.delta2[f].0;
                for i in 0..EO16_NUM_INSTANCES {
                    out.0[i] = out.0[i].wrapping_sub(d2[i]);
                }
            }
        } else {
            for i in 0..EO16_NUM_INSTANCES {
                out.0[i] = out.0[i].wrapping_add(d1[i]);
            }
            while flips != 0 {
                let f = flips.trailing_zeros() as usize;
                flips &= flips - 1;
                let d2 = &tbl.delta2[f].0;
                for i in 0..EO16_NUM_INSTANCES {
                    out.0[i] = out.0[i].wrapping_add(d2[i]);
                }
            }
        }
        out
    }
}

/// Standalone single-stage L2-resident (`269.1 KiB`) endgame move-ordering evaluator.
#[derive(Clone)]
pub struct EndOrderEval {
    pub weights: Vec<i16>, // length == EO16_TABLE_LEN (137,781), anti-symmetric & mirror-symmetric
    pub w_dd: i32,         // centi-disc weight per `(my_discs - opp_discs)`
    pub w_c16: i32,        // centi-disc weight per `(my_center16 - opp_center16)`
}

impl EndOrderEval {
    pub fn new(weights: Vec<i16>, w_dd: i32, w_c16: i32) -> Self {
        assert_eq!(weights.len(), EO16_TABLE_LEN);
        let _ = eo16_tables();
        Self {
            weights,
            w_dd,
            w_c16,
        }
    }

    #[inline(always)]
    pub fn full_sum(&self, v: &Eo16Vec) -> i32 {
        let offs = &eo16_tables().inst_offsets;
        let w = self.weights.as_ptr();
        let mut acc = 0i32;
        for i in 0..EO16_NUM_INSTANCES {
            acc += unsafe { *w.add(offs[i] + v.0[i] as usize) } as i32;
        }
        acc
    }

    /// 1-YMM differential evaluation (~6 cycles): updates ONLY the ~5 changed instances!
    #[inline(always)]
    pub fn diff_sum(&self, base_sum: i32, base_v: &Eo16Vec, child_v: &Eo16Vec) -> i32 {
        let mut sum = base_sum;
        let offs = &eo16_tables().inst_offsets;
        let w = self.weights.as_ptr();

        #[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
        unsafe {
            use std::arch::x86_64::*;
            let eq = _mm256_cmpeq_epi16(
                _mm256_load_si256(base_v.0.as_ptr() as *const __m256i),
                _mm256_load_si256(child_v.0.as_ptr() as *const __m256i),
            );
            let mut m = (!(_mm256_movemask_epi8(eq) as u32)) & 0x5555_5555;
            while m != 0 {
                let i = (m.trailing_zeros() >> 1) as usize;
                m &= m - 1;
                let o = *offs.get_unchecked(i);
                sum += (*w.add(o + *child_v.0.get_unchecked(i) as usize) as i32)
                    - (*w.add(o + *base_v.0.get_unchecked(i) as usize) as i32);
            }
        }

        #[cfg(not(all(target_arch = "x86_64", target_feature = "avx2")))]
        unsafe {
            for i in 0..EO16_NUM_INSTANCES {
                let nv = child_v.0[i];
                let ov = base_v.0[i];
                if nv != ov {
                    let o = offs[i];
                    sum += (*w.add(o + nv as usize) as i32) - (*w.add(o + ov as usize) as i32);
                }
            }
        }
        sum
    }
}

/// Calibrated Multi-ProbCut table entry `(shallow_depth, a, b, sigma)`.
#[derive(Debug, Clone, Copy, Default)]
pub struct MpcEntry {
    pub shallow_depth: u8,
    pub a: f32,
    pub b: f32,
    pub sigma: f32,
}

/// Parity-stratified 50-instance D4 Pattern Evaluator with 64-bin nonlinear mobility LUT,
/// optional AVX2 Othello-NNUE SCReLU residual head, and balanced-ternary incremental `depth 1..2` kernel.
#[derive(Clone)]
pub struct PatternEval {
    pub num_stages: usize,
    weights_bt: Vec<i16>,
    stage_tails: Vec<[i16; 1 + 2 * MOB_BINS]>, // [0]=bias, [1..33]=my_mob, [33..65]=opp_mob (3.9 KiB L1!)
    pub nnue: Option<NnueResidual>,
    pub end_order: Option<EndOrderEval>,
    pub mpc_table: Vec<(u8, u8, MpcEntry)>,
    mpc_grid: [[Option<MpcEntry>; MAX_MPC_DEPTH]; MAX_STAGES],
    pub mpc_t_sigma: f32,
}

/// Quantize raw centi-disc leaf evaluation to integer discs (`100` centi-discs, matching Edax's
/// integer-disc granularity). Rounding noise (`RMSE +0.008d` on `5.3d` base) is negligible while
/// collapsing 100x finer transposition equivalence classes and eliminating spurious PVS re-searches!
#[inline(always)]
fn quantize_leaf_disc(raw: i32) -> Score {
    let clamped = raw.clamp(-6350, 6350);
    if clamped >= 0 {
        ((clamped + 50) / 100) * 100
    } else {
        ((clamped - 50) / 100) * 100
    }
}

impl PatternEval {
    pub fn new(weights: Vec<i16>, mpc_table: Vec<(u8, u8, MpcEntry)>) -> Self {
        Self::new_with_nnue(weights, mpc_table, None)
    }

    pub fn new_with_nnue(
        weights: Vec<i16>,
        mpc_table: Vec<(u8, u8, MpcEntry)>,
        nnue: Option<NnueResidual>,
    ) -> Self {
        assert!(weights.len() % STAGE_STRIDE == 0 && !weights.is_empty());
        let num_stages = weights.len() / STAGE_STRIDE;
        let weights_bt = build_bt_weights(&weights, num_stages);
        let mut stage_tails = Vec::with_capacity(num_stages);
        for st in 0..num_stages {
            let base = st * STAGE_STRIDE;
            let mut t = [0i16; 1 + 2 * MOB_BINS];
            t[0] = weights[base + OFF_BIAS];
            t[1..1 + MOB_BINS].copy_from_slice(&weights[base + OFF_MY_MOB..base + OFF_MY_MOB + MOB_BINS]);
            t[1 + MOB_BINS..1 + 2 * MOB_BINS]
                .copy_from_slice(&weights[base + OFF_OPP_MOB..base + OFF_OPP_MOB + MOB_BINS]);
            stage_tails.push(t);
        }
        Self::from_bt(num_stages, weights_bt, stage_tails, mpc_table, nnue)
    }

    pub(crate) fn from_bt(
        num_stages: usize,
        weights_bt: Vec<i16>,
        stage_tails: Vec<[i16; 1 + 2 * MOB_BINS]>,
        mpc_table: Vec<(u8, u8, MpcEntry)>,
        nnue: Option<NnueResidual>,
    ) -> Self {
        assert!(num_stages > 0 && num_stages <= MAX_STAGES);
        assert_eq!(weights_bt.len(), num_stages * PATTERN_TABLE_STRIDE);
        assert_eq!(stage_tails.len(), num_stages);
        let mut mpc_grid = [[None; MAX_MPC_DEPTH]; MAX_STAGES];
        for &(st, d, e) in &mpc_table {
            if (st as usize) < MAX_STAGES && (d as usize) < MAX_MPC_DEPTH && e.sigma > 1.0 && e.a > 0.2 {
                mpc_grid[st as usize][d as usize] = Some(e);
            }
        }
        let _ = bt_tables();
        Self {
            num_stages,
            weights_bt,
            stage_tails,
            nnue,
            end_order: None,
            mpc_table,
            mpc_grid,
            mpc_t_sigma: 1.15,
        }
    }

    /// Read canonical old-indexed linear weight without retaining a duplicate `weights` table.
    #[inline]
    pub(crate) fn weight_old_at(&self, stage: usize, old_idx: usize) -> i16 {
        if old_idx < PATTERN_TABLE_STRIDE {
            let bt_idx = bt_to_old_table()[old_idx];
            self.weights_bt[stage * PATTERN_TABLE_STRIDE + bt_idx]
        } else if old_idx == OFF_BIAS {
            self.stage_tails[stage][0]
        } else if old_idx < OFF_OPP_MOB {
            self.stage_tails[stage][1 + (old_idx - OFF_MY_MOB)]
        } else {
            self.stage_tails[stage][1 + MOB_BINS + (old_idx - OFF_OPP_MOB)]
        }
    }

    /// Maps `ply` (`0..60`) to stage index.
    /// For `num_stages == 30`, uses the parity-stratified manifold `2*(ply/4) + (ply%2)`
    /// so even plies and odd plies NEVER share a weight table!
    #[inline]
    pub fn stage_for_ply(&self, ply: u16) -> usize {
        let p = (ply as usize).min(59);
        if self.num_stages == 30 {
            (p / 4) * 2 + (p & 1)
        } else {
            ((p * self.num_stages) / 60).min(self.num_stages - 1)
        }
    }

    /// Full linear + NNUE evaluation using ONLY L3-resident `weights_bt` + `stage_tails` + `emb_bt`.
    /// Eliminates 33.8 MiB of cold `self.weights` + `emb_old` L3 thrashing (67.6 MiB -> 33.8 MiB < 36 MiB L3!).
    #[inline]
    pub fn evaluate_planes_with_mobs(
        &self,
        me: u64,
        opp: u64,
        ply: u16,
        my_mob: usize,
        opp_mob: usize,
    ) -> Score {
        let stage = self.stage_for_ply(ply);
        let bt = bt_tables();
        let v = extract_bt_features(me, opp);
        let w = &self.weights_bt[stage * PATTERN_TABLE_STRIDE..(stage + 1) * PATTERN_TABLE_STRIDE];
        let tail = &self.stage_tails[stage];
        let offs = &bt.inst_offsets;
        let mm = my_mob.min(MOB_BINS - 1);
        let om = opp_mob.min(MOB_BINS - 1);
        let mut acc: i32 = tail[0] as i32
            + tail[1 + mm] as i32
            + tail[1 + MOB_BINS + om] as i32;
        for i in 0..NUM_INSTANCES {
            acc += unsafe { *w.get_unchecked(offs[i] + v.0[i] as usize) } as i32;
        }
        if let Some(ref nnue) = self.nnue {
            acc += if nnue.hidden == 32 {
                nnue.eval_bt_full::<32>(&v, mm, om, stage, bt)
            } else {
                nnue.eval_bt_full::<64>(&v, mm, om, stage, bt)
            };
        }
        quantize_leaf_disc(acc)
    }

    /// Pure linear pattern + nonlinear mobility evaluation using ONLY `weights_bt` + L1 `stage_tails`.
    /// Never touches `self.weights` (8.2 MiB) or `emb_old` (8.8 MiB), saving 17 MiB of L3 cache pressure!
    #[inline]
    pub fn evaluate_linear_planes(&self, me: u64, opp: u64, ply: u16) -> Score {
        let stage = self.stage_for_ply(ply);
        let bt = bt_tables();
        let v = extract_bt_features(me, opp);
        let w = &self.weights_bt[stage * PATTERN_TABLE_STRIDE..(stage + 1) * PATTERN_TABLE_STRIDE];
        let tail = &self.stage_tails[stage];
        let offs = &bt.inst_offsets;
        let mm = (legal_moves_bb(me, opp).count_ones() as usize).min(MOB_BINS - 1);
        let om = (legal_moves_bb(opp, me).count_ones() as usize).min(MOB_BINS - 1);
        let mut acc: i32 = tail[0] as i32
            + tail[1 + mm] as i32
            + tail[1 + MOB_BINS + om] as i32;
        for i in 0..NUM_INSTANCES {
            acc += unsafe { *w.get_unchecked(offs[i] + v.0[i] as usize) } as i32;
        }
        quantize_leaf_disc(acc)
    }

    /// Ultra-fast 12-pattern corner/edge endgame ordering evaluation (`4x` cheaper than full 50-pattern!):
    /// sums only `edge_2x` (0..4), `corner_3x3` (4..8), and `edge_block_10` (46..50) from `weights_bt`.
    #[inline]
    pub fn evaluate_endgame_order_fast(&self, me: u64, opp: u64, ply: u16) -> Score {
        let stage = self.stage_for_ply(ply);
        let bt = bt_tables();
        let luts = row_luts();
        let w = &self.weights_bt[stage * PATTERN_TABLE_STRIDE..(stage + 1) * PATTERN_TABLE_STRIDE];
        let offs = &bt.inst_offsets;

        let t_m = transpose(me);
        let t_o = transpose(opp);
        let rb = me.to_le_bytes();
        let rw = opp.to_le_bytes();
        let cb = t_m.to_le_bytes();
        let cw = t_o.to_le_bytes();

        #[inline(always)]
        fn cell_bt(me: u64, opp: u64, sq: u8) -> i32 {
            1 + (((opp >> sq) & 1) as i32) - (((me >> sq) & 1) as i32)
        }
        #[inline(always)]
        fn line8_bt(luts: &RowLuts, bb: u8, bw: u8) -> i32 {
            3280 + (luts.fwd[bw as usize] as i32) - (luts.fwd[bb as usize] as i32)
        }
        #[inline(always)]
        fn c3_lo_bt(luts: &RowLuts, bb: u8, bw: u8) -> i32 {
            13 + (luts.c3[(bw & 7) as usize] as i32) - (luts.c3[(bb & 7) as usize] as i32)
        }
        #[inline(always)]
        fn c3_hi_bt(luts: &RowLuts, bb: u8, bw: u8) -> i32 {
            13 + (luts.c3_rev[(bw >> 5) as usize] as i32) - (luts.c3_rev[(bb >> 5) as usize] as i32)
        }
        #[inline(always)]
        fn edge_blk_bt(luts: &RowLuts, r0b: u8, r0w: u8, r1b: u8, r1w: u8) -> usize {
            let hi = 364 + (luts.eb6[r0w as usize] as i32) - (luts.eb6[r0b as usize] as i32);
            let lo = 40 + (luts.eb4[r1w as usize] as i32) - (luts.eb4[r1b as usize] as i32);
            (hi * 81 + lo) as usize
        }

        let mut acc: i32 = self.stage_tails[stage][0] as i32;
        unsafe {
            // 0..4: edge_2x
            acc += *w.get_unchecked(offs[0] + (line8_bt(luts, rb[0], rw[0]) * 9 + cell_bt(me, opp, 9) * 3 + cell_bt(me, opp, 14)) as usize) as i32;
            acc += *w.get_unchecked(offs[1] + (line8_bt(luts, rb[7], rw[7]) * 9 + cell_bt(me, opp, 49) * 3 + cell_bt(me, opp, 54)) as usize) as i32;
            acc += *w.get_unchecked(offs[2] + (line8_bt(luts, cb[0], cw[0]) * 9 + cell_bt(me, opp, 9) * 3 + cell_bt(me, opp, 49)) as usize) as i32;
            acc += *w.get_unchecked(offs[3] + (line8_bt(luts, cb[7], cw[7]) * 9 + cell_bt(me, opp, 14) * 3 + cell_bt(me, opp, 54)) as usize) as i32;
            // 4..8: corner_3x3
            acc += *w.get_unchecked(offs[4] + (c3_lo_bt(luts, rb[0], rw[0]) * 729 + c3_lo_bt(luts, rb[1], rw[1]) * 27 + c3_lo_bt(luts, rb[2], rw[2])) as usize) as i32;
            acc += *w.get_unchecked(offs[5] + (c3_hi_bt(luts, rb[0], rw[0]) * 729 + c3_hi_bt(luts, rb[1], rw[1]) * 27 + c3_hi_bt(luts, rb[2], rw[2])) as usize) as i32;
            acc += *w.get_unchecked(offs[6] + (c3_lo_bt(luts, rb[7], rw[7]) * 729 + c3_lo_bt(luts, rb[6], rw[6]) * 27 + c3_lo_bt(luts, rb[5], rw[5])) as usize) as i32;
            acc += *w.get_unchecked(offs[7] + (c3_hi_bt(luts, rb[7], rw[7]) * 729 + c3_hi_bt(luts, rb[6], rw[6]) * 27 + c3_hi_bt(luts, rb[5], rw[5])) as usize) as i32;
            // 46..50: edge_block_10
            acc += *w.get_unchecked(offs[46] + edge_blk_bt(luts, rb[0], rw[0], rb[1], rw[1])) as i32;
            acc += *w.get_unchecked(offs[47] + edge_blk_bt(luts, rb[7], rw[7], rb[6], rw[6])) as i32;
            acc += *w.get_unchecked(offs[48] + edge_blk_bt(luts, cb[0], cw[0], cb[1], cw[1])) as i32;
            acc += *w.get_unchecked(offs[49] + edge_blk_bt(luts, cb[7], cw[7], cb[6], cw[6])) as i32;
        }
        acc.clamp(-6350, 6350)
    }

    #[inline]
    pub fn evaluate_planes(&self, me: u64, opp: u64, ply: u16) -> Score {
        let my_mob = legal_moves_bb(me, opp).count_ones() as usize;
        let opp_mob = legal_moves_bb(opp, me).count_ones() as usize;
        self.evaluate_planes_with_mobs(me, opp, ply, my_mob, opp_mob)
    }

    /// Ultra-fast leaf evaluation directly from incremental balanced-ternary feature vector `f`.
    #[inline(always)]
    fn eval_0_bt(
        &self,
        me: u64,
        opp: u64,
        is_black: bool,
        ply: u16,
        f: &BtVec,
        bt: &BtTables,
    ) -> (Score, bool) {
        let my_m = legal_moves_bb(me, opp);
        let opp_m = legal_moves_bb(opp, me);
        if my_m == 0 && opp_m == 0 {
            return (final_score_centi(me, opp), true);
        }
        let stage = self.stage_for_ply(ply);
        let w = &self.weights_bt[stage * PATTERN_TABLE_STRIDE..(stage + 1) * PATTERN_TABLE_STRIDE];
        let tail = &self.stage_tails[stage];
        let v = if is_black { *f } else { bt_swap_color(f, bt) };
        let offs = &bt.inst_offsets;

        let mm = (my_m.count_ones() as usize).min(MOB_BINS - 1);
        let om = (opp_m.count_ones() as usize).min(MOB_BINS - 1);
        let mut acc: i32 = tail[0] as i32
            + tail[1 + mm] as i32
            + tail[1 + MOB_BINS + om] as i32;
        for i in 0..NUM_INSTANCES {
            acc += unsafe { *w.get_unchecked(offs[i] + v.0[i] as usize) } as i32;
        }
        if let Some(ref nnue) = self.nnue {
            acc += if nnue.hidden == 32 {
                nnue.eval_bt_full::<32>(&v, mm, om, stage, bt)
            } else {
                nnue.eval_bt_full::<64>(&v, mm, om, stage, bt)
            };
        }
        (quantize_leaf_disc(acc), false)
    }

    #[inline(always)]
    fn accumulate_lin_bt(&self, stage: usize, v: &BtVec, bt: &BtTables) -> i32 {
        let w = &self.weights_bt[stage * PATTERN_TABLE_STRIDE..(stage + 1) * PATTERN_TABLE_STRIDE];
        let offs = &bt.inst_offsets;
        let mut acc = 0i32;
        for i in 0..NUM_INSTANCES {
            acc += unsafe { *w.get_unchecked(offs[i] + v.0[i] as usize) } as i32;
        }
        acc
    }

    /// Depth-1 Lazy 2-Ply Hierarchical Othello-NNUE kernel:
    /// Because NNUE is a tight residual (`std ~ 1.5d`) atop our 50-pattern GMRF, leaves whose
    /// linear score sits `>= 5.5 discs` outside `[best.max(alpha), beta]` skip `emb_bt` completely.
    /// When a contested leaf DOES require NNUE, `base_h` (`h1`) is lazily derived via a 15-row diff
    /// from the depth-2 parent `h0` (itself lazily initialized ONCE per ~40 leaves!), cutting
    /// accumulator initialization cost by 3.3x with bit-for-bit identical scores!
    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    fn eval_1_bt_nnue_cached<const H: usize>(
        &self,
        nnue: &NnueResidual,
        me: u64,
        opp: u64,
        is_black: bool,
        ply: u16,
        f: &BtVec,
        base_v: &BtVec,
        base_lin: i32,
        leaf_stage: usize,
        mut parent_h0: Option<(&BtVec, &mut [i16; H], &mut bool)>,
        alpha: Score,
        beta: Score,
        nodes: &mut u64,
        bt: &BtTables,
    ) -> (Score, bool) {
        let moves = legal_moves_bb(me, opp);
        if moves == 0 {
            if legal_moves_bb(opp, me) == 0 {
                return (final_score_centi(me, opp), true);
            }
            *nodes += 1;
            let (s, ex) = self.eval_1_bt(opp, me, !is_black, ply, f, -beta, -alpha, nodes, bt);
            return (-s, ex);
        }

        const LAZY_MARGIN: i32 = 550; // 5.5 discs (~3.5 sigma of NNUE residual!)
        let use_lazy = alpha > -6000 && beta < 6000;
        let child_is_black = !is_black;
        let w = &self.weights_bt[leaf_stage * PATTERN_TABLE_STRIDE..(leaf_stage + 1) * PATTERN_TABLE_STRIDE];
        let tail = &self.stage_tails[leaf_stage];
        let base_bias = tail[0] as i32;

        let mut base_h = [0i16; H];
        let mut has_base_h = false;

        const CORNERS: u64 = 0x8100_0000_0000_0081;
        let mut best = -6500;
        let mut all_exact = true;
        for mut rem in [moves & CORNERS, moves & !CORNERS] {
            while rem != 0 {
                let sq = rem.trailing_zeros() as u8;
                rem &= rem - 1;
                let fl = flips_bb(me, opp, sq);
                if fl == opp {
                    return (6400, true);
                }
                let f_child = bt_apply_move(f, is_black, sq, fl, bt);
                *nodes += 1;
                let c_me = opp ^ fl;
                let c_opp = me | (1u64 << sq) | fl;
                let my_m = legal_moves_bb(c_me, c_opp);
                let opp_m = legal_moves_bb(c_opp, c_me);
                let (s, ex) = if my_m == 0 && opp_m == 0 {
                    (final_score_centi(c_me, c_opp), true)
                } else {
                    let v_child = if child_is_black {
                        f_child
                    } else {
                        bt_swap_color(&f_child, bt)
                    };
                    let mm = (my_m.count_ones() as usize).min(MOB_BINS - 1);
                    let om = (opp_m.count_ones() as usize).min(MOB_BINS - 1);
                    let c_lin = NnueResidual::diff_lin_only(base_lin, base_v, &v_child, w, bt);
                    let lin_total = base_bias
                        + c_lin
                        + tail[1 + mm] as i32
                        + tail[1 + MOB_BINS + om] as i32;
                    let bound_lo = best.max(alpha);
                    if use_lazy
                        && (-lin_total >= beta + LAZY_MARGIN || -lin_total <= bound_lo - LAZY_MARGIN)
                    {
                        (quantize_leaf_disc(lin_total), false)
                    } else {
                        if !has_base_h {
                            if let Some((p_v0, p_h0, p_has_h0)) = parent_h0.as_mut() {
                                if !**p_has_h0 {
                                    **p_h0 = nnue.accumulate_bt::<H>(p_v0, bt);
                                    **p_has_h0 = true;
                                }
                                base_h = nnue.diff_h_only::<H>(p_h0, p_v0, base_v, bt);
                            } else {
                                base_h = nnue.accumulate_bt::<H>(base_v, bt);
                            }
                            has_base_h = true;
                        }
                        let c_h = nnue.diff_h_only::<H>(&base_h, base_v, &v_child, bt);
                        (nnue.finish_leaf_from_lin::<H>(c_h, lin_total, mm, om, leaf_stage), false)
                    }
                };
                let sc = -s;
                if sc >= beta {
                    return (sc, ex);
                }
                if !ex {
                    all_exact = false;
                }
                if sc > best {
                    best = sc;
                }
            }
        }
        (best, all_exact)
    }

    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    fn eval_1_bt_nnue<const H: usize>(
        &self,
        nnue: &NnueResidual,
        me: u64,
        opp: u64,
        is_black: bool,
        ply: u16,
        f: &BtVec,
        alpha: Score,
        beta: Score,
        nodes: &mut u64,
        bt: &BtTables,
    ) -> (Score, bool) {
        let child_is_black = !is_black;
        let base_v = if child_is_black { *f } else { bt_swap_color(f, bt) };
        let leaf_stage = self.stage_for_ply(ply + 1);
        let base_lin = self.accumulate_lin_bt(leaf_stage, &base_v, bt);
        self.eval_1_bt_nnue_cached::<H>(
            nnue, me, opp, is_black, ply, f, &base_v, base_lin, leaf_stage, None, alpha, beta, nodes, bt,
        )
    }

    /// 2-ply Lazy Hierarchical Othello-NNUE kernel: maintains differential linear base `lin0 -> lin1`
    /// at zero NNUE cost, and lazily shares `h0` across all `depth=1` children so `h1` only pays a
    /// 15-row diff (never a 50-row full scan!) when contested leaves arise.
    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    fn eval_2_bt_nnue<const H: usize>(
        &self,
        nnue: &NnueResidual,
        me: u64,
        opp: u64,
        is_black: bool,
        ply: u16,
        f: &BtVec,
        moves: u64,
        mut alpha: Score,
        beta: Score,
        nodes: &mut u64,
        bt: &BtTables,
    ) -> (Score, bool) {
        let leaf_stage = self.stage_for_ply(ply + 2);
        let w = &self.weights_bt[leaf_stage * PATTERN_TABLE_STRIDE..(leaf_stage + 1) * PATTERN_TABLE_STRIDE];
        let v0 = if is_black { *f } else { bt_swap_color(f, bt) };
        let lin0 = self.accumulate_lin_bt(leaf_stage, &v0, bt);
        let mut h0 = [0i16; H];
        let mut has_h0 = false;

        const CORNERS: u64 = 0x8100_0000_0000_0081;
        let mut best = -6500;
        let mut all_exact = true;
        for mut rem in [moves & CORNERS, moves & !CORNERS] {
            while rem != 0 {
                let sq = rem.trailing_zeros() as u8;
                rem &= rem - 1;
                let fl = flips_bb(me, opp, sq);
                if fl == opp {
                    return (6400, true);
                }
                let f1 = bt_apply_move(f, is_black, sq, fl, bt);
                let v1 = if is_black { f1 } else { bt_swap_color(&f1, bt) };
                let lin1 = NnueResidual::diff_lin_only(lin0, &v0, &v1, w, bt);
                *nodes += 1;
                let (s, ex) = self.eval_1_bt_nnue_cached::<H>(
                    nnue,
                    opp ^ fl,
                    me | (1u64 << sq) | fl,
                    !is_black,
                    ply + 1,
                    &f1,
                    &v1,
                    lin1,
                    leaf_stage,
                    Some((&v0, &mut h0, &mut has_h0)),
                    -beta,
                    -alpha,
                    nodes,
                    bt,
                );
                let sc = -s;
                if sc >= beta {
                    return (sc, ex);
                }
                if !ex {
                    all_exact = false;
                }
                if sc > best {
                    best = sc;
                    if sc > alpha {
                        alpha = sc;
                    }
                }
            }
        }
        (best, all_exact)
    }

    /// Depth-1 incremental AVX2 search: updates all 50 patterns in ~5 cycles per move,
    /// and when Othello-NNUE is attached, updates ONLY changed pattern embeddings via AVX2 diff mask!
    #[inline]
    fn eval_1_bt(
        &self,
        me: u64,
        opp: u64,
        is_black: bool,
        ply: u16,
        f: &BtVec,
        alpha: Score,
        beta: Score,
        nodes: &mut u64,
        bt: &BtTables,
    ) -> (Score, bool) {
        let moves = legal_moves_bb(me, opp);
        if moves == 0 {
            if legal_moves_bb(opp, me) == 0 {
                return (final_score_centi(me, opp), true);
            }
            *nodes += 1;
            let (s, ex) = self.eval_1_bt(opp, me, !is_black, ply, f, -beta, -alpha, nodes, bt);
            return (-s, ex);
        }

        if let Some(ref nnue) = self.nnue {
            return if nnue.hidden == 32 {
                self.eval_1_bt_nnue::<32>(nnue, me, opp, is_black, ply, f, alpha, beta, nodes, bt)
            } else {
                self.eval_1_bt_nnue::<64>(nnue, me, opp, is_black, ply, f, alpha, beta, nodes, bt)
            };
        }

        const CORNERS: u64 = 0x8100_0000_0000_0081;
        let mut best = -6500;
        let mut all_exact = true;
        for mut rem in [moves & CORNERS, moves & !CORNERS] {
            while rem != 0 {
                let sq = rem.trailing_zeros() as u8;
                rem &= rem - 1;
                let fl = flips_bb(me, opp, sq);
                if fl == opp {
                    return (6400, true);
                }
                let f_child = bt_apply_move(f, is_black, sq, fl, bt);
                *nodes += 1;
                let (s, ex) = self.eval_0_bt(
                    opp ^ fl,
                    me | (1u64 << sq) | fl,
                    !is_black,
                    ply + 1,
                    &f_child,
                    bt,
                );
                let sc = -s;
                if sc >= beta {
                    return (sc, ex);
                }
                if !ex {
                    all_exact = false;
                }
                if sc > best {
                    best = sc;
                }
            }
        }
        (best, all_exact)
    }

    /// Depth-2 incremental AVX2 search: computes features ONCE, then runs incremental `eval_1_bt`!
    #[inline]
    fn eval_2_bt(
        &self,
        me: u64,
        opp: u64,
        is_black: bool,
        ply: u16,
        f: &BtVec,
        mut alpha: Score,
        beta: Score,
        nodes: &mut u64,
        bt: &BtTables,
    ) -> (Score, bool) {
        let moves = legal_moves_bb(me, opp);
        if moves == 0 {
            if legal_moves_bb(opp, me) == 0 {
                return (final_score_centi(me, opp), true);
            }
            *nodes += 1;
            let (s, ex) = self.eval_2_bt(opp, me, !is_black, ply, f, -beta, -alpha, nodes, bt);
            return (-s, ex);
        }

        if let Some(ref nnue) = self.nnue {
            return if nnue.hidden == 32 {
                self.eval_2_bt_nnue::<32>(nnue, me, opp, is_black, ply, f, moves, alpha, beta, nodes, bt)
            } else {
                self.eval_2_bt_nnue::<64>(nnue, me, opp, is_black, ply, f, moves, alpha, beta, nodes, bt)
            };
        }

        const CORNERS: u64 = 0x8100_0000_0000_0081;
        let mut best = -6500;
        let mut all_exact = true;
        for mut rem in [moves & CORNERS, moves & !CORNERS] {
            while rem != 0 {
                let sq = rem.trailing_zeros() as u8;
                rem &= rem - 1;
                let fl = flips_bb(me, opp, sq);
                if fl == opp {
                    return (6400, true);
                }
                let f_child = bt_apply_move(f, is_black, sq, fl, bt);
                *nodes += 1;
                let (s, ex) = self.eval_1_bt(
                    opp ^ fl,
                    me | (1u64 << sq) | fl,
                    !is_black,
                    ply + 1,
                    &f_child,
                    -beta,
                    -alpha,
                    nodes,
                    bt,
                );
                let sc = -s;
                if sc >= beta {
                    return (sc, ex);
                }
                if !ex {
                    all_exact = false;
                }
                if sc > best {
                    best = sc;
                    if sc > alpha {
                        alpha = sc;
                    }
                }
            }
        }
        (best, all_exact)
    }
    /// Differential pure-linear depth-1 shallow move-ordering kernel: updates ONLY the ~15 changed
    /// pattern linear weights per leaf via `diff_lin_only` (3.3x fewer L3 lookups than full scan,
    /// zero NNUE gathers, bit-for-bit identical linear scores!).
    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    fn eval_1_bt_linear_cached(
        &self,
        me: u64,
        opp: u64,
        is_black: bool,
        ply: u16,
        f: &BtVec,
        base_v: &BtVec,
        base_lin: i32,
        leaf_stage: usize,
        alpha: Score,
        beta: Score,
        nodes: &mut u64,
        bt: &BtTables,
    ) -> (Score, bool) {
        let moves = legal_moves_bb(me, opp);
        if moves == 0 {
            if legal_moves_bb(opp, me) == 0 {
                return (final_score_centi(me, opp), true);
            }
            *nodes += 1;
            let (s, ex) = self.eval_1_bt_linear(opp, me, !is_black, ply, f, -beta, -alpha, nodes, bt);
            return (-s, ex);
        }
        let child_is_black = !is_black;
        let w = &self.weights_bt[leaf_stage * PATTERN_TABLE_STRIDE..(leaf_stage + 1) * PATTERN_TABLE_STRIDE];
        let tail = &self.stage_tails[leaf_stage];
        let base_bias = tail[0] as i32;

        const CORNERS: u64 = 0x8100_0000_0000_0081;
        let mut best = -6500;
        let mut all_exact = true;
        for mut rem in [moves & CORNERS, moves & !CORNERS] {
            while rem != 0 {
                let sq = rem.trailing_zeros() as u8;
                rem &= rem - 1;
                let fl = flips_bb(me, opp, sq);
                if fl == opp {
                    return (6400, true);
                }
                let f_child = bt_apply_move(f, is_black, sq, fl, bt);
                *nodes += 1;
                let c_me = opp ^ fl;
                let c_opp = me | (1u64 << sq) | fl;
                let my_m = legal_moves_bb(c_me, c_opp);
                let opp_m = legal_moves_bb(c_opp, c_me);
                let (s, ex) = if my_m == 0 && opp_m == 0 {
                    (final_score_centi(c_me, c_opp), true)
                } else {
                    let v_child = if child_is_black {
                        f_child
                    } else {
                        bt_swap_color(&f_child, bt)
                    };
                    let mm = (my_m.count_ones() as usize).min(MOB_BINS - 1);
                    let om = (opp_m.count_ones() as usize).min(MOB_BINS - 1);
                    let c_lin = NnueResidual::diff_lin_only(base_lin, base_v, &v_child, w, bt);
                    let lin_total = base_bias
                        + c_lin
                        + tail[1 + mm] as i32
                        + tail[1 + MOB_BINS + om] as i32;
                    (quantize_leaf_disc(lin_total), false)
                };
                let sc = -s;
                if sc >= beta {
                    return (sc, ex);
                }
                if !ex {
                    all_exact = false;
                }
                if sc > best {
                    best = sc;
                }
            }
        }
        (best, all_exact)
    }

    #[inline]
    fn eval_1_bt_linear(
        &self,
        me: u64,
        opp: u64,
        is_black: bool,
        ply: u16,
        f: &BtVec,
        alpha: Score,
        beta: Score,
        nodes: &mut u64,
        bt: &BtTables,
    ) -> (Score, bool) {
        let child_is_black = !is_black;
        let base_v = if child_is_black { *f } else { bt_swap_color(f, bt) };
        let leaf_stage = self.stage_for_ply(ply + 1);
        let base_lin = self.accumulate_lin_bt(leaf_stage, &base_v, bt);
        self.eval_1_bt_linear_cached(
            me, opp, is_black, ply, f, &base_v, base_lin, leaf_stage, alpha, beta, nodes, bt,
        )
    }

    /// Differential 2-ply pure-linear move-ordering kernel (`lin0 -> lin1 -> lin2`, 3.3x fewer L3 lookups!).
    #[inline]
    fn eval_2_bt_linear(
        &self,
        me: u64,
        opp: u64,
        is_black: bool,
        ply: u16,
        f: &BtVec,
        mut alpha: Score,
        beta: Score,
        nodes: &mut u64,
        bt: &BtTables,
    ) -> (Score, bool) {
        let moves = legal_moves_bb(me, opp);
        if moves == 0 {
            if legal_moves_bb(opp, me) == 0 {
                return (final_score_centi(me, opp), true);
            }
            *nodes += 1;
            let (s, ex) = self.eval_2_bt_linear(opp, me, !is_black, ply, f, -beta, -alpha, nodes, bt);
            return (-s, ex);
        }
        let leaf_stage = self.stage_for_ply(ply + 2);
        let w = &self.weights_bt[leaf_stage * PATTERN_TABLE_STRIDE..(leaf_stage + 1) * PATTERN_TABLE_STRIDE];
        let v0 = if is_black { *f } else { bt_swap_color(f, bt) };
        let lin0 = self.accumulate_lin_bt(leaf_stage, &v0, bt);

        const CORNERS: u64 = 0x8100_0000_0000_0081;
        let mut best = -6500;
        let mut all_exact = true;
        for mut rem in [moves & CORNERS, moves & !CORNERS] {
            while rem != 0 {
                let sq = rem.trailing_zeros() as u8;
                rem &= rem - 1;
                let fl = flips_bb(me, opp, sq);
                if fl == opp {
                    return (6400, true);
                }
                let f1 = bt_apply_move(f, is_black, sq, fl, bt);
                let v1 = if is_black { f1 } else { bt_swap_color(&f1, bt) };
                let lin1 = NnueResidual::diff_lin_only(lin0, &v0, &v1, w, bt);
                *nodes += 1;
                let (s, ex) = self.eval_1_bt_linear_cached(
                    opp ^ fl,
                    me | (1u64 << sq) | fl,
                    !is_black,
                    ply + 1,
                    &f1,
                    &v1,
                    lin1,
                    leaf_stage,
                    -beta,
                    -alpha,
                    nodes,
                    bt,
                );
                let sc = -s;
                if sc >= beta {
                    return (sc, ex);
                }
                if !ex {
                    all_exact = false;
                }
                if sc > best {
                    best = sc;
                    if sc > alpha {
                        alpha = sc;
                    }
                }
            }
        }
        (best, all_exact)
    }
}

/// Classic static square priorities for fast move ordering (higher = better).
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

/// Static square-priority move-ordering hint; X/C squares lose their penalty once the adjacent
/// corner is occupied.
#[inline]
pub(crate) fn static_order_hint(state: &OthelloState, action: Move) -> i32 {
    if action.is_pass() {
        return -1000;
    }
    let sq = action.square();
    let occ = state.black | state.white;
    let bonus = match sq {
        1 | 8 | 9 if (occ & (1u64 << 0)) != 0 => 65,
        6 | 14 | 15 if (occ & (1u64 << 7)) != 0 => 65,
        48 | 49 | 57 if (occ & (1u64 << 56)) != 0 => 65,
        54 | 55 | 62 if (occ & (1u64 << 63)) != 0 => 65,
        _ => 0,
    };
    ORDER_TABLE[sq] + bonus
}

impl Evaluator<Othello> for PatternEval {
    #[inline]
    fn evaluate(&self, state: &OthelloState) -> Score {
        let (me, opp) = state.me_opp();
        self.evaluate_planes(me, opp, state.ply())
    }

    #[inline]
    fn evaluate_mpc_pregate(&self, state: &OthelloState) -> (Score, Score) {
        let (me, opp) = state.me_opp();
        let lin = self.evaluate_linear_planes(me, opp, state.ply());
        if self.nnue.is_some() {
            (lin, 200)
        } else {
            (lin, 0)
        }
    }

    /// Fused `depth == 0` leaf evaluation: computes `legal_moves_bb` ONCE for both
    /// terminal detection and nonlinear mobility lookup.
    #[inline]
    fn evaluate_leaf(&self, state: &OthelloState) -> (Score, bool) {
        let (me, opp) = state.me_opp();
        let my_m = legal_moves_bb(me, opp);
        let opp_m = legal_moves_bb(opp, me);
        if my_m == 0 && opp_m == 0 {
            return (final_score_centi(me, opp), true);
        }
        (
            self.evaluate_planes_with_mobs(
                me,
                opp,
                state.ply(),
                my_m.count_ones() as usize,
                opp_m.count_ones() as usize,
            ),
            false,
        )
    }

    #[inline]
    fn move_order_hint(&self, state: &OthelloState, action: Move) -> i32 {
        static_order_hint(state, action)
    }

    #[inline]
    fn order_move_score(&self, state: &OthelloState, action: Move, next: &OthelloState, depth: u8) -> i32 {
        if action.is_pass() {
            return -100_000;
        }
        let empties = state.empty_count();
        let sq = action.square();
        let is_corner = matches!(sq, 0 | 7 | 56 | 63);
        let (n_me, n_opp) = next.me_opp();
        if (depth as u32) >= empties || empties <= 16 {
            let opp_mob = weighted_mobility(n_me, n_opp);
            let pot_mob = potential_mobility(n_me, n_opp);
            let c_stab = corner_stability(n_opp);
            let odd_mask = odd_quadrant_mask(!(state.black | state.white));
            let parity_bonus = if ((odd_mask >> sq) & 1) != 0 { 128 } else { 0 };
            let hint = static_order_hint(state, action);
            if empties <= 14 {
                // Pure fastest-first ordering for tiny exact trees (`e <= 14`).
                (36 - opp_mob) * 32768
                    + c_stab * 2048
                    + (36 - pot_mob) * 32
                    + parity_bonus
                    + hint
            } else {
                // Balanced proof-tree ordering (`p_i / c_i`): evaluation distinguishes real
                // cutoffs from blunders while opponent mobility minimizes subtree cost.
                let sign = if next.turn == state.turn { 1 } else { -1 };
                let pat = sign * self.evaluate_endgame_order_fast(n_me, n_opp, next.ply());
                let mob_w = if empties >= 20 { 250 } else { 450 };
                let stab_w = if empties >= 20 { 100 } else { 120 };
                let pot_w = if empties >= 20 { 15 } else { 20 };
                (36 - opp_mob) * mob_w
                    + c_stab * stab_w
                    + (36 - pot_mob) * pot_w
                    + parity_bonus
                    + pat
                    + hint
            }
        } else if depth >= 5 {
            let sign = if next.turn == state.turn { 1 } else { -1 };
            let opp_mob = weighted_mobility(n_me, n_opp);
            let c_stab = corner_stability(n_opp);
            sign * self.evaluate_linear_planes(n_me, n_opp, next.ply())
                + (24 - opp_mob) * 55
                + c_stab * 70
                + if is_corner { 350 } else { 0 }
        } else {
            static_order_hint(state, action)
        }
    }

    #[inline]
    fn mpc_params(&self, ply: u16, depth: u8) -> Option<MpcParams> {
        let d = depth as usize;
        if d >= MAX_MPC_DEPTH {
            return None;
        }
        let stage = self.stage_for_ply(ply);
        self.mpc_grid[stage][d].map(|e| MpcParams {
            shallow_depth: e.shallow_depth,
            a: e.a,
            b: e.b,
            sigma: e.sigma,
            t_sigma: self.mpc_t_sigma,
        })
    }

    #[inline]
    fn exact_horizon(&self, state: &OthelloState) -> Option<u8> {
        Some(state.empty_count() as u8)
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
                Some(self),
                nodes,
                aborted,
                should_stop,
            ))
        } else {
            None
        }
    }

    #[inline]
    fn fast_shallow_leaf(
        &self,
        state: &OthelloState,
        depth: u8,
        alpha: Score,
        beta: Score,
        nodes: &mut u64,
    ) -> Option<(Score, bool)> {
        if depth == 1 || depth == 2 {
            let bt = bt_tables();
            let f = extract_bt_features(state.black, state.white);
            let is_black = state.turn == Side::Black;
            let (me, opp) = state.me_opp();
            let ply = state.ply();
            if depth == 1 {
                Some(self.eval_1_bt(me, opp, is_black, ply, &f, alpha, beta, nodes, bt))
            } else {
                Some(self.eval_2_bt(me, opp, is_black, ply, &f, alpha, beta, nodes, bt))
            }
        } else {
            None
        }
    }

    #[inline]
    fn fast_order_shallow(
        &self,
        state: &OthelloState,
        depth: u8,
        alpha: Score,
        beta: Score,
        nodes: &mut u64,
    ) -> Option<(Score, bool)> {
        if depth == 1 || depth == 2 {
            let bt = bt_tables();
            let f = extract_bt_features(state.black, state.white);
            let is_black = state.turn == Side::Black;
            let (me, opp) = state.me_opp();
            let ply = state.ply();
            if depth == 1 {
                Some(self.eval_1_bt_linear(me, opp, is_black, ply, &f, alpha, beta, nodes, bt))
            } else {
                Some(self.eval_2_bt_linear(me, opp, is_black, ply, &f, alpha, beta, nodes, bt))
            }
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::{Rng, SeedableRng};

    fn reference_extract(me: u64, opp: u64) -> [u32; NUM_INSTANCES] {
        let insts = compiled_instances();
        let mut out = [0u32; NUM_INSTANCES];
        for (i, inst) in insts.iter().enumerate() {
            let mut idx = 0u32;
            for k in 0..inst.len {
                idx = idx * 3 + cell_val(me, opp, inst.cells[k]);
            }
            out[i] = (inst.offset as u32) + idx;
        }
        out
    }

    #[test]
    fn fast_lut_pattern_extraction_matches_reference_bit_for_bit() {
        let mut rng = rand::rngs::StdRng::seed_from_u64(0x1234_5678);
        for _ in 0..2000 {
            let a: u64 = rng.r#gen();
            let b: u64 = rng.r#gen();
            let me = a & !b;
            let opp = b & !a;
            let expected = reference_extract(me, opp);
            let mut got = [0u32; NUM_INSTANCES];
            extract_pattern_indices(me, opp, &mut got);
            assert_eq!(got, expected, "LUT mismatch on me={me:#x}, opp={opp:#x}");
        }
    }

    #[test]
    fn all_50_pattern_instances_cover_distinct_cell_sets_and_full_board_d4_symmetry() {
        use std::collections::HashSet;
        let insts = compiled_instances();
        let mut seen_sets: HashSet<Vec<u8>> = HashSet::new();
        let mut covered_board = 0u64;
        for inst in insts.iter() {
            let mut sorted: Vec<u8> = inst.cells[..inst.len].to_vec();
            sorted.sort_unstable();
            for &sq in &sorted {
                covered_board |= 1u64 << sq;
            }
            assert!(
                seen_sets.insert(sorted.clone()),
                "duplicate geometric pattern instance detected: {:?}",
                sorted
            );
        }
        assert_eq!(covered_board, u64::MAX, "patterns must cover all 64 squares");
        assert_eq!(seen_sets.len(), NUM_INSTANCES);
    }

    #[test]
    fn parity_stratified_30_stages_never_mix_even_and_odd_plies() {
        let eval = PatternEval::new(vec![0i16; 30 * STAGE_STRIDE], vec![]);
        for p in 0..60u16 {
            let st = eval.stage_for_ply(p);
            assert!(st < 30);
            assert_eq!(st & 1, (p as usize) & 1, "ply {p} mapped to wrong parity stage {st}");
        }
    }

    #[test]
    fn balanced_ternary_avx2_incremental_eval_matches_reference_bit_for_bit() {
        let mut rng = rand::rngs::StdRng::seed_from_u64(0x9876_5432);
        let mut w = vec![0i16; 2 * STAGE_STRIDE];
        for slot in &mut w {
            *slot = rng.gen_range(-80..=80);
        }
        let eval = PatternEval::new(w, vec![]);
        let bt = bt_tables();

        // 1. Verify extract_bt_features + eval_0_bt matches evaluate_leaf on 1000 random boards (both sides)
        for _ in 0..1000 {
            let a: u64 = rng.r#gen();
            let b: u64 = rng.r#gen();
            let black = a & !b;
            let white = b & !a;
            for turn in [Side::Black, Side::White] {
                let st = OthelloState { black, white, turn };
                let f = extract_bt_features(black, white);
                let (me, opp) = st.me_opp();
                let got = eval.eval_0_bt(me, opp, turn == Side::Black, st.ply(), &f, bt);
                let exp = eval.evaluate_leaf(&st);
                assert_eq!(got, exp, "eval_0_bt mismatch on turn={turn:?} black={black:#x} white={white:#x}");
            }
        }

        // 2. Verify incremental bt_apply_move matches fresh extract_bt_features across real games!
        let mut checked_moves = 0usize;
        for _ in 0..40 {
            let mut st = OthelloState::INITIAL;
            let mut f = extract_bt_features(st.black, st.white);
            while !st.is_terminal() {
                let (me, opp) = st.me_opp();
                let m = legal_moves_bb(me, opp);
                if m == 0 {
                    st = st.apply_move(Move::PASS);
                    continue;
                }
                let sq = m.trailing_zeros() as u8;
                let fl = flips_bb(me, opp, sq);
                let f_inc = bt_apply_move(&f, st.turn == Side::Black, sq, fl, bt);
                st = st.apply_move(Move(sq));
                let f_ref = extract_bt_features(st.black, st.white);
                assert_eq!(&f_inc.0[..NUM_INSTANCES], &f_ref.0[..NUM_INSTANCES], "incremental bt_apply_move drifted at sq={sq}");
                f = f_inc;
                checked_moves += 1;
            }
        }
        assert!(checked_moves >= 1000);
    }

    #[test]
    fn nnue_avx2_incremental_eval_matches_reference_bit_for_bit() {
        let mut rng = rand::rngs::StdRng::seed_from_u64(0x2026_1101);
        let feat_space = PATTERN_TABLE_STRIDE + 2 * MOB_BINS;
        for hidden in [32usize, 64usize] {
            let mut w = vec![0i16; 2 * STAGE_STRIDE];
            for slot in &mut w {
                *slot = rng.gen_range(-60..=60);
            }
            let mut emb_old = vec![0i8; feat_space * hidden];
            for v in &mut emb_old {
                *v = rng.gen_range(-80..=80);
            }
            let st_bias: Vec<i16> = (0..2 * hidden).map(|_| rng.gen_range(-300..=300)).collect();
            let out_w: Vec<i16> = (0..2 * hidden).map(|_| rng.gen_range(-4000..=4000)).collect();
            let out_b: Vec<i16> = vec![rng.gen_range(-100..=100), rng.gen_range(-100..=100)];
            let nnue = NnueResidual::new(hidden, 2, emb_old, st_bias, out_w, out_b);
            let eval = PatternEval::new_with_nnue(w, vec![], Some(nnue));
            let bt = bt_tables();

            // 1. Random boards: eval_0_bt matches reference evaluate_leaf bit-for-bit!
            for _ in 0..300 {
                let a: u64 = rng.r#gen();
                let b: u64 = rng.r#gen();
                let black = a & !b;
                let white = b & !a;
                for turn in [Side::Black, Side::White] {
                    let st = OthelloState { black, white, turn };
                    let f = extract_bt_features(black, white);
                    let (me, opp) = st.me_opp();
                    let got = eval.eval_0_bt(me, opp, turn == Side::Black, st.ply(), &f, bt);
                    let exp = eval.evaluate_leaf(&st);
                    assert_eq!(got, exp, "NNUE H={hidden} eval_0_bt mismatch");
                }
            }

            // 2. Full games: differential eval_1_bt_nnue matches brute-force depth-1 reference bit-for-bit!
            for _ in 0..12 {
                let mut st = OthelloState::INITIAL;
                while !st.is_terminal() {
                    let (me, opp) = st.me_opp();
                    let m = legal_moves_bb(me, opp);
                    if m != 0 {
                        let f = extract_bt_features(st.black, st.white);
                        let mut n_dummy = 0u64;
                        let (got_sc, got_ex) = eval.eval_1_bt(
                            me,
                            opp,
                            st.turn == Side::Black,
                            st.ply(),
                            &f,
                            -6500,
                            6500,
                            &mut n_dummy,
                            bt,
                        );
                        // Brute-force depth-1 over all legal moves using scalar evaluate_leaf
                        let mut ref_best = -6500;
                        let mut ref_all_ex = true;
                        let mut rem = m;
                        while rem != 0 {
                            let sq = rem.trailing_zeros() as u8;
                            rem &= rem - 1;
                            let nxt = st.apply_move(Move(sq));
                            let (cs, cex) = if nxt.turn == st.turn {
                                // wipeout or pass? Check wipeout first
                                let fl = flips_bb(me, opp, sq);
                                if fl == opp {
                                    (6400, true)
                                } else {
                                    let (s, e) = eval.evaluate_leaf(&nxt);
                                    (s, e)
                                }
                            } else {
                                let (s, e) = eval.evaluate_leaf(&nxt);
                                (-s, e)
                            };
                            if cs > ref_best {
                                ref_best = cs;
                            }
                            if !cex {
                                ref_all_ex = false;
                            }
                        }
                        assert_eq!(
                            (got_sc, got_ex),
                            (ref_best, ref_all_ex),
                            "NNUE H={hidden} differential eval_1_bt mismatch at ply={}",
                            st.ply()
                        );
                        // Also verify 2-ply differential eval_2_bt matches brute-force depth-2 minimax!
                        let (got2, _) = eval.eval_2_bt(
                            me,
                            opp,
                            st.turn == Side::Black,
                            st.ply(),
                            &f,
                            -6500,
                            6500,
                            &mut n_dummy,
                            bt,
                        );
                        let mut ref2 = -6500;
                        let mut rem2 = m;
                        while rem2 != 0 {
                            let sq1 = rem2.trailing_zeros() as u8;
                            rem2 &= rem2 - 1;
                            let fl1 = flips_bb(me, opp, sq1);
                            let sc1 = if fl1 == opp {
                                6400
                            } else {
                                let nxt1 = st.apply_move(Move(sq1));
                                let f1 = extract_bt_features(nxt1.black, nxt1.white);
                                let (m1, o1) = nxt1.me_opp();
                                let (s1, _) = eval.eval_1_bt(
                                    m1,
                                    o1,
                                    nxt1.turn == Side::Black,
                                    nxt1.ply(),
                                    &f1,
                                    -6500,
                                    6500,
                                    &mut n_dummy,
                                    bt,
                                );
                                -s1
                            };
                            if sc1 > ref2 {
                                ref2 = sc1;
                            }
                        }
                        assert_eq!(got2, ref2, "NNUE H={hidden} 2-ply eval_2_bt mismatch at ply={}", st.ply());
                        let sq = m.trailing_zeros() as u8;
                        st = st.apply_move(Move(sq));
                    } else {
                        st = st.apply_move(Move::PASS);
                    }
                }
            }
        }
    }

    #[test]
    fn evaluate_linear_planes_bt_matches_reference_weights_bit_for_bit() {
        let mut rng = rand::rngs::StdRng::seed_from_u64(0x2026_1201);
        let mut w = vec![0i16; 4 * STAGE_STRIDE];
        for slot in &mut w {
            *slot = rng.gen_range(-100..=100);
        }
        let w_ref = w.clone();
        let eval = PatternEval::new(w, vec![]);
        for _ in 0..500 {
            let a: u64 = rng.r#gen();
            let b: u64 = rng.r#gen();
            let black = a & !b;
            let white = b & !a;
            for turn in [Side::Black, Side::White] {
                let st = OthelloState { black, white, turn };
                let (me, opp) = st.me_opp();
                let ply = st.ply();
                let got = eval.evaluate_linear_planes(me, opp, ply);
                // Compute reference directly from `extract_pattern_indices` + `w_ref`
                let stage = eval.stage_for_ply(ply);
                let base = &w_ref[stage * STAGE_STRIDE..(stage + 1) * STAGE_STRIDE];
                let mut idxs = [0u32; NUM_INSTANCES];
                extract_pattern_indices(me, opp, &mut idxs);
                let mut sum = base[OFF_BIAS] as i32;
                for &idx in &idxs {
                    sum += base[idx as usize] as i32;
                }
                let my_mob = legal_moves_bb(me, opp).count_ones().min((MOB_BINS - 1) as u32) as usize;
                let opp_mob = legal_moves_bb(opp, me).count_ones().min((MOB_BINS - 1) as u32) as usize;
                sum += base[OFF_MY_MOB + my_mob] as i32;
                sum += base[OFF_OPP_MOB + opp_mob] as i32;
                let exp = quantize_leaf_disc(sum);
                assert_eq!(got, exp, "evaluate_linear_planes mismatch on turn={turn:?}");
            }
        }
    }

    #[test]
    fn nnue_v4_2layer_avx2_matches_reference_scalar_bit_for_bit() {
        let mut rng = rand::rngs::StdRng::seed_from_u64(0x2026_1204);
        let hidden = 64usize;
        let l2_dim = 16usize;
        let stages = 2usize;
        let feat_space = PATTERN_TABLE_STRIDE + 2 * MOB_BINS;

        let w: Vec<i16> = (0..stages * STAGE_STRIDE).map(|_| rng.gen_range(-60..=60)).collect();
        let emb_old: Vec<i8> = (0..feat_space * hidden).map(|_| rng.gen_range(-127..=127)).collect();
        let st_bias: Vec<i16> = (0..stages * hidden).map(|_| rng.gen_range(-800..=800)).collect();
        let out_w: Vec<i16> = (0..stages * hidden).map(|_| rng.gen_range(-16000..=16000)).collect();
        let out_b: Vec<i16> = (0..stages).map(|_| rng.gen_range(-150..=150)).collect();
        let l2_w: Vec<i8> = (0..stages * l2_dim * hidden).map(|_| rng.gen_range(-127..=127)).collect();
        let l2_b: Vec<i16> = (0..stages * l2_dim).map(|_| rng.gen_range(-800..=800)).collect();
        let l2_out_w: Vec<i16> = (0..stages * l2_dim).map(|_| rng.gen_range(-20000..=20000)).collect();

        let l2 = NnueL2 {
            l2_dim,
            l2_w,
            l2_b,
            l2_out_w,
        };
        let nnue = NnueResidual::new_with_l2(hidden, stages, emb_old, st_bias, out_w, out_b, Some(l2));

        // 1. Direct extreme-value stress test: AVX2 two_layer_head vs two_layer_head_scalar!
        let l2_ref = nnue.l2.as_ref().unwrap();
        for trial in 0..500 {
            let mut acc = [0i16; 64];
            for k in 0..64 {
                acc[k] = if trial == 0 {
                    // Saturating extreme positive test: c1=127 everywhere!
                    3000
                } else if trial == 1 {
                    -3000
                } else {
                    rng.gen_range(-600..=600)
                };
            }
            for st in 0..stages {
                let got = nnue.two_layer_head(&acc, st, l2_ref);
                let exp = nnue.two_layer_head_scalar(&acc, st, l2_ref);
                assert_eq!(got, exp, "V4 two_layer_head AVX2/scalar mismatch trial={trial} st={st}");
            }
        }

        // 2. Encode/decode format roundtrip + eval_0_bt bit-exactness!
        let eval_orig = PatternEval::new_with_nnue(w, vec![], Some(nnue));
        let encoded = crate::format::encode_pattern(&eval_orig);
        assert_eq!(crate::format::peek_kind(&encoded).unwrap(), crate::format::KIND_PATTERN_NNUE_V4);
        let eval = crate::format::decode_pattern(&encoded).expect("decode V4");
        assert_eq!(
            crate::format::encode_pattern(&eval),
            encoded,
            "single-copy BT encode_pattern roundtrip must be byte-identical"
        );
        let bt = bt_tables();

        for _ in 0..200 {
            let a: u64 = rng.r#gen();
            let b: u64 = rng.r#gen();
            let black = a & !b;
            let white = b & !a;
            for turn in [Side::Black, Side::White] {
                let st = OthelloState { black, white, turn };
                let f = extract_bt_features(black, white);
                let (me, opp) = st.me_opp();
                let got = eval.eval_0_bt(me, opp, turn == Side::Black, st.ply(), &f, bt);
                let exp = eval.evaluate_leaf(&st);
                assert_eq!(got, exp, "V4 eval_0_bt mismatch after encode/decode roundtrip");
                // Also verify BT evaluate_planes_with_mobs matches old-indexed reference bit-for-bit!
                let mm = (legal_moves_bb(me, opp).count_ones() as usize).min(MOB_BINS - 1);
                let om = (legal_moves_bb(opp, me).count_ones() as usize).min(MOB_BINS - 1);
                let stage = eval.stage_for_ply(st.ply());
                let mut idxs = [0u32; NUM_INSTANCES];
                extract_pattern_indices(me, opp, &mut idxs);
                let mut leg = eval.weight_old_at(stage, OFF_BIAS) as i32
                    + eval.weight_old_at(stage, OFF_MY_MOB + mm) as i32
                    + eval.weight_old_at(stage, OFF_OPP_MOB + om) as i32;
                for &idx in &idxs {
                    leg += eval.weight_old_at(stage, idx as usize) as i32;
                }
                leg += eval.nnue.as_ref().unwrap().eval_old_indices::<64>(&idxs, mm, om, stage);
                assert_eq!(
                    eval.evaluate_planes_with_mobs(me, opp, st.ply(), mm, om),
                    quantize_leaf_disc(leg),
                    "BT evaluate_planes_with_mobs drifted from legacy weights/emb_old!"
                );
            }
        }
    }

    #[test]
    fn eo16_incremental_matches_full_extraction_and_antisymmetry() {
        use rand::{Rng, SeedableRng};
        let mut rng = rand::rngs::StdRng::seed_from_u64(0xE016_F00D);
        // Build an exact anti-symmetric test weight table
        let mut w = vec![0i16; EO16_TABLE_LEN];
        let mut off = 0usize;
        for spec in &PATTERN_SPECS[..3] {
            for i in 0..(spec.size / 2) {
                let v = rng.gen_range(-400i16..=400i16);
                w[off + i] = v;
                w[off + spec.size - 1 - i] = -v;
            }
            off += spec.size;
        }
        let eo = EndOrderEval::new(w, 15, 10);

        for _ in 0..500 {
            let mut st = OthelloState::INITIAL;
            let mut v = extract_eo16_features(st.black, st.white);
            let mut sum = eo.full_sum(&v);
            for _ in 0..60 {
                let mask = st.legal_mask();
                if mask == 0 {
                    if st.is_terminal() {
                        break;
                    }
                    st = st.apply_move(Move::PASS);
                    continue;
                }
                let mut m = mask;
                let mut moves = Vec::new();
                while m != 0 {
                    moves.push(m.trailing_zeros() as u8);
                    m &= m - 1;
                }
                let sq = moves[rng.gen_range(0..moves.len())];
                let (me, opp) = st.me_opp();
                let fl = flips_bb(me, opp, sq);
                let is_black = st.turn == Side::Black;
                let nv = eo16_apply_move(v, is_black, sq, fl);
                let nsum = eo.diff_sum(sum, &v, &nv);
                st = st.apply_move(Move(sq));
                let exp_v = extract_eo16_features(st.black, st.white);
                let exp_sum = eo.full_sum(&exp_v);
                assert_eq!(nv, exp_v, "eo16_apply_move diverged from full extraction");
                assert_eq!(nsum, exp_sum, "eo16 diff_sum diverged from full_sum");
                // Anti-symmetry check: swapping black/white negates full_sum identically!
                let sw_v = extract_eo16_features(st.white, st.black);
                assert_eq!(eo.full_sum(&sw_v), -exp_sum, "eo16 anti-symmetry broken");
                v = nv;
                sum = nsum;
            }
        }
    }
}
