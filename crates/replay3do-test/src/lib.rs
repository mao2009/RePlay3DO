//! Test support for RePlay3DO integration tests.

use std::path::Path;

/// Write a synthetic 1 MiB "BIOS" containing a small ARM program.
///
/// The program is hand assembled (no copyrighted BIOS data is used):
/// ```text
///   mov r0, #0x20
///   mov r0, r0, lsl #16      @ r0 = 0x00200000 (VRAM)
///   mov r1, #0x42
///   str r1, [r0]
///   ldr r2, [r0]
///   mov r4, #0x1000
///   str r1, [r4]            @ write to DRAM: disables the ROM overlay
///   b .
/// ```
pub fn synthetic_program() -> [u32; 8] {
    [
        0xE3A0_0020, // mov r0, #0x20
        0xE1A0_0800, // mov r0, r0, lsl #16
        0xE3A0_1042, // mov r1, #0x42
        0xE580_1000, // str r1, [r0]
        0xE3A0_4A01, // mov r4, #0x1000
        0xE584_1000, // str r1, [r4]  (disables ROM overlay)
        0xE590_2000, // ldr r2, [r0]
        0xEAFF_FFFE, // b .
    ]
}

/// Write a synthetic 1 MiB "BIOS" containing a small ARM program.
///
/// A real 3DO BIOS copies itself to DRAM before disabling the ROM overlay;
/// tests must copy [`synthetic_program`] into DRAM to keep executing after the
/// overlay is disabled.
pub fn write_synthetic_bios(path: &Path) -> std::io::Result<()> {
    let mut rom = vec![0u8; 1024 * 1024];
    for (i, insn) in synthetic_program().iter().enumerate() {
        rom[i * 4..i * 4 + 4].copy_from_slice(&insn.to_be_bytes());
    }
    std::fs::write(path, rom)
}

/// Write an ISO image of `sectors` sectors where every byte is derived from
/// the sector number and the offset.
pub fn write_pattern_iso(path: &Path, sectors: usize) -> std::io::Result<Vec<u8>> {
    let mut data = Vec::with_capacity(sectors * 2048);
    for sector in 0..sectors {
        for offset in 0..2048 {
            data.push(((sector * 31 + offset) & 0xFF) as u8);
        }
    }
    std::fs::write(path, &data)?;
    Ok(data)
}
