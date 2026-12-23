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
            let path =
                std::env::temp_dir().join(format!("replay3do-m3u-{}-{nanos}", std::process::id()));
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

    fn write_playlist(dir: &Path, name: &str, text: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, text).unwrap();
        path
    }

    #[test]
    fn parses_multiple_entries_comments_blank_lines_and_relative_paths() {
        let dir = TempDir::new();
        let absolute = dir.path().join("absolute.iso");
        let m3u = write_playlist(
            dir.path(),
            "set.m3u",
            &format!(
                "#EXTM3U\r\n\r\ndisc1.cue\r\n  # a comment\r\nsub/disc2.iso\r\n{}\r\n\r\n",
                absolute.display()
            ),
        );
        let playlist = Playlist::parse(&m3u).unwrap();
        assert_eq!(
            playlist.entries,
            vec![
                dir.path().join("disc1.cue"),
                dir.path().join("sub/disc2.iso"),
                absolute,
            ]
        );
    }

    #[test]
    fn utf8_bom_is_ignored() {
        let dir = TempDir::new();
        let m3u = write_playlist(
            dir.path(),
            "bom.m3u8",
            "\u{feff}disc1.iso\n\u{feff}#comment\ndisc2.iso\n",
        );
        let playlist = Playlist::parse(&m3u).unwrap();
        assert_eq!(
            playlist.entries,
            vec![dir.path().join("disc1.iso"), dir.path().join("disc2.iso")]
        );
    }

    #[test]
    fn hash_inside_a_name_is_not_a_comment() {
        let dir = TempDir::new();
        let m3u = write_playlist(dir.path(), "hash.m3u", "disc#1.iso\n");
        let playlist = Playlist::parse(&m3u).unwrap();
        assert_eq!(playlist.entries, vec![dir.path().join("disc#1.iso")]);
    }

    #[test]
    fn empty_and_comment_only_playlists_have_no_entries() {
        let dir = TempDir::new();
        let m3u = write_playlist(dir.path(), "empty.m3u", "#EXTM3U\n\n   \n# disc.iso\n");
        assert!(Playlist::parse(&m3u).unwrap().entries.is_empty());
    }

    #[test]
    fn missing_playlist_is_an_error() {
        let dir = TempDir::new();
        assert!(Playlist::parse(dir.path().join("absent.m3u")).is_err());
    }
}
