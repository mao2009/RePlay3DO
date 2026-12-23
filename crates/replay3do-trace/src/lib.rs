//! Structured execution tracing for RePlay3DO.
//!
//! The crate is deliberately independent of the emulator core so that it can
//! be reused by third-party BIOS, emulator and Homebrew tooling:
//!
//! * [`event`] defines the rich RePlay3DO trace event model,
//! * [`instruction`] normalizes instruction-level traces (including the 5DO
//!   `trace` output format),
//! * [`buffer`] is the bounded ring buffer used while the machine runs,
//! * [`aif`] parses ARM Image Format headers,
//! * [`disasm`] is a small ARMv3 disassembler,
//! * [`diff`] streams two traces and reports the first meaningful divergence,
//! * [`portable`] emits the Trace Event v1 JSONL schema used by BiosDevKit.
//!
//! Nothing in this crate changes guest state: every API is analysis-only.

pub mod aif;
pub mod buffer;
pub mod diff;
pub mod disasm;
pub mod event;
pub mod instruction;
pub mod portable;

pub use aif::{AifHeader, AIF_MAGIC};
pub use buffer::{TraceBuffer, TraceFilter};
pub use diff::{
    diff_readers, Canonical, CanonicalValue, DiffError, DiffOptions, DiffReport, DiffResult,
    Divergence, DivergenceKind, FieldChange, MatchStatus, Side, TraceFormat,
};
pub use event::{EventKind, TraceEvent, TRACE_SCHEMA_VERSION};
pub use instruction::{InstructionRecord, TraceHeader};
