//! M3U playlist parsing.

use std::path::{Path, PathBuf};

use crate::{confine_path, Result};

/// An M3U playlist of disc images.
#[derive(Debug, Clone, Default)]
pub struct Playlist {
    pub entries: Vec<PathBuf>,
}

impl Playlist {
    /// Parse an M3U/M3U8 file. Relative entries are resolved against the
    /// playlist's directory. `#` starts a comment.
    pub fn parse(path: impl AsRef<Path>) -> Result<Self> {
        Self::parse_within(path, None)
    }

    /// Parse a playlist, confining every entry to `root` when given.
    pub fn parse_within(path: impl AsRef<Path>, root: Option<&Path>) -> Result<Self> {
        let path = path.as_ref();
        let text = std::fs::read_to_string(path)?;
        let dir = path.parent().unwrap_or(Path::new("."));
        let mut entries = Vec::new();
        for line in text.lines() {
            let line = line.trim().trim_start_matches('\u{feff}');
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let p = Path::new(line);
            let mut entry = if p.is_absolute() {
                p.to_path_buf()
            } else {
                dir.join(p)
            };
            if let Some(root) = root {
                entry = confine_path(&entry, root)?;
            }
            entries.push(entry);
        }
        Ok(Self { entries })
    }
}
