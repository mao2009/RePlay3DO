//! RePlay3DO emulation core: machine, bus, peripherals, media and states.
//!
//! The crate is UI independent. The CLI, MCP server, libretro core and GUI all
//! drive the same [`Machine`] API.

pub mod bios;
pub mod bus;
pub mod cdrom;
pub mod input;
pub mod machine;
pub mod nvram;
pub mod savestate;

pub use bios::{BiosImage, BiosSource};
pub use bus::{DeviceBus, ResetKind, DRAM_SIZE, RAM_SIZE, ROM_SIZE, VRAM_SIZE};
pub use input::{
    InputState, PadState, PAD_A, PAD_B, PAD_C, PAD_DOWN, PAD_LEFT, PAD_RIGHT, PAD_START, PAD_UP,
};
pub use machine::{
    FrameResult, Machine, MachineConfig, MachineError, NvramInfo, Performance, RegisterSnapshot,
    ARM_CLOCK_HZ, CYCLES_PER_FRAME, FRAME_RATE_HZ,
};
pub use nvram::{Nvram, NVRAM_SIZE as NVRAM_BYTES};
pub use savestate::{read_state, write_state, SaveState, StateError, STATE_VERSION};
