//! Streaming differential trace comparison.
//!
//! Two traces are read line by line; nothing is loaded whole. Lines are
//! normalized into [`Canonical`] records with an alignment key and a set of
//! comparable numeric fields. The comparer then:
//!
//! 1. matches equal records,
//! 2. on a mismatch, tries to resynchronize within a bounded look-ahead
//!    window (so an inserted or dropped record is reported as such),
//! 3. otherwise reports the records as changed when their keys agree,
//! 4. stops at an ambiguous mismatch instead of guessing.
//!
//! Both emulators' instruction traces and both rich/portable JSONL event
//! traces normalize through the same path.

use std::collections::{BTreeMap, VecDeque};
use std::io::BufRead;

use serde::Serialize;

use crate::instruction::InstructionRecord;

/// Input dialect.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TraceFormat {
    /// Detect per line: `{` starts JSON, `I ` or a hex triplet is an
    /// instruction line.
    #[default]
    Auto,
    /// Instruction records (5DO or RePlay3DO canonical).
    Instruction,
    /// JSONL events (RePlay3DO rich or Trace Event v1).
    EventJson,
}

/// A normalized trace line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Canonical {
    /// Alignment key: equal keys are candidates for the same event.
    pub key: String,
    /// Comparable numeric fields.
    pub fields: BTreeMap<String, u64>,
    /// Human-readable form shown in reports.
    pub text: String,
}

/// How two records differ.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DivergenceKind {
    /// Present on the left (expected) side only.
    Missing,
    /// Present on the right (actual) side only.
    Extra,
    /// Same alignment key, different fields.
    Changed,
    /// No bounded alignment was possible.
    Ambiguous,
}

/// One reported divergence.
#[derive(Debug, Clone, Serialize)]
pub struct Divergence {
    pub kind: DivergenceKind,
    /// Index in the aligned stream (number of matched records before it).
    pub index: u64,
    pub left_line: Option<u64>,
    pub right_line: Option<u64>,
    pub left: Option<String>,
    pub right: Option<String>,
    /// Fields present on both sides with different values.
    pub changed_fields: Vec<String>,
    /// Fields only one side recorded (for example 5DO has no registers).
    pub uncomparable_fields: Vec<String>,
}

/// Comparison settings.
#[derive(Debug, Clone)]
pub struct DiffOptions {
    pub format: TraceFormat,
    /// Context records kept before the first divergence.
    pub context: usize,
    /// Look-ahead window used for resynchronization.
    pub window: usize,
    /// Maximum divergences to report.
    pub max_divergences: usize,
    /// Restrict to records whose related address (or PC) is in range.
    pub address_min: Option<u32>,
    pub address_max: Option<u32>,
    /// Restrict JSON events to these event names.
    pub event_filter: Vec<String>,
    /// Compare register fields. Harmless when one side has none.
    pub compare_registers: bool,
    /// Field names (for example `cpsr`) excluded from the comparison.
    pub ignore_fields: Vec<String>,
}

impl Default for DiffOptions {
    fn default() -> Self {
        Self {
            format: TraceFormat::Auto,
            context: 3,
            window: 64,
            max_divergences: 1,
            address_min: None,
            address_max: None,
            event_filter: Vec::new(),
            compare_registers: true,
            ignore_fields: Vec::new(),
        }
    }
}

/// Comparison result. Serializes to JSON for tooling.
#[derive(Debug, Clone, Serialize)]
pub struct DiffReport {
    pub left_records: u64,
    pub right_records: u64,
    pub left_skipped: u64,
    pub right_skipped: u64,
    pub matched: u64,
    pub divergences: Vec<Divergence>,
    pub context_before: Vec<String>,
    pub context_after_left: Vec<String>,
    pub context_after_right: Vec<String>,
    /// True when comparison stopped because of the divergence limit.
    pub truncated: bool,
    /// True when both inputs ended without any divergence.
    pub identical: bool,
}

impl DiffReport {
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }
}

struct LineSource<R: BufRead> {
    reader: R,
    line_no: u64,
    pending: VecDeque<(u64, Canonical)>,
    skipped: u64,
    total: u64,
    format: TraceFormat,
    options: DiffOptions,
}

impl<R: BufRead> LineSource<R> {
    fn new(reader: R, options: DiffOptions) -> Self {
        Self {
            reader,
            line_no: 0,
            pending: VecDeque::new(),
            skipped: 0,
            total: 0,
            format: options.format,
            options,
        }
    }

    fn read_next(&mut self) -> Option<(u64, Canonical)> {
        let mut line = String::new();
        loop {
            line.clear();
            match self.reader.read_line(&mut line) {
                Ok(0) => return None,
                Ok(_) => {
                    self.line_no += 1;
                    let trimmed = line.trim_end_matches(['\r', '\n']);
                    if trimmed.trim().is_empty() || trimmed.trim_start().starts_with('#') {
                        continue;
                    }
                    match canonicalize(trimmed, self.format, &self.options) {
                        Some(record) => {
                            self.total += 1;
                            return Some((self.line_no, record));
                        }
                        None => {
                            // Filters intentionally drop records; parse
                            // failures are counted as skipped.
                            if !filtered_out(trimmed, self.format, &self.options) {
                                self.skipped += 1;
                            }
                        }
                    }
                }
                Err(_) => return None,
            }
        }
    }

    fn next(&mut self) -> Option<(u64, Canonical)> {
        if let Some(item) = self.pending.pop_front() {
            return Some(item);
        }
        self.read_next()
    }

    fn peek_at(&mut self, offset: usize) -> Option<&(u64, Canonical)> {
        while self.pending.len() <= offset {
            match self.read_next() {
                Some(item) => self.pending.push_back(item),
                None => break,
            }
        }
        self.pending.get(offset)
    }
}

fn filtered_out(line: &str, format: TraceFormat, options: &DiffOptions) -> bool {
    let trimmed = line.trim();
    let is_json = match format {
        TraceFormat::EventJson => true,
        TraceFormat::Instruction => false,
        TraceFormat::Auto => trimmed.starts_with('{'),
    };
    if !is_json {
        return false;
    }
    let Ok(value) = serde_json::from_str::<serde_json::Value>(trimmed) else {
        return false;
    };
    let name = event_name(&value);
    let address = event_address(&value);
    !in_address_range(address, options)
        || name.as_deref().is_some_and(|name| {
            !options.event_filter.is_empty() && !options.event_filter.contains(&name.to_string())
        })
}

fn in_address_range(address: Option<u32>, options: &DiffOptions) -> bool {
    if options.address_min.is_none() && options.address_max.is_none() {
        return true;
    }
    match address {
        Some(address) => {
            options.address_min.is_none_or(|min| address >= min)
                && options.address_max.is_none_or(|max| address <= max)
        }
        None => false,
    }
}

fn canonicalize(line: &str, format: TraceFormat, options: &DiffOptions) -> Option<Canonical> {
    let is_json = match format {
        TraceFormat::EventJson => true,
        TraceFormat::Instruction => false,
        TraceFormat::Auto => line.trim_start().starts_with('{'),
    };
    if is_json {
        canonicalize_event(line, options)
    } else {
        canonicalize_instruction(line, options)
    }
}

fn canonicalize_instruction(line: &str, options: &DiffOptions) -> Option<Canonical> {
    let record = InstructionRecord::parse(line)?;
    if !in_address_range(Some(record.pc), options) {
        return None;
    }
    let mut fields = BTreeMap::new();
    fields.insert("pc".to_string(), record.pc as u64);
    fields.insert("cpsr".to_string(), record.cpsr as u64);
    if options.compare_registers {
        if let Some(registers) = &record.registers {
            for (index, value) in registers.iter().enumerate() {
                fields.insert(format!("r{index}"), *value as u64);
            }
        }
    }
    Some(Canonical {
        key: format!("insn@{}", record.pc),
        fields,
        text: record.to_canonical(),
    })
}

fn event_name(value: &serde_json::Value) -> Option<String> {
    value
        .get("event")
        .and_then(|v| v.as_str())
        .or_else(|| {
            value
                .get("kind")
                .and_then(|k| k.get("type"))
                .and_then(|v| v.as_str())
        })
        .or_else(|| value.get("type").and_then(|v| v.as_str()))
        .map(str::to_string)
}

fn parse_u64(value: &serde_json::Value) -> Option<u64> {
    if let Some(n) = value.as_u64() {
        return Some(n);
    }
    let text = value.as_str()?;
    let text = text.strip_prefix("0x").unwrap_or(text);
    u64::from_str_radix(text, 16).ok()
}

fn event_address(value: &serde_json::Value) -> Option<u32> {
    value
        .get("address")
        .and_then(parse_u64)
        .or_else(|| {
            value
                .get("kind")
                .and_then(|k| k.get("address"))
                .and_then(parse_u64)
        })
        .and_then(|v| u32::try_from(v).ok())
}

fn canonicalize_event(line: &str, options: &DiffOptions) -> Option<Canonical> {
    let value: serde_json::Value = serde_json::from_str(line).ok()?;
    let name = event_name(&value)?;
    if !options.event_filter.is_empty() && !options.event_filter.contains(&name) {
        return None;
    }
    let address = event_address(&value);
    if !in_address_range(address, options) {
        return None;
    }
    let mut fields = BTreeMap::new();
    flatten("", &value, &mut fields);
    // Monotonic counters and identity fields never align between producers.
    for key in ["sequence", "instruction", "cycle", "schema_version"] {
        fields.remove(key);
    }
    if !options.compare_registers {
        fields.retain(|key, _| !key.starts_with("registers.") && !key.starts_with("r"));
    }
    let key = match address {
        Some(address) => format!("{name}@0x{address:08x}"),
        None => name,
    };
    Some(Canonical {
        key,
        fields,
        text: line.trim().to_string(),
    })
}

/// Flatten every numeric value (and hex string) in a JSON document.
fn flatten(prefix: &str, value: &serde_json::Value, out: &mut BTreeMap<String, u64>) {
    match value {
        serde_json::Value::Object(map) => {
            for (key, value) in map {
                let path = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{prefix}.{key}")
                };
                flatten(&path, value, out);
            }
        }
        serde_json::Value::Array(items) => {
            for (index, value) in items.iter().enumerate() {
                flatten(&format!("{prefix}.{index}"), value, out);
            }
        }
        serde_json::Value::Number(_) | serde_json::Value::String(_) => {
            if let Some(number) = parse_u64(value) {
                out.insert(prefix.to_string(), number);
            }
        }
        _ => {}
    }
}

fn compare_fields(
    left: &Canonical,
    right: &Canonical,
    ignore: &[String],
) -> (Vec<String>, Vec<String>) {
    let mut changed = Vec::new();
    let mut uncomparable = Vec::new();
    for (key, left_value) in &left.fields {
        if ignore.iter().any(|ignored| ignored == key) {
            continue;
        }
        match right.fields.get(key) {
            Some(right_value) if right_value != left_value => changed.push(key.clone()),
            Some(_) => {}
            None => uncomparable.push(key.clone()),
        }
    }
    for key in right.fields.keys() {
        if ignore.iter().any(|ignored| ignored == key) {
            continue;
        }
        if !left.fields.contains_key(key) {
            uncomparable.push(key.clone());
        }
    }
    uncomparable.sort();
    uncomparable.dedup();
    (changed, uncomparable)
}

fn equivalent(left: &Canonical, right: &Canonical, ignore: &[String]) -> bool {
    left.key == right.key && compare_fields(left, right, ignore).0.is_empty()
}

/// Compare two readers and report divergences.
pub fn diff_readers<L: BufRead, R: BufRead>(left: L, right: R, options: DiffOptions) -> DiffReport {
    let mut left = LineSource::new(left, options.clone());
    let mut right = LineSource::new(right, options.clone());
    let mut matched = 0u64;
    let mut divergences = Vec::new();
    let mut context_before: VecDeque<String> = VecDeque::new();
    let mut context_after_left = Vec::new();
    let mut context_after_right = Vec::new();
    let mut truncated = false;
    let mut divergent = false;

    loop {
        if divergent && divergences.len() >= options.max_divergences.max(1) {
            truncated = true;
            break;
        }
        let a = left.next();
        let b = right.next();
        match (a, b) {
            (None, None) => break,
            (Some((line_a, x)), Some((line_b, y))) => {
                if equivalent(&x, &y, &options.ignore_fields) {
                    matched += 1;
                    if options.context > 0 {
                        context_before.push_back(x.text.clone());
                        while context_before.len() > options.context {
                            context_before.pop_front();
                        }
                    }
                    continue;
                }
                // Try bounded resynchronization before declaring a change.
                let mut left_ahead = None;
                for offset in 0..options.window {
                    match left.peek_at(offset) {
                        Some((_, candidate)) if candidate.key == y.key => {
                            left_ahead = Some(offset);
                            break;
                        }
                        Some(_) => {}
                        None => break,
                    }
                }
                let mut right_ahead = None;
                for offset in 0..options.window {
                    match right.peek_at(offset) {
                        Some((_, candidate)) if candidate.key == x.key => {
                            right_ahead = Some(offset);
                            break;
                        }
                        Some(_) => {}
                        None => break,
                    }
                }
                let kind = if x.key == y.key {
                    DivergenceKind::Changed
                } else {
                    match (left_ahead, right_ahead) {
                        (Some(l), Some(r)) if l <= r => {
                            for _ in 0..l {
                                left.next();
                            }
                            // `y` is the record the left side resynchronizes
                            // to; it must be compared again on the next loop.
                            right.pending.push_front((line_b, y.clone()));
                            DivergenceKind::Extra
                        }
                        (Some(_), Some(_)) => {
                            for _ in 0..right_ahead.unwrap() {
                                right.next();
                            }
                            left.pending.push_front((line_a, x.clone()));
                            DivergenceKind::Missing
                        }
                        (Some(l), None) => {
                            for _ in 0..l {
                                left.next();
                            }
                            right.pending.push_front((line_b, y.clone()));
                            DivergenceKind::Extra
                        }
                        (None, Some(r)) => {
                            for _ in 0..r {
                                right.next();
                            }
                            left.pending.push_front((line_a, x.clone()));
                            DivergenceKind::Missing
                        }
                        (None, None) => DivergenceKind::Ambiguous,
                    }
                };
                let (changed_fields, uncomparable_fields) =
                    compare_fields(&x, &y, &options.ignore_fields);
                divergences.push(Divergence {
                    kind,
                    index: matched,
                    left_line: Some(line_a),
                    right_line: Some(line_b),
                    left: Some(x.text.clone()),
                    right: Some(y.text.clone()),
                    changed_fields,
                    uncomparable_fields,
                });
                divergent = true;
                if kind == DivergenceKind::Ambiguous {
                    break;
                }
                if options.context > 0 {
                    for _ in 0..options.context {
                        if let Some((_, item)) = left.next() {
                            context_after_left.push(item.text);
                        }
                        if let Some((_, item)) = right.next() {
                            context_after_right.push(item.text);
                        }
                    }
                }
            }
            (Some((line_a, x)), None) => {
                divergences.push(Divergence {
                    kind: DivergenceKind::Missing,
                    index: matched,
                    left_line: Some(line_a),
                    right_line: None,
                    left: Some(x.text),
                    right: None,
                    changed_fields: Vec::new(),
                    uncomparable_fields: Vec::new(),
                });
                divergent = true;
            }
            (None, Some((line_b, y))) => {
                divergences.push(Divergence {
                    kind: DivergenceKind::Extra,
                    index: matched,
                    left_line: None,
                    right_line: Some(line_b),
                    left: None,
                    right: Some(y.text),
                    changed_fields: Vec::new(),
                    uncomparable_fields: Vec::new(),
                });
                divergent = true;
            }
        }
        if divergent && options.max_divergences <= 1 {
            truncated = true;
            break;
        }
    }

    DiffReport {
        left_records: left.total,
        right_records: right.total,
        left_skipped: left.skipped,
        right_skipped: right.skipped,
        matched,
        identical: divergences.is_empty() && left.pending.is_empty() && right.pending.is_empty(),
        divergences,
        context_before: context_before.into_iter().collect(),
        context_after_left,
        context_after_right,
        truncated,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn diff(left: &str, right: &str) -> DiffReport {
        diff_readers(
            Cursor::new(left.to_string()),
            Cursor::new(right.to_string()),
            DiffOptions {
                max_divergences: 1,
                context: 2,
                ..DiffOptions::default()
            },
        )
    }

    #[test]
    fn identical_instruction_traces_match() {
        let trace =
            "I pc=00000000 cpsr=00000013 r0=00000001\nI pc=00000004 cpsr=00000013 r0=00000002\n";
        let report = diff(trace, trace);
        assert!(report.identical);
        assert_eq!(report.matched, 2);
    }

    #[test]
    fn first_register_divergence_is_reported_with_context() {
        let left = "I pc=00000000 cpsr=00000013 r0=00000001\nI pc=00000004 cpsr=00000013 r0=00000002\nI pc=00000008 cpsr=00000013 r0=00000003\n";
        let right = "I pc=00000000 cpsr=00000013 r0=00000001\nI pc=00000004 cpsr=00000013 r0=000000ff\nI pc=00000008 cpsr=00000013 r0=00000003\n";
        let report = diff(left, right);
        assert_eq!(report.matched, 1);
        let first = &report.divergences[0];
        assert_eq!(first.kind, DivergenceKind::Changed);
        assert!(first.changed_fields.contains(&"r0".to_string()));
        assert_eq!(report.context_before.len(), 1);
    }

    #[test]
    fn missing_record_resynchronizes() {
        let left = "I pc=00000000 cpsr=00000013\nI pc=00000008 cpsr=00000013\n";
        let right = "I pc=00000000 cpsr=00000013\nI pc=00000004 cpsr=00000013\nI pc=00000008 cpsr=00000013\n";
        let report = diff(left, right);
        assert_eq!(report.divergences[0].kind, DivergenceKind::Missing);
    }

    #[test]
    fn extra_record_resynchronizes() {
        let left = "I pc=00000000 cpsr=00000013\nI pc=00000004 cpsr=00000013\nI pc=00000008 cpsr=00000013\n";
        let right = "I pc=00000000 cpsr=00000013\nI pc=00000008 cpsr=00000013\n";
        let report = diff(left, right);
        assert_eq!(report.divergences[0].kind, DivergenceKind::Extra);
    }

    #[test]
    fn fivedo_lines_parse_and_compare_on_pc_and_cpsr() {
        let left = "000284ec 00000010 e1a00080 mov r0, r0, lsl #1\n000284f0 00000010 e58d0000 str r0, [r13]\n";
        let right = "I pc=000284ec cpsr=00000010\nI pc=000284f0 cpsr=00000010\n";
        let report = diff(left, right);
        assert!(report.identical, "{report:?}");
    }

    #[test]
    fn json_events_filter_and_compare_details() {
        let left = r#"{"sequence":1,"kind":{"type":"mmio","op":1,"address":208,"value":5},"pc":256,"cpsr":19}"#;
        let right = r#"{"sequence":9,"kind":{"type":"mmio","op":1,"address":208,"value":6},"pc":256,"cpsr":19}"#;
        let report = diff_readers(
            Cursor::new(left),
            Cursor::new(right),
            DiffOptions::default(),
        );
        assert_eq!(report.divergences[0].kind, DivergenceKind::Changed);
        assert!(report.divergences[0]
            .changed_fields
            .iter()
            .any(|f| f.contains("value")));
    }

    #[test]
    fn event_filter_drops_unrelated_events() {
        let left = concat!(
            r#"{"kind":{"type":"irq","cause":4},"pc":1}"#,
            "\n",
            r#"{"kind":{"type":"mmio","address":8,"value":1},"pc":2}"#,
            "\n"
        );
        let right = concat!(
            r#"{"kind":{"type":"irq","cause":4},"pc":1}"#,
            "\n",
            r#"{"kind":{"type":"mmio","address":8,"value":2},"pc":2}"#,
            "\n"
        );
        let report = diff_readers(
            Cursor::new(left),
            Cursor::new(right),
            DiffOptions {
                event_filter: vec!["mmio".into()],
                ..DiffOptions::default()
            },
        );
        assert_eq!(report.left_records, 1);
        assert_eq!(report.divergences[0].kind, DivergenceKind::Changed);
    }

    #[test]
    fn address_range_limits_comparison() {
        let left = "I pc=00001000 cpsr=13\nI pc=00002000 cpsr=13\n";
        let right = "I pc=00001000 cpsr=13\nI pc=00002000 cpsr=99\n";
        let report = diff_readers(
            Cursor::new(left),
            Cursor::new(right),
            DiffOptions {
                address_min: Some(0x1000),
                address_max: Some(0x1FFF),
                ..DiffOptions::default()
            },
        );
        assert!(report.identical);
        assert_eq!(report.left_records, 1);
    }
}
