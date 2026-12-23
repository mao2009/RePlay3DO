//! Streaming differential trace comparison.
//!
//! Two traces are read line by line; nothing is loaded whole. Lines are
//! normalized into [`Canonical`] records with an alignment key and a set of
//! typed, comparable fields. The comparer then:
//!
//! 1. matches equal records,
//! 2. on a mismatch, tries to resynchronize within a bounded look-ahead
//!    window (so an inserted or dropped record is reported as such),
//! 3. otherwise reports the records as changed when their keys agree,
//! 4. stops at an ambiguous mismatch instead of guessing.
//!
//! I/O errors, invalid UTF-8 and over-long lines are typed errors
//! ([`DiffError`]); they are never reported as a clean end of input. Input is
//! bounded per line, and options are bounded before any allocation.
//!
//! Both emulators' instruction traces and both rich/portable JSONL event
//! traces normalize through the same path.

use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::io::BufRead;

use serde::Serialize;

use crate::instruction::InstructionRecord;

/// Maximum bytes of one input line (JSON or instruction record).
pub const MAX_LINE_BYTES: usize = 1 << 20;
/// Maximum resynchronization look-ahead window.
pub const MAX_WINDOW: usize = 65_536;
/// Maximum context records kept before a divergence.
pub const MAX_CONTEXT: usize = 10_000;
/// Maximum divergences reported in one comparison.
pub const MAX_DIVERGENCES: usize = 10_000;
/// Maximum length of one string field retained from a record.
pub const MAX_STRING_BYTES: usize = 4096;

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

/// Which side of the comparison a record came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Left,
    Right,
}

impl fmt::Display for Side {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Left => f.write_str("left"),
            Self::Right => f.write_str("right"),
        }
    }
}

/// Typed input failure. A comparison never turns one of these into a match.
#[derive(Debug)]
pub enum DiffError {
    Io {
        side: Side,
        line: u64,
        message: String,
    },
    LineTooLong {
        side: Side,
        line: u64,
        limit: usize,
    },
    InvalidUtf8 {
        side: Side,
        line: u64,
    },
    InvalidOptions {
        message: String,
    },
}

impl fmt::Display for DiffError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io {
                side,
                line,
                message,
            } => write!(f, "{side} input: i/o error at line {line}: {message}"),
            Self::LineTooLong { side, line, limit } => {
                write!(f, "{side} input: line {line} exceeds {limit} bytes")
            }
            Self::InvalidUtf8 { side, line } => {
                write!(f, "{side} input: invalid UTF-8 at line {line}")
            }
            Self::InvalidOptions { message } => write!(f, "invalid options: {message}"),
        }
    }
}

impl std::error::Error for DiffError {}

pub type DiffResult<T> = Result<T, DiffError>;

/// Typed comparison value. Distinguishes types that text flattening would
/// collapse (`1`, `"1"`, `true`, `null`, missing).
#[derive(Debug, Clone, PartialEq)]
pub enum CanonicalValue {
    Int(i64),
    Float(f64),
    Str(String),
    Bool(bool),
    Null,
    Array(Vec<CanonicalValue>),
    Object(BTreeMap<String, CanonicalValue>),
}

impl CanonicalValue {
    pub fn type_name(&self) -> &'static str {
        match self {
            Self::Int(_) => "integer",
            Self::Float(_) => "float",
            Self::Str(_) => "string",
            Self::Bool(_) => "boolean",
            Self::Null => "null",
            Self::Array(_) => "array",
            Self::Object(_) => "object",
        }
    }

    /// Stable single-line rendering for reports.
    pub fn render(&self) -> String {
        match self {
            Self::Int(value) => value.to_string(),
            Self::Float(value) => format!("{value:?}"),
            Self::Str(value) => format!("{value:?}"),
            Self::Bool(value) => value.to_string(),
            Self::Null => "null".to_string(),
            Self::Array(items) => {
                let rendered: Vec<String> = items.iter().map(Self::render).collect();
                format!("[{}]", rendered.join(", "))
            }
            Self::Object(map) => {
                let rendered: Vec<String> = map
                    .iter()
                    .map(|(key, value)| format!("{key}: {}", value.render()))
                    .collect();
                format!("{{{}}}", rendered.join(", "))
            }
        }
    }
}

/// A normalized trace line.
#[derive(Debug, Clone, PartialEq)]
pub struct Canonical {
    /// Alignment key: equal keys are candidates for the same event.
    pub key: String,
    /// Comparable typed fields.
    pub fields: BTreeMap<String, CanonicalValue>,
    /// Human-readable form shown in reports.
    pub text: String,
}

/// How two records (or a whole comparison) matched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MatchStatus {
    /// Every field is present on both sides with equal values.
    StrictMatch,
    /// All fields present on both sides are equal, but some fields could not
    /// be compared (for example 5DO instruction lines carry no registers).
    PartialMatch,
    /// At least one comparable field differs, or a record is missing.
    Diverged,
    /// Records align but no field can be compared.
    Uncomparable,
    /// The comparison stopped before the inputs ended, or some lines could
    /// not be parsed.
    Incomplete,
    /// The input could not be read.
    InputError,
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

/// One field present on both sides with different values.
#[derive(Debug, Clone, Serialize)]
pub struct FieldChange {
    pub field: String,
    pub left_type: &'static str,
    pub right_type: &'static str,
    pub left: String,
    pub right: String,
}

/// One reported divergence.
#[derive(Debug, Clone, Serialize)]
pub struct Divergence {
    pub kind: DivergenceKind,
    pub status: MatchStatus,
    /// Index in the aligned stream (number of matched records before it).
    pub index: u64,
    pub left_line: Option<u64>,
    pub right_line: Option<u64>,
    pub left: Option<String>,
    pub right: Option<String>,
    /// Fields present on both sides with different values.
    pub changed_fields: Vec<FieldChange>,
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
    /// Strict mode: a field present on only one side is a divergence.
    /// Heterogeneous mode (the default) reports it as a partial match.
    pub strict: bool,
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
            strict: false,
        }
    }
}

impl DiffOptions {
    fn validate(&self) -> DiffResult<()> {
        if self.window > MAX_WINDOW {
            return Err(DiffError::InvalidOptions {
                message: format!("window must be at most {MAX_WINDOW}"),
            });
        }
        if self.context > MAX_CONTEXT {
            return Err(DiffError::InvalidOptions {
                message: format!("context must be at most {MAX_CONTEXT}"),
            });
        }
        if self.max_divergences == 0 || self.max_divergences > MAX_DIVERGENCES {
            return Err(DiffError::InvalidOptions {
                message: format!("max_divergences must be between 1 and {MAX_DIVERGENCES}"),
            });
        }
        if let (Some(min), Some(max)) = (self.address_min, self.address_max) {
            if min > max {
                return Err(DiffError::InvalidOptions {
                    message: "address_min is above address_max".to_string(),
                });
            }
        }
        Ok(())
    }
}

/// Comparison result. Serializes to JSON for tooling.
#[derive(Debug, Clone, Serialize)]
pub struct DiffReport {
    /// Overall classification of the comparison.
    pub status: MatchStatus,
    /// Whether strict matching was requested.
    pub strict: bool,
    /// Records consumed from each side (not the file length when the
    /// comparison stopped early).
    pub left_consumed: u64,
    pub right_consumed: u64,
    /// Lines that could not be parsed into a record.
    pub left_skipped: u64,
    pub right_skipped: u64,
    pub matched: u64,
    pub strict_matches: u64,
    pub partial_matches: u64,
    /// Fields compared on matched records (equal or not).
    pub comparable_fields: u64,
    /// Fields present on one side only on matched records.
    pub uncomparable_fields: u64,
    /// Records reported as missing or extra.
    pub missing_records: u64,
    /// Unparsable lines on both sides.
    pub unparsable_lines: u64,
    pub divergences: Vec<Divergence>,
    pub context_before: Vec<String>,
    pub context_after_left: Vec<String>,
    pub context_after_right: Vec<String>,
    /// True when comparison stopped because of the divergence limit or a
    /// bounded window, not because both inputs ended.
    pub truncated: bool,
    /// True when both inputs ended with no divergence and no skipped line.
    pub identical: bool,
}

impl DiffReport {
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }
}

struct LineSource<R: BufRead> {
    reader: R,
    side: Side,
    line_no: u64,
    pending: VecDeque<(u64, Canonical)>,
    skipped: u64,
    total: u64,
    format: TraceFormat,
    options: DiffOptions,
}

impl<R: BufRead> LineSource<R> {
    fn new(reader: R, side: Side, options: DiffOptions) -> Self {
        Self {
            reader,
            side,
            line_no: 0,
            pending: VecDeque::new(),
            skipped: 0,
            total: 0,
            format: options.format,
            options,
        }
    }

    /// Read one bounded line. The reader is never asked to allocate an
    /// unbounded line, and I/O errors are not confused with EOF.
    fn read_bounded_line(&mut self) -> DiffResult<Option<String>> {
        let mut bytes = Vec::new();
        loop {
            let available = self.reader.fill_buf().map_err(|error| DiffError::Io {
                side: self.side,
                line: self.line_no + 1,
                message: error.to_string(),
            })?;
            if available.is_empty() {
                break;
            }
            let newline = available.iter().position(|byte| *byte == b'\n');
            let take = newline.map(|index| index + 1).unwrap_or(available.len());
            if bytes.len() + take > MAX_LINE_BYTES {
                return Err(DiffError::LineTooLong {
                    side: self.side,
                    line: self.line_no + 1,
                    limit: MAX_LINE_BYTES,
                });
            }
            bytes.extend_from_slice(&available[..take]);
            self.reader.consume(take);
            if newline.is_some() {
                break;
            }
        }
        if bytes.is_empty() {
            return Ok(None);
        }
        self.line_no += 1;
        match String::from_utf8(bytes) {
            Ok(line) => Ok(Some(line)),
            Err(_) => Err(DiffError::InvalidUtf8 {
                side: self.side,
                line: self.line_no,
            }),
        }
    }

    fn read_next(&mut self) -> DiffResult<Option<(u64, Canonical)>> {
        loop {
            let Some(line) = self.read_bounded_line()? else {
                return Ok(None);
            };
            let trimmed = line.trim_end_matches(['\r', '\n']);
            if trimmed.trim().is_empty() || trimmed.trim_start().starts_with('#') {
                continue;
            }
            if let Some(record) = canonicalize(trimmed, self.format, &self.options) {
                self.total += 1;
                return Ok(Some((self.line_no, record)));
            }
            if !filtered_out(trimmed, self.format, &self.options) {
                self.skipped += 1;
            }
        }
    }

    fn next(&mut self) -> DiffResult<Option<(u64, Canonical)>> {
        if let Some(item) = self.pending.pop_front() {
            return Ok(Some(item));
        }
        self.read_next()
    }

    fn peek_at(&mut self, offset: usize) -> DiffResult<Option<&(u64, Canonical)>> {
        while self.pending.len() <= offset {
            match self.read_next()? {
                Some(item) => self.pending.push_back(item),
                None => break,
            }
        }
        Ok(self.pending.get(offset))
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
        let Some(record) = InstructionRecord::parse(trimmed) else {
            return false;
        };
        return !in_address_range(Some(record.pc), options);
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
    fields.insert("pc".to_string(), CanonicalValue::Int(record.pc as i64));
    fields.insert("cpsr".to_string(), CanonicalValue::Int(record.cpsr as i64));
    if options.compare_registers {
        if let Some(registers) = &record.registers {
            for (index, value) in registers.iter().enumerate() {
                fields.insert(format!("r{index}"), CanonicalValue::Int(*value as i64));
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
    flatten("", &value, &mut fields, false);
    // Monotonic counters and identity fields never align between producers.
    for key in ["sequence", "instruction", "cycle", "schema_version"] {
        fields.remove(key);
    }
    if !options.compare_registers {
        fields.retain(|key, _| !key.starts_with("registers.") && !key.starts_with('r'));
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

/// Numeric strings are only normalized where the schema defines a numeric
/// encoding: the portable `address` field and the `registers` object (hex
/// strings). A general string such as a module name is never reinterpreted as
/// a number.
fn numeric_string_field(parent: &str, key: &str) -> bool {
    key == "address" || parent == "registers" || parent.ends_with(".registers")
}

fn truncate_string(text: &str) -> String {
    if text.len() <= MAX_STRING_BYTES {
        return text.to_string();
    }
    let mut end = MAX_STRING_BYTES;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...[truncated]", &text[..end])
}

/// Convert a JSON document to typed values, preserving structure through
/// index/key paths.
fn flatten(
    prefix: &str,
    value: &serde_json::Value,
    out: &mut BTreeMap<String, CanonicalValue>,
    normalize_numeric: bool,
) {
    match value {
        serde_json::Value::Object(map) => {
            for (key, value) in map {
                let path = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{prefix}.{key}")
                };
                let normalize = normalize_numeric || numeric_string_field(prefix, key);
                flatten(&path, value, out, normalize);
            }
        }
        serde_json::Value::Array(items) => {
            let rendered: Vec<CanonicalValue> = items
                .iter()
                .map(|item| {
                    let mut map = BTreeMap::new();
                    flatten("", item, &mut map, normalize_numeric);
                    if map.len() == 1 {
                        map.into_values().next().unwrap()
                    } else {
                        CanonicalValue::Object(map)
                    }
                })
                .collect();
            out.insert(prefix.to_string(), CanonicalValue::Array(rendered));
        }
        serde_json::Value::Number(number) => {
            let parsed = if let Some(int) = number.as_i64() {
                CanonicalValue::Int(int)
            } else {
                CanonicalValue::Float(number.as_f64().unwrap_or(f64::NAN))
            };
            out.insert(prefix.to_string(), parsed);
        }
        serde_json::Value::String(text) => {
            let normalized = if normalize_numeric {
                if let Ok(int) = text.parse::<i64>() {
                    Some(CanonicalValue::Int(int))
                } else if let Some(hex) = text.strip_prefix("0x") {
                    i64::from_str_radix(hex, 16).ok().map(CanonicalValue::Int)
                } else {
                    text.parse::<f64>().ok().map(CanonicalValue::Float)
                }
            } else {
                None
            };
            out.insert(
                prefix.to_string(),
                normalized.unwrap_or_else(|| CanonicalValue::Str(truncate_string(text))),
            );
        }
        serde_json::Value::Bool(value) => {
            out.insert(prefix.to_string(), CanonicalValue::Bool(*value));
        }
        serde_json::Value::Null => {
            out.insert(prefix.to_string(), CanonicalValue::Null);
        }
    }
}

struct FieldComparison {
    changed: Vec<FieldChange>,
    uncomparable: Vec<String>,
    comparable: u64,
}

fn compare_fields(left: &Canonical, right: &Canonical, ignore: &[String]) -> FieldComparison {
    let mut changed = Vec::new();
    let mut uncomparable = Vec::new();
    let mut comparable = 0;
    for (key, left_value) in &left.fields {
        if ignore.iter().any(|ignored| ignored == key) {
            continue;
        }
        match right.fields.get(key) {
            Some(right_value) => {
                comparable += 1;
                if right_value != left_value {
                    changed.push(FieldChange {
                        field: key.clone(),
                        left_type: left_value.type_name(),
                        right_type: right_value.type_name(),
                        left: left_value.render(),
                        right: right_value.render(),
                    });
                }
            }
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
    FieldComparison {
        changed,
        uncomparable,
        comparable,
    }
}

fn classify(
    left: &Canonical,
    right: &Canonical,
    options: &DiffOptions,
) -> (MatchStatus, FieldComparison) {
    let comparison = compare_fields(left, right, &options.ignore_fields);
    let status = if !comparison.changed.is_empty() {
        MatchStatus::Diverged
    } else if comparison.comparable == 0 && !comparison.uncomparable.is_empty() {
        MatchStatus::Uncomparable
    } else if !comparison.uncomparable.is_empty() {
        if options.strict {
            MatchStatus::Diverged
        } else {
            MatchStatus::PartialMatch
        }
    } else {
        MatchStatus::StrictMatch
    };
    (status, comparison)
}

/// Compare two readers and report divergences.
///
/// Returns a typed error for I/O failures, invalid UTF-8 and over-long lines;
/// an unreadable input is never reported as an identical trace.
pub fn diff_readers<L: BufRead, R: BufRead>(
    left: L,
    right: R,
    options: DiffOptions,
) -> DiffResult<DiffReport> {
    options.validate()?;
    let mut left = LineSource::new(left, Side::Left, options.clone());
    let mut right = LineSource::new(right, Side::Right, options.clone());
    let mut matched = 0u64;
    let mut strict_matches = 0u64;
    let mut partial_matches = 0u64;
    let mut comparable_fields = 0u64;
    let mut uncomparable_fields = 0u64;
    let mut missing_records = 0u64;
    let mut divergences = Vec::new();
    let mut context_before: VecDeque<String> = VecDeque::new();
    let mut context_after_left = Vec::new();
    let mut context_after_right = Vec::new();
    let mut truncated = false;
    let mut divergent = false;

    loop {
        if divergent && divergences.len() >= options.max_divergences {
            truncated = true;
            break;
        }
        let a = left.next()?;
        let b = right.next()?;
        match (a, b) {
            (None, None) => break,
            (Some((line_a, x)), Some((line_b, y))) => {
                let (status, comparison) = classify(&x, &y, &options);
                if matches!(
                    status,
                    MatchStatus::StrictMatch
                        | MatchStatus::PartialMatch
                        | MatchStatus::Uncomparable
                ) {
                    matched += 1;
                    comparable_fields += comparison.comparable;
                    uncomparable_fields += comparison.uncomparable.len() as u64;
                    if status == MatchStatus::StrictMatch {
                        strict_matches += 1;
                    } else {
                        partial_matches += 1;
                    }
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
                    match left.peek_at(offset)? {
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
                    match right.peek_at(offset)? {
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
                                left.next()?;
                            }
                            right.pending.push_front((line_b, y.clone()));
                            DivergenceKind::Extra
                        }
                        (Some(_), Some(_)) => {
                            for _ in 0..right_ahead.unwrap() {
                                right.next()?;
                            }
                            left.pending.push_front((line_a, x.clone()));
                            DivergenceKind::Missing
                        }
                        (Some(l), None) => {
                            for _ in 0..l {
                                left.next()?;
                            }
                            right.pending.push_front((line_b, y.clone()));
                            DivergenceKind::Extra
                        }
                        (None, Some(r)) => {
                            for _ in 0..r {
                                right.next()?;
                            }
                            left.pending.push_front((line_a, x.clone()));
                            DivergenceKind::Missing
                        }
                        (None, None) => DivergenceKind::Ambiguous,
                    }
                };
                let (status, comparison) = if kind == DivergenceKind::Changed {
                    let (status, comparison) = classify(&x, &y, &options);
                    let status = if status == MatchStatus::StrictMatch {
                        MatchStatus::Diverged
                    } else {
                        status
                    };
                    (status, Some(comparison))
                } else {
                    missing_records += 1;
                    (MatchStatus::Diverged, None)
                };
                divergences.push(Divergence {
                    kind,
                    status,
                    index: matched,
                    left_line: Some(line_a),
                    right_line: Some(line_b),
                    left: Some(x.text.clone()),
                    right: Some(y.text.clone()),
                    changed_fields: comparison
                        .as_ref()
                        .map(|c| c.changed.clone())
                        .unwrap_or_default(),
                    uncomparable_fields: comparison.map(|c| c.uncomparable).unwrap_or_default(),
                });
                divergent = true;
                if kind == DivergenceKind::Ambiguous {
                    truncated = true;
                    break;
                }
                if options.context > 0 {
                    for _ in 0..options.context {
                        if let Some((_, item)) = left.next()? {
                            context_after_left.push(item.text);
                        }
                        if let Some((_, item)) = right.next()? {
                            context_after_right.push(item.text);
                        }
                    }
                }
            }
            (Some((line_a, x)), None) => {
                missing_records += 1;
                divergences.push(Divergence {
                    kind: DivergenceKind::Missing,
                    status: MatchStatus::Diverged,
                    index: matched,
                    left_line: Some(line_a),
                    right_line: None,
                    left: Some(x.text),
                    right: None,
                    changed_fields: Vec::new(),
                    uncomparable_fields: Vec::new(),
                });
                divergent = true;
                truncated = true;
            }
            (None, Some((line_b, y))) => {
                missing_records += 1;
                divergences.push(Divergence {
                    kind: DivergenceKind::Extra,
                    status: MatchStatus::Diverged,
                    index: matched,
                    left_line: None,
                    right_line: Some(line_b),
                    left: None,
                    right: Some(y.text),
                    changed_fields: Vec::new(),
                    uncomparable_fields: Vec::new(),
                });
                divergent = true;
                truncated = true;
            }
        }
    }

    let unparsable_lines = left.skipped + right.skipped;
    let status = if !divergences.is_empty() {
        MatchStatus::Diverged
    } else if truncated || unparsable_lines > 0 {
        MatchStatus::Incomplete
    } else if partial_matches > 0 {
        MatchStatus::PartialMatch
    } else {
        MatchStatus::StrictMatch
    };
    let identical = status == MatchStatus::StrictMatch && !truncated;
    Ok(DiffReport {
        status,
        strict: options.strict,
        left_consumed: left.total,
        right_consumed: right.total,
        left_skipped: left.skipped,
        right_skipped: right.skipped,
        matched,
        strict_matches,
        partial_matches,
        comparable_fields,
        uncomparable_fields,
        missing_records,
        unparsable_lines,
        divergences,
        context_before: context_before.into_iter().collect(),
        context_after_left,
        context_after_right,
        truncated,
        identical,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Read};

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
        .unwrap()
    }

    /// Reader that returns `fail_after` bytes and then an I/O error.
    struct FailingRead {
        data: Vec<u8>,
        position: usize,
        fail_after: usize,
    }

    impl Read for FailingRead {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            if self.position >= self.fail_after {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::ConnectionReset,
                    "simulated disconnect",
                ));
            }
            let remaining = (self.fail_after - self.position).min(out.len());
            let available = (self.data.len() - self.position).min(remaining);
            out[..available].copy_from_slice(&self.data[self.position..self.position + available]);
            self.position += available;
            Ok(available)
        }
    }

    #[test]
    fn identical_instruction_traces_match() {
        let trace =
            "I pc=00000000 cpsr=00000013 r0=00000001\nI pc=00000004 cpsr=00000013 r0=00000002\n";
        let report = diff(trace, trace);
        assert!(report.identical);
        assert_eq!(report.status, MatchStatus::StrictMatch);
        assert_eq!(report.matched, 2);
        assert_eq!(report.strict_matches, 2);
    }

    #[test]
    fn first_register_divergence_is_reported_with_context() {
        let left = "I pc=00000000 cpsr=00000013 r0=00000001\nI pc=00000004 cpsr=00000013 r0=00000002\nI pc=00000008 cpsr=00000013 r0=00000003\n";
        let right = "I pc=00000000 cpsr=00000013 r0=00000001\nI pc=00000004 cpsr=00000013 r0=000000ff\nI pc=00000008 cpsr=00000013 r0=00000003\n";
        let report = diff(left, right);
        assert_eq!(report.matched, 1);
        let first = &report.divergences[0];
        assert_eq!(first.kind, DivergenceKind::Changed);
        assert!(first
            .changed_fields
            .iter()
            .any(|change| change.field == "r0"));
        assert_eq!(report.context_before.len(), 1);
    }

    #[test]
    fn missing_record_resynchronizes() {
        let left = "I pc=00000000 cpsr=00000013\nI pc=00000008 cpsr=00000013\n";
        let right = "I pc=00000000 cpsr=00000013\nI pc=00000004 cpsr=00000013\nI pc=00000008 cpsr=00000013\n";
        let report = diff(left, right);
        assert_eq!(report.divergences[0].kind, DivergenceKind::Missing);
        assert_eq!(report.missing_records, 1);
    }

    #[test]
    fn extra_record_resynchronizes() {
        let left = "I pc=00000000 cpsr=00000013\nI pc=00000004 cpsr=00000013\nI pc=00000008 cpsr=00000013\n";
        let right = "I pc=00000000 cpsr=00000013\nI pc=00000008 cpsr=00000013\n";
        let report = diff(left, right);
        assert_eq!(report.divergences[0].kind, DivergenceKind::Extra);
    }

    #[test]
    fn fivedo_lines_are_a_partial_match_against_registers() {
        let left = "000284ec 00000010 e1a00080 mov r0, r0, lsl #1\n000284f0 00000010 e58d0000 str r0, [r13]\n";
        let right =
            "I pc=000284ec cpsr=00000010 r0=00000000\nI pc=000284f0 cpsr=00000010 r0=00000000\n";
        let report = diff(left, right);
        assert_eq!(report.status, MatchStatus::PartialMatch);
        assert_eq!(report.partial_matches, 2);
        assert!(report.uncomparable_fields > 0);
    }

    #[test]
    fn strict_mode_treats_one_sided_fields_as_divergence() {
        let left = "000284ec 00000010 e1a00080\n";
        let right = "I pc=000284ec cpsr=00000010 r0=00000000\n";
        let report = diff_readers(
            Cursor::new(left),
            Cursor::new(right),
            DiffOptions {
                strict: true,
                ..DiffOptions::default()
            },
        )
        .unwrap();
        assert_eq!(report.status, MatchStatus::Diverged);
    }

    #[test]
    fn typed_values_distinguish_string_number_bool_and_null() {
        let left = r#"{"kind":{"type":"probe"},"mode":"svc","count":1,"flag":true,"none":null}"#;
        let right =
            r#"{"kind":{"type":"probe"},"mode":"irq","count":"1","flag":"true","none":false}"#;
        let report = diff_readers(
            Cursor::new(left),
            Cursor::new(right),
            DiffOptions::default(),
        )
        .unwrap();
        let changed: Vec<&str> = report.divergences[0]
            .changed_fields
            .iter()
            .map(|change| change.field.as_str())
            .collect();
        assert!(changed.contains(&"mode"));
        assert!(changed.contains(&"count"));
        assert!(changed.contains(&"flag"));
        assert!(changed.contains(&"none"));
    }

    #[test]
    fn numeric_strings_are_normalized_only_for_schema_fields() {
        let left = r#"{"kind":{"type":"probe"},"address":"0x100","registers":{"r0":"0x10"},"name":"0x10"}"#;
        let right = r#"{"kind":{"type":"probe"},"address":256,"registers":{"r0":16},"name":"16"}"#;
        let report = diff_readers(
            Cursor::new(left),
            Cursor::new(right),
            DiffOptions::default(),
        )
        .unwrap();
        let divergence = &report.divergences[0];
        let changed: Vec<&str> = divergence
            .changed_fields
            .iter()
            .map(|change| change.field.as_str())
            .collect();
        assert_eq!(changed, vec!["name"]);
    }

    #[test]
    fn json_events_filter_and_compare_details() {
        let left = r#"{"sequence":1,"kind":{"type":"mmio","op":1,"address":208,"value":5},"pc":256,"cpsr":19}"#;
        let right = r#"{"sequence":9,"kind":{"type":"mmio","op":1,"address":208,"value":6},"pc":256,"cpsr":19}"#;
        let report = diff_readers(
            Cursor::new(left),
            Cursor::new(right),
            DiffOptions::default(),
        )
        .unwrap();
        assert_eq!(report.divergences[0].kind, DivergenceKind::Changed);
        assert!(report.divergences[0]
            .changed_fields
            .iter()
            .any(|change| change.field.contains("value")));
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
        )
        .unwrap();
        assert_eq!(report.left_consumed, 1);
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
        )
        .unwrap();
        assert!(report.identical, "{report:?}");
        assert_eq!(report.left_consumed, 1);
    }

    #[test]
    fn normal_eof_is_not_an_error() {
        let report = diff("", "").clone();
        assert_eq!(report.status, MatchStatus::StrictMatch);
        assert_eq!(report.left_consumed, 0);
        assert_eq!(report.matched, 0);
    }

    #[test]
    fn io_error_at_start_is_reported() {
        let reader = std::io::BufReader::new(FailingRead {
            data: b"I pc=0 cpsr=0\n".to_vec(),
            position: 0,
            fail_after: 0,
        });
        let error = diff_readers(reader, Cursor::new(""), DiffOptions::default()).unwrap_err();
        match error {
            DiffError::Io { side, .. } => assert_eq!(side, Side::Left),
            other => panic!("unexpected {other}"),
        }
    }

    #[test]
    fn io_error_mid_stream_is_reported() {
        let reader = std::io::BufReader::new(FailingRead {
            data: b"I pc=0 cpsr=0\nI pc=4 cpsr=0\n".to_vec(),
            position: 0,
            fail_after: 12,
        });
        let error = diff_readers(
            reader,
            Cursor::new("I pc=0 cpsr=0\nI pc=4 cpsr=0\n"),
            DiffOptions::default(),
        )
        .unwrap_err();
        assert!(matches!(error, DiffError::Io { .. }));
    }

    #[test]
    fn one_sided_read_failure_names_the_side() {
        let reader = std::io::BufReader::new(FailingRead {
            data: Vec::new(),
            position: 0,
            fail_after: 0,
        });
        let error = diff_readers(
            Cursor::new("I pc=0 cpsr=0\n"),
            reader,
            DiffOptions::default(),
        )
        .unwrap_err();
        match error {
            DiffError::Io { side, .. } => assert_eq!(side, Side::Right),
            other => panic!("unexpected {other}"),
        }
    }

    #[test]
    fn invalid_utf8_is_reported() {
        let bytes = vec![0xff, 0xfe, b'\n'];
        let error = diff_readers(
            Cursor::new(bytes),
            Cursor::new(Vec::new()),
            DiffOptions::default(),
        )
        .unwrap_err();
        assert!(matches!(error, DiffError::InvalidUtf8 { .. }));
    }

    #[test]
    fn truncated_json_line_is_counted_not_matched() {
        let left = r#"{"kind":{"type":"irq","cause":4}}"#;
        let right = "{\"kind\":{\"type\":\"irq\"";
        let report = diff(left, right);
        assert_eq!(report.status, MatchStatus::Diverged);
        assert!(report.unparsable_lines > 0);
    }

    #[test]
    fn over_long_line_is_rejected_without_allocating_it() {
        let long = format!("I pc=0 cpsr=0 {}\n", "x".repeat(MAX_LINE_BYTES));
        let error =
            diff_readers(Cursor::new(long), Cursor::new(""), DiffOptions::default()).unwrap_err();
        assert!(matches!(error, DiffError::LineTooLong { .. }));
    }

    #[test]
    fn invalid_options_are_rejected() {
        let error = diff_readers(
            Cursor::new(""),
            Cursor::new(""),
            DiffOptions {
                window: MAX_WINDOW + 1,
                ..DiffOptions::default()
            },
        )
        .unwrap_err();
        assert!(matches!(error, DiffError::InvalidOptions { .. }));
    }
}
