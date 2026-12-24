//! ARM60 CPU interpreter and bus interface for RePlay3DO.

pub mod arm;
pub mod bus;

pub use arm::{
    Arm60, CpuEvent, CpuEventKind, CpuStats, ExceptionCounts, ExceptionKind, Mode, StepResult,
    FLAG_C, FLAG_F, FLAG_I, FLAG_N, FLAG_T, FLAG_V, FLAG_Z, VECTOR_DATA_ABORT, VECTOR_FIQ,
    VECTOR_IRQ, VECTOR_PREFETCH_ABORT, VECTOR_RESET, VECTOR_SWI, VECTOR_UNDEFINED,
};
pub use bus::Bus;
