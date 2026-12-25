//! BIOS loading and identification.
//!
//! The 3DO BIOS is copyrighted and is never bundled. The user supplies it.
//! Identification is by size and checksum only; no BIOS bytes are embedded.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Known 3DO BIOS image sizes in bytes.
pub const BIOS_SIZES: [usize; 4] = [128 * 1024, 512 * 1024, 1024 * 1024, 2 * 1024 * 1024];

/// Where the BIOS came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BiosSource {
    /// No BIOS provided (boot verification is blocked).
    Absent,
    /// A file supplied by the user.
    UserProvided,
}

/// A loaded BIOS image.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BiosImage {
    pub data: Vec<u8>,
    pub source: BiosSource,
    pub path: Option<PathBuf>,
    pub size: usize,
    pub crc32: u32,
}

impl BiosImage {
    /// An absent BIOS: zero-filled 2 MiB window, clearly flagged.
    pub fn absent() -> Self {
        Self {
            data: vec![0; 2 * 1024 * 1024],
            source: BiosSource::Absent,
            path: None,
            size: 0,
            crc32: 0,
        }
    }

    pub fn present(&self) -> bool {
        self.source != BiosSource::Absent
    }

    /// Load and validate a BIOS image. Only the size is validated; a correct
    /// checksum cannot be checked without shipping copyrighted data.
    pub fn load(path: impl AsRef<Path>) -> std::io::Result<Self> {
        let path = path.as_ref().to_path_buf();
        let data = std::fs::read(&path)?;
        let size = data.len();
        if !BIOS_SIZES.contains(&size) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("unsupported BIOS size {size} bytes (expected one of {BIOS_SIZES:?})"),
            ));
        }
        let crc32 = crc32fast::hash(&data);
        Ok(Self {
            data,
            source: BiosSource::UserProvided,
            path: Some(path),
            size,
            crc32,
        })
    }

    pub fn describe(&self) -> String {
        match self.source {
            BiosSource::Absent => "BIOS: absent (boot verification BLOCKED_ENVIRONMENT)".into(),
            BiosSource::UserProvided => format!(
                "BIOS: {} bytes, crc32 {:08x}, {}",
                self.size,
                self.crc32,
                self.path
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default()
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn direct_128k_load_succeeds_and_preserves_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bios_128k.bin");
        // Synthetic, non-trivial payload: distinct per-byte pattern.
        let data: Vec<u8> = (0..128 * 1024)
            .map(|i| (i as u8).wrapping_mul(37).wrapping_add(13))
            .collect();
        fs::write(&path, &data).unwrap();
        let image = BiosImage::load(&path).unwrap();
        assert_eq!(image.size, 128 * 1024);
        assert_eq!(image.data, data);
        assert_eq!(image.crc32, crc32fast::hash(&data));
        assert!(image.present());
        assert_eq!(image.path.as_ref(), Some(&path));
    }

    #[test]
    fn all_accepted_sizes_load() {
        let dir = tempfile::tempdir().unwrap();
        for &size in &BIOS_SIZES {
            let path = dir.path().join(format!("bios_{size}.bin"));
            let data = vec![0xABu8; size];
            fs::write(&path, &data).unwrap();
            let image = BiosImage::load(&path).unwrap();
            assert_eq!(image.size, size);
            assert_eq!(image.data.len(), size);
        }
    }

    #[test]
    fn rejected_size_errors() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bad.bin");
        fs::write(&path, vec![0u8; 1024]).unwrap();
        assert!(BiosImage::load(&path).is_err());
    }
}
