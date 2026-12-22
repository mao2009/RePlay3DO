//! ISO (2048 byte cooked sector) images.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use crate::{
    DiscBackend, DiscToc, MediaError, Result, SectorForm, TrackInfo, TrackKind, MODE1_SECTOR_SIZE,
    RAW_SECTOR_SIZE,
};

pub struct IsoDisc {
    label: String,
    path: PathBuf,
    file: File,
    toc: DiscToc,
}

impl IsoDisc {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        let file = File::open(&path)?;
        let len = file.metadata()?.len();
        let sectors = (len / MODE1_SECTOR_SIZE as u64) as u32;
        let toc = DiscToc {
            tracks: vec![TrackInfo {
                number: 1,
                kind: TrackKind::Data,
                form: SectorForm::Mode1_2048,
                start_lba: 0,
                sectors,
                file: Some(path.clone()),
                file_offset: 0,
            }],
            leadout_lba: sectors,
        };
        Ok(Self {
            label: path
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "iso".into()),
            path,
            file,
            toc,
        })
    }

    fn read_at(&mut self, lba: u32) -> Result<Option<(SectorForm, Vec<u8>)>> {
        let Some(track) = self.toc.track_for_lba(lba).cloned() else {
            return Ok(None);
        };
        let offset = track.file_offset + (lba - track.start_lba) as u64 * MODE1_SECTOR_SIZE as u64;
        self.file.seek(SeekFrom::Start(offset))?;
        let mut buf = vec![0u8; MODE1_SECTOR_SIZE];
        let n = self.file.read(&mut buf)?;
        buf.truncate(n);
        Ok(Some((track.form, buf)))
    }
}

impl DiscBackend for IsoDisc {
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
        out.fill(0);
        match self.read_at(lba)? {
            Some((_form, data)) => {
                let n = data.len().min(MODE1_SECTOR_SIZE);
                out[16..16 + n].copy_from_slice(&data[..n]);
                Ok(true)
            }
            None => Err(MediaError::OutOfRange { lba }),
        }
    }

    fn read_sector(&mut self, lba: u32, out: &mut [u8; MODE1_SECTOR_SIZE]) -> Result<bool> {
        out.fill(0);
        match self.read_at(lba)? {
            Some((_form, data)) => {
                let n = data.len().min(MODE1_SECTOR_SIZE);
                out[..n].copy_from_slice(&data[..n]);
                Ok(true)
            }
            None => Err(MediaError::OutOfRange { lba }),
        }
    }
}
