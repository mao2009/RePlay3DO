//! Bounded event ring buffer and event filters.
//!
//! Tracing must never be an unbounded allocation: the buffer keeps at most
//! `limit` events, evicts the oldest first, and counts what it dropped so a
//! truncated trace is reported as truncated instead of looking complete.

use std::collections::VecDeque;

use crate::event::TraceEvent;

/// Default retained-byte budget (events plus their strings).
pub const DEFAULT_TRACE_BYTES: usize = 64 << 20;
/// Hard cap for the retained-byte budget.
pub const MAX_TRACE_BYTES: usize = 256 << 20;
/// One event larger than this is rejected instead of being stored.
pub const MAX_EVENT_BYTES: usize = 64 << 10;

/// Selects which events are stored.
#[derive(Debug, Clone, Default)]
pub struct TraceFilter {
    /// Only these event names (empty = all).
    pub include: Vec<String>,
    /// Never these event names.
    pub exclude: Vec<String>,
    /// Only events whose related address is in `[min, max]`.
    pub address_min: Option<u32>,
    pub address_max: Option<u32>,
    /// Only events whose PC is in `[min, max]`.
    pub pc_min: Option<u32>,
    pub pc_max: Option<u32>,
}

impl TraceFilter {
    pub fn allows(&self, event: &TraceEvent) -> bool {
        let name = event.kind.name();
        if !self.include.is_empty() && !self.include.iter().any(|k| k == name) {
            return false;
        }
        if self.exclude.iter().any(|k| k == name) {
            return false;
        }
        if let Some(min) = self.address_min {
            match event.address {
                Some(address) if address >= min => {}
                _ => return false,
            }
        }
        if let Some(max) = self.address_max {
            match event.address {
                Some(address) if address <= max => {}
                _ => return false,
            }
        }
        if let Some(min) = self.pc_min {
            if event.pc < min {
                return false;
            }
        }
        if let Some(max) = self.pc_max {
            if event.pc > max {
                return false;
            }
        }
        true
    }
}

/// Ring buffer of trace events.
#[derive(Debug)]
pub struct TraceBuffer {
    events: VecDeque<TraceEvent>,
    limit: usize,
    byte_limit: usize,
    retained_bytes: usize,
    peak_bytes: usize,
    dropped: u64,
    dropped_by_bytes: u64,
    rejected_oversized: u64,
    filter: TraceFilter,
    enabled: bool,
}

impl TraceBuffer {
    pub fn new(limit: usize) -> Self {
        Self::with_limits(limit, DEFAULT_TRACE_BYTES)
    }

    /// Event-count and byte budgets together.
    pub fn with_limits(limit: usize, byte_limit: usize) -> Self {
        Self {
            events: VecDeque::new(),
            limit,
            byte_limit: byte_limit.min(MAX_TRACE_BYTES),
            retained_bytes: 0,
            peak_bytes: 0,
            dropped: 0,
            dropped_by_bytes: 0,
            rejected_oversized: 0,
            filter: TraceFilter::default(),
            enabled: true,
        }
    }

    /// A disabled buffer allocates nothing and stores nothing.
    pub fn disabled() -> Self {
        Self {
            events: VecDeque::new(),
            limit: 0,
            byte_limit: 0,
            retained_bytes: 0,
            peak_bytes: 0,
            dropped: 0,
            dropped_by_bytes: 0,
            rejected_oversized: 0,
            filter: TraceFilter::default(),
            enabled: false,
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }

    pub fn set_limit(&mut self, limit: usize) {
        let shrink = limit < self.limit;
        self.limit = limit;
        self.evict_to_limits(false);
        if shrink {
            self.events.shrink_to_fit();
        }
    }

    pub fn limit(&self) -> usize {
        self.limit
    }

    /// Set the retained-byte budget. Existing events are evicted oldest first.
    pub fn set_byte_limit(&mut self, byte_limit: usize) {
        let shrink = byte_limit < self.byte_limit;
        self.byte_limit = byte_limit.min(MAX_TRACE_BYTES);
        self.evict_to_limits(true);
        if shrink {
            self.events.shrink_to_fit();
        }
    }

    pub fn byte_limit(&self) -> usize {
        self.byte_limit
    }

    /// Estimated bytes retained by the stored events (including strings).
    pub fn retained_bytes(&self) -> usize {
        self.retained_bytes
    }

    /// Highest retained-byte value observed.
    pub fn peak_bytes(&self) -> usize {
        self.peak_bytes
    }

    /// Events evicted because of the byte budget (also counted in
    /// [`Self::dropped`]).
    pub fn dropped_by_bytes(&self) -> u64 {
        self.dropped_by_bytes
    }

    /// Events rejected because a single event exceeded the byte budget or
    /// [`MAX_EVENT_BYTES`].
    pub fn rejected_oversized(&self) -> u64 {
        self.rejected_oversized
    }

    fn evict_to_limits(&mut self, by_bytes: bool) {
        while self.events.len() > self.limit
            || (self.byte_limit > 0 && self.retained_bytes > self.byte_limit)
        {
            let Some(old) = self.events.pop_front() else {
                break;
            };
            self.retained_bytes = self.retained_bytes.saturating_sub(old.estimated_size());
            self.dropped += 1;
            if by_bytes && self.events.len() < self.limit {
                self.dropped_by_bytes += 1;
            }
        }
    }

    pub fn set_filter(&mut self, filter: TraceFilter) {
        self.filter = filter;
    }

    pub fn filter(&self) -> &TraceFilter {
        &self.filter
    }

    pub fn push(&mut self, event: TraceEvent) {
        if !self.enabled || self.limit == 0 || self.byte_limit == 0 || !self.filter.allows(&event) {
            return;
        }
        let size = event.estimated_size();
        if size > self.byte_limit || size > MAX_EVENT_BYTES {
            self.rejected_oversized += 1;
            return;
        }
        while self.events.len() >= self.limit || self.retained_bytes + size > self.byte_limit {
            let byte_pressure = self.retained_bytes + size > self.byte_limit;
            let Some(old) = self.events.pop_front() else {
                break;
            };
            self.retained_bytes = self.retained_bytes.saturating_sub(old.estimated_size());
            self.dropped += 1;
            if byte_pressure {
                self.dropped_by_bytes += 1;
            }
        }
        self.retained_bytes += size;
        self.peak_bytes = self.peak_bytes.max(self.retained_bytes);
        self.events.push_back(event);
    }

    pub fn len(&self) -> usize {
        self.events.len()
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    /// Number of events evicted by the ring (or by a shrinking limit).
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    pub fn clear(&mut self) {
        self.events.clear();
        self.retained_bytes = 0;
        self.dropped = 0;
        self.dropped_by_bytes = 0;
        self.rejected_oversized = 0;
    }

    /// Drop retained events and release their capacity.
    pub fn clear_and_shrink(&mut self) {
        self.clear();
        self.events.shrink_to_fit();
        self.peak_bytes = 0;
    }

    pub fn iter(&self) -> impl Iterator<Item = &TraceEvent> {
        self.events.iter()
    }

    /// Take every retained event as an owning iterator.
    ///
    /// The events are moved out of the buffer, so the byte accounting is
    /// correct even if the iterator is dropped early or forgotten with
    /// `mem::forget` (the events then leak, but the buffer no longer claims
    /// them).
    pub fn drain(&mut self) -> impl Iterator<Item = TraceEvent> {
        self.retained_bytes = 0;
        std::mem::take(&mut self.events).into_iter()
    }

    /// Take every retained event as an owned collection.
    pub fn take_events(&mut self) -> VecDeque<TraceEvent> {
        self.retained_bytes = 0;
        std::mem::take(&mut self.events)
    }

    /// Write every retained event as JSONL.
    pub fn write_jsonl(&self, mut out: impl std::io::Write) -> std::io::Result<usize> {
        let mut written = 0;
        for event in &self.events {
            writeln!(out, "{}", event.to_json())?;
            written += 1;
        }
        Ok(written)
    }

    /// Count retained events by kind name.
    pub fn counts(&self) -> std::collections::BTreeMap<String, u64> {
        let mut counts = std::collections::BTreeMap::new();
        for event in &self.events {
            *counts.entry(event.kind.name().to_string()).or_insert(0) += 1;
        }
        counts
    }
}

impl Default for TraceBuffer {
    fn default() -> Self {
        Self::new(65_536)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::EventKind;

    fn event(sequence: u64, kind: EventKind) -> TraceEvent {
        TraceEvent::new(
            sequence,
            kind,
            0x100,
            sequence,
            sequence,
            0,
            "svc".into(),
            0x13,
            0,
            [0; 16],
            0,
            None,
        )
    }

    #[test]
    fn ring_evicts_oldest_and_counts_drops() {
        let mut buffer = TraceBuffer::new(2);
        for i in 0..5 {
            buffer.push(event(
                i,
                EventKind::Marker {
                    label: i.to_string(),
                },
            ));
        }
        assert_eq!(buffer.len(), 2);
        assert_eq!(buffer.dropped(), 3);
        let seqs: Vec<u64> = buffer.iter().map(|e| e.sequence).collect();
        assert_eq!(seqs, vec![3, 4]);
    }

    #[test]
    fn disabled_buffer_stores_nothing() {
        let mut buffer = TraceBuffer::disabled();
        buffer.push(event(0, EventKind::Marker { label: "x".into() }));
        assert!(buffer.is_empty());
    }

    #[test]
    fn filter_selects_by_kind_and_address() {
        let mut buffer = TraceBuffer::new(10);
        buffer.set_filter(TraceFilter {
            include: vec!["mmio".into()],
            address_min: Some(0x0340_0000),
            address_max: Some(0x0340_FFFF),
            ..Default::default()
        });
        buffer.push(event(
            0,
            EventKind::Mmio {
                op: 1,
                address: 0x0340_0010,
                value: 1,
            },
        ));
        buffer.push(event(
            1,
            EventKind::Mmio {
                op: 1,
                address: 0x0330_0010,
                value: 1,
            },
        ));
        buffer.push(event(2, EventKind::Irq { cause: 4 }));
        assert_eq!(buffer.len(), 1);
        assert_eq!(buffer.iter().next().unwrap().sequence, 0);
    }

    #[test]
    fn byte_budget_evicts_oldest_and_is_never_exceeded() {
        let mut buffer = TraceBuffer::with_limits(100, 1024);
        for i in 0..50 {
            buffer.push(event(
                i,
                EventKind::Marker {
                    label: "x".repeat(64),
                },
            ));
        }
        assert!(buffer.retained_bytes() <= 1024);
        assert!(buffer.len() < 50);
        assert!(buffer.peak_bytes() <= 1024);
        assert!(buffer.dropped_by_bytes() > 0);
        assert_eq!(buffer.dropped(), buffer.dropped_by_bytes());
    }

    #[test]
    fn oversized_event_is_rejected_not_stored() {
        let mut buffer = TraceBuffer::with_limits(10, 128);
        buffer.push(event(
            0,
            EventKind::Marker {
                label: "x".repeat(256),
            },
        ));
        assert!(buffer.is_empty());
        assert_eq!(buffer.retained_bytes(), 0);
        assert_eq!(buffer.rejected_oversized(), 1);
    }

    #[test]
    fn shrinking_the_byte_limit_evicts() {
        let mut buffer = TraceBuffer::with_limits(100, 1 << 20);
        for i in 0..10 {
            buffer.push(event(
                i,
                EventKind::Marker {
                    label: String::new(),
                },
            ));
        }
        assert_eq!(buffer.len(), 10);
        buffer.set_byte_limit(1);
        assert!(buffer.is_empty());
        assert_eq!(buffer.retained_bytes(), 0);
    }

    #[test]
    fn clear_and_shrink_releases_the_ring() {
        let mut buffer = TraceBuffer::with_limits(100, 1 << 20);
        for i in 0..10 {
            buffer.push(event(
                i,
                EventKind::Marker {
                    label: String::new(),
                },
            ));
        }
        buffer.clear_and_shrink();
        assert!(buffer.is_empty());
        assert_eq!(buffer.retained_bytes(), 0);
        assert_eq!(buffer.peak_bytes(), 0);
    }

    #[test]
    fn drain_keeps_byte_accounting_consistent() {
        let mut buffer = TraceBuffer::with_limits(100, 1 << 20);
        for i in 0..5 {
            buffer.push(event(
                i,
                EventKind::Marker {
                    label: "x".repeat(32),
                },
            ));
        }
        assert!(buffer.retained_bytes() > 0);
        {
            let mut drained = buffer.drain();
            let _ = drained.next();
            // Dropping the iterator early still removes every event.
        }
        assert!(buffer.is_empty());
        assert_eq!(buffer.retained_bytes(), 0);
        buffer.push(event(9, EventKind::Marker { label: "y".into() }));
        assert_eq!(buffer.len(), 1);
        assert!(buffer.retained_bytes() > 0);
        let all: Vec<_> = buffer.drain().collect();
        assert_eq!(all.len(), 1);
        assert_eq!(buffer.retained_bytes(), 0);
    }

    #[test]
    fn forgotten_drain_iterator_cannot_corrupt_accounting() {
        let mut buffer = TraceBuffer::with_limits(100, 1 << 20);
        for i in 0..3 {
            buffer.push(event(
                i,
                EventKind::Marker {
                    label: String::new(),
                },
            ));
        }
        std::mem::forget(buffer.drain());
        assert!(buffer.is_empty());
        assert_eq!(buffer.retained_bytes(), 0);
        buffer.push(event(
            4,
            EventKind::Marker {
                label: String::new(),
            },
        ));
        assert_eq!(buffer.len(), 1);
        assert!(buffer.retained_bytes() > 0);
    }

    #[test]
    fn shrinking_the_limit_evicts_and_counts() {
        let mut buffer = TraceBuffer::new(4);
        for i in 0..4 {
            buffer.push(event(
                i,
                EventKind::Marker {
                    label: String::new(),
                },
            ));
        }
        buffer.set_limit(1);
        assert_eq!(buffer.len(), 1);
        assert_eq!(buffer.dropped(), 3);
    }
}
