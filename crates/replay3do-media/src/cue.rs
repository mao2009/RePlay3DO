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
                    if idx == "01" {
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

        // Resolve per-track file offsets and lengths. For the first file the
        // file starts at disc LBA 0; for later files it starts at the first
        // track that references it.
        for i in 0..tracks.len() {
            let file_index = tracks[i].file_index;
            let base_lba = tracks
                .iter()
                .take(i + 1)
                .find(|t| t.file_index == file_index)
                .map(|t| t.info.start_lba)
                .unwrap_or(0);
            let base_lba = if file_index == 0 { 0 } else { base_lba };
            let raw = tracks[i].info.form.raw_size() as u64;
            let delta = tracks[i]
                .info
                .start_lba
                .checked_sub(base_lba)
                .ok_or_else(|| {
                    MediaError::Malformed(format!(
                        "track {} starts before the first track of its file",
                        tracks[i].info.number
                    ))
                })?;
            tracks[i].info.file_offset = delta as u64 * raw;
            let _ = base_lba;
        }

        // Compute track lengths from the next track start or the file end.
        for i in 0..tracks.len() {
            let start = tracks[i].info.start_lba;
            let file_index = tracks[i].file_index;
            let raw = tracks[i].info.form.raw_size() as u64;
            let file_sectors = (files[file_index].metadata()?.len() / raw) as u32;
            // Use the same base convention as the offset loop above: file 0
            // starts at disc LBA 0, later files at their first track.
            let base = if file_index == 0 {
                0
            } else {
                tracks
                    .iter()
                    .find(|t| t.file_index == file_index)
                    .map(|t| t.info.start_lba)
                    .unwrap_or(0)
            };
            let file_end = base.saturating_add(file_sectors);
            let next = tracks
                .iter()
                .skip(i + 1)
                .find(|t| t.file_index == file_index)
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
    use crate::msf_to_lba;

    #[test]
    fn msf_parsing_and_overflow() {
        assert_eq!(msf_to_lba("00:02:00"), Some(150));
        assert_eq!(msf_to_lba("01:00:00"), Some(4500));
        assert_eq!(msf_to_lba("0x:00:00"), None);
        assert_eq!(msf_to_lba("4000000000:00:00"), None);
    }
}
