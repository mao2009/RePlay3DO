//! Optical media abstraction for RePlay3DO.
//!
//! Supports CUE/BIN, ISO, M3U playlists and ZMD archives, with an optional
//! CHD backend. The crate is deliberately independent from the emulation
//! core so that media handling can be unit tested on its own.
//!
//! Nothing in this crate bundles copyrighted disc data. Disc images must be
//! supplied by the user.

#[cfg(feature = "chd")]
pub mod chd;
pub mod cue;
pub mod iso;
pub mod m3u;
pub mod swap;

pub use m3u::Playlist;
pub use swap::{MediaManager, ResetAction, SwapPolicy, SwapReport};
pub mod zmd;

use std::fmt;
use std::path::{Path, PathBuf};

/// Size of a raw (2352 byte) CD sector.
pub const RAW_SECTOR_SIZE: usize = 2352;
/// Size of a Mode 1 user-data sector.
pub const MODE1_SECTOR_SIZE: usize = 2048;
/// Size of a Mode 2 user-data sector (form 1 payload size).
pub const MODE2_SECTOR_SIZE: usize = 2048;

/// Errors produced by the media layer.
#[derive(Debug, thiserror::Error)]
pub enum MediaError {
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("unsupported media: {0}")]
    Unsupported(String),
    #[error("malformed media: {0}")]
    Malformed(String),
    #[error("sector {lba} is outside the disc")]
    OutOfRange { lba: u32 },
    #[error("no disc inserted")]
    NoDisc,
    #[error("ZMD error: {0}")]
    Zmd(String),
}

impl From<zmd_core::ZmdError> for MediaError {
    fn from(value: zmd_core::ZmdError) -> Self {
        MediaError::Zmd(value.to_string())
    }
}

pub type Result<T> = std::result::Result<T, MediaError>;

/// Parse `mm:ss:ff` into an LBA without overflowing.
pub fn msf_to_lba(msf: &str) -> Option<u32> {
    let mut it = msf.split(':');
    let m: u64 = it.next()?.trim().parse().ok()?;
    let s: u64 = it.next()?.trim().parse().ok()?;
    let f: u64 = it.next()?.trim().parse().ok()?;
    let lba = m
        .checked_mul(60)?
        .checked_add(s)?
        .checked_mul(75)?
        .checked_add(f)?;
    u32::try_from(lba).ok()
}

/// Resolve `path` and require it to stay inside `root`.
///
/// This is the boundary for paths referenced *inside* media files (CUE
/// `FILE` lines, M3U entries, save-state media lists), not just command-line
/// arguments.
pub fn confine_path(path: &Path, root: &Path) -> Result<PathBuf> {
    let canonical = path
        .canonicalize()
        .map_err(|e| MediaError::Unsupported(format!("cannot resolve {}: {e}", path.display())))?;
    let root = root.canonicalize().map_err(|e| {
        MediaError::Unsupported(format!("cannot resolve root {}: {e}", root.display()))
    })?;
    if !canonical.starts_with(&root) {
        return Err(MediaError::Unsupported(format!(
            "path outside the allowed root: {}",
            canonical.display()
        )));
    }
    Ok(canonical)
}

/// Physical layout of the sectors of one track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(non_camel_case_types)]
pub enum SectorForm {
    /// 2048 byte user data only (cooked ISO).
    Mode1_2048,
    /// 2352 byte raw sectors, Mode 1 payload.
    Mode1_2352,
    /// 2352 byte raw sectors, Mode 2 payload.
    Mode2_2352,
    /// 2336 byte Mode 2 sectors without sync/header.
    Mode2_2336,
    /// CD-DA audio.
    Audio_2352,
}

impl SectorForm {
    /// Raw size of one sector on disc.
    pub fn raw_size(self) -> usize {
        match self {
            SectorForm::Mode1_2048 => 2048,
            SectorForm::Mode1_2352 | SectorForm::Mode2_2352 | SectorForm::Audio_2352 => 2352,
            SectorForm::Mode2_2336 => 2336,
        }
    }

    pub fn is_audio(self) -> bool {
        matches!(self, SectorForm::Audio_2352)
    }
}

/// Type of a track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackKind {
    Data,
    Audio,
}

impl fmt::Display for TrackKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TrackKind::Data => f.write_str("data"),
            TrackKind::Audio => f.write_str("audio"),
        }
    }
}

/// One track of a disc.
#[derive(Debug, Clone)]
pub struct TrackInfo {
    /// 1-based CD track number.
    pub number: u8,
    pub kind: TrackKind,
    pub form: SectorForm,
    /// First LBA covered by this track (INDEX 01 plus pregap handling).
    pub start_lba: u32,
    /// Number of addressable sectors.
    pub sectors: u32,
    /// Backing file for the track, if file based.
    pub file: Option<PathBuf>,
    /// Byte offset of the first sector in `file`.
    pub file_offset: u64,
}

impl TrackInfo {
    pub fn end_lba(&self) -> u32 {
        self.start_lba.saturating_add(self.sectors)
    }

    pub fn contains(&self, lba: u32) -> bool {
        lba >= self.start_lba && lba < self.end_lba()
    }
}

/// Table of contents of an inserted disc.
#[derive(Debug, Clone, Default)]
pub struct DiscToc {
    pub tracks: Vec<TrackInfo>,
    pub leadout_lba: u32,
}

impl DiscToc {
    pub fn first_data_track(&self) -> Option<&TrackInfo> {
        self.tracks.iter().find(|t| t.kind == TrackKind::Data)
    }

    pub fn track_for_lba(&self, lba: u32) -> Option<&TrackInfo> {
        self.tracks.iter().find(|t| t.contains(lba))
    }
}

/// A readable disc image.
pub trait DiscBackend: Send {
    /// Human readable label (usually the file name).
    fn label(&self) -> &str;
    /// Source path, when the disc is file backed.
    fn source_path(&self) -> Option<&Path>;
    /// Table of contents.
    fn toc(&self) -> &DiscToc;
    /// Total number of sectors.
    fn sector_count(&self) -> u32 {
        self.toc().leadout_lba
    }
    /// Read one raw sector (2352 bytes, zero padded for cooked images).
    fn read_raw_sector(&mut self, lba: u32, out: &mut [u8; RAW_SECTOR_SIZE]) -> Result<bool>;
    /// Read the user data (2048 bytes) of one sector.
    fn read_sector(&mut self, lba: u32, out: &mut [u8; MODE1_SECTOR_SIZE]) -> Result<bool>;

    /// Number of selectable media objects inside this image (e.g. ZMD discs).
    fn media_count(&self) -> usize {
        1
    }

    /// Select one of [`DiscBackend::media_count`] media objects.
    fn select_media(&mut self, index: usize) -> Result<()> {
        if index == 0 {
            Ok(())
        } else {
            Err(MediaError::Unsupported(format!(
                "media index {index} is not selectable in this image"
            )))
        }
    }
}

/// Copy the user data out of a raw sector.
pub fn user_data_from_raw(raw: &[u8], form: SectorForm) -> Option<&[u8]> {
    match form {
        SectorForm::Mode1_2048 => raw.get(..2048),
        SectorForm::Mode1_2352 => raw.get(16..16 + 2048),
        SectorForm::Mode2_2352 => {
            // 8 byte subheader after the 16 byte header. Mode 2 form 2
            // sectors carry 2324 bytes of user data instead of 2048.
            let subheader = raw.get(16..20)?;
            let form2 = subheader[2] & 0x20 != 0;
            if form2 {
                raw.get(24..24 + 2324)
            } else {
                raw.get(24..24 + 2048)
            }
        }
        SectorForm::Mode2_2336 => {
            let subheader = raw.get(0..4)?;
            if subheader[2] & 0x20 != 0 {
                raw.get(8..8 + 2324)
            } else {
                raw.get(8..8 + 2048)
            }
        }
        SectorForm::Audio_2352 => None,
    }
}

/// Open a disc image from a path, detecting the format from the extension.
pub fn open_disc(path: impl AsRef<Path>) -> Result<Box<dyn DiscBackend>> {
    open_disc_within(path, None)
}

/// Open a disc image, confining any paths referenced inside it to `root`.
pub fn open_disc_within(
    path: impl AsRef<Path>,
    root: Option<&Path>,
) -> Result<Box<dyn DiscBackend>> {
    let path = path.as_ref();
    let confined;
    let path = match root {
        Some(root) => {
            confined = confine_path(path, root)?;
            confined.as_path()
        }
        None => path,
    };
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "cue" => Ok(Box::new(cue::CueDisc::open_within(path, root)?)),
        "iso" => Ok(Box::new(iso::IsoDisc::open(path)?)),
        "zmd" => Ok(Box::new(zmd::ZmdDisc::open(path)?)),
        "chd" => open_chd(path),
        "m3u" => Err(MediaError::Unsupported(
            "M3U is a playlist; load it through MediaManager::open_m3u".into(),
        )),
        other => Err(MediaError::Unsupported(format!(
            "unknown disc extension '{other}' (expected cue, iso, zmd, chd or m3u)"
        ))),
    }
}

fn open_chd(path: &Path) -> Result<Box<dyn DiscBackend>> {
    #[cfg(feature = "chd")]
    {
        Ok(Box::new(chd::ChdDisc::open(path)?))
    }
    #[cfg(not(feature = "chd"))]
    {
        Err(MediaError::Unsupported(format!(
            "CHD requires the 'chd' feature: {}",
            path.display()
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::swap::{MediaManager, SwapPolicy};
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempTree(PathBuf);

    impl TempTree {
        fn new() -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let base = std::env::temp_dir()
                .join(format!("replay3do-media-{}-{nanos}", std::process::id()));
            std::fs::create_dir_all(base.join("root")).unwrap();
            Self(base)
        }

        fn root(&self) -> PathBuf {
            self.0.join("root")
        }

        fn write_iso(&self, path: &Path) {
            std::fs::write(path, vec![0u8; MODE1_SECTOR_SIZE]).unwrap();
        }
    }

    impl Drop for TempTree {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn from_paths_rejects_media_outside_allowed_root() {
        let tree = TempTree::new();
        let outside = tree.0.join("outside.iso");
        tree.write_iso(&outside);

        let result = MediaManager::from_paths(
            vec![outside],
            Some(0),
            false,
            SwapPolicy::AutoReset,
            Some(tree.root()),
        );
        assert!(result.is_err(), "outside media path must be rejected");
        assert!(result
            .err()
            .unwrap()
            .to_string()
            .contains("outside the allowed root"));
    }

    #[test]
    fn from_paths_loads_media_inside_allowed_root() {
        let tree = TempTree::new();
        let inside = tree.root().join("inside.iso");
        tree.write_iso(&inside);

        let manager = MediaManager::from_paths(
            vec![inside],
            Some(0),
            false,
            SwapPolicy::AutoReset,
            Some(tree.root()),
        )
        .expect("inside media path must load");
        assert!(manager.has_disc());
    }
}
