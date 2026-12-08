use crate::pattern::{
    MAX_STAGES, MOB_BINS, MpcEntry, NnueL2, NnueResidual, PATTERN_TABLE_STRIDE, PatternEval,
    STAGE_STRIDE, canonical_packing,
};
use crate::resnet::{ResNetEval, SeResBlock};

/// Normative binary weights contract (`weights.bin`).
///
/// Header (8 bytes, little-endian):
/// - `magic`: `[u8; 4] = *b"AOTH"`
/// - `version`: `u16 = 1`
/// - `kind`: `u16` (`2 = ResNetV1`, `3 = PatternV2` linear, `4 = PatternNnueV3` 1L-SCReLU, `5 = PatternNnueV4` 2L-vpmaddubsw)
pub const MAGIC: &[u8; 4] = b"AOTH";
pub const FORMAT_VERSION: u16 = 1;
pub const KIND_RESNET_V1: u16 = 2;
pub const KIND_PATTERN_V2: u16 = 3;
pub const KIND_PATTERN_NNUE_V3: u16 = 4;
pub const KIND_PATTERN_NNUE_V4: u16 = 5;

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

    fn read_u16(&mut self) -> Result<u16, FormatError> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }

    fn read_u32(&mut self) -> Result<u32, FormatError> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn read_f32(&mut self) -> Result<f32, FormatError> {
        Ok(f32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn read_f32_vec(&mut self, n: usize) -> Result<Vec<f32>, FormatError> {
        let raw = self.take(n * 4)?;
        let mut out = Vec::with_capacity(n);
        for chunk in raw.chunks_exact(4) {
            out.push(f32::from_le_bytes(chunk.try_into().unwrap()));
        }
        Ok(out)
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

pub fn encode_pattern(eval: &PatternEval) -> Vec<u8> {
    let pack = canonical_packing();
    let num_stages = eval.num_stages;
    let packed_total = num_stages * pack.packed_stage_stride;
    let packed_feat_stride = pack.packed_stage_stride - 1;
    let kind = match eval.nnue.as_ref() {
        Some(n) if n.l2.is_some() => KIND_PATTERN_NNUE_V4,
        Some(_) => KIND_PATTERN_NNUE_V3,
        None => KIND_PATTERN_V2,
    };
    let mut out = Vec::with_capacity(28 + packed_total * 2 + eval.mpc_table.len() * 16);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
    out.extend_from_slice(&kind.to_le_bytes());
    out.extend_from_slice(&(num_stages as u32).to_le_bytes());
    out.extend_from_slice(&(pack.packed_stage_stride as u32).to_le_bytes());
    out.extend_from_slice(&(eval.mpc_table.len() as u32).to_le_bytes());
    if let Some(ref nnue) = eval.nnue {
        out.extend_from_slice(&(nnue.hidden as u32).to_le_bytes());
        if let Some(ref l2) = nnue.l2 {
            out.extend_from_slice(&(l2.l2_dim as u32).to_le_bytes());
        }
    }
    for st in 0..num_stages {
        let base = st * STAGE_STRIDE;
        for &src in &pack.packed_sources {
            out.extend_from_slice(&eval.weights[base + src as usize].to_le_bytes());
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
    if let Some(ref nnue) = eval.nnue {
        let h = nnue.hidden;
        for &src in &pack.packed_sources[..packed_feat_stride] {
            let off = (src as usize) * h;
            for &v in &nnue.emb_old[off..off + h] {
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
        if let Some(ref l2) = nnue.l2 {
            for &v in &l2.l2_w {
                out.push(v as u8);
            }
            for &v in &l2.l2_b {
                out.extend_from_slice(&v.to_le_bytes());
            }
            for &v in &l2.l2_out_w {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
    }
    out
}

pub fn decode_pattern(bytes: &[u8]) -> Result<PatternEval, FormatError> {
    let kind = peek_kind(bytes)?;
    if kind != KIND_PATTERN_V2 && kind != KIND_PATTERN_NNUE_V3 && kind != KIND_PATTERN_NNUE_V4 {
        return Err(FormatError::UnexpectedKind {
            expected: KIND_PATTERN_NNUE_V4,
            actual: kind,
        });
    }
    let pack = canonical_packing();
    let mut r = Reader::new(&bytes[8..]);
    let num_stages = r.read_u32()? as usize;
    let packed_stride = r.read_u32()? as usize;
    let mpc_len = r.read_u32()? as usize;
    let nnue_hidden = if kind == KIND_PATTERN_NNUE_V3 || kind == KIND_PATTERN_NNUE_V4 {
        r.read_u32()? as usize
    } else {
        0
    };
    let nnue_l2 = if kind == KIND_PATTERN_NNUE_V4 {
        r.read_u32()? as usize
    } else {
        0
    };
    if num_stages == 0 || num_stages > MAX_STAGES || packed_stride != pack.packed_stage_stride {
        return Err(FormatError::Truncated);
    }
    if nnue_hidden != 0 && nnue_hidden != 32 && nnue_hidden != 64 {
        return Err(FormatError::Truncated);
    }
    if kind == KIND_PATTERN_NNUE_V4 && (nnue_hidden != 64 || nnue_l2 != 16) {
        return Err(FormatError::Truncated);
    }
    let packed = r.read_i16_vec(num_stages * packed_stride)?;
    let mut weights = vec![0i16; num_stages * STAGE_STRIDE];
    for st in 0..num_stages {
        let p_base = st * packed_stride;
        let w_base = st * STAGE_STRIDE;
        for (i, &p_off) in pack.expand_from_packed.iter().enumerate() {
            weights[w_base + i] = packed[p_base + p_off as usize];
        }
    }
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
    let nnue = if nnue_hidden > 0 {
        let packed_feat_stride = packed_stride - 1;
        let feat_space = PATTERN_TABLE_STRIDE + 2 * MOB_BINS;
        let packed_emb = r.read_i8_vec(packed_feat_stride * nnue_hidden)?;
        let mut emb_old = vec![0i8; feat_space * nnue_hidden];
        for i in 0..feat_space {
            let p_off = pack.expand_from_packed[i] as usize;
            let src = p_off * nnue_hidden;
            let dst = i * nnue_hidden;
            emb_old[dst..dst + nnue_hidden].copy_from_slice(&packed_emb[src..src + nnue_hidden]);
        }
        let st_bias = r.read_i16_vec(num_stages * nnue_hidden)?;
        let out_w = r.read_i16_vec(num_stages * nnue_hidden)?;
        let out_b = r.read_i16_vec(num_stages)?;
        let l2 = if nnue_l2 > 0 {
            let l2_w = r.read_i8_vec(num_stages * nnue_l2 * nnue_hidden)?;
            let l2_b = r.read_i16_vec(num_stages * nnue_l2)?;
            let l2_out_w = r.read_i16_vec(num_stages * nnue_l2)?;
            Some(NnueL2 {
                l2_dim: nnue_l2,
                l2_w,
                l2_b,
                l2_out_w,
            })
        } else {
            None
        };
        Some(NnueResidual::new_with_l2(
            nnue_hidden,
            num_stages,
            emb_old,
            st_bias,
            out_w,
            out_b,
            l2,
        ))
    } else {
        None
    };
    Ok(PatternEval::new_with_nnue(weights, mpc_table, nnue))
}

pub fn decode_resnet(bytes: &[u8]) -> Result<ResNetEval, FormatError> {
    let kind = peek_kind(bytes)?;
    if kind != KIND_RESNET_V1 {
        return Err(FormatError::UnexpectedKind {
            expected: KIND_RESNET_V1,
            actual: kind,
        });
    }
    let mut r = Reader::new(&bytes[8..]);
    let channels = r.read_u16()? as usize;
    let num_blocks = r.read_u16()? as usize;
    let se_channels = r.read_u16()? as usize;
    let _reserved = r.read_u16()?;

    let stem_w = r.read_f32_vec(channels * 3 * 9)?;
    let stem_b = r.read_f32_vec(channels)?;
    let mut blocks = Vec::with_capacity(num_blocks);
    for _ in 0..num_blocks {
        let conv1_w = r.read_f32_vec(channels * channels * 9)?;
        let conv1_b = r.read_f32_vec(channels)?;
        let conv2_w = r.read_f32_vec(channels * channels * 9)?;
        let conv2_b = r.read_f32_vec(channels)?;
        let se_fc1_w = r.read_f32_vec(se_channels * channels)?;
        let se_fc1_b = r.read_f32_vec(se_channels)?;
        let se_fc2_w = r.read_f32_vec(channels * se_channels)?;
        let se_fc2_b = r.read_f32_vec(channels)?;
        blocks.push(SeResBlock {
            conv1_w,
            conv1_b,
            conv2_w,
            conv2_b,
            se_fc1_w,
            se_fc1_b,
            se_fc2_w,
            se_fc2_b,
        });
    }
    let pol_conv_w = r.read_f32_vec(2 * channels)?;
    let pol_conv_b = r.read_f32_vec(2)?;
    let pol_fc_w = r.read_f32_vec(65 * 128)?;
    let pol_fc_b = r.read_f32_vec(65)?;
    let val_conv_w = r.read_f32_vec(channels)?;
    let val_conv_b = r.read_f32_vec(1)?;
    let val_fc1_w = r.read_f32_vec(64 * 64)?;
    let val_fc1_b = r.read_f32_vec(64)?;
    let val_fc2_w = r.read_f32_vec(64)?;
    let val_fc2_b = r.read_f32()?;

    Ok(ResNetEval {
        channels,
        se_channels,
        stem_w,
        stem_b,
        blocks,
        pol_conv_w,
        pol_conv_b,
        pol_fc_w,
        pol_fc_b,
        val_conv_w,
        val_conv_b,
        val_fc1_w,
        val_fc1_b,
        val_fc2_w,
        val_fc2_b,
    })
}
