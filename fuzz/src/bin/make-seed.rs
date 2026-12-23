//! Write valid save-state seeds for the `savestate_decode` fuzz target.
//!
//! A fuzzer that starts from random bytes never gets past the magic/version
//! header. These seeds are real encodings produced by the same serializer as
//! the product, so mutations exercise the payload decoder, the device
//! invariant validation and the media-selection rules.
//!
//! Usage: cargo run --manifest-path fuzz/Cargo.toml --bin make-seed -- <dir>

use replay3do_core::savestate::SaveState;
use replay3do_core::{Machine, MachineConfig};
use std::path::PathBuf;

fn main() {
    let dir = PathBuf::from(
        std::env::args()
            .nth(1)
            .expect("usage: make-seed <corpus-dir>"),
    );
    std::fs::create_dir_all(&dir).expect("corpus directory");
    let machine = Machine::new(MachineConfig::default()).expect("machine");
    let base = SaveState::decode(&machine.state_bytes()).expect("valid state");

    let mut variants: Vec<(&str, SaveState)> = vec![("baseline", base.clone())];

    let mut progressed = base.clone();
    progressed.frames = 1234;
    progressed.input_buttons = [0xffff, 0x0001];
    progressed.input_selected = 1;
    variants.push(("input-progress", progressed));

    for policy in ["auto-reset", "no-reset", "manual-reset"] {
        let mut state = base.clone();
        state.swap_policy = policy.into();
        variants.push((policy, state));
    }

    let mut single = base.clone();
    single.media_paths = vec![PathBuf::from("disc1.cue")];
    single.media_index = Some(0);
    single.media_ejected = false;
    variants.push(("single-disc", single));

    let mut multi = base.clone();
    multi.media_paths = (1..=4).map(|i| PathBuf::from(format!("disc{i}.cue"))).collect();
    multi.media_index = Some(2);
    multi.media_ejected = false;
    multi.media_selection = 3;
    variants.push(("multi-disc", multi));

    let mut ejected = base.clone();
    ejected.media_paths = vec![PathBuf::from("multi.zmd")];
    ejected.media_index = Some(0);
    ejected.media_ejected = true;
    ejected.media_selection = 7;
    variants.push(("ejected-selection", ejected));

    let mut ram_pattern = base.clone();
    for (index, byte) in ram_pattern.ram.iter_mut().enumerate() {
        *byte = (index % 251) as u8;
    }
    variants.push(("ram-pattern", ram_pattern));

    let mut counters = base.clone();
    counters.cpu.cycles = u64::MAX - 1;
    counters.madam.frame_counter = u64::MAX - 1;
    variants.push(("counter-boundary", counters));

    for (name, state) in variants {
        let path = dir.join(name);
        std::fs::write(&path, state.encode()).expect("write seed");
        println!("{}", path.display());
    }
}
