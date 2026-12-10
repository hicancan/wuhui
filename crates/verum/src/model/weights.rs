use crate::model::features::{
    MOB_BINS, OFF_BIAS, OFF_MY_MOB, OFF_OPP_MOB, PATTERN_TABLE_STRIDE, bt_to_old_table,
    canonical_packing,
};
use crate::model::nnue::NnueResidual;
use crate::model::{MAX_STAGES, MpcEntry, PatternEval};

/// Normative binary weights contract (`weights.bin`).
///
/// Header (8 bytes, little-endian):
/// - `magic`: `[u8; 4] = *b"AOTH"`
/// - `version`: `u16 = 1`
/// - `kind`: `u16` (`4 = PatternNnueV3`: linear patterns + 1L-SCReLU residual)
pub const MAGIC: &[u8; 4] = b"AOTH";
pub const FORMAT_VERSION: u16 = 1;
pub const KIND_PATTERN_NNUE_V3: u16 = 4;

#[derive(Debug)]
pub enum FormatError {
    TooShort,
    BadMagic,
    UnsupportedVersion(u16),
    UnexpectedKind { expected: u16, actual: u16 },
    Truncated,
}

impl std::fmt::Display for FormatError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for FormatError {}

struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], FormatError> {
        if self.pos + n > self.buf.len() {
            return Err(FormatError::Truncated);
        }
        let s = &self.buf[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }

    fn read_u8(&mut self) -> Result<u8, FormatError> {
        Ok(self.take(1)?[0])
    }

    fn read_u32(&mut self) -> Result<u32, FormatError> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn read_f32(&mut self) -> Result<f32, FormatError> {
        Ok(f32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn read_i8_vec(&mut self, n: usize) -> Result<Vec<i8>, FormatError> {
        let raw = self.take(n)?;
        Ok(raw.iter().map(|&b| b as i8).collect())
    }

    fn read_i16_vec(&mut self, n: usize) -> Result<Vec<i16>, FormatError> {
        let raw = self.take(n * 2)?;
        let mut out = Vec::with_capacity(n);
        for chunk in raw.chunks_exact(2) {
            out.push(i16::from_le_bytes(chunk.try_into().unwrap()));
        }
        Ok(out)
    }
}

pub fn peek_kind(bytes: &[u8]) -> Result<u16, FormatError> {
    if bytes.len() < 8 {
        return Err(FormatError::TooShort);
    }
    if &bytes[0..4] != MAGIC {
        return Err(FormatError::BadMagic);
    }
    let ver = u16::from_le_bytes([bytes[4], bytes[5]]);
    if ver != FORMAT_VERSION {
        return Err(FormatError::UnsupportedVersion(ver));
    }
    Ok(u16::from_le_bytes([bytes[6], bytes[7]]))
}

/// Encoder of the same format (the trainer writes it; the round-trip test pins it).
#[cfg(test)]
pub(crate) fn encode_pattern(eval: &PatternEval) -> Vec<u8> {
    let pack = canonical_packing();
    let num_stages = eval.num_stages;
    let packed_total = num_stages * pack.packed_stage_stride;
    let packed_feat_stride = pack.packed_stage_stride - 1;
    let nnue = &eval.nnue;
    let mut out = Vec::with_capacity(28 + packed_total * 2 + eval.mpc_table.len() * 16);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
    out.extend_from_slice(&KIND_PATTERN_NNUE_V3.to_le_bytes());
    out.extend_from_slice(&(num_stages as u32).to_le_bytes());
    out.extend_from_slice(&(pack.packed_stage_stride as u32).to_le_bytes());
    out.extend_from_slice(&(eval.mpc_table.len() as u32).to_le_bytes());
    out.extend_from_slice(&(nnue.hidden as u32).to_le_bytes());
    for st in 0..num_stages {
        for &src in &pack.packed_sources {
            out.extend_from_slice(&eval.weight_old_at(st, src as usize).to_le_bytes());
        }
    }
    for &(stage, depth, e) in &eval.mpc_table {
        out.push(stage);
        out.push(depth);
        out.push(e.shallow_depth);
        out.push(0u8);
        out.extend_from_slice(&e.a.to_le_bytes());
        out.extend_from_slice(&e.b.to_le_bytes());
        out.extend_from_slice(&e.sigma.to_le_bytes());
    }
    for &src in &pack.packed_sources[..packed_feat_stride] {
        for &v in nnue.emb_old_row(src as usize) {
            out.push(v as u8);
        }
    }
    for &v in &nnue.st_bias {
        out.extend_from_slice(&v.to_le_bytes());
    }
    for &v in &nnue.out_w {
        out.extend_from_slice(&v.to_le_bytes());
    }
    for &v in &nnue.out_b {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

pub fn decode_pattern(bytes: &[u8]) -> Result<PatternEval, FormatError> {
    let kind = peek_kind(bytes)?;
    if kind != KIND_PATTERN_NNUE_V3 {
        return Err(FormatError::UnexpectedKind {
            expected: KIND_PATTERN_NNUE_V3,
            actual: kind,
        });
    }
    let pack = canonical_packing();
    let mut r = Reader::new(&bytes[8..]);
    let num_stages = r.read_u32()? as usize;
    let packed_stride = r.read_u32()? as usize;
    let mpc_len = r.read_u32()? as usize;
    let nnue_hidden = r.read_u32()? as usize;
    if num_stages == 0 || num_stages > MAX_STAGES || packed_stride != pack.packed_stage_stride {
        return Err(FormatError::Truncated);
    }
    if nnue_hidden != 32 && nnue_hidden != 64 {
        return Err(FormatError::Truncated);
    }
    let bt_to_old = bt_to_old_table();
    let packed = r.read_i16_vec(num_stages * packed_stride)?;
    let mut weights_bt = vec![0i16; num_stages * PATTERN_TABLE_STRIDE];
    let mut stage_tails = Vec::with_capacity(num_stages);
    for st in 0..num_stages {
        let p_base = st * packed_stride;
        let w_base = st * PATTERN_TABLE_STRIDE;
        for i in 0..PATTERN_TABLE_STRIDE {
            let p_off = pack.expand_from_packed[bt_to_old[i]] as usize;
            weights_bt[w_base + i] = packed[p_base + p_off];
        }
        let mut t = [0i16; 1 + 2 * MOB_BINS];
        t[0] = packed[p_base + pack.expand_from_packed[OFF_BIAS] as usize];
        for k in 0..MOB_BINS {
            t[1 + k] = packed[p_base + pack.expand_from_packed[OFF_MY_MOB + k] as usize];
            t[1 + MOB_BINS + k] =
                packed[p_base + pack.expand_from_packed[OFF_OPP_MOB + k] as usize];
        }
        stage_tails.push(t);
    }
    drop(packed);
    let mut mpc_table = Vec::with_capacity(mpc_len);
    for _ in 0..mpc_len {
        let stage = r.read_u8()?;
        let depth = r.read_u8()?;
        let shallow_depth = r.read_u8()?;
        let _pad = r.read_u8()?;
        let a = r.read_f32()?;
        let b = r.read_f32()?;
        let sigma = r.read_f32()?;
        mpc_table.push((
            stage,
            depth,
            MpcEntry {
                shallow_depth,
                a,
                b,
                sigma,
            },
        ));
    }
    let packed_feat_stride = packed_stride - 1;
    let packed_emb = r.read_i8_vec(packed_feat_stride * nnue_hidden)?;
    let mut emb_bt = vec![0i8; PATTERN_TABLE_STRIDE * nnue_hidden];
    for i in 0..PATTERN_TABLE_STRIDE {
        let p_off = pack.expand_from_packed[bt_to_old[i]] as usize;
        let src = p_off * nnue_hidden;
        let dst = i * nnue_hidden;
        emb_bt[dst..dst + nnue_hidden].copy_from_slice(&packed_emb[src..src + nnue_hidden]);
    }
    let mut emb_mob = vec![0i8; 2 * MOB_BINS * nnue_hidden];
    for k in 0..(2 * MOB_BINS) {
        let p_off = pack.expand_from_packed[PATTERN_TABLE_STRIDE + k] as usize;
        let src = p_off * nnue_hidden;
        let dst = k * nnue_hidden;
        emb_mob[dst..dst + nnue_hidden].copy_from_slice(&packed_emb[src..src + nnue_hidden]);
    }
    drop(packed_emb);
    let st_bias = r.read_i16_vec(num_stages * nnue_hidden)?;
    let out_w = r.read_i16_vec(num_stages * nnue_hidden)?;
    let out_b = r.read_i16_vec(num_stages)?;
    let nnue = NnueResidual::from_bt(
        nnue_hidden,
        num_stages,
        emb_bt,
        emb_mob,
        st_bias,
        out_w,
        out_b,
    );
    Ok(PatternEval::from_bt(
        num_stages,
        weights_bt,
        stage_tails,
        mpc_table,
        nnue,
    ))
}
