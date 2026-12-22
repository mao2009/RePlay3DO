//! CHD ("Compressed Hunks of Data") support via the `chd-rs` crate.
//!
//! A CD CHD stores 2448-byte frames (2352 bytes of sector data plus 96 bytes
//! of subcode). This backend reads raw sectors directly from the CHD's
//! logical stream without extracting the archive.
//!
//! Limitation: the track table (TOC) embedded in the CHD metadata is not
//! parsed yet, so the disc is exposed as one data track covering the whole
//! image. Data-sector reads are correct for the common single-data-track
//! layout; audio tracks and their byte order are not handled.
//!
//! The backend is only compiled with the `chd` feature.

use std::path::{Path, PathBuf};

use chd::{Chd, ChdType, CD_FRAME_SIZE as FRAME_SIZE};

use crate::{
    user_data_from_raw, DiscBackend, DiscToc, MediaError, Result, SectorForm, TrackInfo, TrackKind,
    MODE1_SECTOR_SIZE, RAW_SECTOR_SIZE,
};

pub struct ChdDisc {
    label: String,
    path: PathBuf,
    chd: Chd,
    toc: DiscToc,
    frames: u32,
}

impl ChdDisc {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        let mut chd = Chd::open(&path)
            .map_err(|e| MediaError::Unsupported(format!("CHD open error: {e}")))?;
        let info = chd.info();
        if info.chd_type != ChdType::Cd {
            return Err(MediaError::Unsupported(format!(
                "CHD is not a CD image: {:?}",
                info.chd_type
            )));
        }
        let frames = (info.logical_size / FRAME_SIZE as u64) as u32;
        let track_count = chd.track_count().unwrap_or(1).max(1);
        let toc = DiscToc {
            tracks: vec![TrackInfo {
                number: 1,
                kind: TrackKind::Data,
                form: SectorForm::Mode1_2352,
                start_lba: 0,
                sectors: frames,
                file: Some(path.clone()),
                file_offset: 0,
            }],
            leadout_lba: frames,
        };
        let _ = track_count;
        Ok(Self {
            label: path
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "chd".into()),
            path,
            chd,
            toc,
            frames,
        })
    }
}

impl DiscBackend for ChdDisc {
    fn label(&self) -> &str {
        &self.label
    }

    fn source_path(&self) -> Option<&Path> {
        Some(&self.path)
    }

    fn toc(&self) -> &DiscToc {
        &self.toc
    }

    fn read_raw_sector(&mut self, lba: u32, out: &mut [u8; RAW_SECTOR_SIZE]) -> Result<bool> {
        if lba >= self.frames {
            return Err(MediaError::OutOfRange { lba });
        }
        let offset = lba as u64 * FRAME_SIZE as u64;
        self.chd
            .read_bytes(offset, out)
            .map_err(|e| MediaError::Unsupported(format!("CHD read error: {e}")))?;
        Ok(true)
    }

    fn read_sector(&mut self, lba: u32, out: &mut [u8; MODE1_SECTOR_SIZE]) -> Result<bool> {
        let mut raw = [0u8; RAW_SECTOR_SIZE];
        self.read_raw_sector(lba, &mut raw)?;
        // The mode byte lives at offset 15 of a raw sector header.
        let form = if raw[15] == 2 {
            SectorForm::Mode2_2352
        } else {
            SectorForm::Mode1_2352
        };
        let Some(user) = user_data_from_raw(&raw, form) else {
            return Ok(false);
        };
        let n = user.len().min(MODE1_SECTOR_SIZE);
        out[..n].copy_from_slice(&user[..n]);
        Ok(true)
    }
}
