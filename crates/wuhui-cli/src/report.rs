//! An experiment is an ordered stream. The header fixes the inputs and
//! executable, a final summary distinguishes a completed run from a partial one.
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

pub fn digest(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

pub fn build() -> Result<Value, String> {
    let path = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe = fs::read(&path).map_err(|e| format!("read executable: {e}"))?;
    Ok(json!({
        "version":env!("CARGO_PKG_VERSION"),
        "binary_sha256":digest(&exe),
        "weights_sha256":digest(wuhui::model::EMBEDDED),
        "arch":std::env::consts::ARCH,
        "os":std::env::consts::OS
    }))
}

/// Inputs, previous runs and recordings must survive a mistyped output path.
pub fn create(path: &Path) -> Result<File, String> {
    File::create_new(path).map_err(|e| format!("create {}: {e}", path.display()))
}

pub struct Report(Option<File>);

impl Report {
    pub fn open(path: Option<&Path>) -> Result<Self, String> {
        path.map(create).transpose().map(Self)
    }

    pub fn row(&mut self, row: impl FnOnce() -> Value) -> Result<(), String> {
        if let Some(file) = &mut self.0 {
            writeln!(file, "{}", row()).map_err(|e| format!("write report: {e}"))?;
        }
        Ok(())
    }
}
