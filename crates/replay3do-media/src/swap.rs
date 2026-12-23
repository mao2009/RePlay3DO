//! Multi-disc management and disc-swap policy.
//!
//! The swap policy is a first-class, selectable part of the public API:
//!
//! * [`SwapPolicy::AutoReset`] - reset the machine after a disc change. This is
//!   the default because Opera's Psychic Detective verification succeeded with
//!   an automatic reset after each disc change (Disc 1->2, 2->3, 3->1) and
//!   progress continued from NVRAM.
//! * [`SwapPolicy::NoReset`] - keep running after the change (5DO-style).
//! * [`SwapPolicy::ManualReset`] - do not reset; report that a manual reset is
//!   required.
//!
//! The default is a policy choice, not a claim that AutoReset is correct for
//! every 3DO title. Re-inserting the same disc never resets.

use std::path::{Path, PathBuf};

use crate::{
    m3u::Playlist, open_disc_within, DiscBackend, DiscToc, MediaError, Result, MODE1_SECTOR_SIZE,
    RAW_SECTOR_SIZE,
};

/// What to do with the machine after a disc change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SwapPolicy {
    /// Reset after a real disc change (Opera-verified default).
    #[default]
    AutoReset,
    /// Keep running after a disc change (5DO style).
    NoReset,
    /// Keep running, but report that the caller should reset manually.
    ManualReset,
}

impl SwapPolicy {
    pub fn as_str(self) -> &'static str {
        match self {
            SwapPolicy::AutoReset => "auto-reset",
            SwapPolicy::NoReset => "no-reset",
            SwapPolicy::ManualReset => "manual-reset",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().replace('_', "-").as_str() {
            "auto" | "auto-reset" | "reset" => Some(SwapPolicy::AutoReset),
            "none" | "no-reset" | "hot" | "hot-swap" => Some(SwapPolicy::NoReset),
            "manual" | "manual-reset" => Some(SwapPolicy::ManualReset),
            _ => None,
        }
    }
}

/// Action the machine should take after a swap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResetAction {
    None,
    Reset,
}

/// Outcome of an insert/eject operation.
#[derive(Debug, Clone, Default)]
pub struct SwapReport {
    pub changed: bool,
    pub same_disc: bool,
    pub reset: Option<ResetAction>,
    pub manual_reset_required: bool,
    pub from: Option<String>,
    pub to: Option<String>,
}

impl SwapReport {
    pub fn reset_action(&self) -> ResetAction {
        self.reset.unwrap_or(ResetAction::None)
    }
}

struct Slot {
    path: PathBuf,
    disc: Option<Box<dyn DiscBackend>>,
}

/// Owns the inserted discs and decides what a disc change means.
pub struct MediaManager {
    slots: Vec<Slot>,
    current: Option<usize>,
    /// Path of the image that was actually inserted. Kept across an eject so
    /// that reinserting the same disc is recognised, and left untouched by
    /// [`MediaManager::replace_index`] so replacing the selected image counts
    /// as a disc change.
    inserted_path: Option<PathBuf>,
    policy: SwapPolicy,
    ejected: bool,
    media_selection: usize,
    allowed_root: Option<PathBuf>,
    history: Vec<String>,
}

impl MediaManager {
    pub fn new(policy: SwapPolicy) -> Self {
        Self {
            slots: Vec::new(),
            current: None,
            inserted_path: None,
            policy,
            ejected: true,
            media_selection: 0,
            allowed_root: None,
            history: Vec::new(),
        }
    }

    /// Rebuild a manager from saved paths (used by save states). The disc at
    /// `index` is reopened unless the tray was ejected.
    pub fn from_paths(
        paths: Vec<PathBuf>,
        index: Option<usize>,
        ejected: bool,
        policy: SwapPolicy,
        allowed_root: Option<PathBuf>,
    ) -> Result<Self> {
        let mut slots = Vec::with_capacity(paths.len());
        for path in paths {
            slots.push(Slot { path, disc: None });
        }
        let inserted_path = index.and_then(|i| slots.get(i)).map(|s| s.path.clone());
        let mut manager = Self {
            slots,
            current: None,
            inserted_path,
            policy,
            ejected: true,
            media_selection: 0,
            allowed_root,
            history: Vec::new(),
        };
        if let Some(i) = index {
            if manager.slots.get(i).is_none() {
                return Err(MediaError::Malformed(format!(
                    "disc index {i} out of range"
                )));
            }
            manager.current = Some(i);
            if !ejected {
                let path = manager.slots[i].path.clone();
                let root = manager.allowed_root.clone();
                manager.slots[i].disc = Some(open_disc_within(&path, root.as_deref())?);
                manager.ejected = false;
            }
        }
        Ok(manager)
    }

    /// Restrict paths referenced inside media files (CUE/M3U) to `root`.
    pub fn set_allowed_root(&mut self, root: Option<PathBuf>) {
        self.allowed_root = root;
    }

    pub fn allowed_root(&self) -> Option<&PathBuf> {
        self.allowed_root.as_ref()
    }

    pub fn policy(&self) -> SwapPolicy {
        self.policy
    }

    pub fn set_policy(&mut self, policy: SwapPolicy) {
        self.policy = policy;
    }

    pub fn history(&self) -> &[String] {
        &self.history
    }

    /// Load a disc or an M3U playlist and insert its first disc.
    pub fn open(&mut self, path: impl AsRef<Path>) -> Result<SwapReport> {
        let root = self.allowed_root.clone();
        self.open_within(path, root.as_deref())
    }

    /// Open a disc or playlist with an explicit confinement root.
    pub fn open_within(
        &mut self,
        path: impl AsRef<Path>,
        root: Option<&Path>,
    ) -> Result<SwapReport> {
        let path = path.as_ref();
        if path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("m3u"))
            .unwrap_or(false)
        {
            let playlist = Playlist::parse_within(path, root)?;
            if playlist.entries.is_empty() {
                return Err(MediaError::Malformed("M3U playlist is empty".into()));
            }
            let mut first = None;
            for entry in playlist.entries {
                let index = self.find_or_add_slot(entry);
                first.get_or_insert(index);
            }
            // Insert the playlist's first entry, not slot 0: the manager may
            // already hold discs from an earlier open.
            self.insert_index_within(first.unwrap(), root)
        } else {
            let index = self.find_or_add_slot(path.to_path_buf());
            self.insert_index_within(index, root)
        }
    }

    fn find_or_add_slot(&mut self, path: PathBuf) -> usize {
        if let Some(i) = self.slots.iter().position(|s| s.path == path) {
            return i;
        }
        self.slots.push(Slot { path, disc: None });
        self.slots.len() - 1
    }

    /// Insert the disc at `index` of the known disc list.
    ///
    /// Reinserting the disc that is already selected (including after an
    /// eject) never triggers a reset.
    pub fn insert_index(&mut self, index: usize) -> Result<SwapReport> {
        let root = self.allowed_root.clone();
        self.insert_index_within(index, root.as_deref())
    }

    fn insert_index_within(&mut self, index: usize, root: Option<&Path>) -> Result<SwapReport> {
        if self.slots.get(index).is_none() {
            return Err(MediaError::Malformed(format!(
                "disc index {index} out of range"
            )));
        }
        let target_path = self.slots[index].path.clone();
        if target_path.as_os_str().is_empty() {
            return Err(MediaError::Malformed(format!(
                "disc slot {index} has no image"
            )));
        }

        let same_disc = self.current == Some(index)
            && self.inserted_path.as_deref() == Some(target_path.as_path());
        if same_disc {
            if self.slots[index].disc.is_none() {
                self.slots[index].disc = Some(open_disc_within(&target_path, root)?);
            }
            self.ejected = false;
            self.inserted_path = Some(target_path.clone());
            return Ok(SwapReport {
                changed: true,
                same_disc: true,
                reset: Some(ResetAction::None),
                manual_reset_required: false,
                from: Some(target_path.display().to_string()),
                to: Some(target_path.display().to_string()),
            });
        }

        let from = self.inserted_path.as_ref().map(|p| p.display().to_string());

        if self.slots[index].disc.is_none() {
            self.slots[index].disc = Some(open_disc_within(&target_path, root)?);
        }
        self.current = Some(index);
        self.inserted_path = Some(target_path.clone());
        self.ejected = false;
        self.media_selection = 0;

        let reset = match self.policy {
            SwapPolicy::AutoReset => ResetAction::Reset,
            SwapPolicy::NoReset | SwapPolicy::ManualReset => ResetAction::None,
        };
        let report = SwapReport {
            changed: true,
            same_disc: false,
            reset: Some(reset),
            manual_reset_required: self.policy == SwapPolicy::ManualReset,
            from,
            to: Some(target_path.display().to_string()),
        };
        self.history.push(format!(
            "insert {} ({})",
            report.to.as_deref().unwrap_or("?"),
            self.policy.as_str()
        ));
        Ok(report)
    }

    /// Insert a disc by path, adding it to the disc list if it is new. No M3U is
    /// required.
    pub fn insert_path(&mut self, path: impl AsRef<Path>) -> Result<SwapReport> {
        let index = self.find_or_add_slot(path.as_ref().to_path_buf());
        self.insert_index(index)
    }

    /// Eject the current disc. The slot keeps its path so it can be reinserted.
    pub fn eject(&mut self) -> SwapReport {
        let changed = !self.ejected;
        let from = self
            .inserted_path
            .clone()
            .or_else(|| {
                self.current
                    .and_then(|i| self.slots.get(i))
                    .map(|s| s.path.clone())
            })
            .map(|p| p.display().to_string());
        if let Some(i) = self.current {
            self.slots[i].disc = None;
        }
        // Keep `current` (and the inserted path) as the selected image; only
        // the tray is open, so reinserting it is still the same disc.
        self.ejected = true;
        if changed {
            self.history.push("eject".into());
        }
        SwapReport {
            changed,
            same_disc: false,
            reset: Some(ResetAction::None),
            manual_reset_required: false,
            from,
            to: None,
        }
    }

    /// Replace the image path of a slot. A cached disc is dropped and the
    /// slot is reopened on the next insert.
    pub fn replace_index(&mut self, index: usize, path: impl AsRef<Path>) -> Result<()> {
        let slot = self
            .slots
            .get_mut(index)
            .ok_or_else(|| MediaError::Malformed(format!("disc index {index} out of range")))?;
        slot.path = path.as_ref().to_path_buf();
        slot.disc = None;
        Ok(())
    }

    /// Add an empty image slot (filled later by `replace_index`).
    pub fn add_slot(&mut self) -> usize {
        self.slots.push(Slot {
            path: PathBuf::new(),
            disc: None,
        });
        self.slots.len() - 1
    }

    /// Select an image without inserting it (used while the tray is open).
    pub fn select_index(&mut self, index: usize) -> Result<()> {
        if self.slots.get(index).is_none() {
            return Err(MediaError::Malformed(format!(
                "disc index {index} out of range"
            )));
        }
        self.current = Some(index);
        Ok(())
    }

    /// Number of selectable media objects in the inserted disc (ZMD).
    pub fn media_count(&self) -> usize {
        self.current
            .and_then(|i| self.slots[i].disc.as_ref())
            .map(|d| d.media_count())
            .unwrap_or(0)
    }

    /// Select a media object inside the inserted disc.
    pub fn select_media(&mut self, index: usize) -> Result<()> {
        let i = self.current.ok_or(MediaError::NoDisc)?;
        let disc = self.slots[i].disc.as_mut().ok_or(MediaError::NoDisc)?;
        disc.select_media(index)?;
        self.media_selection = index;
        self.history.push(format!("select media {index}"));
        Ok(())
    }

    pub fn media_selection(&self) -> usize {
        self.media_selection
    }

    pub fn has_disc(&self) -> bool {
        self.current.is_some() && !self.ejected
    }

    pub fn disc_count(&self) -> usize {
        self.slots.len()
    }

    pub fn current_index(&self) -> Option<usize> {
        self.current
    }

    pub fn labels(&self) -> Vec<String> {
        self.slots
            .iter()
            .map(|s| s.path.display().to_string())
            .collect()
    }

    pub fn current_label(&self) -> Option<String> {
        self.current
            .and_then(|i| self.slots.get(i))
            .map(|s| s.path.display().to_string())
    }

    pub fn toc(&self) -> Option<DiscToc> {
        let i = self.current?;
        self.slots[i].disc.as_ref().map(|d| d.toc().clone())
    }

    pub fn read_sector(&mut self, lba: u32, out: &mut [u8; MODE1_SECTOR_SIZE]) -> Result<bool> {
        let i = self.current.ok_or(MediaError::NoDisc)?;
        let disc = self.slots[i].disc.as_mut().ok_or(MediaError::NoDisc)?;
        disc.read_sector(lba, out)
    }

    pub fn read_raw_sector(&mut self, lba: u32, out: &mut [u8; RAW_SECTOR_SIZE]) -> Result<bool> {
        let i = self.current.ok_or(MediaError::NoDisc)?;
        let disc = self.slots[i].disc.as_mut().ok_or(MediaError::NoDisc)?;
        disc.read_raw_sector(lba, out)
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
                std::env::temp_dir().join(format!("replay3do-swap-{}-{nanos}", std::process::id()));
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

    fn write_iso(dir: &Path, name: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, vec![0u8; MODE1_SECTOR_SIZE * 4]).unwrap();
        path
    }

    fn write_cue_bin(dir: &Path, name: &str) -> PathBuf {
        let bin = dir.join(format!("{name}.bin"));
        let mut image = vec![0u8; RAW_SECTOR_SIZE * 2];
        for sector in 0..2 {
            let start = sector * RAW_SECTOR_SIZE;
            image[start + 16..start + 16 + MODE1_SECTOR_SIZE].fill(0x5A);
        }
        std::fs::write(&bin, image).unwrap();
        let cue = dir.join(format!("{name}.cue"));
        std::fs::write(
            &cue,
            format!("FILE \"{name}.bin\" BINARY\n  TRACK 01 MODE1/2352\n    INDEX 01 00:00:00\n"),
        )
        .unwrap();
        cue
    }

    #[test]
    fn cue_bin_inserts_directly_without_a_playlist() {
        let dir = TempDir::new();
        let cue = write_cue_bin(dir.path(), "disc");
        let mut manager = MediaManager::new(SwapPolicy::AutoReset);
        let report = manager.open(&cue).unwrap();
        assert!(report.changed);
        assert!(manager.has_disc());
        assert_eq!(manager.disc_count(), 1);
        assert_eq!(manager.toc().unwrap().tracks.len(), 1);
        let mut out = [0u8; MODE1_SECTOR_SIZE];
        assert!(manager.read_sector(0, &mut out).unwrap());
        assert!(out.iter().all(|&b| b == 0x5A));
    }

    #[test]
    fn opening_a_playlist_after_a_disc_inserts_the_first_entry() {
        let dir = TempDir::new();
        let a = write_iso(dir.path(), "a.iso");
        let b = write_iso(dir.path(), "b.iso");
        let c = write_iso(dir.path(), "c.iso");
        let m3u = dir.path().join("set.m3u");
        std::fs::write(&m3u, "b.iso\nc.iso\n").unwrap();

        let mut manager = MediaManager::new(SwapPolicy::AutoReset);
        manager.open(&a).unwrap();
        let report = manager.open(&m3u).unwrap();
        assert_eq!(manager.disc_count(), 3);
        assert_eq!(manager.current_index(), Some(1));
        assert_eq!(manager.current_label(), Some(b.display().to_string()));
        assert_eq!(report.to, Some(b.display().to_string()));
        // Slot 0 still holds the previously inserted disc.
        assert!(!manager.insert_index(0).unwrap().same_disc);
        assert_eq!(manager.current_label(), Some(a.display().to_string()));
        assert_eq!(manager.disc_count(), 3);
        assert_eq!(manager.labels()[2], c.display().to_string());
    }

    #[test]
    fn eject_and_reinsert_same_disc_keeps_state() {
        let dir = TempDir::new();
        let a = write_iso(dir.path(), "a.iso");
        let mut manager = MediaManager::new(SwapPolicy::AutoReset);
        manager.open(&a).unwrap();

        let report = manager.eject();
        assert!(report.changed);
        assert!(!manager.has_disc());
        assert!(!manager.eject().changed, "second eject changes nothing");

        let report = manager.insert_index(0).unwrap();
        assert!(report.same_disc);
        assert_eq!(report.reset_action(), ResetAction::None);
        assert!(manager.has_disc());
    }

    #[test]
    fn different_disc_respects_each_policy() {
        let dir = TempDir::new();
        let a = write_iso(dir.path(), "a.iso");
        let b = write_iso(dir.path(), "b.iso");
        let mut manager = MediaManager::new(SwapPolicy::AutoReset);
        manager.open(&a).unwrap();
        manager.insert_path(&b).unwrap();

        let report = manager.insert_index(0).unwrap();
        assert!(!report.same_disc);
        assert_eq!(report.reset_action(), ResetAction::Reset);

        manager.set_policy(SwapPolicy::NoReset);
        let report = manager.insert_index(1).unwrap();
        assert!(!report.same_disc);
        assert_eq!(report.reset_action(), ResetAction::None);
        assert!(!report.manual_reset_required);

        manager.set_policy(SwapPolicy::ManualReset);
        let report = manager.insert_index(0).unwrap();
        assert!(!report.same_disc);
        assert_eq!(report.reset_action(), ResetAction::None);
        assert!(report.manual_reset_required);
    }

    #[test]
    fn replacing_the_inserted_image_counts_as_a_disc_change() {
        let dir = TempDir::new();
        let a = write_iso(dir.path(), "a.iso");
        let b = write_iso(dir.path(), "b.iso");
        let mut manager = MediaManager::new(SwapPolicy::AutoReset);
        manager.open(&a).unwrap();
        manager.replace_index(0, &b).unwrap();

        let report = manager.insert_index(0).unwrap();
        assert!(!report.same_disc);
        assert_eq!(report.reset_action(), ResetAction::Reset);
        assert_eq!(report.from, Some(a.display().to_string()));
        assert_eq!(report.to, Some(b.display().to_string()));
    }
}
