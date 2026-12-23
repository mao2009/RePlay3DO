//! CUE/BIN support.
//!
//! Parses the subset of the CUE sheet grammar that 3DO dumps use:
//! `FILE`, `TRACK`, `INDEX`, `PREGAP` and `POSTGAP`. Multi-file sheets are
//! supported with the usual convention that each file holds a contiguous
//! chunk of the disc.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use crate::{
    confine_path, msf_to_lba, user_data_from_raw, DiscBackend, DiscToc, MediaError, Result,
    SectorForm, TrackInfo, TrackKind, MODE1_SECTOR_SIZE, RAW_SECTOR_SIZE,
};

#[derive(Debug)]
struct CueTrack {
    info: TrackInfo,
    file_index: usize,
}

pub struct CueDisc {
    label: String,
    path: PathBuf,
    files: Vec<File>,
    tracks: Vec<CueTrack>,
    toc: DiscToc,
}

fn parse_form(token: &str) -> Option<SectorForm> {
    match token.to_ascii_uppercase().as_str() {
        "MODE1/2048" => Some(SectorForm::Mode1_2048),
        "MODE1/2352" => Some(SectorForm::Mode1_2352),
        "MODE2/2352" => Some(SectorForm::Mode2_2352),
        "MODE2/2336" => Some(SectorForm::Mode2_2336),
        "AUDIO" => Some(SectorForm::Audio_2352),
        _ => None,
    }
}

impl CueDisc {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::open_within(path, None)
    }

    /// Open a CUE sheet, confining every referenced file to `root` when given.
    pub fn open_within(path: impl AsRef<Path>, root: Option<&Path>) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        let text = std::fs::read_to_string(&path)?;
        let dir = path.parent().unwrap_or(Path::new(".")).to_path_buf();

        let mut pending_file: Option<(PathBuf, usize)> = None;
        // The file that owns the track currently being parsed. A FILE line can
        // appear before the track that belongs to it, but a later FILE line
        // must not reassign an earlier track.
        let mut cur_file: Option<(PathBuf, usize)> = None;
        let mut tracks: Vec<CueTrack> = Vec::new();
        let mut file_paths: Vec<PathBuf> = Vec::new();

        let mut cur_form = SectorForm::Mode1_2352;
        let mut cur_number = 0u8;
        let mut cur_index01: Option<u32> = None;
        let mut cur_pregap = 0u32;

        let flush = |tracks: &mut Vec<CueTrack>,
                     file_paths: &[PathBuf],
                     pending_file: Option<(PathBuf, usize)>,
                     cur_number: u8,
                     cur_form: SectorForm,
                     cur_index01: Option<u32>,
                     cur_pregap: u32|
         -> Result<()> {
            let Some((_, file_index)) = pending_file else {
                return Ok(());
            };
            if cur_number == 0 {
                return Ok(());
            }
            let index = cur_index01.ok_or_else(|| {
                MediaError::Malformed(format!("track {cur_number} has no INDEX 01"))
            })?;
            let start_lba = index;
            let kind = if cur_form.is_audio() {
                TrackKind::Audio
            } else {
                TrackKind::Data
            };
            let _ = &file_paths[file_index];
            tracks.push(CueTrack {
                info: TrackInfo {
                    number: cur_number,
                    kind,
                    form: cur_form,
                    start_lba,
                    sectors: 0,
                    file: Some(file_paths[file_index].clone()),
                    file_offset: 0,
                },
                file_index,
            });
            let _ = cur_pregap;
            Ok(())
        };

        for raw_line in text.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut words = line.split_whitespace();
            let Some(kw) = words.next() else { continue };
            match kw.to_ascii_uppercase().as_str() {
                "FILE" => {
                    // FILE "name.bin" BINARY
                    let rest = line[kw.len()..].trim();
                    let name = if let Some(stripped) = rest.strip_prefix('"') {
                        stripped.split('"').next().unwrap_or_default().to_string()
                    } else {
                        rest.split_whitespace()
                            .next()
                            .unwrap_or_default()
                            .to_string()
                    };
                    let mut p = if Path::new(&name).is_absolute() {
                        PathBuf::from(&name)
                    } else {
                        dir.join(&name)
                    };
                    if let Some(root) = root {
                        p = confine_path(&p, root)?;
                    }
                    if !p.exists() {
                        return Err(MediaError::Malformed(format!(
                            "CUE references missing file: {}",
                            p.display()
                        )));
                    }
                    let index = file_paths.len();
                    file_paths.push(p);
                    pending_file = Some((PathBuf::from(name), index));
                }
                "TRACK" => {
                    flush(
                        &mut tracks,
                        &file_paths,
                        cur_file.clone(),
                        cur_number,
                        cur_form,
                        cur_index01,
                        cur_pregap,
                    )?;
                    cur_file = pending_file.clone();
                    cur_number = words.next().unwrap_or("0").parse().unwrap_or(0);
                    cur_form = words
                        .next()
                        .and_then(parse_form)
                        .unwrap_or(SectorForm::Mode1_2352);
                    cur_index01 = None;
                    cur_pregap = 0;
                }
                "INDEX" => {
                    let idx = words.next().unwrap_or("0");
                    let msf = words.next().unwrap_or("00:00:00");
                    if idx.parse::<u8>().ok() == Some(1) {
                        cur_index01 = msf_to_lba(msf);
                    }
                }
                "PREGAP" => {
                    cur_pregap = words.next().and_then(msf_to_lba).unwrap_or(0);
                }
                "POSTGAP" | "REM" | "CATALOG" | "TITLE" | "PERFORMER" | "SONGWRITER" | "ISRC" => {}
                _ => {}
            }
        }
        flush(
            &mut tracks,
            &file_paths,
            cur_file,
            cur_number,
            cur_form,
            cur_index01,
            cur_pregap,
        )?;

        if tracks.is_empty() {
            return Err(MediaError::Malformed(
                "CUE sheet contains no usable tracks".into(),
            ));
        }

        let mut files = Vec::with_capacity(file_paths.len());
        for p in &file_paths {
            files.push(File::open(p)?);
        }

        // INDEX values are offsets from the start of their FILE, so the files
        // of a multi-file sheet are laid out back to back on the disc. Sector
        // counts use the format of the first track in each file.
        let mut file_raw = vec![0usize; file_paths.len()];
        let mut file_sectors = vec![0u32; file_paths.len()];
        for track in &tracks {
            let f = track.file_index;
            if file_raw[f] == 0 {
                let raw = track.info.form.raw_size();
                file_raw[f] = raw;
                file_sectors[f] = (files[f].metadata()?.len() / raw as u64) as u32;
            }
        }

        let mut file_base = vec![0u32; file_paths.len()];
        let mut next_base = 0u32;
        for f in 0..file_paths.len() {
            file_base[f] = next_base;
            next_base = next_base.saturating_add(file_sectors[f]);
        }

        // Offsets are file relative. INDEX values inside one file must not go
        // backwards (a track cannot start before the previous track).
        let index_lba: Vec<u32> = tracks.iter().map(|t| t.info.start_lba).collect();
        let mut file_last_index = vec![None; file_paths.len()];
        for i in 0..tracks.len() {
            let f = tracks[i].file_index;
            if let Some(prev) = file_last_index[f] {
                if index_lba[i] < prev {
                    return Err(MediaError::Malformed(format!(
                        "track {} starts before the previous track of its file",
                        tracks[i].info.number
                    )));
                }
            }
            file_last_index[f] = Some(index_lba[i]);
            tracks[i].info.file_offset =
                index_lba[i] as u64 * tracks[i].info.form.raw_size() as u64;
        }

        // Place each track at its file's disc base.
        for i in 0..tracks.len() {
            let f = tracks[i].file_index;
            tracks[i].info.start_lba = file_base[f].checked_add(index_lba[i]).ok_or_else(|| {
                MediaError::Malformed(format!(
                    "track {} has an out-of-range INDEX",
                    tracks[i].info.number
                ))
            })?;
        }

        // Compute track lengths from the next track start or the file end.
        for i in 0..tracks.len() {
            let f = tracks[i].file_index;
            let start = tracks[i].info.start_lba;
            let file_end = file_base[f].saturating_add(file_sectors[f]);
            let next = tracks[i + 1..]
                .iter()
                .find(|t| t.file_index == f)
                .map(|t| t.info.start_lba);
            let end = next.map(|n| n.min(file_end)).unwrap_or(file_end);
            tracks[i].info.sectors = end.saturating_sub(start);
        }

        let leadout = tracks.iter().map(|t| t.info.end_lba()).max().unwrap_or(0);
        let toc = DiscToc {
            tracks: tracks.iter().map(|t| t.info.clone()).collect(),
            leadout_lba: leadout,
        };

        Ok(Self {
            label: path
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "cue".into()),
            path,
            files,
            tracks,
            toc,
        })
    }

    fn read_raw(&mut self, lba: u32) -> Result<(SectorForm, Vec<u8>)> {
        let track = self
            .tracks
            .iter()
            .find(|t| t.info.contains(lba))
            .ok_or(MediaError::OutOfRange { lba })?;
        let form = track.info.form;
        let raw_size = form.raw_size();
        let offset = track.info.file_offset + (lba - track.info.start_lba) as u64 * raw_size as u64;
        let file = &mut self.files[track.file_index];
        file.seek(SeekFrom::Start(offset))?;
        let mut buf = vec![0u8; raw_size];
        file.read_exact(&mut buf)?;
        Ok((form, buf))
    }
}

impl DiscBackend for CueDisc {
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
        let (form, data) = self.read_raw(lba)?;
        match form {
            SectorForm::Mode1_2048 => out[16..16 + 2048].copy_from_slice(&data[..2048]),
            SectorForm::Mode2_2336 => out[..2336].copy_from_slice(&data[..2336]),
            _ => {
                let n = data.len().min(RAW_SECTOR_SIZE);
                out[..n].copy_from_slice(&data[..n]);
            }
        }
        Ok(true)
    }

    fn read_sector(&mut self, lba: u32, out: &mut [u8; MODE1_SECTOR_SIZE]) -> Result<bool> {
        out.fill(0);
        let (form, data) = self.read_raw(lba)?;
        if form.is_audio() {
            return Ok(false);
        }
        let Some(user) = user_data_from_raw(&data, form) else {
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
    use crate::msf_to_lba;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path =
                std::env::temp_dir().join(format!("replay3do-cue-{}-{nanos}", std::process::id()));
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

    /// Write a raw Mode 1/2352 image whose user-data byte is `payload`.
    fn write_bin(dir: &Path, name: &str, sectors: &[u8]) -> PathBuf {
        let mut image = Vec::with_capacity(sectors.len() * RAW_SECTOR_SIZE);
        for &payload in sectors {
            let mut raw = vec![0u8; RAW_SECTOR_SIZE];
            raw[16..16 + MODE1_SECTOR_SIZE].fill(payload);
            image.extend_from_slice(&raw);
        }
        let path = dir.join(name);
        std::fs::write(&path, image).unwrap();
        path
    }

    fn write_cue(dir: &Path, name: &str, text: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, text).unwrap();
        path
    }

    #[test]
    fn msf_parsing_and_overflow() {
        assert_eq!(msf_to_lba("00:02:00"), Some(150));
        assert_eq!(msf_to_lba("01:00:00"), Some(4500));
        assert_eq!(msf_to_lba("0x:00:00"), None);
        assert_eq!(msf_to_lba("4000000000:00:00"), None);
    }

    #[test]
    fn single_file_cue_is_usable_without_a_playlist() {
        let dir = TempDir::new();
        write_bin(dir.path(), "disc.bin", &[0x11, 0x22]);
        let cue = write_cue(
            dir.path(),
            "disc.cue",
            "FILE \"disc.bin\" BINARY\n  TRACK 01 MODE1/2352\n    INDEX 01 00:00:00\n",
        );
        let mut disc = CueDisc::open(&cue).unwrap();
        assert_eq!(disc.toc().tracks.len(), 1);
        assert_eq!(disc.toc().tracks[0].start_lba, 0);
        assert_eq!(disc.toc().tracks[0].sectors, 2);
        assert_eq!(disc.toc().leadout_lba, 2);

        let mut out = [0u8; MODE1_SECTOR_SIZE];
        assert!(disc.read_sector(0, &mut out).unwrap());
        assert!(out.iter().all(|&b| b == 0x11));
        assert!(disc.read_sector(1, &mut out).unwrap());
        assert!(out.iter().all(|&b| b == 0x22));
        assert!(disc.read_sector(2, &mut out).is_err());
    }

    #[test]
    fn multi_file_cue_places_each_file_after_the_previous_one() {
        let dir = TempDir::new();
        write_bin(dir.path(), "a.bin", &[0xAA, 0xAA]);
        write_bin(dir.path(), "b.bin", &[0xBB, 0xBB, 0xBB]);
        let cue = write_cue(
            dir.path(),
            "multi.cue",
            "FILE \"a.bin\" BINARY\n  TRACK 01 MODE1/2352\n    INDEX 01 00:00:00\n\
             FILE \"b.bin\" BINARY\n  TRACK 02 MODE1/2352\n    INDEX 01 00:00:00\n",
        );
        let mut disc = CueDisc::open(&cue).unwrap();
        let toc = disc.toc();
        assert_eq!(toc.tracks.len(), 2);
        assert_eq!(toc.tracks[0].start_lba, 0);
        assert_eq!(toc.tracks[0].sectors, 2);
        assert_eq!(toc.tracks[1].start_lba, 2);
        assert_eq!(toc.tracks[1].sectors, 3);
        assert_eq!(toc.leadout_lba, 5);

        let mut out = [0u8; MODE1_SECTOR_SIZE];
        assert!(disc.read_sector(1, &mut out).unwrap());
        assert!(out.iter().all(|&b| b == 0xAA));
        assert!(disc.read_sector(2, &mut out).unwrap());
        assert!(
            out.iter().all(|&b| b == 0xBB),
            "sector 2 must come from the second file"
        );
    }

    #[test]
    fn index_01_may_be_written_without_a_leading_zero() {
        let dir = TempDir::new();
        write_bin(dir.path(), "disc.bin", &[0x33]);
        let cue = write_cue(
            dir.path(),
            "disc.cue",
            "FILE \"disc.bin\" BINARY\n  TRACK 01 MODE1/2352\n    INDEX 1 00:00:00\n",
        );
        let disc = CueDisc::open(&cue).unwrap();
        assert_eq!(disc.toc().tracks[0].start_lba, 0);
        assert_eq!(disc.toc().tracks[0].sectors, 1);
    }

    #[test]
    fn track_without_index_01_is_rejected() {
        let dir = TempDir::new();
        write_bin(dir.path(), "disc.bin", &[0x44]);
        let cue = write_cue(
            dir.path(),
            "disc.cue",
            "FILE \"disc.bin\" BINARY\n  TRACK 01 MODE1/2352\n",
        );
        let err = match CueDisc::open(&cue) {
            Ok(_) => panic!("track without INDEX 01 must be rejected"),
            Err(e) => e,
        };
        assert!(err.to_string().contains("no INDEX 01"), "{err}");
    }

    #[test]
    fn backwards_index_in_one_file_is_rejected() {
        let dir = TempDir::new();
        write_bin(dir.path(), "disc.bin", &[0; 4]);
        let cue = write_cue(
            dir.path(),
            "disc.cue",
            "FILE \"disc.bin\" BINARY\n  TRACK 01 MODE1/2352\n    INDEX 01 00:00:00\n\
               TRACK 02 MODE1/2352\n    INDEX 01 00:00:02\n\
               TRACK 03 MODE1/2352\n    INDEX 01 00:00:01\n",
        );
        let err = match CueDisc::open(&cue) {
            Ok(_) => panic!("backwards INDEX must be rejected"),
            Err(e) => e,
        };
        assert!(err.to_string().contains("starts before"), "{err}");
    }
}
