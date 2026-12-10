use crate::search::generic::{ActionBuf, Game, SCORE_INF};
use serde::{Deserialize, Serialize};
use std::fmt;

/// Final-score scale: centi-discs in `[-6400, +6400]`, positive favours the side to move.
pub type Score = i32;

/// Side to move (`Black = 0` moves first, `White = 1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[repr(u8)]
pub enum Side {
    Black = 0,
    White = 1,
}

impl Side {
    #[inline]
    pub const fn opp(self) -> Self {
        match self {
            Side::Black => Side::White,
            Side::White => Side::Black,
        }
    }
}

/// Square index `0..64` (`row * 8 + col`, a1 = 0, h8 = 63) or `64` for Pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct Move(pub u8);

impl Move {
    pub const PASS: Move = Move(64);

    #[inline]
    pub const fn from_rc(row: u8, col: u8) -> Self {
        Move(row * 8 + col)
    }

    #[inline]
    pub const fn is_pass(self) -> bool {
        self.0 == 64
    }

    #[inline]
    pub const fn square(self) -> usize {
        self.0 as usize
    }

    #[inline]
    pub const fn row(self) -> u8 {
        self.0 >> 3
    }

    #[inline]
    pub const fn col(self) -> u8 {
        self.0 & 7
    }

    pub fn to_algebraic(self) -> String {
        if self.is_pass() {
            "pass".to_string()
        } else {
            let col = (b'a' + self.col()) as char;
            let row = (b'1' + self.row()) as char;
            format!("{col}{row}")
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        let t = s.trim().to_ascii_lowercase();
        if t == "pass" || t == "--" || t == "ps" {
            return Some(Move::PASS);
        }
        let b = t.as_bytes();
        if b.len() == 2 && (b'a'..=b'h').contains(&b[0]) && (b'1'..=b'8').contains(&b[1]) {
            let col = b[0] - b'a';
            let row = b[1] - b'1';
            return Some(Move::from_rc(row, col));
        }
        None
    }
}

impl fmt::Display for Move {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_algebraic())
    }
}

/// Minimal irreducible Othello board representation (17 bytes, Copy).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct OthelloState {
    pub black: u64,
    pub white: u64,
    pub turn: Side,
}

impl OthelloState {
    pub const INITIAL: Self = Self {
        // d4 (27) = White, e4 (28) = Black, d5 (35) = Black, e5 (36) = White
        black: (1u64 << 28) | (1u64 << 35),
        white: (1u64 << 27) | (1u64 << 36),
        turn: Side::Black,
    };

    #[inline]
    pub const fn from_planes(me: u64, opp: u64, turn: Side) -> Self {
        match turn {
            Side::Black => Self {
                black: me,
                white: opp,
                turn,
            },
            Side::White => Self {
                black: opp,
                white: me,
                turn,
            },
        }
    }

    #[inline]
    pub const fn me_opp(&self) -> (u64, u64) {
        match self.turn {
            Side::Black => (self.black, self.white),
            Side::White => (self.white, self.black),
        }
    }

    #[inline]
    pub const fn disc_counts(&self) -> (u32, u32) {
        (self.black.count_ones(), self.white.count_ones())
    }

    #[inline]
    pub const fn empty_count(&self) -> u32 {
        (!(self.black | self.white)).count_ones()
    }

    #[inline]
    pub const fn ply(&self) -> u16 {
        (self.black | self.white).count_ones().saturating_sub(4) as u16
    }

    #[inline]
    pub fn legal_mask(&self) -> u64 {
        let (me, opp) = self.me_opp();
        legal_moves_bb(me, opp)
    }

    #[inline]
    pub fn is_terminal(&self) -> bool {
        let (me, opp) = self.me_opp();
        legal_moves_bb(me, opp) == 0 && legal_moves_bb(opp, me) == 0
    }

    #[inline]
    pub fn is_legal(&self, m: Move) -> bool {
        let mask = self.legal_mask();
        if m.is_pass() {
            mask == 0 && !self.is_terminal()
        } else {
            m.0 < 64 && ((mask >> m.0) & 1) != 0
        }
    }

    /// Standard 8x8 integer grid (0 = empty, 1 = black, -1 = white) for JSON wire/UI.
    pub fn to_grid(&self) -> [[i8; 8]; 8] {
        let mut g = [[0i8; 8]; 8];
        for sq in 0..64usize {
            let bit = 1u64 << sq;
            g[sq >> 3][sq & 7] = if (self.black & bit) != 0 {
                1
            } else if (self.white & bit) != 0 {
                -1
            } else {
                0
            };
        }
        g
    }

    pub fn from_grid(grid: &[[i8; 8]; 8], turn: Side) -> Option<Self> {
        let mut black = 0u64;
        let mut white = 0u64;
        for (r, row) in grid.iter().enumerate() {
            for (c, &v) in row.iter().enumerate() {
                let bit = 1u64 << (r * 8 + c);
                match v {
                    0 => {}
                    1 => black |= bit,
                    -1 => white |= bit,
                    _ => return None,
                }
            }
        }
        Some(Self { black, white, turn })
    }

    /// Convert to Edax 65-char board string (`X`=black, `O`=white, `-`=empty, + ` X`/` O`).
    pub fn to_edax_string(&self) -> String {
        let mut s = String::with_capacity(66);
        for sq in 0..64usize {
            let bit = 1u64 << sq;
            s.push(if (self.black & bit) != 0 {
                'X'
            } else if (self.white & bit) != 0 {
                'O'
            } else {
                '-'
            });
        }
        s.push(' ');
        s.push(match self.turn {
            Side::Black => 'X',
            Side::White => 'O',
        });
        s
    }

    pub fn apply_move(&self, m: Move) -> Self {
        if m.is_pass() {
            return Self {
                black: self.black,
                white: self.white,
                turn: self.turn.opp(),
            };
        }
        let (me, opp) = self.me_opp();
        let flipped = flips_bb(me, opp, m.0);
        debug_assert!(flipped != 0, "illegal move {} applied", m);
        let new_me = me | (1u64 << m.0) | flipped;
        let new_opp = opp & !flipped;
        Self::from_planes(new_opp, new_me, self.turn.opp())
    }
}

/// Bit-parallel Kogge-Stone legal move generator across all 8 directions.
/// Uses AVX2 4-lane parallel variable shifts (`vpsllvq`/`vpsrlvq`) on x86-64-v3 (~9 cycles),
/// falling back cleanly to portable scalar Kogge-Stone on WASM and other targets.
#[inline(always)]
pub fn legal_moves_bb(me: u64, opp: u64) -> u64 {
    #[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
    {
        legal_moves_bb_avx2(me, opp)
    }
    #[cfg(not(all(target_arch = "x86_64", target_feature = "avx2")))]
    {
        legal_moves_bb_scalar(me, opp)
    }
}

#[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
#[inline(always)]
fn legal_moves_bb_avx2(me: u64, opp: u64) -> u64 {
    unsafe {
        use std::arch::x86_64::*;
        let p4 = _mm256_set1_epi64x(me as i64);
        let o4 = _mm256_set1_epi64x(opp as i64);
        // Lanes: [0]=E/W (±1), [1]=S/N (±8), [2]=SE/NW (±9), [3]=SW/NE (±7)
        let edge_mask = _mm256_set_epi64x(
            0x007e_7e7e_7e7e_7e00u64 as i64,
            0x007e_7e7e_7e7e_7e00u64 as i64,
            0x00ff_ffff_ffff_ff00u64 as i64,
            0x7e7e_7e7e_7e7e_7e7eu64 as i64,
        );
        let m_opp = _mm256_and_si256(o4, edge_mask);
        let sh1 = _mm256_set_epi64x(7, 9, 8, 1);
        let sh2 = _mm256_set_epi64x(14, 18, 16, 2);

        // 4 positive directions (+1, +8, +9, +7) in parallel via 3-step Kogge-Stone
        let mut fl_l = _mm256_and_si256(m_opp, _mm256_sllv_epi64(p4, sh1));
        fl_l = _mm256_or_si256(fl_l, _mm256_and_si256(m_opp, _mm256_sllv_epi64(fl_l, sh1)));
        let m2_l = _mm256_and_si256(m_opp, _mm256_sllv_epi64(m_opp, sh1));
        fl_l = _mm256_or_si256(fl_l, _mm256_and_si256(m2_l, _mm256_sllv_epi64(fl_l, sh2)));
        fl_l = _mm256_or_si256(fl_l, _mm256_and_si256(m2_l, _mm256_sllv_epi64(fl_l, sh2)));
        let mv_l = _mm256_sllv_epi64(fl_l, sh1);

        // 4 negative directions (-1, -8, -9, -7) in parallel via 3-step Kogge-Stone
        let mut fl_r = _mm256_and_si256(m_opp, _mm256_srlv_epi64(p4, sh1));
        fl_r = _mm256_or_si256(fl_r, _mm256_and_si256(m_opp, _mm256_srlv_epi64(fl_r, sh1)));
        let m2_r = _mm256_srlv_epi64(m2_l, sh1);
        fl_r = _mm256_or_si256(fl_r, _mm256_and_si256(m2_r, _mm256_srlv_epi64(fl_r, sh2)));
        fl_r = _mm256_or_si256(fl_r, _mm256_and_si256(m2_r, _mm256_srlv_epi64(fl_r, sh2)));
        let mv_r = _mm256_srlv_epi64(fl_r, sh1);

        // Horizontal OR of all 4 lanes (single vector-to-GPR transfer)
        let mv256 = _mm256_or_si256(mv_l, mv_r);
        let mv128 = _mm_or_si128(_mm256_castsi256_si128(mv256), _mm256_extracti128_si256(mv256, 1));
        let mv64 = _mm_cvtsi128_si64(_mm_or_si128(mv128, _mm_unpackhi_epi64(mv128, mv128))) as u64;
        mv64 & !(me | opp)
    }
}

#[inline(always)]
pub const fn legal_moves_bb_scalar(me: u64, opp: u64) -> u64 {
    const NOT_A: u64 = 0xfefe_fefe_fefe_fefe;
    const NOT_H: u64 = 0x7f7f_7f7f_7f7f_7f7f;
    let empty = !(me | opp);
    let opp_h = opp & 0x7e7e_7e7e_7e7e_7e7e; // interior columns for horizontal/diag shifts
    let opp_v = opp & 0x00ff_ffff_ffff_ff00; // interior rows for vertical shifts
    let opp_d = opp & 0x007e_7e7e_7e7e_7e00; // interior for diagonals

    let mut moves = 0u64;

    // East (+1)
    let mut t = opp_h & ((me & NOT_H) << 1);
    t |= opp_h & (t << 1);
    t |= opp_h & (t << 1);
    t |= opp_h & (t << 1);
    t |= opp_h & (t << 1);
    t |= opp_h & (t << 1);
    moves |= empty & (t << 1) & NOT_A;

    // West (-1)
    t = opp_h & ((me & NOT_A) >> 1);
    t |= opp_h & (t >> 1);
    t |= opp_h & (t >> 1);
    t |= opp_h & (t >> 1);
    t |= opp_h & (t >> 1);
    t |= opp_h & (t >> 1);
    moves |= empty & (t >> 1) & NOT_H;

    // South (+8)
    t = opp_v & (me << 8);
    t |= opp_v & (t << 8);
    t |= opp_v & (t << 8);
    t |= opp_v & (t << 8);
    t |= opp_v & (t << 8);
    t |= opp_v & (t << 8);
    moves |= empty & (t << 8);

    // North (-8)
    t = opp_v & (me >> 8);
    t |= opp_v & (t >> 8);
    t |= opp_v & (t >> 8);
    t |= opp_v & (t >> 8);
    t |= opp_v & (t >> 8);
    t |= opp_v & (t >> 8);
    moves |= empty & (t >> 8);

    // South-East (+9)
    t = opp_d & ((me & NOT_H) << 9);
    t |= opp_d & (t << 9);
    t |= opp_d & (t << 9);
    t |= opp_d & (t << 9);
    t |= opp_d & (t << 9);
    t |= opp_d & (t << 9);
    moves |= empty & (t << 9) & NOT_A;

    // North-West (-9)
    t = opp_d & ((me & NOT_A) >> 9);
    t |= opp_d & (t >> 9);
    t |= opp_d & (t >> 9);
    t |= opp_d & (t >> 9);
    t |= opp_d & (t >> 9);
    t |= opp_d & (t >> 9);
    moves |= empty & (t >> 9) & NOT_H;

    // South-West (+7)
    t = opp_d & ((me & NOT_A) << 7);
    t |= opp_d & (t << 7);
    t |= opp_d & (t << 7);
    t |= opp_d & (t << 7);
    t |= opp_d & (t << 7);
    t |= opp_d & (t << 7);
    moves |= empty & (t << 7) & NOT_H;

    // North-East (-7)
    t = opp_d & ((me & NOT_H) >> 7);
    t |= opp_d & (t >> 7);
    t |= opp_d & (t >> 7);
    t |= opp_d & (t >> 7);
    t |= opp_d & (t >> 7);
    t |= opp_d & (t >> 7);
    moves |= empty & (t >> 7) & NOT_A;

    moves
}

/// Precomputed 8-neighbor bitmask for instant 1-cycle non-adjacent flip reject.
const NEIGHBOR_MASK: [u64; 64] = {
    let mut t = [0u64; 64];
    let mut sq = 0usize;
    while sq < 64 {
        let r = (sq / 8) as i32;
        let c = (sq % 8) as i32;
        let mut m = 0u64;
        let mut dr = -1i32;
        while dr <= 1 {
            let mut dc = -1i32;
            while dc <= 1 {
                if dr != 0 || dc != 0 {
                    let nr = r + dr;
                    let nc = c + dc;
                    if nr >= 0 && nr < 8 && nc >= 0 && nc < 8 {
                        m |= 1u64 << ((nr * 8 + nc) as usize);
                    }
                }
                dc += 1;
            }
            dr += 1;
        }
        t[sq] = m;
        sq += 1;
    }
    t
};

/// Single 64-byte L1D cache line per square holding both 4-lane upward and 4-lane downward ray masks
/// (`64 * 64B = 4 KiB`, 32-byte aligned for zero-split AVX2 `vmovdqa` loads).
#[repr(C, align(64))]
struct SquareRays {
    /// 4 upward rays strictly above `sq`: lanes `[0..4]` = `E (+1), SW (+7), S (+8), SE (+9)`.
    hi: [u64; 4],
    /// 4 downward rays strictly below `sq`: lanes `[0..4]` = `W (-1), NE (-7), N (-8), NW (-9)`.
    /// Every bit index is `<= 62`, so masked bitboards are always non-negative signed `i64`.
    lo: [u64; 4],
}

const SQUARE_RAYS: [SquareRays; 64] = {
    let hi_dirs: [(i32, i32); 4] = [(0, 1), (1, -1), (1, 0), (1, 1)];
    let lo_dirs: [(i32, i32); 4] = [(0, -1), (-1, 1), (-1, 0), (-1, -1)];
    let mut t = [const { SquareRays { hi: [0; 4], lo: [0; 4] } }; 64];
    let mut sq = 0usize;
    while sq < 64 {
        let r0 = (sq / 8) as i32;
        let c0 = (sq % 8) as i32;
        let mut d = 0usize;
        while d < 4 {
            let mut mh = 0u64;
            let mut r = r0 + hi_dirs[d].0;
            let mut c = c0 + hi_dirs[d].1;
            while r >= 0 && r < 8 && c >= 0 && c < 8 {
                mh |= 1u64 << ((r * 8 + c) as usize);
                r += hi_dirs[d].0;
                c += hi_dirs[d].1;
            }
            t[sq].hi[d] = mh;

            let mut ml = 0u64;
            r = r0 + lo_dirs[d].0;
            c = c0 + lo_dirs[d].1;
            while r >= 0 && r < 8 && c >= 0 && c < 8 {
                ml |= 1u64 << ((r * 8 + c) as usize);
                r += lo_dirs[d].0;
                c += lo_dirs[d].1;
            }
            t[sq].lo[d] = ml;
            d += 1;
        }
        sq += 1;
    }
    t
};

/// Diagonal masks for 3-cycle magic-multiply diagonal projection (`* 0x0101_0101_0101_0101 >> 56`).
const DIAG1_MASK: [u64; 64] = {
    let mut t = [0u64; 64];
    let mut sq = 0usize;
    while sq < 64 {
        let r0 = (sq / 8) as i32;
        let c0 = (sq % 8) as i32;
        let diff = r0 - c0;
        let mut m = 0u64;
        let mut r = 0i32;
        while r < 8 {
            let c = r - diff;
            if c >= 0 && c < 8 {
                m |= 1u64 << ((r * 8 + c) as usize);
            }
            r += 1;
        }
        t[sq] = m;
        sq += 1;
    }
    t
};

const DIAG2_MASK: [u64; 64] = {
    let mut t = [0u64; 64];
    let mut sq = 0usize;
    while sq < 64 {
        let r0 = (sq / 8) as i32;
        let c0 = (sq % 8) as i32;
        let sum = r0 + c0;
        let mut m = 0u64;
        let mut r = 0i32;
        while r < 8 {
            let c = sum - r;
            if c >= 0 && c < 8 {
                m |= 1u64 << ((r * 8 + c) as usize);
            }
            r += 1;
        }
        t[sq] = m;
        sq += 1;
    }
    t
};

/// 2 KiB L1-resident LUT: exact flip count on a full 8-cell line when placing `me` at `pos`
/// (1-empty endgame: all non-`me` bits on the line are `opp`, out-of-board diagonal bits are 0).
const LAST_FLIP_LUT: [[u8; 8]; 256] = {
    let mut lut = [[0u8; 8]; 256];
    let mut b = 0usize;
    while b < 256 {
        let mut pos = 0usize;
        while pos < 8 {
            let mut cnt = 0u8;
            // Scan right
            let mut i = pos + 1;
            while i < 8 {
                if ((b >> i) & 1) != 0 {
                    cnt += (i - pos - 1) as u8;
                    break;
                }
                i += 1;
            }
            // Scan left
            if pos > 0 {
                let mut j = pos - 1;
                loop {
                    if ((b >> j) & 1) != 0 {
                        cnt += (pos - j - 1) as u8;
                        break;
                    }
                    if j == 0 {
                        break;
                    }
                    j -= 1;
                }
            }
            lut[b][pos] = cnt;
            pos += 1;
        }
        b += 1;
    }
    lut
};

/// Exact 1-empty flip count in ~14 CPU cycles (zero branches, zero `opp`, 4 magic-line LUT lookups).
/// Precondition: `sq` is the sole empty square on the board (`opp == !(me | (1 << sq))`).
#[inline(always)]
pub fn count_last_flip(me: u64, sq: u8) -> i32 {
    let s = sq as usize;
    let r = s >> 3;
    let c = s & 7;
    let row_b = ((me >> (r * 8)) & 0xff) as usize;
    let col_b = ((((me >> c) & 0x0101_0101_0101_0101).wrapping_mul(0x0102_0408_1020_4080)) >> 56)
        as usize;
    let d1_b = (((me & DIAG1_MASK[s]).wrapping_mul(0x0101_0101_0101_0101)) >> 56) as usize;
    let d2_b = (((me & DIAG2_MASK[s]).wrapping_mul(0x0101_0101_0101_0101)) >> 56) as usize;
    (LAST_FLIP_LUT[row_b][c]
        + LAST_FLIP_LUT[col_b][r]
        + LAST_FLIP_LUT[d1_b][c]
        + LAST_FLIP_LUT[d2_b][c]) as i32
}

/// Bitboard flip mask across all 8 directions:
/// Uses branchless 4-lane AVX2 masked BLSMSK (upward rays, zero shifts) + parallel shadow `vpcmpgtq`
/// (downward rays) from a single 64-byte L1D cache line per square (~8 cycles) on x86-64-v3,
/// falling back cleanly to superscalar BLSI/LZCNT rays on WASM and other targets.
#[inline(always)]
pub fn flips_bb(me: u64, opp: u64, sq: u8) -> u64 {
    #[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
    {
        flips_bb_avx2(me, opp, sq)
    }
    #[cfg(not(all(target_arch = "x86_64", target_feature = "avx2")))]
    {
        flips_bb_scalar(me, opp, sq)
    }
}

/// Bitboard flip mask for a move ALREADY known to be legal (skips `NEIGHBOR_MASK` pre-check).
#[inline(always)]
pub fn flips_bb_legal(me: u64, opp: u64, sq: u8) -> u64 {
    #[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
    {
        flips_bb_avx2_unchecked(me, opp, sq)
    }
    #[cfg(not(all(target_arch = "x86_64", target_feature = "avx2")))]
    {
        flips_bb_scalar(me, opp, sq)
    }
}

#[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
#[inline(always)]
fn flips_bb_avx2(me: u64, opp: u64, sq: u8) -> u64 {
    let s = sq as usize;
    if (NEIGHBOR_MASK[s] & opp) == 0 {
        return 0;
    }
    flips_bb_avx2_unchecked(me, opp, sq)
}

#[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
#[inline(always)]
fn flips_bb_avx2_unchecked(me: u64, opp: u64, sq: u8) -> u64 {
    let s = sq as usize;
    unsafe {
        use std::arch::x86_64::*;
        let rays = SQUARE_RAYS.get_unchecked(s);
        let p4 = _mm256_set1_epi64x(me as i64);
        let o4 = _mm256_set1_epi64x(opp as i64);

        // 4 downward rays (-1, -7, -8, -9): parallel shadow below highest own disc + signed >
        // (every bit in `rays.lo` is <= 62, so disjoint `rp` & `re` are always non-negative i64).
        let lo_mask = _mm256_load_si256(rays.lo.as_ptr() as *const __m256i);
        let rp = _mm256_and_si256(p4, lo_mask);
        let mut rs = _mm256_or_si256(rp, _mm256_srlv_epi64(rp, _mm256_set_epi64x(9, 8, 7, 1)));
        rs = _mm256_or_si256(rs, _mm256_srlv_epi64(rs, _mm256_set_epi64x(18, 16, 14, 2)));
        rs = _mm256_or_si256(rs, _mm256_srlv_epi64(rs, _mm256_set_epi64x(36, 32, 28, 4)));
        let re = _mm256_xor_si256(_mm256_andnot_si256(o4, lo_mask), rp);
        let dn_flip = _mm256_and_si256(
            _mm256_andnot_si256(rs, lo_mask),
            _mm256_cmpgt_epi64(rp, re),
        );

        // 4 upward rays (+1, +7, +8, +9): branchless masked BLSMSK (7 ops, ZERO shifts!)
        let hi_mask = _mm256_load_si256(rays.hi.as_ptr() as *const __m256i);
        let lo = _mm256_andnot_si256(o4, hi_mask);
        let span = _mm256_and_si256(
            _mm256_xor_si256(_mm256_add_epi64(lo, _mm256_set1_epi64x(-1)), lo),
            hi_mask,
        );
        let lf = _mm256_andnot_si256(p4, span);
        let up_flip = _mm256_andnot_si256(_mm256_cmpeq_epi64(lf, span), lf);

        // Horizontal OR of all 4 lanes (single vector-to-GPR transfer)
        let fl256 = _mm256_or_si256(dn_flip, up_flip);
        let fl128 = _mm_or_si128(
            _mm256_castsi256_si128(fl256),
            _mm256_extracti128_si256(fl256, 1),
        );
        let r128 = _mm_or_si128(fl128, _mm_unpackhi_epi64(fl128, fl128));
        _mm_cvtsi128_si64(r128) as u64
    }
}

/// Independent 8-ray BLSI/LZCNT bitboard flip mask with 1-cycle adjacency pre-reject.
/// Zero serial shift chains: all 8 rays execute in parallel across superscalar ALU ports.
#[inline(always)]
pub const fn flips_bb_scalar(me: u64, opp: u64, sq: u8) -> u64 {
    let s = sq as usize;
    if (NEIGHBOR_MASK[s] & opp) == 0 {
        return 0;
    }
    let not_opp = !opp;
    let hi_rays = SQUARE_RAYS[s].hi;
    let lo_rays = SQUARE_RAYS[s].lo;
    let mut flipped = 0u64;

    // 4 upward rays: branchless BLSI (`x & -x`) isolates lowest non-opp blocker
    let mut i = 0;
    while i < 4 {
        let ray = hi_rays[i];
        let non_opp = not_opp & ray;
        let blocker = non_opp & non_opp.wrapping_neg();
        let ok = (((blocker & me) != 0) as u64).wrapping_neg();
        flipped |= ray & blocker.wrapping_sub(1) & ok;
        i += 1;
    }

    // 4 downward rays: LZCNT (`leading_zeros`) isolates highest non-opp blocker (`hi <= 62`)
    let mut j = 0;
    while j < 4 {
        let ray = lo_rays[j];
        let non_opp = not_opp & ray;
        if non_opp != 0 {
            let hi = 63 - non_opp.leading_zeros();
            let ok = (((me >> hi) & 1) as u64).wrapping_neg();
            flipped |= ray & (!0u64 << (hi + 1)) & ok;
        }
        j += 1;
    }

    flipped
}

/// Fast 64-bit board hash (wyhash-style 128-bit multiply-fold, ~3 cycles, zero cache footprint).
#[inline(always)]
pub const fn hash_planes(me: u64, opp: u64, turn: Side) -> u64 {
    let a = me ^ 0xa076_1d64_78bd_642f;
    let b = opp ^ 0xe703_7ed1_a0b4_28db;
    let t = (a as u128).wrapping_mul(b as u128);
    let mut h = (t as u64) ^ ((t >> 64) as u64);
    if matches!(turn, Side::White) {
        h ^= 0x8ebc_6af0_9c88_c6e3;
    }
    h ^= h >> 30;
    h = h.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    h ^= h >> 27;
    h = h.wrapping_mul(0x94d0_49bb_1331_11eb);
    h ^ (h >> 31)
}

/// D4 dihedral symmetry group (8 symmetries: 4 rotations x 2 reflections) on 64-bit bitboards.
#[inline(always)]
pub const fn flip_vertical(x: u64) -> u64 {
    x.swap_bytes()
}

#[inline(always)]
pub const fn flip_horizontal(mut x: u64) -> u64 {
    x = ((x >> 1) & 0x5555_5555_5555_5555) | ((x & 0x5555_5555_5555_5555) << 1);
    x = ((x >> 2) & 0x3333_3333_3333_3333) | ((x & 0x3333_3333_3333_3333) << 2);
    ((x >> 4) & 0x0f0f_0f0f_0f0f_0f0f) | ((x & 0x0f0f_0f0f_0f0f_0f0f) << 4)
}

#[inline(always)]
pub const fn transpose(mut x: u64) -> u64 {
    let mut t = (x ^ (x >> 7)) & 0x00aa_00aa_00aa_00aa;
    x ^= t ^ (t << 7);
    t = (x ^ (x >> 14)) & 0x0000_cccc_0000_cccc;
    x ^= t ^ (t << 14);
    t = (x ^ (x >> 28)) & 0x0000_0000_f0f0_f0f0;
    x ^ t ^ (t << 28)
}

#[inline(always)]
pub const fn transform_bb(mut x: u64, sym: u8) -> u64 {
    if (sym & 1) != 0 {
        x = flip_horizontal(x);
    }
    if (sym & 2) != 0 {
        x = flip_vertical(x);
    }
    if (sym & 4) != 0 {
        x = transpose(x);
    }
    x
}

#[inline(always)]
pub const fn transform_sq(sq: u8, sym: u8) -> u8 {
    if sq >= 64 {
        return sq;
    }
    let mut r = sq >> 3;
    let mut c = sq & 7;
    if (sym & 1) != 0 {
        c = 7 - c;
    }
    if (sym & 2) != 0 {
        r = 7 - r;
    }
    if (sym & 4) != 0 {
        let tmp = r;
        r = c;
        c = tmp;
    }
    (r << 3) | c
}

/// Inverse symmetry index in D4 (such that `transform_sq(transform_sq(sq, s), inverse_sym(s)) == sq`).
#[inline(always)]
pub const fn inverse_sym(sym: u8) -> u8 {
    match sym & 7 {
        0 => 0,
        1 => 1,
        2 => 2,
        3 => 3,
        4 => 4,
        5 => 6,
        6 => 5,
        7 => 7,
        _ => 0,
    }
}

/// Exact final score in centi-discs (`[-6400, +6400]`) when neither side can move.
/// Follows standard Othello scoring: empty squares go to the winner.
#[inline(always)]
pub const fn final_score_centi(me: u64, opp: u64) -> Score {
    let my_c = me.count_ones() as i32;
    let opp_c = opp.count_ones() as i32;
    let diff = my_c - opp_c;
    let empty = 64 - my_c - opp_c;
    let adjusted = if diff > 0 {
        diff + empty
    } else if diff < 0 {
        diff - empty
    } else {
        0
    };
    adjusted * 100
}

/// Exact 1D retrograde edge-stability LUT (`64 KiB`, L2-resident, built once in <0.4 ms).
///
/// For any valid 8-cell edge `(me_row, opp_row)` (`me_row & opp_row == 0`), `lut[(me_row << 8) | opp_row]`
/// gives the exact bitmask of `me_row`'s discs that can NEVER be flipped along the edge under ANY
/// sequence of future edge placements by either color (including interior-only moves that fill edge
/// squares without edge flips). Strictly dominates corner-chain + full-edge seeding!
fn edge_stability_lut() -> &'static [u8; 65536] {
    use std::sync::OnceLock;
    static LUT: OnceLock<Box<[u8; 65536]>> = OnceLock::new();
    LUT.get_or_init(|| {
        #[inline]
        fn flip_1d(mover: u8, other: u8, pos: usize) -> (u8, u8) {
            let bit = 1u8 << pos;
            let mut flips = 0u8;
            // Scan right
            let mut run = 0u8;
            let mut i = pos + 1;
            while i < 8 {
                let m = 1u8 << i;
                if (other & m) != 0 {
                    run |= m;
                } else {
                    if (mover & m) != 0 {
                        flips |= run;
                    }
                    break;
                }
                i += 1;
            }
            // Scan left
            if pos > 0 {
                let mut run = 0u8;
                let mut j = pos - 1;
                loop {
                    let m = 1u8 << j;
                    if (other & m) != 0 {
                        run |= m;
                    } else {
                        if (mover & m) != 0 {
                            flips |= run;
                        }
                        break;
                    }
                    if j == 0 {
                        break;
                    }
                    j -= 1;
                }
            }
            (mover | bit | flips, other & !flips)
        }

        // Group all 3^8 = 6,561 valid (me, opp) edge pairs by occupied popcount (8 down to 0).
        let mut by_occ: [Vec<(u8, u8)>; 9] = std::array::from_fn(|_| Vec::new());
        for me in 0..=255u8 {
            let empty_mask = !me;
            // Enumerate all subsets `opp` of `!me`
            let mut opp = empty_mask;
            loop {
                let cnt = (me | opp).count_ones() as usize;
                by_occ[cnt].push((me, opp));
                if opp == 0 {
                    break;
                }
                opp = (opp - 1) & empty_mask;
            }
        }

        let mut stable_all = vec![0u8; 65536];
        for &(me, opp) in &by_occ[8] {
            stable_all[((me as usize) << 8) | (opp as usize)] = 0xff;
        }
        for cnt in (0..8).rev() {
            for &(me, opp) in &by_occ[cnt] {
                let occ = me | opp;
                let mut st = occ;
                let mut rem = !occ;
                while rem != 0 {
                    let k = rem.trailing_zeros() as usize;
                    rem &= rem - 1;
                    // Move by `me` at `k`
                    let (n_me, n_opp) = flip_1d(me, opp, k);
                    let flipped_opp = opp ^ n_opp;
                    st &= !flipped_opp & stable_all[((n_me as usize) << 8) | (n_opp as usize)];
                    // Move by `opp` at `k`
                    let (n_opp2, n_me2) = flip_1d(opp, me, k);
                    let flipped_me = me ^ n_me2;
                    st &= !flipped_me & stable_all[((n_me2 as usize) << 8) | (n_opp2 as usize)];
                    if st == 0 {
                        break;
                    }
                }
                stable_all[((me as usize) << 8) | (opp as usize)] = st;
            }
        }

        let mut own = vec![0u8; 65536].into_boxed_slice();
        for me in 0..=255u8 {
            let base = (me as usize) << 8;
            for opp in 0..=255usize {
                own[base | opp] = stable_all[base | opp] & me;
            }
        }
        own.try_into().ok().unwrap()
    })
}

/// Exact carry-free byte -> column A bitboard expansion (`2 KiB`, L1-resident).
const COL_A_EXPAND: [u64; 256] = {
    let mut t = [0u64; 256];
    let mut b = 0usize;
    while b < 256 {
        let mut m = 0u64;
        let mut r = 0usize;
        while r < 8 {
            if ((b >> r) & 1) != 0 {
                m |= 1u64 << (r * 8);
            }
            r += 1;
        }
        t[b] = m;
        b += 1;
    }
    t
};

/// Instant branchless 4-edge exact 1D-retrograde stable mask for `discs` (~5 CPU cycles on SSE2).
#[inline(always)]
pub fn edge_stable_discs_mask(discs: u64, other: u64) -> u64 {
    let lut = edge_stability_lut();
    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    unsafe {
        use std::arch::x86_64::*;
        let p0 = _mm_cvtsi64_si128(discs as i64);
        let o0 = _mm_cvtsi64_si128(other as i64);
        let po_rows = _mm_unpacklo_epi8(o0, p0);
        let top_idx = (_mm_extract_epi16(po_rows, 0) as u16) as usize;
        let bot_idx = (_mm_extract_epi16(po_rows, 7) as u16) as usize;
        let po_cols = _mm_unpacklo_epi64(o0, p0);
        let left_idx = _mm_movemask_epi8(_mm_slli_epi64(po_cols, 7)) as usize;
        let right_idx = _mm_movemask_epi8(po_cols) as usize;

        let s_top = *lut.get_unchecked(top_idx) as u64;
        let s_bot = (*lut.get_unchecked(bot_idx) as u64) << 56;
        let s_left = *COL_A_EXPAND.get_unchecked(*lut.get_unchecked(left_idx) as usize);
        let s_right = *COL_A_EXPAND.get_unchecked(*lut.get_unchecked(right_idx) as usize) << 7;
        return s_top | s_bot | s_left | s_right;
    }

    #[cfg(not(all(target_arch = "x86_64", target_feature = "sse2")))]
    {
        const LEFT_EDGE: u64 = 0x0101_0101_0101_0101;
        const COL_PACK: u64 = 0x0102_0408_1020_4080;
        let td = (discs & 0xff) as usize;
        let to = (other & 0xff) as usize;
        let bd = (discs >> 56) as usize;
        let bo = (other >> 56) as usize;
        let ld = (((discs & LEFT_EDGE).wrapping_mul(COL_PACK)) >> 56) as usize;
        let lo = (((other & LEFT_EDGE).wrapping_mul(COL_PACK)) >> 56) as usize;
        let rd = ((((discs >> 7) & LEFT_EDGE).wrapping_mul(COL_PACK)) >> 56) as usize;
        let ro = ((((other >> 7) & LEFT_EDGE).wrapping_mul(COL_PACK)) >> 56) as usize;

        let s_top = unsafe { *lut.get_unchecked((td << 8) | to) } as u64;
        let s_bot = (unsafe { *lut.get_unchecked((bd << 8) | bo) } as u64) << 56;
        let s_left = COL_A_EXPAND[unsafe { *lut.get_unchecked((ld << 8) | lo) } as usize];
        let s_right = COL_A_EXPAND[unsafe { *lut.get_unchecked((rd << 8) | ro) } as usize] << 7;
        s_top | s_bot | s_left | s_right
    }
}

/// Sound lower bound on the number of unconditionally stable discs belonging to `discs`.
///
/// Uses exact 1D retrograde 64 KiB edge stability seeding + branchless 4-axis full-line
/// computation + complete 4-axis fixpoint propagation. Mathematically guaranteed NEVER to
/// overestimate: every bit set in the returned mask can never be flipped on any legal continuation.
#[inline]
pub fn stable_discs_mask(discs: u64, occ: u64) -> u64 {
    let edge_st = edge_stable_discs_mask(discs, occ ^ discs);
    stable_discs_mask_from_edge(discs, occ, edge_st)
}

/// Fast cutoff-oriented stable disc counter: returns `Some(count)` when `discs` has at least
/// `min_needed` unconditionally stable discs, short-circuiting immediately via 1-cycle `popcnt`
/// impossibility filter, 5-cycle 4-edge LUT check, and exact edge-tightened interior upper bound!
#[inline(always)]
pub fn stable_discs_at_least(discs: u64, occ: u64, min_needed: u32) -> Option<i32> {
    if discs.count_ones() < min_needed {
        return None;
    }
    let edge_st = edge_stable_discs_mask(discs, occ ^ discs);
    let edge_cnt = edge_st.count_ones();
    if edge_cnt >= min_needed {
        return Some(edge_cnt as i32);
    }
    // Exact upper bound: interior propagation can NEVER add unstable edge discs,
    // so final stable count <= `edge_cnt + popcnt(discs & CENTRAL)`.
    let central = discs & 0x007e_7e7e_7e7e_7e00;
    if edge_cnt + central.count_ones() < min_needed {
        return None;
    }
    // Check if full 4-axis + fixpoint reaches `min_needed`
    let cnt = stable_discs_mask_from_edge(discs, occ, edge_st).count_ones();
    if cnt >= min_needed {
        Some(cnt as i32)
    } else {
        None
    }
}

#[inline]
fn stable_discs_mask_from_edge(discs: u64, occ: u64, mut stable: u64) -> u64 {
    const CENTRAL: u64 = 0x007e_7e7e_7e7e_7e00;
    let central = discs & CENTRAL;
    if central == 0 {
        return stable;
    }

    let (full_h, full_v, full_d9, full_d7) = full_lines_4axis(occ, stable == 0, central);
    if full_h == 0 && full_v == 0 && stable == 0 {
        return 0;
    }
    stable |= central & full_h & full_v & full_d9 & full_d7;
    if stable == 0 {
        return 0;
    }

    // Contact propagation only ever adds interior (`central`) discs, where ±1/±8/±7/±9
    // shifts never wrap off-board — zero border masks required!
    let mut old = 0u64;
    while stable != old {
        old = stable;
        let h_ok = (stable >> 1) | (stable << 1) | full_h;
        let v_ok = (stable >> 8) | (stable << 8) | full_v;
        let d9_ok = (stable >> 9) | (stable << 9) | full_d9;
        let d7_ok = (stable >> 7) | (stable << 7) | full_d7;
        stable |= central & h_ok & v_ok & d9_ok & d7_ok;
    }
    stable
}

/// Computes full-line masks along all 4 axes `(H, V, D9, D7)` simultaneously using SSE2
/// `(occ, occ.swap_bytes())` so both diagonals execute in lockstep with constant shifts.
#[inline(always)]
fn full_lines_4axis(occ: u64, zero_edge_seed: bool, central: u64) -> (u64, u64, u64, u64) {
    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    unsafe {
        use std::arch::x86_64::*;
        let v_occ = _mm_cvtsi64_si128(occ as i64);
        let full_h = _mm_cvtsi128_si64(_mm_cmpeq_epi8(v_occ, _mm_set1_epi8(-1))) as u64;

        let mut full_v = occ;
        full_v &= full_v.rotate_right(8);
        full_v &= full_v.rotate_right(16);
        full_v &= full_v.rotate_right(32);

        if zero_edge_seed && (central & full_h & full_v) == 0 {
            return (0, 0, 0, 0);
        }

        // Parallel D9 on lane 0 (`occ`) and D7 on lane 1 (`occ.swap_bytes()`)
        let e0 = _mm_set1_epi64x(0xff80_8080_8080_8080u64 as i64);
        let e1 = _mm_set1_epi64x(0x0101_0101_0101_01ffu64 as i64);
        let e2l = _mm_set1_epi64x(0xffff_c0c0_c0c0_c0c0u64 as i64);
        let e2r = _mm_set1_epi64x(0x0303_0303_0303_ffffu64 as i64);
        let e3 = _mm_set1_epi64x(0x0f0f_0f0f_f0f0_f0f0u64 as i64);

        let v_pair = _mm_unpacklo_epi64(v_occ, _mm_cvtsi64_si128(occ.swap_bytes() as i64));
        let mut l = _mm_and_si128(v_pair, _mm_or_si128(e0, _mm_srli_epi64(v_pair, 9)));
        let mut r = _mm_and_si128(v_pair, _mm_or_si128(e1, _mm_slli_epi64(v_pair, 9)));
        l = _mm_and_si128(l, _mm_or_si128(e2l, _mm_srli_epi64(l, 18)));
        r = _mm_and_si128(r, _mm_or_si128(e2r, _mm_slli_epi64(r, 18)));
        let diag = _mm_and_si128(
            _mm_and_si128(l, r),
            _mm_or_si128(e3, _mm_or_si128(_mm_srli_epi64(l, 36), _mm_slli_epi64(r, 36))),
        );
        let full_d9 = _mm_cvtsi128_si64(diag) as u64;
        let full_d7 = (_mm_cvtsi128_si64(_mm_unpackhi_epi64(diag, diag)) as u64).swap_bytes();
        return (full_h, full_v, full_d9, full_d7);
    }

    #[cfg(not(all(target_arch = "x86_64", target_feature = "sse2")))]
    {
        const LEFT_EDGE: u64 = 0x0101_0101_0101_0101;
        let mut fh = occ;
        fh &= fh >> 4;
        fh &= fh >> 2;
        fh &= fh >> 1;
        let full_h = (fh & LEFT_EDGE).wrapping_mul(0xff);

        let mut full_v = occ;
        full_v &= full_v.rotate_right(8);
        full_v &= full_v.rotate_right(16);
        full_v &= full_v.rotate_right(32);

        if zero_edge_seed && (central & full_h & full_v) == 0 {
            return (0, 0, 0, 0);
        }

        let mut l9 = occ;
        let mut r9 = occ;
        l9 &= 0xff80_8080_8080_8080 | (l9 >> 9);
        r9 &= 0x0101_0101_0101_01ff | (r9 << 9);
        l9 &= 0xffff_c0c0_c0c0_c0c0 | (l9 >> 18);
        r9 &= 0x0303_0303_0303_ffff | (r9 << 18);
        let full_d9 = l9 & r9 & (0x0f0f_0f0f_f0f0_f0f0 | (l9 >> 36) | (r9 << 36));

        let rocc = occ.swap_bytes();
        let mut l7 = rocc;
        let mut r7 = rocc;
        l7 &= 0xff80_8080_8080_8080 | (l7 >> 9);
        r7 &= 0x0101_0101_0101_01ff | (r7 << 9);
        l7 &= 0xffff_c0c0_c0c0_c0c0 | (l7 >> 18);
        r7 &= 0x0303_0303_0303_ffff | (r7 << 18);
        let full_d7 = (l7 & r7 & (0x0f0f_0f0f_f0f0_f0f0 | (l7 >> 36) | (r7 << 36))).swap_bytes();
        (full_h, full_v, full_d9, full_d7)
    }
}

/// Sound symmetric exact bounds `(lb, ub)` on `current_player`'s final centi-disc score via stability.
/// Mathematically proven for all terminal states including double-pass with empty squares:
///   `(2 * my_stable - 64) * 100 <= true_score <= (64 - 2 * opp_stable) * 100`.
#[inline]
pub fn stability_bounds(me: u64, opp: u64) -> Option<(Score, Score)> {
    let occ = me | opp;
    let my_edge = edge_stable_discs_mask(me, opp);
    let opp_edge = edge_stable_discs_mask(opp, me);
    if my_edge == 0 && opp_edge == 0 {
        return None;
    }
    let lb = if my_edge != 0 {
        let ms = stable_discs_mask_from_edge(me, occ, my_edge).count_ones() as i32;
        (2 * ms - 64) * 100
    } else {
        -6400
    };
    let ub = if opp_edge != 0 {
        let os = stable_discs_mask_from_edge(opp, occ, opp_edge).count_ones() as i32;
        (64 - 2 * os) * 100
    } else {
        6400
    };
    Some((lb, ub))
}

/// Quadrant bitmasks for exact endgame parity ordering.
pub const QUADRANTS: [u64; 4] = [
    0x0000_0000_0f0f_0f0f, // top-left
    0x0000_0000_f0f0_f0f0, // top-right
    0x0f0f_0f0f_0000_0000, // bottom-left
    0xf0f0_f0f0_0000_0000, // bottom-right
];

/// Mask of all empty squares sitting inside odd-parity quadrants (strongly preferred in endgames!).
#[inline(always)]
pub const fn odd_quadrant_mask(empty: u64) -> u64 {
    let mut m = 0u64;
    if ((empty & QUADRANTS[0]).count_ones() & 1) != 0 {
        m |= QUADRANTS[0];
    }
    if ((empty & QUADRANTS[1]).count_ones() & 1) != 0 {
        m |= QUADRANTS[1];
    }
    if ((empty & QUADRANTS[2]).count_ones() & 1) != 0 {
        m |= QUADRANTS[2];
    }
    if ((empty & QUADRANTS[3]).count_ones() & 1) != 0 {
        m |= QUADRANTS[3];
    }
    m
}

/// Ultra-fast 1-empty exact leaf solver (~14 CPU cycles: zero flips_bb, zero bitboard mutation).
#[inline(always)]
fn solve_last_one(me: u64, opp: u64, sq: u8, nodes: &mut u64) -> Score {
    *nodes += 1;
    let my_cnt = me.count_ones() as i32;
    let f = count_last_flip(me, sq);
    if f > 0 {
        return (2 * (my_cnt + f) - 62) * 100;
    }
    let fo = count_last_flip(opp, sq);
    if fo > 0 {
        *nodes += 1;
        return (2 * (my_cnt - fo) - 64) * 100;
    }
    if my_cnt >= 32 {
        (2 * my_cnt - 62) * 100
    } else {
        (2 * my_cnt - 64) * 100
    }
}

/// Unrolled 2-empty exact leaf solver (zero bitboard scan, direct `solve_last_one` dispatch).
#[inline(always)]
fn solve_last_two(
    me: u64,
    opp: u64,
    sq1: u8,
    sq2: u8,
    mut alpha: Score,
    beta: Score,
    passed: bool,
    nodes: &mut u64,
) -> Score {
    let mut best = -SCORE_INF;
    let mut had = false;

    let f1 = flips_bb(me, opp, sq1);
    if f1 != 0 {
        had = true;
        *nodes += 1;
        let sc = -solve_last_one(opp & !f1, me | (1u64 << sq1) | f1, sq2, nodes);
        if sc >= beta {
            return sc;
        }
        best = sc;
        if sc > alpha {
            alpha = sc;
        }
    }

    let f2 = flips_bb(me, opp, sq2);
    if f2 != 0 {
        *nodes += 1;
        let sc = -solve_last_one(opp & !f2, me | (1u64 << sq2) | f2, sq1, nodes);
        if sc > best {
            best = sc;
        }
        return best;
    }

    if !had {
        if passed {
            return final_score_centi(me, opp);
        }
        *nodes += 1;
        return -solve_last_two(opp, me, sq1, sq2, -beta, -alpha, true, nodes);
    }
    best
}

/// Unrolled 3-empty exact leaf solver.
#[inline(always)]
fn solve_last_three(
    me: u64,
    opp: u64,
    sq1: u8,
    sq2: u8,
    sq3: u8,
    mut alpha: Score,
    beta: Score,
    passed: bool,
    nodes: &mut u64,
) -> Score {
    let mut best = -SCORE_INF;
    let mut had = false;

    let f1 = flips_bb(me, opp, sq1);
    if f1 != 0 {
        had = true;
        *nodes += 1;
        let sc = -solve_last_two(opp & !f1, me | (1u64 << sq1) | f1, sq2, sq3, -beta, -alpha, false, nodes);
        if sc >= beta {
            return sc;
        }
        best = sc;
        if sc > alpha {
            alpha = sc;
        }
    }

    let f2 = flips_bb(me, opp, sq2);
    if f2 != 0 {
        had = true;
        *nodes += 1;
        let sc = -solve_last_two(opp & !f2, me | (1u64 << sq2) | f2, sq1, sq3, -beta, -alpha, false, nodes);
        if sc > best {
            best = sc;
            if sc >= beta {
                return sc;
            }
            if sc > alpha {
                alpha = sc;
            }
        }
    }

    let f3 = flips_bb(me, opp, sq3);
    if f3 != 0 {
        *nodes += 1;
        let sc = -solve_last_two(opp & !f3, me | (1u64 << sq3) | f3, sq1, sq2, -beta, -alpha, false, nodes);
        if sc > best {
            best = sc;
        }
        return best;
    }

    if !had {
        if passed {
            return final_score_centi(me, opp);
        }
        *nodes += 1;
        return -solve_last_three(opp, me, sq1, sq2, sq3, -beta, -alpha, true, nodes);
    }
    best
}

/// Unrolled 4-empty exact leaf solver with quadrant-parity ordering.
#[inline(always)]
fn solve_last_four(
    me: u64,
    opp: u64,
    empty: u64,
    mut alpha: Score,
    beta: Score,
    passed: bool,
    nodes: &mut u64,
) -> Score {
    let odd = empty & odd_quadrant_mask(empty);
    let even = empty & !odd;
    let mut sqs = [0u8; 4];
    let mut n = 0usize;
    let mut m = odd;
    while m != 0 {
        sqs[n] = m.trailing_zeros() as u8;
        m &= m - 1;
        n += 1;
    }
    let mut m = even;
    while m != 0 {
        sqs[n] = m.trailing_zeros() as u8;
        m &= m - 1;
        n += 1;
    }

    let [s0, s1, s2, s3] = sqs;
    let mut best = -SCORE_INF;
    let mut had = false;

    for (sq, r0, r1, r2) in [
        (s0, s1, s2, s3),
        (s1, s0, s2, s3),
        (s2, s0, s1, s3),
        (s3, s0, s1, s2),
    ] {
        let f = flips_bb(me, opp, sq);
        if f != 0 {
            had = true;
            *nodes += 1;
            let sc = -solve_last_three(
                opp & !f,
                me | (1u64 << sq) | f,
                r0,
                r1,
                r2,
                -beta,
                -alpha,
                false,
                nodes,
            );
            if sc > best {
                best = sc;
                if sc >= beta {
                    return sc;
                }
                if sc > alpha {
                    alpha = sc;
                }
            }
        }
    }

    if !had {
        if passed {
            return final_score_centi(me, opp);
        }
        *nodes += 1;
        return -solve_last_four(opp, me, empty, -beta, -alpha, true, nodes);
    }
    best
}

/// Ultra-fast specialized base-case exact leaf solver for `empty_count <= 6`.
/// Uses quadrant parity ordering + unrolled 1..4 empty micro-kernels (with 14-cycle LUT 1-empty).
#[inline]
pub fn solve_tiny_empties(
    me: u64,
    opp: u64,
    mut alpha: Score,
    beta: Score,
    passed: bool,
    nodes: &mut u64,
) -> Score {
    let empty = !(me | opp);
    let e_cnt = empty.count_ones();
    match e_cnt {
        0 => return final_score_centi(me, opp),
        1 => return solve_last_one(me, opp, empty.trailing_zeros() as u8, nodes),
        2 => {
            let sq1 = empty.trailing_zeros() as u8;
            let sq2 = (empty & (empty - 1)).trailing_zeros() as u8;
            return solve_last_two(me, opp, sq1, sq2, alpha, beta, passed, nodes);
        }
        3 => {
            let odd = empty & odd_quadrant_mask(empty);
            let mut sqs = [0u8; 3];
            let mut idx = 0usize;
            for mut m in [odd, empty & !odd] {
                while m != 0 {
                    sqs[idx] = m.trailing_zeros() as u8;
                    m &= m - 1;
                    idx += 1;
                }
            }
            return solve_last_three(me, opp, sqs[0], sqs[1], sqs[2], alpha, beta, passed, nodes);
        }
        4 => return solve_last_four(me, opp, empty, alpha, beta, passed, nodes),
        _ => {}
    }

    let mut best = -SCORE_INF;
    let mut had_move = false;
    let odd = empty & odd_quadrant_mask(empty);

    for mut rem in [odd, empty & !odd] {
        while rem != 0 {
            let sq = rem.trailing_zeros() as u8;
            rem &= rem - 1;
            let f = flips_bb(me, opp, sq);
            if f == 0 {
                continue;
            }
            had_move = true;
            *nodes += 1;
            let next_me = opp & !f;
            let next_opp = me | (1u64 << sq) | f;
            let score = if e_cnt == 5 {
                -solve_last_four(next_me, next_opp, empty ^ (1u64 << sq), -beta, -alpha, false, nodes)
            } else {
                -solve_tiny_empties(next_me, next_opp, -beta, -alpha, false, nodes)
            };
            if score > best {
                best = score;
                if score >= beta {
                    return score;
                }
                if score > alpha {
                    alpha = score;
                }
            }
        }
    }

    if !had_move {
        if passed {
            return final_score_centi(me, opp);
        }
        *nodes += 1;
        return -solve_tiny_empties(opp, me, -beta, -alpha, true, nodes);
    }

    best
}

pub struct Othello;

impl Game for Othello {
    const NUM_PLAYERS: usize = 2;
    const HAS_CHANCE: bool = false;
    const MAX_SCORE: Score = 6400;
    const SCORE_UNIT: Score = 100;

    type State = OthelloState;
    type Action = Move;

    #[inline]
    fn initial_state() -> Self::State {
        OthelloState::INITIAL
    }

    #[inline]
    fn current_player(state: &Self::State) -> usize {
        state.turn as usize
    }

    #[inline]
    fn legal_actions(state: &Self::State, out: &mut ActionBuf<Self::Action>) {
        out.clear();
        let (me, opp) = state.me_opp();
        let mut mask = legal_moves_bb(me, opp);
        if mask == 0 {
            if legal_moves_bb(opp, me) != 0 {
                out.push(Move::PASS);
            }
            return;
        }
        while mask != 0 {
            let sq = mask.trailing_zeros() as u8;
            mask &= mask - 1;
            out.push(Move(sq));
        }
    }

    #[inline]
    fn apply(state: &Self::State, action: Self::Action) -> Self::State {
        state.apply_move(action)
    }

    #[inline]
    fn terminal(state: &Self::State) -> Option<Score> {
        let (me, opp) = state.me_opp();
        if legal_moves_bb(me, opp) == 0 && legal_moves_bb(opp, me) == 0 {
            Some(final_score_centi(me, opp))
        } else {
            None
        }
    }

    #[inline]
    fn hash(state: &Self::State) -> u64 {
        let (me, opp) = state.me_opp();
        hash_planes(me, opp, state.turn)
    }

    #[inline]
    fn ply(state: &Self::State) -> u16 {
        state.ply()
    }

    #[inline]
    fn encode_action(action: Self::Action) -> u16 {
        action.0 as u16
    }

    #[inline]
    fn decode_action(code: u16) -> Self::Action {
        Move(code as u8)
    }
}

/// Exact Perft leaf counter matching standard Othello Perft / OEIS A124004
/// (Pass counts as 1 ply; terminal wipeout positions reached before depth 0 count as 1 leaf).
pub fn perft(state: &OthelloState, depth: u8) -> u64 {
    if depth == 0 {
        return 1;
    }
    let (me, opp) = state.me_opp();
    let mut mask = legal_moves_bb(me, opp);
    if mask == 0 {
        if legal_moves_bb(opp, me) == 0 {
            return 1;
        }
        let next = state.apply_move(Move::PASS);
        return perft(&next, depth - 1);
    }
    if depth == 1 {
        return mask.count_ones() as u64;
    }
    let mut total = 0u64;
    while mask != 0 {
        let sq = mask.trailing_zeros() as u8;
        mask &= mask - 1;
        let f = flips_bb(me, opp, sq);
        let next = OthelloState::from_planes(opp & !f, me | (1u64 << sq) | f, state.turn.opp());
        total += perft(&next, depth - 1);
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;

    fn naive_flips(me: u64, opp: u64, sq: u8) -> u64 {
        let r0 = (sq >> 3) as i32;
        let c0 = (sq & 7) as i32;
        if ((me | opp) & (1u64 << sq)) != 0 {
            return 0;
        }
        let mut total = 0u64;
        for dr in -1..=1 {
            for dc in -1..=1 {
                if dr == 0 && dc == 0 { continue; }
                let mut r = r0 + dr;
                let mut c = c0 + dc;
                let mut line = 0u64;
                while (0..8).contains(&r) && (0..8).contains(&c) {
                    let bit = 1u64 << (r * 8 + c);
                    if (opp & bit) != 0 {
                        line |= bit;
                    } else if (me & bit) != 0 {
                        total |= line;
                        break;
                    } else {
                        break;
                    }
                    r += dr;
                    c += dc;
                }
            }
        }
        total
    }

    #[test]
    fn bitboard_matches_naive_2d_oracle_over_random_games() {
        use rand::{Rng, SeedableRng};
        let mut rng = rand::rngs::StdRng::seed_from_u64(0xCAFE_BABE);
        for _ in 0..300 {
            let mut s = OthelloState::INITIAL;
            for _ in 0..64 {
                let (me, opp) = s.me_opp();
                let mut expected_mask = 0u64;
                for sq in 0..64u8 {
                    let nf = naive_flips(me, opp, sq);
                    if nf != 0 {
                        expected_mask |= 1u64 << sq;
                        assert_eq!(flips_bb(me, opp, sq), nf, "flip mismatch at sq={sq}");
                    } else if ((me | opp) & (1u64 << sq)) == 0 {
                        assert_eq!(flips_bb(me, opp, sq), 0, "false flip at sq={sq}");
                    }
                }
                let got_mask = legal_moves_bb(me, opp);
                assert_eq!(got_mask, expected_mask);
                if got_mask == 0 {
                    if legal_moves_bb(opp, me) == 0 {
                        break;
                    }
                    s = s.apply_move(Move::PASS);
                } else {
                    let mut m = got_mask;
                    let mut list = Vec::new();
                    while m != 0 {
                        list.push(m.trailing_zeros() as u8);
                        m &= m - 1;
                    }
                    let pick = list[rng.gen_range(0..list.len())];
                    s = s.apply_move(Move(pick));
                }
            }
        }
    }

    #[test]
    fn perft_matches_exact_mathematical_othello_sequence() {
        // Known exact Othello Perft(1..9) leaf counts (OEIS A124004).
        const EXPECTED: [(u8, u64); 9] = [
            (1, 4),
            (2, 12),
            (3, 56),
            (4, 244),
            (5, 1_396),
            (6, 8_200),
            (7, 55_092),
            (8, 390_216),
            (9, 3_005_288),
        ];
        let root = OthelloState::INITIAL;
        for (depth, expected) in EXPECTED {
            assert_eq!(perft(&root, depth), expected, "Perft mismatch at depth {depth}");
        }
    }

    #[test]
    fn d4_symmetries_are_bijective_and_equivariant() {
        let s = OthelloState::INITIAL
            .apply_move(Move::parse("c4").unwrap())
            .apply_move(Move::parse("c3").unwrap())
            .apply_move(Move::parse("d3").unwrap());
        let (me, opp) = s.me_opp();
        let legal = legal_moves_bb(me, opp);
        for sym in 0..8u8 {
            let t_me = transform_bb(me, sym);
            let t_opp = transform_bb(opp, sym);
            let t_legal = legal_moves_bb(t_me, t_opp);
            assert_eq!(t_legal, transform_bb(legal, sym));
            let inv = inverse_sym(sym);
            assert_eq!(transform_bb(t_me, inv), me);
            assert_eq!(transform_bb(t_opp, inv), opp);
            for sq in 0..64u8 {
                assert_eq!(transform_sq(transform_sq(sq, sym), inv), sq);
            }
        }
    }

    #[test]
    fn stability_mask_is_mathematically_sound_never_flips() {
        use rand::{Rng, SeedableRng};
        let mut rng = rand::rngs::StdRng::seed_from_u64(0x57AB_1E00);
        for _ in 0..300 {
            let mut s = OthelloState::INITIAL;
            for _ in 0..64 {
                let occ = s.black | s.white;
                let st_b = stable_discs_mask(s.black, occ);
                let st_w = stable_discs_mask(s.white, occ);
                assert_eq!(st_b & !s.black, 0);
                assert_eq!(st_w & !s.white, 0);
                let mask = s.legal_mask();
                if mask == 0 {
                    if s.is_terminal() { break; }
                    s = s.apply_move(Move::PASS);
                    continue;
                }
                let mut m = mask;
                let mut list = Vec::new();
                while m != 0 {
                    let sq = m.trailing_zeros() as u8;
                    m &= m - 1;
                    let next = s.apply_move(Move(sq));
                    // Soundness theorem: NO stable disc may ever disappear or flip color!
                    assert_eq!(next.black & st_b, st_b, "black stable disc flipped!");
                    assert_eq!(next.white & st_w, st_w, "white stable disc flipped!");
                    list.push(sq);
                }
                s = s.apply_move(Move(list[rng.gen_range(0..list.len())]));
            }
        }
    }

    #[test]
    fn avx2_legal_moves_matches_scalar_on_50000_random_boards() {
        use rand::{Rng, SeedableRng};
        let mut rng = rand::rngs::StdRng::seed_from_u64(0x1122_3344);
        for _ in 0..50_000 {
            let a: u64 = rng.r#gen();
            let b: u64 = rng.r#gen();
            let me = a & !b;
            let opp = b & !a;
            assert_eq!(
                legal_moves_bb(me, opp),
                legal_moves_bb_scalar(me, opp),
                "legal_moves_bb mismatch on me={me:#x} opp={opp:#x}"
            );
        }
    }

    #[test]
    fn solve_tiny_empties_matches_exact_minimax_on_6_empties() {
        use rand::{Rng, SeedableRng};
        fn ref_exact(me: u64, opp: u64, passed: bool) -> Score {
            let mut m = legal_moves_bb(me, opp);
            if m == 0 {
                if passed || legal_moves_bb(opp, me) == 0 {
                    return final_score_centi(me, opp);
                }
                return -ref_exact(opp, me, true);
            }
            let mut best = -SCORE_INF;
            while m != 0 {
                let sq = m.trailing_zeros() as u8;
                m &= m - 1;
                let f = flips_bb(me, opp, sq);
                let sc = -ref_exact(opp & !f, me | (1u64 << sq) | f, false);
                if sc > best { best = sc; }
            }
            best
        }
        let mut rng = rand::rngs::StdRng::seed_from_u64(0xE6D6_A3E0);
        let mut tested = 0;
        while tested < 80 {
            let mut s = OthelloState::INITIAL;
            while s.empty_count() > 6 && !s.is_terminal() {
                let m = s.legal_mask();
                if m == 0 {
                    s = s.apply_move(Move::PASS);
                } else {
                    let mut list = Vec::new();
                    let mut mm = m;
                    while mm != 0 {
                        list.push(mm.trailing_zeros() as u8);
                        mm &= mm - 1;
                    }
                    s = s.apply_move(Move(list[rng.gen_range(0..list.len())]));
                }
            }
            if s.empty_count() >= 1 && s.empty_count() <= 6 && !s.is_terminal() {
                let (me, opp) = s.me_opp();
                let mut nodes = 0u64;
                let fast = solve_tiny_empties(me, opp, -SCORE_INF, SCORE_INF, false, &mut nodes);
                let exact = ref_exact(me, opp, false);
                assert_eq!(fast, exact, "tiny solver mismatch at empties={}", s.empty_count());
                tested += 1;
            }
        }
    }

    #[test]
    fn count_last_flip_matches_flips_bb_on_20000_random_boards() {
        use rand::{Rng, SeedableRng};
        let mut rng = rand::rngs::StdRng::seed_from_u64(0x1A57_F11B);
        for _ in 0..20_000 {
            let sq = rng.gen_range(0..64u8);
            let sq_bit = 1u64 << sq;
            let me = rng.r#gen::<u64>() & !sq_bit;
            let opp = !(me | sq_bit);
            let expected = flips_bb(me, opp, sq).count_ones() as i32;
            let got = count_last_flip(me, sq);
            assert_eq!(got, expected, "count_last_flip mismatch at sq={sq} me={me:#x}");
        }
    }

    #[test]
    fn avx2_flips_bb_matches_scalar_on_50000_random_boards() {
        use rand::{Rng, SeedableRng};
        let mut rng = rand::rngs::StdRng::seed_from_u64(0xF119_5A02);
        for _ in 0..50_000 {
            let a = rng.r#gen::<u64>();
            let b = rng.r#gen::<u64>();
            let me = a & b;
            let opp = a & !b;
            let mut empty = !(me | opp);
            while empty != 0 {
                let sq = empty.trailing_zeros() as u8;
                empty &= empty - 1;
                let got = flips_bb(me, opp, sq);
                let expected = flips_bb_scalar(me, opp, sq);
                assert_eq!(got, expected, "flips_bb mismatch at sq={sq} me={me:#x} opp={opp:#x}");
            }
        }
    }

    #[test]
    fn stability_bounds_strictly_bracket_exact_terminal_scores() {
        use rand::{Rng, SeedableRng};
        let mut rng = rand::rngs::StdRng::seed_from_u64(0xB000_57AB);
        for _ in 0..300 {
            let mut s = OthelloState::INITIAL;
            let mut checkpoints = Vec::new();
            for _ in 0..64 {
                let (me, opp) = s.me_opp();
                if let Some((lb, ub)) = stability_bounds(me, opp) {
                    checkpoints.push((s.turn, lb, ub));
                }
                let mask = s.legal_mask();
                if mask == 0 {
                    if s.is_terminal() { break; }
                    s = s.apply_move(Move::PASS);
                    continue;
                }
                let mut m = mask;
                let mut list = Vec::new();
                while m != 0 {
                    list.push(m.trailing_zeros() as u8);
                    m &= m - 1;
                }
                s = s.apply_move(Move(list[rng.gen_range(0..list.len())]));
            }
            let final_black = final_score_centi(s.black, s.white);
            for (turn, lb, ub) in checkpoints {
                let final_for_turn = if turn == Side::Black { final_black } else { -final_black };
                assert!(
                    lb <= final_for_turn && final_for_turn <= ub,
                    "stability bound violated: {lb} <= {final_for_turn} <= {ub}"
                );
            }
        }
    }

    #[test]
    fn edge_stability_lut_is_sound_d4_equivariant_and_dominates_corner_chains() {
        use rand::{Rng, SeedableRng};
        // Non-trivial mixed-color partial edge: O X O O O O O - (b1=X is unconditionally stable even with 0 own corners!)
        let me = 1u64 << 1; // b1
        let opp = 0b0111_1101u64; // a1, c1..g1
        assert_eq!(edge_stable_discs_mask(me, opp), me);
        assert_eq!(edge_stable_discs_mask(opp, me), 1u64 << 0); // a1 is also unconditionally stable
        // Non-stable example: O X - - - - - - (O playing c1 flips b1!)
        assert_eq!(edge_stable_discs_mask(1u64 << 1, 1u64 << 0), 0);

        let mut rng = rand::rngs::StdRng::seed_from_u64(0xED6E_57AB);
        for _ in 0..20_000 {
            let a: u64 = rng.r#gen();
            let b: u64 = rng.r#gen();
            let discs = a & !b;
            let other = b & !a;
            let occ = discs | other;
            let st_edge = edge_stable_discs_mask(discs, other);
            assert_eq!(st_edge & !discs, 0);
            // D4 equivariance across all 8 board symmetries (verifies col pack/expand bit ordering!)
            for sym in 0..8u8 {
                assert_eq!(
                    edge_stable_discs_mask(transform_bb(discs, sym), transform_bb(other, sym)),
                    transform_bb(st_edge, sym),
                    "edge_stable_discs_mask broke D4 symmetry {sym}"
                );
            }
            // Verify full `stable_discs_mask` D4 equivariance across all 8 symmetries
            let full_mask = stable_discs_mask(discs, occ);
            assert_eq!(full_mask & !discs, 0);
            for sym in 0..8u8 {
                assert_eq!(
                    stable_discs_mask(transform_bb(discs, sym), transform_bb(occ, sym)),
                    transform_bb(full_mask, sym),
                    "stable_discs_mask broke D4 symmetry {sym} on discs={discs:#x} occ={occ:#x}"
                );
            }
            // Verify `stable_discs_at_least` consistency with `stable_discs_mask`
            let full_cnt = full_mask.count_ones();
            if full_cnt > 0 {
                let got = stable_discs_at_least(discs, occ, full_cnt).unwrap() as u32;
                assert_eq!(got, full_cnt);
            }
            assert!(stable_discs_at_least(discs, occ, full_cnt + 1).is_none());
        }
    }
}
