//! NVRAM (32 KiB battery-backed save memory).

use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const NVRAM_SIZE: usize = 32 * 1024;

// 3DO DiscLabel / LinkedMemBlock constants (Portfolio OS filesystem format).
const DISC_LABEL_RECORD_TYPE: u8 = 1;
const VOLUME_SYNC_BYTE: u8 = b'Z'; // 0x5A
const VOLUME_SYNC_BYTE_LEN: usize = 5;
const VOLUME_STRUCTURE_LINKED_MEM: u8 = 2;
const FINGERPRINT_FREEBLOCK: u32 = 0x7AA5_65BD;
const FINGERPRINT_ANCHORBLOCK: u32 = 0x855A_02B6;
const NVRAM_VOLUME_UNIQUE_ID: u32 = u32::MAX; // -1i32
const NVRAM_ROOT_UNIQUE_ID: u32 = u32::MAX - 1; // -2i32

fn write_be_u32(buf: &mut [u8], offset: usize, value: u32) {
    if let Some(slot) = buf.get_mut(offset..offset + 4) {
        slot.copy_from_slice(&value.to_be_bytes());
    }
}

fn write_bytes(buf: &mut [u8], offset: usize, bytes: &[u8]) {
    let Some(dst) = buf.get_mut(offset..) else {
        return;
    };
    let n = bytes.len().min(dst.len());
    dst[..n].copy_from_slice(&bytes[..n]);
}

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
        let mut nvram = Self {
            data: vec![0; NVRAM_SIZE],
            path: None,
            dirty: false,
        };
        nvram.format();
        nvram
    }

    /// Load NVRAM from a file (32 KiB). A missing or short file is zero padded
    /// and an oversized file is truncated. At most [`NVRAM_SIZE`] bytes are
    /// read so a corrupt file cannot force an unbounded allocation.
    ///
    /// If the resulting image is not a valid 3DO NVRAM filesystem (e.g. missing
    /// or unformatted), it is formatted with a fresh DiscLabel so the OS can
    /// recognize the NVRAM device descriptor.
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
        let mut nvram = Self {
            data,
            path: Some(path),
            dirty: false,
        };
        nvram.format_if_uninitialized();
        Ok(nvram)
    }

    /// Returns true when the NVRAM begins with a valid 3DO DiscLabel.
    ///
    /// This matches the 3DO "format" tool's volume header check: record type 1,
    /// five 'Z' (0x5A) sync bytes, and linked-memory volume structure version 2.
    pub fn is_initialized(&self) -> bool {
        if self.data.len() < 132 {
            return false;
        }
        if self.data[0] != DISC_LABEL_RECORD_TYPE {
            return false;
        }
        if self.data[6] != VOLUME_STRUCTURE_LINKED_MEM {
            return false;
        }
        self.data[1..1 + VOLUME_SYNC_BYTE_LEN]
            .iter()
            .all(|&b| b == VOLUME_SYNC_BYTE)
    }

    /// Format the NVRAM as an empty 3DO linked-memory filesystem.
    ///
    /// Layout follows the 3DO Portfolio OS `format`/`lmadm` tools (DiscLabel +
    /// anchor LinkedMemBlock + free LinkedMemBlock). The formatted image is what
    /// a real 3DO uses for fresh/save-game NVRAM and is required for the OS to
    /// recognize the NVRAM device descriptor at 0x03140000.
    pub fn format(&mut self) {
        if self.data.len() != NVRAM_SIZE {
            self.data.resize(NVRAM_SIZE, 0);
        }
        self.data.fill(0);

        // DiscLabel (132 bytes)
        self.data[0] = DISC_LABEL_RECORD_TYPE;
        for b in &mut self.data[1..1 + VOLUME_SYNC_BYTE_LEN] {
            *b = VOLUME_SYNC_BYTE;
        }
        self.data[6] = VOLUME_STRUCTURE_LINKED_MEM;
        // dl_VolumeFlags = 0 (already zeroed)
        write_bytes(&mut self.data, 8, b"RePlay3DO formatted");
        write_bytes(&mut self.data, 40, b"nvram");
        write_be_u32(&mut self.data, 72, NVRAM_VOLUME_UNIQUE_ID);
        write_be_u32(&mut self.data, 76, 1); // dl_VolumeBlockSize
        write_be_u32(&mut self.data, 80, NVRAM_SIZE as u32); // dl_VolumeBlockCount
        write_be_u32(&mut self.data, 84, NVRAM_ROOT_UNIQUE_ID);
        write_be_u32(&mut self.data, 88, 0); // dl_RootDirectoryBlockCount
        write_be_u32(&mut self.data, 92, 1); // dl_RootDirectoryBlockSize
        write_be_u32(&mut self.data, 96, 0); // dl_RootDirectoryLastAvatarIndex
        write_be_u32(&mut self.data, 100, 132); // dl_RootDirectoryAvatarList[0] = sizeof(DiscLabel)

        // Anchor LinkedMemBlock at offset 132
        let anchor = 132usize;
        let free_off = anchor + 20usize;
        write_be_u32(&mut self.data, anchor, FINGERPRINT_ANCHORBLOCK);
        write_be_u32(&mut self.data, anchor + 4, free_off as u32); // flink -> free block
        write_be_u32(&mut self.data, anchor + 8, free_off as u32); // blink -> free block
        write_be_u32(&mut self.data, anchor + 12, 20); // blockcount
        write_be_u32(&mut self.data, anchor + 16, 20); // headerblockcount

        // Free LinkedMemBlock at offset 152
        let free = free_off;
        write_be_u32(&mut self.data, free, FINGERPRINT_FREEBLOCK);
        write_be_u32(&mut self.data, free + 4, anchor as u32); // flink -> label/anchor
        write_be_u32(&mut self.data, free + 8, anchor as u32); // blink -> label/anchor
        write_be_u32(&mut self.data, free + 12, (NVRAM_SIZE - anchor - 20) as u32);
        write_be_u32(&mut self.data, free + 16, 20);
        // Do not mark dirty: formatting is initialization, not a guest save.
    }

    /// Format only when the current contents are not a valid 3DO NVRAM image.
    pub fn format_if_uninitialized(&mut self) {
        if !self.is_initialized() {
            self.format();
        }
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
    fn new_is_formatted_full_image() {
        let nvram = Nvram::new();
        assert_eq!(nvram.data.len(), NVRAM_SIZE);
        assert!(nvram.is_initialized());
        assert!(!nvram.dirty);
        // DiscLabel magic the OS reads as an NVRAM device descriptor.
        assert_eq!(nvram.data[0], 1); // record type
        assert_eq!(&nvram.data[1..6], &[b'Z'; 5]); // sync bytes
        assert_eq!(nvram.data[6], 2); // linked-mem volume structure
        assert_eq!(&nvram.data[40..45], b"nvram");
    }

    #[test]
    fn missing_file_loads_as_formatted_image() {
        let dir = TempDir::new();
        let path = dir.path().join("absent.nvram");
        let nvram = Nvram::load(&path).unwrap();
        assert_eq!(nvram.data.len(), NVRAM_SIZE);
        assert!(nvram.is_initialized());
        assert!(!nvram.dirty);
        assert_eq!(nvram.path.as_deref(), Some(path.as_path()));
    }

    #[test]
    fn uninitialized_file_is_formatted() {
        let dir = TempDir::new();
        let path = dir.path().join("short.nvram");
        // A short/garbage file is not a valid 3DO NVRAM label.
        std::fs::write(&path, [1u8, 2, 3]).unwrap();
        let nvram = Nvram::load(&path).unwrap();
        assert_eq!(nvram.data.len(), NVRAM_SIZE);
        assert!(nvram.is_initialized());
        assert!(!nvram.dirty);
    }

    #[test]
    fn oversized_uninitialized_file_is_truncated_then_formatted() {
        let dir = TempDir::new();
        let path = dir.path().join("huge.nvram");
        let image: Vec<u8> = (0..NVRAM_SIZE + 4096).map(|i| (i % 251) as u8).collect();
        std::fs::write(&path, &image).unwrap();
        let nvram = Nvram::load(&path).unwrap();
        assert_eq!(nvram.data.len(), NVRAM_SIZE);
        assert!(nvram.is_initialized());
    }

    #[test]
    fn initialized_file_is_preserved() {
        let dir = TempDir::new();
        let path = dir.path().join("valid.nvram");
        let mut original = Nvram::new();
        // Simulate a saved game byte written by the OS.
        original.data[500] = 0xAB;
        std::fs::write(&path, &original.data).unwrap();
        let nvram = Nvram::load(&path).unwrap();
        assert!(nvram.is_initialized());
        assert_eq!(nvram.data[500], 0xAB);
        // Structural fields preserved.
        assert_eq!(nvram.data[0], 1);
        assert_eq!(&nvram.data[1..6], &[b'Z'; 5]);
        assert_eq!(nvram.data[6], 2);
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
