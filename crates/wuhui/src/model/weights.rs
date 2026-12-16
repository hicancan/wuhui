//! The model file `weights/model.bin` contains the D4-reduced parameters in
//! the kernel's own feature order. The shape (stages, features, hidden width) is fixed by the
//! code; the file carries only data. Little-endian layout:
//!
//! - `b"WHMW"`, `u16` version `1`, `u16` number of Multi-ProbCut entries
//! - `lin: [i16; STAGES * PACKED_STRIDE]`: per stage, the reduced pattern classes, 32 + 32
//!   mobility bins and the bias (centi-discs)
//! - `emb: [i8; (PACKED_STRIDE - 1) * HIDDEN]` (`ACT_SCALE`): one residual embedding row per
//!   class and bin
//! - `st_bias: [i16; STAGES * HIDDEN]` (`ACT_SCALE`), `out_w: [i16; STAGES * HIDDEN]`
//!   (`OUT_SCALE`), `out_b: [i16; STAGES]` (centi-discs)
//! - per Multi-ProbCut entry: `u8` stage, `u8` depth, `u8` shallow depth, `f32` a, b, sigma

use crate::model::features::PACKED_STRIDE;
use crate::model::{HIDDEN, MPC_DEPTHS, MpcEntry, STAGES};

const MAGIC: &[u8; 4] = b"WHMW";
const VERSION: u16 = 1;
const MPC_ENTRY_BYTES: usize = 15;

/// Native hosts carry the model in their executable. The web host loads it separately.
#[cfg(any(not(target_arch = "wasm32"), test))]
pub const EMBEDDED: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../weights/model.bin"
));

/// The model's parameters as the file stores them (and the trainer optimizes them).
pub struct Weights {
    pub lin: Vec<i16>,
    pub emb: Vec<i8>,
    pub st_bias: Vec<i16>,
    pub out_w: Vec<i16>,
    pub out_b: Vec<i16>,
    /// `(stage, depth, regression)`.
    pub mpc: Vec<(u8, u8, MpcEntry)>,
}

fn file_len(mpc_len: usize) -> usize {
    Weights::HEADER_BYTES
        + 2 * STAGES * PACKED_STRIDE
        + (PACKED_STRIDE - 1) * HIDDEN
        + 2 * (2 * STAGES * HIDDEN + STAGES)
        + mpc_len * MPC_ENTRY_BYTES
}

fn take<'a>(rest: &mut &'a [u8], n: usize) -> &'a [u8] {
    let (head, tail) = rest.split_at(n);
    *rest = tail;
    head
}

fn take_i16(rest: &mut &[u8], n: usize) -> Vec<i16> {
    take(rest, 2 * n)
        .chunks_exact(2)
        .map(|c| i16::from_le_bytes([c[0], c[1]]))
        .collect()
}

impl Weights {
    pub const HEADER_BYTES: usize = MAGIC.len() + 2 * size_of::<u16>();

    pub fn read(bytes: &[u8]) -> Result<Self, &'static str> {
        if bytes.len() < Self::HEADER_BYTES
            || &bytes[..4] != MAGIC
            || bytes[4..6] != VERSION.to_le_bytes()
        {
            return Err("not a WHMW version 1 model file");
        }
        let mpc_len = u16::from_le_bytes([bytes[6], bytes[7]]) as usize;
        if bytes.len() != file_len(mpc_len) {
            return Err("model file length does not match its shape");
        }
        let mut rest = &bytes[Self::HEADER_BYTES..];
        let lin = take_i16(&mut rest, STAGES * PACKED_STRIDE);
        let emb = take(&mut rest, (PACKED_STRIDE - 1) * HIDDEN)
            .iter()
            .map(|&b| b as i8)
            .collect();
        let st_bias = take_i16(&mut rest, STAGES * HIDDEN);
        let out_w = take_i16(&mut rest, STAGES * HIDDEN);
        let out_b = take_i16(&mut rest, STAGES);
        let f32_at = |c: &[u8], at: usize| f32::from_le_bytes(c[at..at + 4].try_into().unwrap());
        let mpc = take(&mut rest, mpc_len * MPC_ENTRY_BYTES)
            .chunks_exact(MPC_ENTRY_BYTES)
            .map(|c| {
                let e = MpcEntry {
                    shallow_depth: c[2],
                    a: f32_at(c, 3),
                    b: f32_at(c, 7),
                    sigma: f32_at(c, 11),
                };
                (c[0], c[1], e)
            })
            .collect();
        let weights = Self {
            lin,
            emb,
            st_bias,
            out_w,
            out_b,
            mpc,
        };
        weights.validate()?;
        Ok(weights)
    }

    fn validate(&self) -> Result<(), &'static str> {
        if self.lin.len() != STAGES * PACKED_STRIDE
            || self.emb.len() != (PACKED_STRIDE - 1) * HIDDEN
            || self.st_bias.len() != STAGES * HIDDEN
            || self.out_w.len() != STAGES * HIDDEN
            || self.out_b.len() != STAGES
        {
            return Err("parameter count does not match the model shape");
        }
        let mut seen = [[false; MPC_DEPTHS.end]; STAGES];
        for &(stage, depth, e) in &self.mpc {
            if stage as usize >= STAGES
                || !MPC_DEPTHS.contains(&(depth as usize))
                || e.shallow_depth >= depth
                || (depth - e.shallow_depth) % 2 != 0
                || !e.a.is_finite()
                || !e.b.is_finite()
                || !e.sigma.is_finite()
                || e.a <= 0.2
                || e.sigma <= 1.0
            {
                return Err("invalid Multi-ProbCut regression");
            }
            if std::mem::replace(&mut seen[stage as usize][depth as usize], true) {
                return Err("duplicate Multi-ProbCut regression");
            }
        }
        Ok(())
    }

    pub fn write(&self) -> Result<Vec<u8>, &'static str> {
        self.validate()?;
        let mpc_len = self.mpc.len() as u16;
        let mut out = Vec::with_capacity(file_len(self.mpc.len()));
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&VERSION.to_le_bytes());
        out.extend_from_slice(&mpc_len.to_le_bytes());
        for v in &self.lin {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend(self.emb.iter().map(|&v| v as u8));
        for v in self.st_bias.iter().chain(&self.out_w).chain(&self.out_b) {
            out.extend_from_slice(&v.to_le_bytes());
        }
        for &(stage, depth, e) in &self.mpc {
            out.extend_from_slice(&[stage, depth, e.shallow_depth]);
            for x in [e.a, e.b, e.sigma] {
                out.extend_from_slice(&x.to_le_bytes());
            }
        }
        Ok(out)
    }

    /// Every parameter zero: the model that knows nothing.
    #[cfg(test)]
    pub(crate) fn zero() -> Self {
        Self {
            lin: vec![0; STAGES * PACKED_STRIDE],
            emb: vec![0; (PACKED_STRIDE - 1) * HIDDEN],
            st_bias: vec![0; STAGES * HIDDEN],
            out_w: vec![0; STAGES * HIDDEN],
            out_b: vec![0; STAGES],
            mpc: vec![],
        }
    }

    /// Uniformly random parameters in ranges that keep the residual accumulator from overflowing.
    #[cfg(test)]
    pub(crate) fn random(seed: u64) -> Self {
        use rand::{Rng, SeedableRng};
        let mut rng = rand::rngs::StdRng::seed_from_u64(seed);
        let mut v16 = |n: usize, r: i16| (0..n).map(|_| rng.gen_range(-r..=r)).collect::<Vec<_>>();
        let lin = v16(STAGES * PACKED_STRIDE, 60);
        let st_bias = v16(STAGES * HIDDEN, 300);
        let out_w = v16(STAGES * HIDDEN, 4000);
        let out_b = v16(STAGES, 100);
        let emb = (0..(PACKED_STRIDE - 1) * HIDDEN)
            .map(|_| rng.gen_range(-80..=80))
            .collect();
        Self {
            lin,
            emb,
            st_bias,
            out_w,
            out_b,
            mpc: vec![],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_model_reads_and_writes_back_byte_identical() {
        let w = Weights::read(EMBEDDED).expect("weights/model.bin");
        assert!(!w.mpc.is_empty());
        assert!(w.write().unwrap() == EMBEDDED);
    }

    #[test]
    fn reject_ambiguous_or_non_decreasing_probes() {
        let mut w = Weights::read(EMBEDDED).unwrap();
        w.mpc.push(w.mpc[0]);
        assert!(w.write().is_err());
        w.mpc.pop();
        let (st, d, e) = w.mpc[0];
        for bad in [
            MpcEntry {
                shallow_depth: d,
                ..e
            },
            MpcEntry {
                shallow_depth: 1,
                ..e
            },
            MpcEntry {
                sigma: f32::NAN,
                ..e
            },
            MpcEntry { a: 0.0, ..e },
        ] {
            w.mpc[0] = (st, d, bad);
            assert!(w.write().is_err());
        }
        let mut bytes = EMBEDDED.to_vec();
        let tail = bytes.len() - MPC_ENTRY_BYTES;
        bytes[tail + 2] = bytes[tail + 1];
        assert!(Weights::read(&bytes).is_err());
    }
}
