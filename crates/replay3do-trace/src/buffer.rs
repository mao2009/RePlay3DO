//! Bounded event ring buffer and event filters.
//!
//! Tracing must never be an unbounded allocation: the buffer keeps at most
//! `limit` events, evicts the oldest first, and counts what it dropped so a
//! truncated trace is reported as truncated instead of looking complete.

use std::collections::VecDeque;

use crate::event::TraceEvent;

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
    dropped: u64,
    filter: TraceFilter,
    enabled: bool,
}

impl TraceBuffer {
    pub fn new(limit: usize) -> Self {
        Self {
            events: VecDeque::new(),
            limit,
            dropped: 0,
            filter: TraceFilter::default(),
            enabled: true,
        }
    }

    /// A disabled buffer allocates nothing and stores nothing.
    pub fn disabled() -> Self {
        Self {
            events: VecDeque::new(),
            limit: 0,
            dropped: 0,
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
        self.limit = limit;
        while self.events.len() > self.limit {
            self.events.pop_front();
            self.dropped += 1;
        }
    }

    pub fn limit(&self) -> usize {
        self.limit
    }

    pub fn set_filter(&mut self, filter: TraceFilter) {
        self.filter = filter;
    }

    pub fn filter(&self) -> &TraceFilter {
        &self.filter
    }

    pub fn push(&mut self, event: TraceEvent) {
        if !self.enabled || self.limit == 0 || !self.filter.allows(&event) {
            return;
        }
        if self.events.len() == self.limit {
            self.events.pop_front();
            self.dropped += 1;
        }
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
        self.dropped = 0;
    }

    pub fn iter(&self) -> impl Iterator<Item = &TraceEvent> {
        self.events.iter()
    }

    pub fn drain(&mut self) -> impl Iterator<Item = TraceEvent> + '_ {
        self.events.drain(..)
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
