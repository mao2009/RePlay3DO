//! ZMD ("ZIP Multi Disc") archive support built on `zmd-core`.
//!
//! A ZMD archive holds one or more media entries described by its manifest.
//! This backend exposes the primary data track of the first media object as a
//! disc image with bounded random access; nothing is extracted to disk.

use std::fs::File;
use std::path::{Path, PathBuf};

use zmd_core::ZmdArchive;

use crate::{
    user_data_from_raw, DiscBackend, DiscToc, MediaError, Result, SectorForm, TrackInfo, TrackKind,
    MODE1_SECTOR_SIZE, RAW_SECTOR_SIZE,
};

/// A disc image stored inside a ZMD archive.
struct ZmdMedia {
    label: String,
    data_entry: String,
    cue_entry: Option<String>,
    data_size: u64,
}

pub struct ZmdDisc {
    label: String,
    path: PathBuf,
    archive: ZmdArchive<File>,
    media: Vec<ZmdMedia>,
    current: usize,
    /// Entry holding the raw track data of the selected media.
    data_entry: String,
    data_size: u64,
    form: SectorForm,
    toc: DiscToc,
}

fn parse_cue_text(text: &str, data_size: u64, data_entry: &str) -> (SectorForm, DiscToc) {
    let mut form = SectorForm::Mode1_2352;
    let mut tracks: Vec<TrackInfo> = Vec::new();
    let mut cur: Option<TrackInfo> = None;
    for line in text.lines() {
        let line = line.trim();
        let mut w = line.split_whitespace();
        match w.next().map(|s| s.to_ascii_uppercase()) {
            Some(k) if k == "TRACK" => {
                let number: u8 = w.next().and_then(|s| s.parse().ok()).unwrap_or(1);
                let kind = w.next().unwrap_or("MODE1/2352");
                form = match kind.to_ascii_uppercase().as_str() {
                    "MODE1/2048" => SectorForm::Mode1_2048,
                    "MODE1/2352" => SectorForm::Mode1_2352,
                    "MODE2/2352" => SectorForm::Mode2_2352,
                    "MODE2/2336" => SectorForm::Mode2_2336,
                    "AUDIO" => SectorForm::Audio_2352,
                    _ => SectorForm::Mode1_2352,
                };
                if let Some(t) = cur.take() {
                    tracks.push(t);
                }
                cur = Some(TrackInfo {
                    number,
                    kind: if form.is_audio() {
                        TrackKind::Audio
                    } else {
                        TrackKind::Data
                    },
                    form,
                    start_lba: 0,
                    sectors: 0,
                    file: Some(PathBuf::from(data_entry)),
                    file_offset: 0,
                });
            }
            Some(k) if k == "INDEX" => {
                let idx = w.next().unwrap_or("0");
                let msf = w.next().unwrap_or("00:00:00");
                if idx == "01" {
                    if let Some(t) = cur.as_mut() {
                        if let Some(lba) = crate::msf_to_lba(msf) {
                            t.start_lba = lba;
                            t.file_offset = t.start_lba as u64 * form.raw_size() as u64;
                        }
                    }
                }
            }
            _ => {}
        }
    }
    if let Some(t) = cur.take() {
        tracks.push(t);
    }
    if tracks.is_empty() {
        let sectors = (data_size / form.raw_size() as u64) as u32;
        tracks.push(TrackInfo {
            number: 1,
            kind: TrackKind::Data,
            form,
            start_lba: 0,
            sectors,
            file: Some(PathBuf::from(data_entry)),
            file_offset: 0,
        });
    }
    // Fill in lengths.
    for i in 0..tracks.len() {
        let end = tracks
            .get(i + 1)
            .map(|t| t.start_lba)
            .unwrap_or((data_size / tracks[i].form.raw_size() as u64) as u32);
        tracks[i].sectors = end.saturating_sub(tracks[i].start_lba);
    }
    let leadout = tracks.iter().map(|t| t.end_lba()).max().unwrap_or(0);
    (
        form,
        DiscToc {
            tracks,
            leadout_lba: leadout,
        },
    )
}

impl ZmdDisc {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        let mut archive = ZmdArchive::open(&path)?;
        let probe = archive.probe();
        let manifest = archive.manifest().clone();
        if manifest.media.is_empty() {
            return Err(MediaError::Malformed(
                "ZMD archive has no media entry".into(),
            ));
        }
        let mut media = Vec::new();
        for (i, m) in manifest.media.iter().enumerate() {
            let data_entry = m
                .files
                .iter()
                .find(|f| {
                    let f = f.to_ascii_lowercase();
                    f.ends_with(".bin") || f.ends_with(".iso")
                })
                .cloned()
                .unwrap_or_else(|| m.entry.clone());
            let cue_entry = m
                .files
                .iter()
                .chain(std::iter::once(&m.entry))
                .find(|f| f.to_ascii_lowercase().ends_with(".cue"))
                .cloned();
            let data_size = archive.entry_info(&data_entry).map(|e| e.size).unwrap_or(0);
            media.push(ZmdMedia {
                label: m
                    .label
                    .clone()
                    .unwrap_or_else(|| format!("{} #{}", probe.title, i + 1)),
                data_entry,
                cue_entry,
                data_size,
            });
        }
        let first = &media[0];
        let (form, toc) = Self::build_toc(&mut archive, first)?;
        let data_entry = first.data_entry.clone();
        let data_size = first.data_size;
        Ok(Self {
            label: probe.title,
            path,
            archive,
            media,
            current: 0,
            data_entry,
            data_size,
            form,
            toc,
        })
    }

    fn build_toc(
        archive: &mut ZmdArchive<File>,
        media: &ZmdMedia,
    ) -> Result<(SectorForm, DiscToc)> {
        match media.cue_entry.as_ref() {
            Some(cue) => {
                let text = archive.read_range(cue, 0, 65536)?;
                let text = String::from_utf8_lossy(&text).into_owned();
                Ok(parse_cue_text(&text, media.data_size, &media.data_entry))
            }
            None => Ok(parse_cue_text("", media.data_size, &media.data_entry)),
        }
    }

    fn read_entry_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<usize> {
        let n = self
            .archive
            .read_at(&self.data_entry.clone(), offset, buf)?;
        Ok(n)
    }
}

impl DiscBackend for ZmdDisc {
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
        let track = self
            .toc
            .track_for_lba(lba)
            .cloned()
            .ok_or(MediaError::OutOfRange { lba })?;
        let off = track.file_offset + (lba - track.start_lba) as u64 * track.form.raw_size() as u64;
        if off >= self.data_size {
            return Err(MediaError::OutOfRange { lba });
        }
        let mut buf = vec![0u8; track.form.raw_size()];
        let n = self.read_entry_at(off, &mut buf)?;
        buf.truncate(n);
        match track.form {
            SectorForm::Mode1_2048 => {
                let n = n.min(2048);
                out[16..16 + n].copy_from_slice(&buf[..n]);
            }
            SectorForm::Mode2_2336 => {
                let n = n.min(2336);
                out[..n].copy_from_slice(&buf[..n]);
            }
            _ => {
                let n = n.min(RAW_SECTOR_SIZE);
                out[..n].copy_from_slice(&buf[..n]);
            }
        }
        Ok(true)
    }

    fn media_count(&self) -> usize {
        self.media.len()
    }

    fn select_media(&mut self, index: usize) -> Result<()> {
        let media = self.media.get(index).ok_or_else(|| {
            MediaError::Malformed(format!("ZMD media index {index} out of range"))
        })?;
        let (form, toc) = Self::build_toc(&mut self.archive, media)?;
        self.form = form;
        self.toc = toc;
        self.data_entry = media.data_entry.clone();
        self.data_size = media.data_size;
        self.current = index;
        Ok(())
    }

    fn read_sector(&mut self, lba: u32, out: &mut [u8; MODE1_SECTOR_SIZE]) -> Result<bool> {
        let mut raw = [0u8; RAW_SECTOR_SIZE];
        self.read_raw_sector(lba, &mut raw)?;
        let form = self
            .toc
            .track_for_lba(lba)
            .map(|t| t.form)
            .unwrap_or(self.form);
        // Cooked MODE1/2048 sectors are stored after a synthetic 16-byte
        // header by `read_raw_sector`, so decode from that offset instead of
        // treating the buffer as a raw sector.
        let user = if form == SectorForm::Mode1_2048 {
            raw.get(16..16 + MODE1_SECTOR_SIZE)
        } else {
            user_data_from_raw(&raw, form)
        };
        let Some(user) = user else {
            return Ok(false);
        };
        let n = user.len().min(MODE1_SECTOR_SIZE);
        out[..n].copy_from_slice(&user[..n]);
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use zmd_core::{ArchiveWriter, EntryRole, Limits, Manifest, WriteOptions};

    const CUE_MODED1_2048: &str =
        "FILE \"disc.bin\" BINARY\n  TRACK 01 MODE1/2048\n    INDEX 01 00:00:00\n";

    fn write_fixture(path: &Path, data: &[u8], cue: &str) {
        let manifest = Manifest::from_json(
            r#"{
              "format": "ZMD",
              "version": "0.1.0-draft",
              "game": {"platform": "3do", "titles": {"en": "Fixture"}},
              "media": [{
                "id": "disc1", "type": "optical-disc", "format": "bin-cue",
                "entry": "media/disc.cue",
                "files": ["media/disc.cue", "media/disc.bin"]
              }]
            }"#,
            &Limits::default(),
        )
        .unwrap();
        let mut writer = ArchiveWriter::create(path, manifest, WriteOptions::default()).unwrap();
        writer
            .writer_mut()
            .add_entry(
                "media/disc.bin",
                Cursor::new(data),
                Some(data.len() as u64),
                EntryRole::Media,
            )
            .unwrap();
        writer
            .writer_mut()
            .add_entry(
                "media/disc.cue",
                Cursor::new(cue.as_bytes()),
                Some(cue.len() as u64),
                EntryRole::Companion,
            )
            .unwrap();
        writer.finish().unwrap();
    }

    /// Write a two-media ZMD archive with one MODE1/2048 data track each.
    fn write_multi_fixture(path: &Path, disc1: &[u8], disc2: &[u8]) {
        let manifest = Manifest::from_json(
            r#"{
              "format": "ZMD",
              "version": "0.1.0-draft",
              "game": {"platform": "3do", "titles": {"en": "Fixture"}},
              "media": [
                {"id": "disc1", "type": "optical-disc", "format": "bin-cue",
                 "entry": "media/d1.cue", "files": ["media/d1.cue", "media/d1.bin"]},
                {"id": "disc2", "type": "optical-disc", "format": "bin-cue",
                 "entry": "media/d2.cue", "files": ["media/d2.cue", "media/d2.bin"]}
              ]
            }"#,
            &Limits::default(),
        )
        .unwrap();
        let mut writer = ArchiveWriter::create(path, manifest, WriteOptions::default()).unwrap();
        for (name, data) in [("d1", disc1), ("d2", disc2)] {
            writer
                .writer_mut()
                .add_entry(
                    format!("media/{name}.bin").as_str(),
                    Cursor::new(data),
                    Some(data.len() as u64),
                    EntryRole::Media,
                )
                .unwrap();
            writer
                .writer_mut()
                .add_entry(
                    format!("media/{name}.cue").as_str(),
                    Cursor::new(CUE_MODED1_2048.as_bytes()),
                    Some(CUE_MODED1_2048.len() as u64),
                    EntryRole::Companion,
                )
                .unwrap();
        }
        writer.finish().unwrap();
    }

    #[test]
    fn multi_media_archive_selects_discs() {
        let s1: [u8; MODE1_SECTOR_SIZE] = std::array::from_fn(|i| (i % 251) as u8);
        let s2: [u8; MODE1_SECTOR_SIZE] = std::array::from_fn(|i| (255 - i % 256) as u8);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "replay3do-zmd-multi-{}-{nanos}.zmd",
            std::process::id()
        ));

        let result = (|| -> Result<()> {
            write_multi_fixture(&path, &s1, &s2);
            let mut disc = ZmdDisc::open(&path)?;
            assert_eq!(disc.media_count(), 2);
            let mut out = [0u8; MODE1_SECTOR_SIZE];
            assert!(disc.read_sector(0, &mut out)?);
            assert_eq!(out, s1);
            disc.select_media(1)?;
            assert!(disc.read_sector(0, &mut out)?);
            assert_eq!(out, s2);
            // Returning to the first disc re-reads its TOC and entry.
            disc.select_media(0)?;
            assert!(disc.read_sector(0, &mut out)?);
            assert_eq!(out, s1);
            assert!(disc.select_media(2).is_err());
            Ok(())
        })();
        let _ = std::fs::remove_file(&path);
        result.unwrap();
    }

    #[test]
    fn mode1_2048_track_returns_cooked_sector_bytes() {
        let sector0: [u8; MODE1_SECTOR_SIZE] = std::array::from_fn(|i| (i % 251) as u8);
        let sector1: [u8; MODE1_SECTOR_SIZE] = std::array::from_fn(|i| (255 - i % 256) as u8);
        let data: Vec<u8> = sector0.iter().chain(sector1.iter()).copied().collect();
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("replay3do-zmd-{}-{nanos}.zmd", std::process::id()));

        let result = (|| -> Result<()> {
            write_fixture(&path, &data, CUE_MODED1_2048);
            let mut disc = ZmdDisc::open(&path)?;
            let mut out = [0u8; MODE1_SECTOR_SIZE];
            assert!(disc.read_sector(0, &mut out)?);
            assert_eq!(out, sector0);
            assert!(disc.read_sector(1, &mut out)?);
            assert_eq!(out, sector1);
            Ok(())
        })();
        let _ = std::fs::remove_file(&path);
        result.unwrap();
    }
}
