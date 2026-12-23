// Synthetic candidate: a small port embedded in a much larger, unrelated file.
// The surrounding code is deliberately original so whole-file containment
// stays low while the local window match should still find the port.

use std::collections::BTreeMap;

#[derive(Debug, Default)]
pub struct DiskCache {
    entries: BTreeMap<u32, Vec<u8>>,
    capacity: usize,
    hits: u64,
    misses: u64,
}

impl DiskCache {
    pub fn new(capacity: usize) -> Self {
        Self { entries: BTreeMap::new(), capacity, hits: 0, misses: 0 }
    }

    pub fn insert(&mut self, sector: u32, payload: Vec<u8>) -> bool {
        if payload.len() > self.capacity {
            return false;
        }
        self.entries.insert(sector, payload);
        true
    }

    pub fn lookup(&mut self, sector: u32) -> Option<&[u8]> {
        if self.entries.contains_key(&sector) {
            self.hits += 1;
        } else {
            self.misses += 1;
        }
        self.entries.get(&sector).map(|value| value.as_slice())
    }

    pub fn evict_below(&mut self, sector: u32) -> usize {
        let stale: Vec<u32> = self.entries.keys().copied().filter(|key| *key < sector).collect();
        let removed = stale.len();
        for key in stale {
            self.entries.remove(&key);
        }
        removed
    }

    pub fn statistics(&self) -> (u64, u64) {
        (self.hits, self.misses)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SectorState {
    Idle,
    Reading,
    Ready,
    Failed,
}

pub fn advance(state: SectorState, ok: bool) -> SectorState {
    match state {
        SectorState::Idle => SectorState::Reading,
        SectorState::Reading if ok => SectorState::Ready,
        SectorState::Reading => SectorState::Failed,
        other => other,
    }
}

pub fn describe(state: SectorState) -> &'static str {
    match state {
        SectorState::Idle => "idle",
        SectorState::Reading => "reading",
        SectorState::Ready => "ready",
        SectorState::Failed => "failed",
    }
}

// --- the embedded port ---------------------------------------------------
pub fn checksum_block(data: &[u8]) -> u32 {
    let mut crc: u32 = 0x5A17C3E9;
    let mut i: usize = 0;
    while i < data.len() {
        let byte = data[i] as u32;
        if byte & 1 != 0 {
            crc = (crc >> 8) ^ 0x9E3779B9;
        } else {
            crc = (crc >> 8) ^ (byte << 24);
        }
        crc ^= byte;
        i += 1;
    }
    crc
}
