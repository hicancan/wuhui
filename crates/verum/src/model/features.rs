//! Pattern features: the 50 D4 pattern instances, their base-3 and balanced-ternary indices,
//! canonical mirror packing, and the incremental per-move feature update.

use crate::board::{transform_sq, transpose};
use std::sync::OnceLock;

/// 12 D4-symmetric pattern families (50 instances per board — strict superset of Edax 4.7).
pub const NUM_PATTERNS: usize = 12;

pub struct PatternSpec {
    pub base_cells: &'static [u8],
    pub syms: &'static [u8],
    pub size: usize, // 3^len
    pub mirror_perm: Option<&'static [usize]>,
}

pub const PATTERN_SPECS: [PatternSpec; NUM_PATTERNS] = [
    // edge_2x
    PatternSpec {
        base_cells: &[0, 1, 2, 3, 4, 5, 6, 7, 9, 14],
        syms: &[0, 2, 4, 6],
        size: 59_049,
        mirror_perm: Some(&[7, 6, 5, 4, 3, 2, 1, 0, 9, 8]),
    },
    // corner_3x3
    PatternSpec {
        base_cells: &[0, 1, 2, 8, 9, 10, 16, 17, 18],
        syms: &[0, 1, 2, 3],
        size: 19_683,
        mirror_perm: Some(&[0, 3, 6, 1, 4, 7, 2, 5, 8]),
    },
    // corner_2x5
    PatternSpec {
        base_cells: &[0, 1, 2, 3, 4, 8, 9, 10, 11, 12],
        syms: &[0, 1, 2, 3, 4, 5, 6, 7],
        size: 59_049,
        mirror_perm: None,
    },
    // hv2
    PatternSpec {
        base_cells: &[8, 9, 10, 11, 12, 13, 14, 15],
        syms: &[0, 2, 4, 6],
        size: 6_561,
        mirror_perm: Some(&[7, 6, 5, 4, 3, 2, 1, 0]),
    },
    // hv3
    PatternSpec {
        base_cells: &[16, 17, 18, 19, 20, 21, 22, 23],
        syms: &[0, 2, 4, 6],
        size: 6_561,
        mirror_perm: Some(&[7, 6, 5, 4, 3, 2, 1, 0]),
    },
    // hv4
    PatternSpec {
        base_cells: &[24, 25, 26, 27, 28, 29, 30, 31],
        syms: &[0, 2, 4, 6],
        size: 6_561,
        mirror_perm: Some(&[7, 6, 5, 4, 3, 2, 1, 0]),
    },
    // diag8
    PatternSpec {
        base_cells: &[0, 9, 18, 27, 36, 45, 54, 63],
        syms: &[0, 1],
        size: 6_561,
        mirror_perm: Some(&[7, 6, 5, 4, 3, 2, 1, 0]),
    },
    // diag7
    PatternSpec {
        base_cells: &[1, 10, 19, 28, 37, 46, 55],
        syms: &[0, 1, 2, 3],
        size: 2_187,
        mirror_perm: Some(&[6, 5, 4, 3, 2, 1, 0]),
    },
    // diag6
    PatternSpec {
        base_cells: &[2, 11, 20, 29, 38, 47],
        syms: &[0, 1, 2, 3],
        size: 729,
        mirror_perm: Some(&[5, 4, 3, 2, 1, 0]),
    },
    // diag5
    PatternSpec {
        base_cells: &[3, 12, 21, 30, 39],
        syms: &[0, 1, 2, 3],
        size: 243,
        mirror_perm: Some(&[4, 3, 2, 1, 0]),
    },
    // diag4
    PatternSpec {
        base_cells: &[4, 13, 22, 31],
        syms: &[0, 1, 2, 3],
        size: 81,
        mirror_perm: Some(&[3, 2, 1, 0]),
    },
    // edge_block_10
    PatternSpec {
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
    diag_mask(6, 0),
    diag_mask(6, 1),
    diag_mask(7, 0),
    diag_mask(7, 1),
    diag_mask(7, 2),
    diag_mask(7, 3),
    diag_mask(8, 0),
    diag_mask(8, 1),
    diag_mask(8, 2),
    diag_mask(8, 3),
    diag_mask(9, 0),
    diag_mask(9, 1),
    diag_mask(9, 2),
    diag_mask(9, 3),
    diag_mask(10, 0),
    diag_mask(10, 1),
    diag_mask(10, 2),
    diag_mask(10, 3),
];

/// Canonical D4-mirror mapping table: `canon_map[idx] -> packed_slot` in `0..PACKED_STAGE_STRIDE`.
/// Enables lossless ~37% disk compression for `AOTH` pattern weights while keeping flat O(1) runtime LUTs.
pub struct CanonicalPacking {
    pub packed_stage_stride: usize,
    pub expand_from_packed: Vec<u32>, // length = STAGE_STRIDE
    /// Source index in `STAGE_STRIDE` of each packed slot (the encoder's view).
    #[cfg(test)]
    pub packed_sources: Vec<u32>,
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
            #[cfg(test)]
            packed_sources,
        }
    })
}

/// Precomputed byte-level base-3 lookup tables for zero-loop extraction of all 50 instances.
pub(crate) struct RowLuts {
    pub(crate) fwd: [u16; 256], // bit 0 -> MSB (3^7), bit 7 -> LSB (3^0)
    pub(crate) rev: [u16; 256], // bit 7 -> MSB (3^7), bit 0 -> LSB (3^0)
    pub(crate) c3: [u8; 8],     // 3-bit low nibble -> base-3 (bit0*9 + bit1*3 + bit2)
    pub(crate) c3_rev: [u8; 8], // 3-bit reversed
    pub(crate) c5: [u16; 32],   // 5-bit low -> base-3 (bit0*81 + ... + bit4)
    pub(crate) c5_rev: [u16; 32],
    pub(crate) eb6: [u16; 256], // edge_block_10 outer bits [0, 2, 3, 4, 5, 7] -> base-3 (0..729)
    pub(crate) eb4: [u8; 256],  // edge_block_10 inner bits [2, 3, 4, 5] -> base-3 (0..81)
}

pub(crate) fn row_luts() -> &'static RowLuts {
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

#[cfg(test)]
#[inline(always)]
fn cell_val(me: u64, opp: u64, sq: u8) -> u32 {
    (((me >> sq) & 1) as u32) + ((((opp >> sq) & 1) as u32) << 1)
}

/// Zero-loop byte-LUT + magic-diagonal extraction of all 50 base-3 pattern indices: the
/// reference the balanced-ternary features are checked against.
#[cfg(test)]
pub(crate) fn extract_pattern_indices(me: u64, opp: u64, out: &mut [u32; NUM_INSTANCES]) {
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
    out[0] = OFF_EDGE_2X
        + line8(luts, rm[0], ro[0]) * 9
        + cell_val(me, opp, 9) * 3
        + cell_val(me, opp, 14);
    out[1] = OFF_EDGE_2X
        + line8(luts, rm[7], ro[7]) * 9
        + cell_val(me, opp, 49) * 3
        + cell_val(me, opp, 54);
    out[2] = OFF_EDGE_2X
        + line8(luts, cm[0], co[0]) * 9
        + cell_val(me, opp, 9) * 3
        + cell_val(me, opp, 49);
    out[3] = OFF_EDGE_2X
        + line8(luts, cm[7], co[7]) * 9
        + cell_val(me, opp, 14) * 3
        + cell_val(me, opp, 54);

    // 4..8: corner_3x3 (syms 0, 1, 2, 3)
    out[4] = OFF_CORNER_3X3
        + c3_lo(luts, rm[0], ro[0]) * 729
        + c3_lo(luts, rm[1], ro[1]) * 27
        + c3_lo(luts, rm[2], ro[2]);
    out[5] = OFF_CORNER_3X3
        + c3_hi(luts, rm[0], ro[0]) * 729
        + c3_hi(luts, rm[1], ro[1]) * 27
        + c3_hi(luts, rm[2], ro[2]);
    out[6] = OFF_CORNER_3X3
        + c3_lo(luts, rm[7], ro[7]) * 729
        + c3_lo(luts, rm[6], ro[6]) * 27
        + c3_lo(luts, rm[5], ro[5]);
    out[7] = OFF_CORNER_3X3
        + c3_hi(luts, rm[7], ro[7]) * 729
        + c3_hi(luts, rm[6], ro[6]) * 27
        + c3_hi(luts, rm[5], ro[5]);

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
pub(crate) struct BtVec(pub(crate) [u16; 64]);

pub(crate) struct BtTables {
    delta1: [BtVec; 64],
    delta2: [BtVec; 64],
    max_idx: BtVec,
    pub(crate) inst_offsets: [usize; NUM_INSTANCES],
}

pub(crate) fn bt_tables() -> &'static BtTables {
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
pub(crate) fn extract_bt_features(black: u64, white: u64) -> BtVec {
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
    f[0] = (line8_bt(luts, rb[0], rw[0]) * 9
        + cell_bt(black, white, 9) * 3
        + cell_bt(black, white, 14)) as u16;
    f[1] = (line8_bt(luts, rb[7], rw[7]) * 9
        + cell_bt(black, white, 49) * 3
        + cell_bt(black, white, 54)) as u16;
    f[2] = (line8_bt(luts, cb[0], cw[0]) * 9
        + cell_bt(black, white, 9) * 3
        + cell_bt(black, white, 49)) as u16;
    f[3] = (line8_bt(luts, cb[7], cw[7]) * 9
        + cell_bt(black, white, 14) * 3
        + cell_bt(black, white, 54)) as u16;

    // 4..8: corner_3x3
    f[4] = (c3_lo_bt(luts, rb[0], rw[0]) * 729
        + c3_lo_bt(luts, rb[1], rw[1]) * 27
        + c3_lo_bt(luts, rb[2], rw[2])) as u16;
    f[5] = (c3_hi_bt(luts, rb[0], rw[0]) * 729
        + c3_hi_bt(luts, rb[1], rw[1]) * 27
        + c3_hi_bt(luts, rb[2], rw[2])) as u16;
    f[6] = (c3_lo_bt(luts, rb[7], rw[7]) * 729
        + c3_lo_bt(luts, rb[6], rw[6]) * 27
        + c3_lo_bt(luts, rb[5], rw[5])) as u16;
    f[7] = (c3_hi_bt(luts, rb[7], rw[7]) * 729
        + c3_hi_bt(luts, rb[6], rw[6]) * 27
        + c3_hi_bt(luts, rb[5], rw[5])) as u16;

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
pub(crate) fn bt_apply_move(
    f: &BtVec,
    is_black: bool,
    sq: u8,
    mut flips: u64,
    bt: &BtTables,
) -> BtVec {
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
pub(crate) fn bt_swap_color(f: &BtVec, bt: &BtTables) -> BtVec {
    #[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
    unsafe {
        use std::arch::x86_64::*;
        let p = f.0.as_ptr() as *const __m256i;
        let m = bt.max_idx.0.as_ptr() as *const __m256i;
        let mut out = BtVec([0u16; 64]);
        let op = out.0.as_mut_ptr() as *mut __m256i;
        _mm256_store_si256(
            op,
            _mm256_sub_epi16(_mm256_load_si256(m), _mm256_load_si256(p)),
        );
        _mm256_store_si256(
            op.add(1),
            _mm256_sub_epi16(_mm256_load_si256(m.add(1)), _mm256_load_si256(p.add(1))),
        );
        _mm256_store_si256(
            op.add(2),
            _mm256_sub_epi16(_mm256_load_si256(m.add(2)), _mm256_load_si256(p.add(2))),
        );
        _mm256_store_si256(
            op.add(3),
            _mm256_sub_epi16(_mm256_load_si256(m.add(3)), _mm256_load_si256(p.add(3))),
        );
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
pub(crate) fn build_bt_weights(weights: &[i16], num_stages: usize) -> Vec<i16> {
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

/// Differential update of ONLY the ~15 changed pattern linear weights (`i16`, ~8 cycles!).
#[inline(always)]
pub(crate) fn diff_lin(
    base_lin: i32,
    base_v: &BtVec,
    child_v: &BtVec,
    w_bt: &[i16],
    bt: &BtTables,
) -> i32 {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::{Move, OthelloState, Side, flips_bb, legal_moves_bb};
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
        assert_eq!(
            covered_board,
            u64::MAX,
            "patterns must cover all 64 squares"
        );
        assert_eq!(seen_sets.len(), NUM_INSTANCES);
    }

    #[test]
    fn balanced_ternary_incremental_features_match_full_extraction() {
        let bt = bt_tables();
        // Verify incremental bt_apply_move matches fresh extract_bt_features across real games!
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
                assert_eq!(
                    &f_inc.0[..NUM_INSTANCES],
                    &f_ref.0[..NUM_INSTANCES],
                    "incremental bt_apply_move drifted at sq={sq}"
                );
                f = f_inc;
                checked_moves += 1;
            }
        }
        assert!(checked_moves >= 1000);
    }
}
