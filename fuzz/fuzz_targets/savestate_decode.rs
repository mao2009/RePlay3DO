#![no_main]

use libfuzzer_sys::fuzz_target;
use replay3do_core::savestate::SaveState;

// The decoder is the untrusted-input entry point used by the MCP load_state
// tool and the RetroArch state loader. A panic, an unbounded allocation or a
// hang here is a bug even if the state is never applied.
fuzz_target!(|data: &[u8]| {
    let _ = SaveState::decode(data);
});
