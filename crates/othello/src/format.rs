use crate::pattern::{MpcEntry, PatternEval, TOTAL_PATTERN_WEIGHTS};
use crate::resnet::{ResNetEval, SeResBlock};

/// Normative binary weights contract (`weights.bin`).
///
/// Header (8 bytes, little-endian):
/// - `magic`: `[u8; 4] = *b"AOTH"`
/// - `version`: `u16 = 1`
/// - `kind`: `u16` (`1 = PatternV1`, `2 = ResNetV1`)
pub const MAGIC: &[u8; 4] = b"AOTH";
pub const FORMAT_VERSION: u16 = 1;
pub const KIND_PATTERN_V1: u16 = 1;
pub const KIND_RESNET_V1: u16 = 2;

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
    let mut out = Vec::with_capacity(16 + eval.weights.len() * 2 + eval.mpc_table.len() * 16);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
    out.extend_from_slice(&KIND_PATTERN_V1.to_le_bytes());
    out.extend_from_slice(&(eval.weights.len() as u32).to_le_bytes());
    out.extend_from_slice(&(eval.mpc_table.len() as u32).to_le_bytes());
    for &w in &eval.weights {
        out.extend_from_slice(&w.to_le_bytes());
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
    out
}

pub fn decode_pattern(bytes: &[u8]) -> Result<PatternEval, FormatError> {
    let kind = peek_kind(bytes)?;
    if kind != KIND_PATTERN_V1 {
        return Err(FormatError::UnexpectedKind {
            expected: KIND_PATTERN_V1,
            actual: kind,
        });
    }
    let mut r = Reader::new(&bytes[8..]);
    let w_len = r.read_u32()? as usize;
    let mpc_len = r.read_u32()? as usize;
    if w_len != TOTAL_PATTERN_WEIGHTS {
        return Err(FormatError::Truncated);
    }
    let weights = r.read_i16_vec(w_len)?;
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
    Ok(PatternEval::new(weights, mpc_table))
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
