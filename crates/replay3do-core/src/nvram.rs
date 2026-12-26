//! NVRAM (32 KiB battery-backed save memory).

use std::io::{Read, Seek, SeekFrom, Write};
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
    /// Source file was larger than the 32 KiB device window when loaded
    /// (CR23-01). Only a save back to this same oversized source path preserves
    /// trailing bytes by writing in place without truncation.
    #[serde(skip, default)]
    source_oversized: bool,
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
            source_oversized: false,
        };
        nvram.format();
        nvram
    }

    /// Load NVRAM from a file (32 KiB). A missing or short file is zero padded
    /// and an oversized file is truncated to the 32 KiB device window. At most
    /// [`NVRAM_SIZE`] bytes are read so a corrupt file cannot force an
    /// unbounded allocation; bytes beyond the device window are not mapped
    /// into `data` (and are preserved on save by [`Self::save`]).
    ///
    /// Auto-formatting is limited to clearly-uninitialized images (CR22-01):
    /// (a) missing file, (b) empty file, (c) regular-size (32 KiB) all-zero
    /// image. Size anomalies are treated conservatively: short all-zero files
    /// and oversized all-zero files are *not* auto-formatted because their size
    /// is not a canonical blank 32 KiB image (they may be truncated/corrupt).
    /// Any image with content that fails identification is preserved
    /// byte-for-byte in the 32 KiB device window so a corrupt/partial save is
    /// never destroyed by load.
    pub fn load(path: impl AsRef<Path>) -> std::io::Result<Self> {
        let path = path.as_ref().to_path_buf();
        let mut data = Vec::with_capacity(NVRAM_SIZE);
        let mut source_len: Option<u64> = None;
        match std::fs::File::open(&path) {
            Ok(file) => {
                source_len = file.metadata().ok().map(|m| m.len());
                file.take(NVRAM_SIZE as u64).read_to_end(&mut data)?;
                if source_len.is_none() {
                    // Metadata unavailable: fall back to bytes read so an
                    // empty read is still treated as "empty file".
                    source_len = Some(data.len() as u64);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        let was_missing = source_len.is_none();
        let was_empty = source_len == Some(0);
        let was_regular_size = source_len == Some(NVRAM_SIZE as u64);
        let was_oversized = source_len.map_or(false, |n| n > NVRAM_SIZE as u64);
        data.resize(NVRAM_SIZE, 0);

        let mut nvram = Self {
            data,
            path: Some(path),
            dirty: false,
            source_oversized: was_oversized,
        };
        if !nvram.is_initialized() {
            let is_all_zero = nvram.data.iter().all(|&b| b == 0);
            let clearly_uninitialized =
                was_missing || was_empty || (was_regular_size && is_all_zero);
            if clearly_uninitialized {
                nvram.format();
            }
            // else: content image with invalid/partial header — preserve bytes
            // exactly (CR22-01/04). Do not destroy potentially real save data.
        }
        Ok(nvram)
    }

    /// Returns true when the NVRAM begins with a valid 3DO DiscLabel.
    ///
    /// This is the identification check (CR22-02): record type 1, five 'Z'
    /// (0x5A) sync bytes, and linked-memory volume structure version 2. It
    /// does not prove full structural integrity; see [`is_structurally_sane`].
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

    /// Light structural sanity check beyond DiscLabel identification (CR22-02).
    ///
    /// A false result means the image is suspicious (header may be valid but
    /// anchor/free block fingerprints or counts are inconsistent). Callers must
    /// preserve content rather than auto-formatting it.
    pub fn is_structurally_sane(&self) -> bool {
        if !self.is_initialized() || self.data.len() != NVRAM_SIZE {
            return false;
        }
        let anchor = 132usize;
        let read_u32 = |off: usize| -> u32 {
            let s = &self.data[off..off + 4];
            u32::from_be_bytes([s[0], s[1], s[2], s[3]])
        };
        if read_u32(anchor) != FINGERPRINT_ANCHORBLOCK {
            return false;
        }
        // anchor blockcount/headerblockcount are 20 in the canonical layout.
        if read_u32(anchor + 12) != 20 || read_u32(anchor + 16) != 20 {
            return false;
        }
        let free = anchor + 20;
        if read_u32(free) != FINGERPRINT_FREEBLOCK {
            return false;
        }
        // free block's forward/back links point at the label/anchor.
        if read_u32(free + 4) != anchor as u32 || read_u32(free + 8) != anchor as u32 {
            return false;
        }
        true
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

    /// Format only when the current contents are a clearly-uninitialized blank
    /// image (no DiscLabel identification and all-zero content). Content-bearing
    /// images that fail identification are preserved (CR22-01).
    /// Whether this image was loaded from an oversized (>32 KiB) source file
    /// (CR23-01). Used by machine savestate restore to carry the oversized
    /// association across a restore that preserves the NVRAM path.
    pub(crate) fn source_oversized(&self) -> bool {
        self.source_oversized
    }

    /// Restore the oversized-source association (see [`source_oversized`]).
    pub(crate) fn set_source_oversized(&mut self, oversized: bool) {
        self.source_oversized = oversized;
    }

    pub fn format_if_uninitialized(&mut self) {
        if !self.is_initialized() && self.data.iter().all(|&b| b == 0) {
            self.format();
        }
    }

    /// Persist the 32 KiB NVRAM device image.
    ///
    /// For a normal (non-oversized-source) save this writes a canonical 32 KiB
    /// file. When saving back to the same path that was loaded as an oversized
    /// source image, the 32 KiB device window is written in place without
    /// truncation so bytes beyond the device window are preserved (CR23-01):
    /// those tail bytes are outside the 3DO NVRAM device model and are never
    /// mapped into `data`, but truncating them on a guest-write save would
    /// silently destroy unrelated file content.
    pub fn save(&mut self, path: impl AsRef<Path>) -> std::io::Result<()> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        // Persist exactly one 32 KiB device image even if `data` was replaced
        // or deserialized with a different length.
        if self.data.len() != NVRAM_SIZE {
            self.data.resize(NVRAM_SIZE, 0);
        }
        // Compare oversized-source identity robustly: a save through a
        // relative/normalized/symlink alias to the same existing file must be
        // treated as the same destination (CR24-03). Lexical PathBuf equality
        // alone misses aliases and would truncate the oversized tail. Hard
        // links are not detected here (distinct directory entries with the
        // same inode are not claimed to be the same source).
        let same_oversized_source =
            self.source_oversized && Self::same_file_identity(self.path.as_deref(), path);
        if same_oversized_source {
            // Write the device window in place; keep any trailing bytes.
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(false)
                .open(path)?;
            file.seek(SeekFrom::Start(0))?;
            file.write_all(&self.data)?;
            file.flush()?;
        } else {
            // Canonical 32 KiB image.
            std::fs::write(path, &self.data)?;
        }
        self.path = Some(path.to_path_buf());
        self.dirty = false;
        // A save to a different path materializes a canonical 32 KiB image at
        // that path; the old oversized-source tail association no longer applies.
        if !same_oversized_source {
            self.source_oversized = false;
        }
        Ok(())
    }

    /// Returns true when two paths refer to the same existing file, accounting
    /// for relative/normalized forms and symlink aliases. Falls back to lexical
    /// equality only when canonicalization is unavailable (e.g. a path that
    /// does not exist yet), so a genuinely new destination stays canonical.
    fn same_file_identity(a: Option<&Path>, b: &Path) -> bool {
        match a {
            Some(a) => match (a.canonicalize(), b.canonicalize()) {
                (Ok(ca), Ok(cb)) => ca == cb,
                // Fall back to lexical equality for paths that cannot be
                // canonicalized (typically because they do not exist yet).
                _ => a == b,
            },
            None => false,
        }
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
    fn empty_file_loads_as_formatted_image() {
        let dir = TempDir::new();
        let path = dir.path().join("empty.nvram");
        std::fs::write(&path, []).unwrap();
        let nvram = Nvram::load(&path).unwrap();
        assert_eq!(nvram.data.len(), NVRAM_SIZE);
        assert!(nvram.is_initialized());
        assert!(!nvram.dirty);
    }

    #[test]
    fn regular_size_all_zero_loads_as_formatted_image() {
        let dir = TempDir::new();
        let path = dir.path().join("zero32k.nvram");
        std::fs::write(&path, vec![0u8; NVRAM_SIZE]).unwrap();
        let nvram = Nvram::load(&path).unwrap();
        assert!(nvram.is_initialized());
        assert!(!nvram.dirty);
        assert_eq!(nvram.data[0], 1);
        assert_eq!(&nvram.data[1..6], &[b'Z'; 5]);
    }

    #[test]
    fn short_content_image_is_preserved_not_formatted() {
        let dir = TempDir::new();
        let path = dir.path().join("short.nvram");
        // A short/garbage file has content bytes; CR22-01 must not destroy it.
        std::fs::write(&path, [1u8, 2, 3]).unwrap();
        let nvram = Nvram::load(&path).unwrap();
        assert_eq!(nvram.data.len(), NVRAM_SIZE);
        assert!(
            !nvram.is_initialized(),
            "content image must not be auto-formatted"
        );
        assert_eq!(&nvram.data[..3], &[1, 2, 3]);
        assert!(
            nvram.data[3..].iter().all(|&b| b == 0),
            "tail is zero-padded"
        );
        assert!(!nvram.dirty);
    }

    #[test]
    fn oversized_content_image_is_preserved_not_formatted() {
        let dir = TempDir::new();
        let path = dir.path().join("huge.nvram");
        let image: Vec<u8> = (0..NVRAM_SIZE + 4096).map(|i| (i % 251) as u8).collect();
        std::fs::write(&path, &image).unwrap();
        let nvram = Nvram::load(&path).unwrap();
        assert_eq!(nvram.data.len(), NVRAM_SIZE);
        assert!(
            !nvram.is_initialized(),
            "oversized content image must not be auto-formatted"
        );
        // First 32KiB preserved exactly (truncation of read, not formatting).
        assert_eq!(nvram.data.as_slice(), &image[..NVRAM_SIZE]);
        assert!(!nvram.dirty);
    }

    // CR23-01: oversized tail bytes are outside the 32KiB device window and are
    // not mapped into `data`, but a guest-write save must not silently destroy
    // them. The in-place save preserves trailing bytes.
    #[test]
    fn oversized_content_save_preserves_tail_bytes() {
        let dir = TempDir::new();
        let path = dir.path().join("huge-tail.nvram");
        let tail: Vec<u8> = (0..4096)
            .map(|i| (0xA0u8).wrapping_add((i % 31) as u8))
            .collect();
        let mut image: Vec<u8> = (0..NVRAM_SIZE).map(|i| (i % 251) as u8).collect();
        image.extend_from_slice(&tail);
        assert_eq!(image.len(), NVRAM_SIZE + tail.len());
        std::fs::write(&path, &image).unwrap();

        let mut nvram = Nvram::load(&path).unwrap();
        assert_eq!(
            nvram.data.as_slice(),
            &image[..NVRAM_SIZE],
            "device window preserved on load"
        );
        assert!(!nvram.dirty);

        // Guest-style write makes the image dirty, then save through the real
        // auto-persist path (save_if_dirty), as machine/libretro/cli use.
        nvram.write(20, 0x5C);
        assert!(nvram.dirty);
        nvram.save_if_dirty().unwrap();
        assert!(!nvram.dirty);

        let raw = std::fs::read(&path).unwrap();
        assert_eq!(
            raw.len(),
            NVRAM_SIZE + tail.len(),
            "tail bytes must survive a guest-write save"
        );
        assert_eq!(&raw[..20], &image[..20], "untouched device bytes preserved");
        assert_eq!(raw[20], 0x5C, "guest write persisted");
        assert_eq!(
            &raw[21..NVRAM_SIZE],
            &image[21..NVRAM_SIZE],
            "untouched device bytes preserved"
        );
        assert_eq!(
            &raw[NVRAM_SIZE..],
            tail.as_slice(),
            "tail bytes beyond device window preserved exactly"
        );

        // Reload: the 32KiB device window reflects the saved state.
        let reloaded = Nvram::load(&path).unwrap();
        assert_eq!(reloaded.data[20], 0x5C);
        assert_eq!(&reloaded.data[..20], &image[..20]);
        assert!(!reloaded.dirty);
    }

    // CR23-02 matrix: short all-zero is a size anomaly (not a canonical blank
    // 32KiB image). Preserve conservatively; do not auto-format.
    #[test]
    fn one_byte_zero_is_preserved_not_formatted() {
        let dir = TempDir::new();
        let path = dir.path().join("one-zero.nvram");
        std::fs::write(&path, [0u8]).unwrap();
        let nvram = Nvram::load(&path).unwrap();
        assert_eq!(nvram.data.len(), NVRAM_SIZE);
        assert!(
            !nvram.is_initialized(),
            "1-byte zero image must not be auto-formatted (size anomaly)"
        );
        assert!(nvram.data.iter().all(|&b| b == 0));
        assert!(!nvram.dirty);
    }

    // CR23-02 matrix: short all-zero (non-empty, non-regular-size) is preserved.
    #[test]
    fn short_all_zero_image_is_preserved_not_formatted() {
        let dir = TempDir::new();
        let path = dir.path().join("short-zero.nvram");
        std::fs::write(&path, vec![0u8; 128]).unwrap();
        let nvram = Nvram::load(&path).unwrap();
        assert_eq!(nvram.data.len(), NVRAM_SIZE);
        assert!(
            !nvram.is_initialized(),
            "short all-zero image must not be auto-formatted (size anomaly)"
        );
        assert!(nvram.data.iter().all(|&b| b == 0));
        assert!(!nvram.dirty);
    }

    // CR23-02 matrix: oversized all-zero is preserved (size anomaly; the
    // device-window bytes are zero but the source is not a canonical 32KiB
    // blank image).
    #[test]
    fn oversized_all_zero_image_is_preserved_not_formatted() {
        let dir = TempDir::new();
        let path = dir.path().join("huge-zero.nvram");
        std::fs::write(&path, vec![0u8; NVRAM_SIZE + 512]).unwrap();
        let nvram = Nvram::load(&path).unwrap();
        assert_eq!(nvram.data.len(), NVRAM_SIZE);
        assert!(
            !nvram.is_initialized(),
            "oversized all-zero image must not be auto-formatted (size anomaly)"
        );
        assert!(nvram.data.iter().all(|&b| b == 0));
        assert!(!nvram.dirty);
    }

    #[test]
    fn partial_header_corruption_is_preserved() {
        let dir = TempDir::new();
        let path = dir.path().join("partial.nvram");
        let mut image = vec![0u8; NVRAM_SIZE];
        // Some DiscLabel magic present but structure is invalid (wrong sync bytes).
        image[0] = 1; // record type matches
        image[1] = b'Z';
        image[2] = b'X'; // broken sync byte
        image[6] = 2; // volume structure matches
        image[500] = 0xCC; // payload content
        std::fs::write(&path, &image).unwrap();
        let nvram = Nvram::load(&path).unwrap();
        assert!(!nvram.is_initialized());
        assert_eq!(
            nvram.data.as_slice(),
            image.as_slice(),
            "bytes preserved exactly"
        );
    }

    #[test]
    fn header_valid_but_structurally_dubious_is_preserved() {
        let dir = TempDir::new();
        let path = dir.path().join("dubious.nvram");
        let mut image = vec![0u8; NVRAM_SIZE];
        // Valid DiscLabel identification...
        image[0] = 1;
        for b in &mut image[1..6] {
            *b = b'Z';
        }
        image[6] = 2;
        // ...but anchor fingerprint/block counts are wrong (structurally dubious).
        image[132] = 0xDE;
        image[133] = 0xAD;
        image[200] = 0x5A; // payload
        std::fs::write(&path, &image).unwrap();
        let nvram = Nvram::load(&path).unwrap();
        assert!(nvram.is_initialized(), "identification passes");
        assert!(!nvram.is_structurally_sane(), "structure is dubious");
        assert_eq!(nvram.data[200], 0x5A, "content preserved");
        assert_eq!(nvram.data[132], 0xDE);
    }

    #[test]
    fn preserved_content_image_reload_persists_guest_write() {
        let dir = TempDir::new();
        let path = dir.path().join("persist.nvram");
        // Start from a content-bearing invalid image (would have been destroyed before CR22-01).
        let mut image = vec![0u8; NVRAM_SIZE];
        image[10] = 0xAA;
        image[11] = 0xBB;
        std::fs::write(&path, &image).unwrap();

        let mut nvram = Nvram::load(&path).unwrap();
        assert!(!nvram.is_initialized());
        assert_eq!(nvram.data[10], 0xAA);

        // Guest-style write to one cell then save.
        nvram.write(20, 0x5C);
        nvram.save_if_dirty().unwrap();

        let reloaded = Nvram::load(&path).unwrap();
        assert_eq!(reloaded.data[10], 0xAA, "pre-existing byte preserved");
        assert_eq!(reloaded.data[11], 0xBB, "pre-existing byte preserved");
        assert_eq!(reloaded.data[20], 0x5C, "guest write persisted");
        assert!(!reloaded.dirty);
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
            source_oversized: false,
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

    #[cfg(unix)]
    #[test]
    fn load_io_failure_leaves_original_bytes_untouched() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new();
        let path = dir.path().join("protected.nvram");
        let original: Vec<u8> = (0..NVRAM_SIZE).map(|i| (i % 251) as u8).collect();
        std::fs::write(&path, &original).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
        let result = Nvram::load(&path);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(result.is_err(), "unreadable image must fail the load");
        assert_eq!(
            std::fs::read(&path).unwrap().as_slice(),
            original.as_slice(),
            "failed load must not overwrite/alter the original file"
        );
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

    // CR24-03: saving through a relative/normalized alias to the same oversized
    // source must preserve tail bytes (not truncate to canonical 32 KiB).
    #[test]
    fn oversized_save_through_normalized_alias_preserves_tail() {
        let dir = TempDir::new();
        let path = dir.path().join("huge.nvram");
        let tail: Vec<u8> = (0..4096)
            .map(|i| (0xA0u8).wrapping_add((i % 31) as u8))
            .collect();
        let mut image: Vec<u8> = (0..NVRAM_SIZE).map(|i| (i % 251) as u8).collect();
        image.extend_from_slice(&tail);
        assert_eq!(image.len(), NVRAM_SIZE + tail.len());
        std::fs::write(&path, &image).unwrap();

        let mut nvram = Nvram::load(&path).unwrap();
        assert!(nvram.source_oversized());
        nvram.write(20, 0x5C);
        assert!(nvram.dirty);

        // A normalized alias that is lexically distinct but resolves to the
        // same existing file.
        std::fs::create_dir_all(dir.path().join("sub")).unwrap();
        let alias = dir.path().join("sub").join("..").join("huge.nvram");
        assert_ne!(alias, path);
        nvram.save(&alias).unwrap();
        assert!(!nvram.dirty);
        assert!(nvram.source_oversized());

        let raw = std::fs::read(&path).unwrap();
        assert_eq!(raw.len(), NVRAM_SIZE + tail.len());
        assert_eq!(raw[20], 0x5C);
        assert_eq!(&raw[NVRAM_SIZE..], tail.as_slice());
    }

    #[cfg(unix)]
    #[test]
    fn oversized_save_through_symlink_alias_preserves_tail() {
        let dir = TempDir::new();
        let path = dir.path().join("huge.nvram");
        let tail: Vec<u8> = (0..4096)
            .map(|i| (0xA0u8).wrapping_add((i % 31) as u8))
            .collect();
        let mut image: Vec<u8> = (0..NVRAM_SIZE).map(|i| (i % 251) as u8).collect();
        image.extend_from_slice(&tail);
        std::fs::write(&path, &image).unwrap();

        let mut nvram = Nvram::load(&path).unwrap();
        nvram.write(20, 0x5C);

        let link = dir.path().join("alias.nvram");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        nvram.save(&link).unwrap();

        let raw = std::fs::read(&path).unwrap();
        assert_eq!(raw.len(), NVRAM_SIZE + tail.len());
        assert_eq!(raw[20], 0x5C);
        assert_eq!(&raw[NVRAM_SIZE..], tail.as_slice());
        assert!(nvram.source_oversized());
    }

    // CR24-03: a genuinely different destination must remain canonical 32 KiB.
    #[test]
    fn oversized_save_to_distinct_path_is_canonical() {
        let dir = TempDir::new();
        let path = dir.path().join("huge.nvram");
        let tail: Vec<u8> = (0..4096)
            .map(|i| (0xA0u8).wrapping_add((i % 31) as u8))
            .collect();
        let mut image: Vec<u8> = (0..NVRAM_SIZE).map(|i| (i % 251) as u8).collect();
        image.extend_from_slice(&tail);
        std::fs::write(&path, &image).unwrap();

        let mut nvram = Nvram::load(&path).unwrap();
        nvram.write(20, 0x5C);

        let other = dir.path().join("other.nvram");
        nvram.save(&other).unwrap();
        let raw = std::fs::read(&other).unwrap();
        assert_eq!(
            raw.len(),
            NVRAM_SIZE,
            "distinct destination stays canonical"
        );
        assert_eq!(raw[20], 0x5C);
        assert!(!nvram.source_oversized());

        // Original oversized source is untouched (still has tail).
        let orig = std::fs::read(&path).unwrap();
        assert_eq!(orig.len(), NVRAM_SIZE + tail.len());
    }

    // CR24-03: a failed save must leave dirty state set and the oversized
    // association available for retry.
    #[test]
    fn failed_save_leaves_dirty_and_oversized_for_retry() {
        let dir = TempDir::new();
        let path = dir.path().join("huge.nvram");
        let mut image: Vec<u8> = (0..NVRAM_SIZE).map(|i| (i % 251) as u8).collect();
        image.extend(vec![0xABu8; 128]);
        std::fs::write(&path, &image).unwrap();

        let mut nvram = Nvram::load(&path).unwrap();
        assert!(nvram.source_oversized());
        nvram.write(5, 0x99);
        assert!(nvram.dirty);

        let blocker = dir.path().join("blocker");
        std::fs::write(&blocker, b"x").unwrap();
        let bad = blocker.join("child.nvram");
        let res = nvram.save(&bad);
        assert!(res.is_err(), "save to invalid parent must fail");
        assert!(nvram.dirty, "dirty must remain set after failed save");
        assert!(
            nvram.source_oversized(),
            "oversized association must remain available for retry"
        );

        // Retry through the original oversized source succeeds and preserves tail.
        nvram.save(&path).unwrap();
        assert!(!nvram.dirty);
        assert!(nvram.source_oversized());
        let raw = std::fs::read(&path).unwrap();
        assert_eq!(raw.len(), NVRAM_SIZE + 128);
        assert_eq!(raw[5], 0x99);
    }
}
