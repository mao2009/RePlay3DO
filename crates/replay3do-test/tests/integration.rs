//! End-to-end integration tests across the CPU, bus, media and save state.

use replay3do_core::{Machine, MachineConfig, SaveState, DRAM_SIZE};
use replay3do_media::{open_disc, MediaManager, ResetAction, SwapPolicy};
use replay3do_test::{synthetic_program, write_pattern_iso, write_synthetic_bios};

fn machine_with_bios(dir: &std::path::Path) -> Machine {
    let bios = dir.join("synthetic-bios.bin");
    write_synthetic_bios(&bios).unwrap();
    Machine::new(MachineConfig {
        bios_path: Some(bios),
        swap_policy: SwapPolicy::AutoReset,
        audio_enabled: true,
        ..Default::default()
    })
    .unwrap()
}

#[test]
fn synthetic_bios_runs_and_disables_overlay() {
    let dir = tempfile::tempdir().unwrap();
    let mut machine = machine_with_bios(dir.path());
    assert!(machine.bios_present());
    // Mirror the BIOS program into DRAM, as the real BIOS does before it
    // disables the ROM overlay.
    for (i, insn) in synthetic_program().iter().enumerate() {
        machine.bus.ram[i * 4..i * 4 + 4].copy_from_slice(&insn.to_be_bytes());
    }
    machine.run_frames(2).unwrap();
    assert_eq!(machine.cpu.r[1], 0x42);
    assert_eq!(
        machine.cpu.r[2], 0x42,
        "LDR must read back the stored value"
    );
    assert_eq!(machine.cpu.r[4], 0x1000);
    // Big-endian word written to VRAM.
    assert_eq!(&machine.bus.ram[0x0020_0000..0x0020_0004], &[0, 0, 0, 0x42]);
    // Writing to DRAM disables the ROM overlay.
    assert_eq!(&machine.bus.ram[0x1000..0x1004], &[0, 0, 0, 0x42]);
    assert!(
        !machine.bus.rom_overlay,
        "overlay must be cleared by DRAM write"
    );
    assert_eq!(machine.bus.stats.overlay_disabled_by_pc, Some(0x1000));
}

#[test]
fn is_media_reads_sectors() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("disc.iso");
    let data = write_pattern_iso(&path, 4).unwrap();
    let mut disc = open_disc(&path).unwrap();
    assert_eq!(disc.toc().leadout_lba, 4);
    let mut sector = [0u8; 2048];
    assert!(disc.read_sector(2, &mut sector).unwrap());
    assert_eq!(&sector[..], &data[2 * 2048..3 * 2048]);
}

#[test]
fn cue_bin_reads_user_data() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("disc.bin");
    let mut f = std::fs::File::create(&bin).unwrap();
    for _ in 0..2 {
        let mut raw = vec![0u8; 2352];
        raw[16..16 + 5].copy_from_slice(b"HELLO");
        f.write_all(&raw).unwrap();
    }
    drop(f);
    let cue = dir.path().join("disc.cue");
    std::fs::write(
        &cue,
        "FILE \"disc.bin\" BINARY\n  TRACK 01 MODE1/2352\n    INDEX 01 00:00:00\n",
    )
    .unwrap();
    let mut disc = open_disc(&cue).unwrap();
    assert_eq!(disc.toc().tracks.len(), 1);
    assert_eq!(disc.toc().tracks[0].sectors, 2);
    let mut sector = [0u8; 2048];
    assert!(disc.read_sector(0, &mut sector).unwrap());
    assert_eq!(&sector[..5], b"HELLO");
}

#[test]
fn m3u_and_swap_policies() {
    let dir = tempfile::tempdir().unwrap();
    let d1 = dir.path().join("disc1.iso");
    let d2 = dir.path().join("disc2.iso");
    write_pattern_iso(&d1, 4).unwrap();
    write_pattern_iso(&d2, 4).unwrap();
    let m3u = dir.path().join("set.m3u");
    std::fs::write(&m3u, "disc1.iso\ndisc2.iso\n").unwrap();

    let mut manager = MediaManager::new(SwapPolicy::AutoReset);
    let report = manager.open(&m3u).unwrap();
    assert!(report.changed);
    assert_eq!(manager.disc_count(), 2);
    assert_eq!(manager.current_index(), Some(0));

    // Same disc: no reset.
    let report = manager.insert_index(0).unwrap();
    assert!(report.same_disc);
    assert_eq!(report.reset_action(), ResetAction::None);

    // Different disc under AutoReset: reset.
    let report = manager.insert_index(1).unwrap();
    assert!(!report.same_disc);
    assert_eq!(report.reset_action(), ResetAction::Reset);

    // NoReset policy.
    manager.set_policy(SwapPolicy::NoReset);
    let report = manager.insert_index(0).unwrap();
    assert_eq!(report.reset_action(), ResetAction::None);

    // ManualReset policy reports that a reset is needed.
    manager.set_policy(SwapPolicy::ManualReset);
    let report = manager.insert_index(1).unwrap();
    assert_eq!(report.reset_action(), ResetAction::None);
    assert!(report.manual_reset_required);

    // Eject and reinsert.
    manager.eject();
    assert!(!manager.has_disc());
    let report = manager.insert_index(0).unwrap();
    assert!(report.changed);
}

#[test]
fn save_state_roundtrip_restores_cpu_and_ram() {
    let dir = tempfile::tempdir().unwrap();
    let mut machine = machine_with_bios(dir.path());
    machine.run_frames(1).unwrap();
    let state = machine.state_bytes();
    // Decode is versioned.
    let decoded = SaveState::decode(&state).unwrap();
    assert_eq!(decoded.version, replay3do_core::STATE_VERSION);

    let saved_r1 = machine.cpu.r[1];
    let saved_pc = machine.cpu.pc();
    // Run further so the state differs.
    machine.run_frames(2).unwrap();
    machine.load_state_bytes(&state).unwrap();
    assert_eq!(machine.cpu.r[1], saved_r1);
    assert_eq!(machine.cpu.pc(), saved_pc);
    assert_eq!(&machine.bus.ram[0x200000..0x200004], &[0, 0, 0, 0x42]);
    assert_eq!(machine.bus.ram.len(), DRAM_SIZE + replay3do_core::VRAM_SIZE);
}

#[test]
fn corrupt_save_state_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let mut machine = machine_with_bios(dir.path());
    let err = machine.load_state_bytes(b"not a state").unwrap_err();
    assert!(err.to_string().contains("save state"));
}

#[test]
fn save_state_with_wrong_buffer_sizes_is_rejected_without_panic() {
    let dir = tempfile::tempdir().unwrap();
    let mut machine = machine_with_bios(dir.path());
    machine.run_frames(1).unwrap();
    let mut state = SaveState::decode(&machine.state_bytes()).unwrap();
    state.ram.truncate(16);
    let bad = state.encode();
    let err = machine.load_state_bytes(&bad).unwrap_err();
    assert!(err.to_string().contains("ram"), "unexpected error: {err}");
    // The machine must still be usable.
    machine.run_frames(1).unwrap();
}

#[test]
fn malformed_multi_file_cue_is_an_error_not_a_panic() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["a.bin", "b.bin"] {
        std::fs::write(dir.path().join(name), vec![0u8; 2352 * 4]).unwrap();
    }
    let cue = dir.path().join("bad.cue");
    std::fs::write(
        &cue,
        "FILE \"a.bin\" BINARY\n  TRACK 01 MODE1/2352\n    INDEX 01 00:00:00\n\
         FILE \"b.bin\" BINARY\n  TRACK 02 MODE1/2352\n    INDEX 01 00:10:00\n\
         TRACK 03 MODE1/2352\n    INDEX 01 00:05:00\n",
    )
    .unwrap();
    let err = match open_disc(&cue) {
        Ok(_) => panic!("non-monotonic CUE must be rejected"),
        Err(e) => e,
    };
    assert!(err.to_string().contains("starts before"), "{err}");
}

#[test]
fn mode2_form2_payload_is_2324_bytes() {
    let mut raw = vec![0u8; 2352];
    raw[18] = 0x20; // form 2 bit in the subheader
    let payload =
        replay3do_media::user_data_from_raw(&raw, replay3do_media::SectorForm::Mode2_2352).unwrap();
    assert_eq!(payload.len(), 2324);
}

#[test]
fn mode2_2336_form2_payload_is_2324_bytes() {
    let mut raw = vec![0u8; 2336];
    raw[2] = 0x20; // form 2 bit in the subheader
    let payload =
        replay3do_media::user_data_from_raw(&raw, replay3do_media::SectorForm::Mode2_2336).unwrap();
    assert_eq!(payload.len(), 2324);
}

#[test]
fn media_referenced_paths_are_confined_to_the_root() {
    use std::io::Write;
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let bin = outside.path().join("secret.bin");
    std::fs::write(&bin, vec![0u8; 2352]).unwrap();

    // CUE inside the root referencing a file outside it.
    let cue = root.path().join("evil.cue");
    let mut f = std::fs::File::create(&cue).unwrap();
    writeln!(f, "FILE \"{}\" BINARY", bin.display()).unwrap();
    writeln!(f, "  TRACK 01 MODE1/2352").unwrap();
    writeln!(f, "    INDEX 01 00:00:00").unwrap();
    drop(f);

    // Without a root the CUE is accepted (CLI behaviour)...
    let mut open = MediaManager::new(SwapPolicy::AutoReset);
    assert!(open.open(&cue).is_ok());
    // ...but with a root the referenced path is rejected.
    let mut confined = MediaManager::new(SwapPolicy::AutoReset);
    confined.set_allowed_root(Some(root.path().to_path_buf()));
    let err = match confined.open(&cue) {
        Ok(_) => panic!("CUE referencing an outside file must be rejected"),
        Err(e) => e,
    };
    assert!(
        err.to_string().contains("outside the allowed root"),
        "{err}"
    );

    // M3U with a parent-directory entry.
    let iso = outside.path().join("disc.iso");
    std::fs::write(&iso, vec![0u8; 2048]).unwrap();
    let m3u = root.path().join("evil.m3u");
    std::fs::write(&m3u, "../disc.iso\n").unwrap();
    let mut confined = MediaManager::new(SwapPolicy::AutoReset);
    confined.set_allowed_root(Some(root.path().to_path_buf()));
    assert!(confined.open(&m3u).is_err());
}

#[test]
fn sandbox_rejects_symlink_escapes() {
    use std::os::unix::fs::symlink;
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let secret = outside.path().join("secret.iso");
    std::fs::write(&secret, vec![0u8; 2048]).unwrap();
    // Symlink inside the root pointing outside it.
    let link = root.path().join("escape.iso");
    symlink(&secret, &link).unwrap();
    let mut manager = MediaManager::new(SwapPolicy::AutoReset);
    manager.set_allowed_root(Some(root.path().to_path_buf()));
    let cue = root.path().join("escape.cue");
    std::fs::write(
        &cue,
        format!(
            "FILE \"{}\" BINARY\n  TRACK 01 MODE1/2352\n    INDEX 01 00:00:00\n",
            link.display()
        ),
    )
    .unwrap();
    assert!(
        manager.open(&cue).is_err(),
        "symlink escape must be rejected"
    );

    // Dangling symlink inside the root: canonicalization fails, also rejected.
    let dangling = root.path().join("dangling.iso");
    symlink(outside.path().join("missing.iso"), &dangling).unwrap();
    let cue2 = root.path().join("dangling.cue");
    std::fs::write(
        &cue2,
        format!(
            "FILE \"{}\" BINARY\n  TRACK 01 MODE1/2352\n    INDEX 01 00:00:00\n",
            dangling.display()
        ),
    )
    .unwrap();
    assert!(manager.open(&cue2).is_err());
}

#[test]
fn zmd_garbage_is_an_error_not_a_panic() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bad.zmd");
    std::fs::write(&path, b"not a zip file").unwrap();
    assert!(open_disc(&path).is_err());
}

#[test]
fn missing_disc_path_is_an_error() {
    let err = match open_disc("/nonexistent/disc.cue") {
        Ok(_) => panic!("missing disc must fail"),
        Err(e) => e,
    };
    assert!(err.to_string().contains("i/o") || err.to_string().contains("No such file"));
}

#[test]
fn headless_machine_without_bios_or_disc_still_runs() {
    let mut machine = Machine::new(MachineConfig::default()).unwrap();
    assert!(!machine.bios_present());
    machine.run_frames(3).unwrap();
    assert_eq!(machine.frames, 3);
    let perf = machine.performance();
    assert!(perf.cpu_instructions > 0);
}
