//! NVRAM (32 KiB battery-backed save memory).

use std::io::Read;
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
    /// Check the invariants a decoded save state must satisfy.
    pub fn validate_state(&self) -> Result<(), String> {
        if self.data.len() != NVRAM_SIZE {
            return Err(format!(
                "data has {} bytes, expected {NVRAM_SIZE}",
                self.data.len()
            ));
        }
        Ok(())
    }

    pub fn new() -> Self {
        Self {
            data: vec![0; NVRAM_SIZE],
            path: None,
            dirty: false,
        }
    }

    /// Load NVRAM from a file (32 KiB). A missing or short file is zero padded
    /// and an oversized file is truncated. At most [`NVRAM_SIZE`] bytes are
    /// read so a corrupt file cannot force an unbounded allocation.
    pub fn load(path: impl AsRef<Path>) -> std::io::Result<Self> {
        let path = path.as_ref().to_path_buf();
        let mut data = Vec::with_capacity(NVRAM_SIZE);
        match std::fs::File::open(&path) {
            Ok(file) => {
                file.take(NVRAM_SIZE as u64).read_to_end(&mut data)?;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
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
        // Persist exactly one 32 KiB image even if `data` was replaced or
        // deserialized with a different length.
        if self.data.len() != NVRAM_SIZE {
            self.data.resize(NVRAM_SIZE, 0);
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
        // The address wraps inside the NVRAM window; a short backing vector
        // (e.g. a hand-built or deserialized value) reads as zero instead of
        // panicking.
        self.data.get(index % NVRAM_SIZE).copied().unwrap_or(0)
    }

    pub fn write(&mut self, index: usize, value: u8) {
        let index = index % NVRAM_SIZE;
        if self.data.len() != NVRAM_SIZE {
            self.data.resize(NVRAM_SIZE, 0);
        }
        self.data[index] = value;
        self.dirty = true;
    }

    /// Fill with a constant (used by tests and factory reset).
    pub fn fill(&mut self, value: u8) {
        self.data.fill(value);
        self.dirty = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir()
                .join(format!("replay3do-nvram-{}-{nanos}", std::process::id()));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn new_is_one_full_image() {
        let nvram = Nvram::new();
        assert_eq!(nvram.data.len(), NVRAM_SIZE);
        assert!(nvram.data.iter().all(|&b| b == 0));
        assert!(!nvram.dirty);
    }

    #[test]
    fn missing_file_loads_as_zeroed_image() {
        let dir = TempDir::new();
        let path = dir.path().join("absent.nvram");
        let nvram = Nvram::load(&path).unwrap();
        assert_eq!(nvram.data.len(), NVRAM_SIZE);
        assert!(nvram.data.iter().all(|&b| b == 0));
        assert_eq!(nvram.path.as_deref(), Some(path.as_path()));
    }

    #[test]
    fn short_file_is_zero_padded() {
        let dir = TempDir::new();
        let path = dir.path().join("short.nvram");
        std::fs::write(&path, [1u8, 2, 3]).unwrap();
        let nvram = Nvram::load(&path).unwrap();
        assert_eq!(nvram.data.len(), NVRAM_SIZE);
        assert_eq!(&nvram.data[..3], &[1, 2, 3]);
        assert!(nvram.data[3..].iter().all(|&b| b == 0));
    }

    #[test]
    fn oversized_file_is_truncated_to_the_nvram_window() {
        let dir = TempDir::new();
        let path = dir.path().join("huge.nvram");
        let image: Vec<u8> = (0..NVRAM_SIZE + 4096).map(|i| (i % 251) as u8).collect();
        std::fs::write(&path, &image).unwrap();
        let nvram = Nvram::load(&path).unwrap();
        assert_eq!(nvram.data.len(), NVRAM_SIZE);
        assert_eq!(nvram.data, image[..NVRAM_SIZE]);
    }

    #[test]
    fn index_wraps_and_writes_mark_dirty() {
        let mut nvram = Nvram::new();
        nvram.write(NVRAM_SIZE + 5, 0xAB);
        assert_eq!(nvram.read(5), 0xAB);
        assert_eq!(nvram.read(NVRAM_SIZE + 5), 0xAB);
        assert!(nvram.dirty);
    }

    #[test]
    fn short_backing_data_never_panics() {
        let mut nvram = Nvram {
            data: vec![1, 2],
            path: None,
            dirty: false,
        };
        assert_eq!(nvram.read(0), 1);
        assert_eq!(nvram.read(7), 0);
        nvram.write(7, 9);
        assert_eq!(nvram.data.len(), NVRAM_SIZE);
        assert_eq!(nvram.read(7), 9);
    }

    #[test]
    fn save_always_writes_one_full_image() {
        let dir = TempDir::new();
        let path = dir.path().join("out.nvram");
        let mut nvram = Nvram::new();
        nvram.data = vec![7; 100];
        nvram.save(&path).unwrap();
        let saved = std::fs::read(&path).unwrap();
        assert_eq!(saved.len(), NVRAM_SIZE);
        assert_eq!(&saved[..100], &[7u8; 100]);
        assert!(saved[100..].iter().all(|&b| b == 0));
    }

    #[test]
    fn save_if_dirty_only_writes_when_dirty() {
        let dir = TempDir::new();
        let path = dir.path().join("dirty.nvram");
        let mut nvram = Nvram::load(&path).unwrap();
        nvram.save_if_dirty().unwrap();
        assert!(!path.exists(), "clean NVRAM must not be written");
        nvram.write(0, 0x42);
        nvram.save_if_dirty().unwrap();
        assert_eq!(std::fs::read(&path).unwrap()[0], 0x42);
        assert!(!nvram.dirty);
    }
}
