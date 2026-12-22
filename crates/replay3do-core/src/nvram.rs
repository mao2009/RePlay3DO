//! NVRAM (32 KiB battery-backed save memory).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const NVRAM_SIZE: usize = 32 * 1024;

/// 3DO NVRAM contents and optional backing file.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Nvram {
    pub data: Vec<u8>,
    #[serde(skip)]
    pub path: Option<PathBuf>,
    pub dirty: bool,
}

impl Default for Nvram {
    fn default() -> Self {
        Self::new()
    }
}

impl Nvram {
    pub fn new() -> Self {
        Self {
            data: vec![0; NVRAM_SIZE],
            path: None,
            dirty: false,
        }
    }

    /// Load NVRAM from a file (32 KiB). A missing or short file is zero padded.
    pub fn load(path: impl AsRef<Path>) -> std::io::Result<Self> {
        let path = path.as_ref().to_path_buf();
        let mut data = match std::fs::read(&path) {
            Ok(d) => d,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(e),
        };
        data.resize(NVRAM_SIZE, 0);
        Ok(Self {
            data,
            path: Some(path),
            dirty: false,
        })
    }

    pub fn save(&mut self, path: impl AsRef<Path>) -> std::io::Result<()> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        std::fs::write(path, &self.data)?;
        self.path = Some(path.to_path_buf());
        self.dirty = false;
        Ok(())
    }

    pub fn save_if_dirty(&mut self) -> std::io::Result<()> {
        if self.dirty {
            if let Some(p) = self.path.clone() {
                self.save(p)?;
            }
        }
        Ok(())
    }

    pub fn read(&self, index: usize) -> u8 {
        self.data[index % NVRAM_SIZE]
    }

    pub fn write(&mut self, index: usize, value: u8) {
        self.data[index % NVRAM_SIZE] = value;
        self.dirty = true;
    }

    /// Fill with a constant (used by tests and factory reset).
    pub fn fill(&mut self, value: u8) {
        self.data.fill(value);
        self.dirty = true;
    }
}
