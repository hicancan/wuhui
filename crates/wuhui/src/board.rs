//! Othello rules: bitboards, legal moves, flips, pass, terminal, final score, D4 symmetry and
//! position hashing. Proved by Perft.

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

/// Minimal irreducible Othello board representation (17 bytes, Copy). Written as its board
/// text (`to_edax_string`) wherever it leaves the process.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct OthelloState {
    pub black: u64,
    pub white: u64,
    pub turn: Side,
}

impl Serialize for OthelloState {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_edax_string())
    }
}

impl<'de> Deserialize<'de> for OthelloState {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        Self::from_edax_string(&text)
            .ok_or_else(|| serde::de::Error::custom(format!("not a board: {text:?}")))
    }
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

    /// Canonical mover-relative position. Keep both planes so equality is exact.
    pub fn canonical(&self) -> (u64, u64) {
        let (me, opp) = self.me_opp();
        (0..8)
            .map(|g| (transform_bb(me, g), transform_bb(opp, g)))
            .min()
            .unwrap()
    }

    /// Orbit under the colour-preserving symmetries of this position.
    pub fn equivalent_moves(&self, mv: Move) -> u64 {
        if mv.0 >= 64 {
            return 0;
        }
        (0..8)
            .filter(|&g| {
                transform_bb(self.black, g) == self.black
                    && transform_bb(self.white, g) == self.white
            })
            .fold(0, |mask, g| mask | (1 << transform_sq(mv.0, g)))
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

    /// The position written as an Edax / `.obf` board, `to_edax_string`'s inverse: 64 cells
    /// (`X`, `x`, `*`, `B`, `b` black; `O`, `o`, `W`, `w` white; `-`, `.` empty), whitespace and
    /// the side to move in the same letters.
    pub fn from_edax_string(text: &str) -> Option<Self> {
        let colour = |ch: u8| match ch {
            b'X' | b'x' | b'*' | b'B' | b'b' => Some(Some(Side::Black)),
            b'O' | b'o' | b'W' | b'w' => Some(Some(Side::White)),
            b'-' | b'.' => Some(None),
            _ => None,
        };
        let mut tokens = text.split_whitespace();
        let (cells, turn) = (tokens.next()?, tokens.next()?);
        if cells.len() != 64 || turn.len() != 1 || tokens.next().is_some() {
            return None;
        }
        let (mut black, mut white) = (0u64, 0u64);
        for (sq, ch) in cells.bytes().enumerate() {
            match colour(ch)? {
                Some(Side::Black) => black |= 1u64 << sq,
                Some(Side::White) => white |= 1u64 << sq,
                None => {}
            }
        }
        let turn = colour(turn.as_bytes()[0])??;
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

    /// 64-bit position hash (side to move included).
    #[inline]
    pub fn hash(&self) -> u64 {
        let (me, opp) = self.me_opp();
        hash_planes(me, opp, self.turn)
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
        let mv128 = _mm_or_si128(
            _mm256_castsi256_si128(mv256),
            _mm256_extracti128_si256(mv256, 1),
        );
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
    let mut t = [const {
        SquareRays {
            hi: [0; 4],
            lo: [0; 4],
        }
    }; 64];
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
        let dn_flip =
            _mm256_and_si256(_mm256_andnot_si256(rs, lo_mask), _mm256_cmpgt_epi64(rp, re));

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
            let ok = ((me >> hi) & 1).wrapping_neg();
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
    final_score_disc(me, opp) * 100
}

#[inline(always)]
pub(crate) const fn final_score_disc(me: u64, opp: u64) -> i32 {
    let my_c = me.count_ones() as i32;
    let opp_c = opp.count_ones() as i32;
    let diff = my_c - opp_c;
    let empty = 64 - my_c - opp_c;
    if diff > 0 {
        diff + empty
    } else if diff < 0 {
        diff - empty
    } else {
        0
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
                if dr == 0 && dc == 0 {
                    continue;
                }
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
            assert_eq!(
                perft(&root, depth),
                expected,
                "Perft mismatch at depth {depth}"
            );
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
            assert_eq!(
                OthelloState::from_planes(me, opp, Side::Black).canonical(),
                OthelloState::from_planes(t_me, t_opp, Side::White).canonical()
            );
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
                assert_eq!(
                    got, expected,
                    "flips_bb mismatch at sq={sq} me={me:#x} opp={opp:#x}"
                );
            }
        }
    }
}
