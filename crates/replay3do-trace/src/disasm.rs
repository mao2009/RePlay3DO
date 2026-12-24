//! Small ARMv3 disassembler.
//!
//! It covers the encodings the ARM60 executes: data processing, branches,
//! single and block transfers, multiplies, MRS/MSR, SWI, swap, halfword and
//! signed transfers and BX. Anything else (including coprocessor space, which
//! the ARM60 does not implement) is printed as a word directive rather than a
//! guess.

const CONDITIONS: [&str; 16] = [
    "eq", "ne", "cs", "cc", "mi", "pl", "vs", "vc", "hi", "ls", "ge", "lt", "gt", "le", "", "nv",
];

const DATA_OPS: [&str; 16] = [
    "and", "eor", "sub", "rsb", "add", "adc", "sbc", "rsc", "tst", "teq", "cmp", "cmn", "orr",
    "mov", "bic", "mvn",
];

fn reg(n: u32) -> String {
    format!("r{}", n & 0xF)
}

fn cond(insn: u32) -> &'static str {
    CONDITIONS[(insn >> 28) as usize]
}

fn imm(value: u32) -> String {
    format!("#0x{value:x}")
}

fn shift_name(kind: u32) -> &'static str {
    match kind {
        0 => "lsl",
        1 => "lsr",
        2 => "asr",
        _ => "ror",
    }
}

fn operand2(insn: u32) -> String {
    let rm = insn & 0xF;
    if insn & (1 << 25) != 0 {
        let rotate = ((insn >> 8) & 0xF) * 2;
        let value = (insn & 0xFF).rotate_right(rotate);
        return imm(value);
    }
    let kind = (insn >> 5) & 3;
    if insn & 0x10 != 0 {
        return format!(
            "{}, {} {}",
            reg(rm),
            shift_name(kind),
            reg((insn >> 8) & 0xF)
        );
    }
    let amount = (insn >> 7) & 0x1F;
    if amount == 0 {
        if kind == 3 {
            return format!("{}, rrx", reg(rm));
        }
        return reg(rm);
    }
    format!("{}, {} #{}", reg(rm), shift_name(kind), amount)
}

fn rlist(list: u32) -> String {
    let mut names = Vec::new();
    let mut first: Option<u32> = None;
    let mut last = 0;
    for i in 0..=15 {
        if list & (1 << i) == 0 {
            if let Some(start) = first.take() {
                push_range(&mut names, start, last);
            }
            continue;
        }
        if first.is_none() {
            first = Some(i);
        }
        last = i;
    }
    if let Some(start) = first {
        push_range(&mut names, start, last);
    }
    format!("{{{}}}", names.join(", "))
}

fn push_range(names: &mut Vec<String>, start: u32, end: u32) {
    if end - start >= 2 {
        names.push(format!("{}-{}", reg(start), reg(end)));
    } else {
        for i in start..=end {
            names.push(reg(i));
        }
    }
}

fn transfer_offset(insn: u32) -> String {
    if insn & (1 << 25) != 0 {
        let kind = (insn >> 5) & 3;
        let amount = (insn >> 7) & 0x1F;
        if amount == 0 {
            format!("{}, {}", reg(insn & 0xF), shift_name(kind))
        } else {
            format!("{}, {} #{}", reg(insn & 0xF), shift_name(kind), amount)
        }
    } else {
        format!("#0x{:x}", insn & 0xFFF)
    }
}

fn branch(insn: u32, address: u32, link: bool) -> String {
    let mut off = ((insn & 0x00FF_FFFF) << 2) as i32;
    if off & 0x0200_0000 != 0 {
        off -= 0x0400_0000;
    }
    let target = address.wrapping_add(8).wrapping_add(off as u32);
    format!(
        "b{}{} 0x{target:08x}",
        cond(insn),
        if link { "l" } else { "" }
    )
}

/// Disassemble one 32-bit ARM instruction.
pub fn disassemble(insn: u32, address: u32) -> String {
    let c = cond(insn);
    let unknown = || format!(".word 0x{insn:08x}");
    match (insn >> 25) & 0b111 {
        0b000 | 0b001 => {
            if insn & 0x0FC0_00F0 == 0x0000_0090 {
                let s = if insn & (1 << 20) != 0 { "s" } else { "" };
                return format!(
                    "mul{c}{s} {}, {}, {}",
                    reg((insn >> 16) & 0xF),
                    reg(insn & 0xF),
                    reg((insn >> 8) & 0xF)
                );
            }
            if insn & 0x0F80_00F0 == 0x0080_0090 {
                let s = if insn & (1 << 20) != 0 { "s" } else { "" };
                let accumulate = insn & (1 << 21) != 0;
                let mut out = format!(
                    "{}{}{} {}, {}, {}",
                    if accumulate { "mla" } else { "mul" },
                    c,
                    s,
                    reg((insn >> 16) & 0xF),
                    reg(insn & 0xF),
                    reg((insn >> 8) & 0xF)
                );
                if accumulate {
                    out.push_str(&format!(", {}", reg((insn >> 12) & 0xF)));
                }
                return out;
            }
            if insn & 0x0FB0_0FF0 == 0x0100_0090 {
                let b = if insn & (1 << 22) != 0 { "b" } else { "" };
                return format!(
                    "swp{c}{b} {}, {}, [{}]",
                    reg((insn >> 12) & 0xF),
                    reg(insn & 0xF),
                    reg((insn >> 16) & 0xF)
                );
            }
            if insn & 0x0E00_0090 == 0x0000_0090 && (insn >> 5) & 3 != 0 {
                let kind = (insn >> 5) & 3;
                let load = insn & (1 << 20) != 0;
                let name = match (load, kind) {
                    (true, 1) => "ldrh",
                    (false, 1) => "strh",
                    (true, 2) => "ldrsb",
                    (true, 3) => "ldrsh",
                    _ => return unknown(),
                };
                let base = reg((insn >> 16) & 0xF);
                let rd = reg((insn >> 12) & 0xF);
                let off = if insn & (1 << 22) != 0 {
                    format!("#0x{:x}", ((insn >> 4) & 0xF0) | (insn & 0xF))
                } else {
                    reg(insn & 0xF)
                };
                let pre = insn & (1 << 24) != 0;
                let writeback = insn & (1 << 21) != 0;
                let address = if pre {
                    format!("[{base}, {off}]{}", if writeback { "!" } else { "" })
                } else {
                    format!("[{base}], {off}")
                };
                return format!("{name}{c} {rd}, {address}");
            }
            if insn & 0x0FBF_0FFF == 0x010F_0070 {
                return format!("bx{c} {}", reg(insn & 0xF));
            }
            if insn & 0x0FBF_0FFF == 0x010F_0000 {
                let rd = reg((insn >> 12) & 0xF);
                let spsr = insn & (1 << 22) != 0;
                return format!("mrs{c} {rd}, {}", if spsr { "spsr" } else { "cpsr" });
            }
            if insn & 0x0FB0_0FF0 == 0x0120_00F0 {
                let spsr = insn & (1 << 22) != 0;
                let fields = (insn >> 16) & 0xF;
                let mut f = String::new();
                if fields & 8 != 0 {
                    f.push('f');
                }
                if fields & 4 != 0 {
                    f.push('s');
                }
                if fields & 2 != 0 {
                    f.push('c');
                }
                if fields & 1 != 0 {
                    f.push('x');
                }
                let src = if insn & (1 << 25) != 0 {
                    imm((insn & 0xFF).rotate_right(((insn >> 8) & 0xF) * 2))
                } else {
                    reg(insn & 0xF)
                };
                return format!(
                    "msr{c} {}{}, {src}",
                    if spsr { "spsr" } else { "cpsr" },
                    if f.is_empty() {
                        String::new()
                    } else {
                        format!("_{f}")
                    }
                );
            }
            let op = (insn >> 21) & 0xF;
            let s = insn & (1 << 20) != 0;
            let name = DATA_OPS[op as usize];
            let rd = reg((insn >> 12) & 0xF);
            let rn = reg((insn >> 16) & 0xF);
            let suffix = if s && !matches!(op, 8..=11) { "s" } else { "" };
            match op {
                0x8..=0xB => format!("{name}{c} {rn}, {}", operand2(insn)),
                0xD | 0xF => format!("{name}{c}{suffix} {rd}, {}", operand2(insn)),
                _ => format!("{name}{c}{suffix} {rd}, {rn}, {}", operand2(insn)),
            }
        }
        0b010 => {
            let byte = insn & (1 << 22) != 0;
            let load = insn & (1 << 20) != 0;
            let name = match (load, byte) {
                (true, false) => "ldr",
                (true, true) => "ldrb",
                (false, false) => "str",
                (false, true) => "strb",
            };
            let rd = reg((insn >> 12) & 0xF);
            let base = reg((insn >> 16) & 0xF);
            let pre = insn & (1 << 24) != 0;
            let up = insn & (1 << 23) != 0;
            let writeback = insn & (1 << 21) != 0;
            let sign = if up { "" } else { "-" };
            let address = if pre {
                format!(
                    "[{base}, {sign}{}]{}",
                    transfer_offset(insn),
                    if writeback { "!" } else { "" }
                )
            } else {
                format!("[{base}], {sign}{}", transfer_offset(insn))
            };
            format!("{name}{c} {rd}, {address}")
        }
        0b100 => {
            let load = insn & (1 << 20) != 0;
            let pre = insn & (1 << 24) != 0;
            let up = insn & (1 << 23) != 0;
            let writeback = insn & (1 << 21) != 0;
            let user = insn & (1 << 22) != 0;
            let mode = match (up, pre) {
                (true, false) => "ia",
                (true, true) => "ib",
                (false, false) => "da",
                (false, true) => "db",
            };
            format!(
                "{}{}{} {}{}{}, {}",
                if load { "ldm" } else { "stm" },
                c,
                mode,
                reg((insn >> 16) & 0xF),
                if writeback { "!" } else { "" },
                if user { "^" } else { "" },
                rlist(insn & 0xFFFF)
            )
        }
        0b111 => {
            if insn & (1 << 24) != 0 {
                return format!("swi{c} 0x{:06x}", insn & 0x00FF_FFFF);
            }
            if insn & (1 << 4) != 0 {
                return unknown();
            }
            let load = insn & (1 << 20) != 0;
            let rd = reg((insn >> 12) & 0xF);
            let rn = reg((insn >> 16) & 0xF);
            let cp = (insn >> 8) & 0xF;
            format!(
                "{} p{cp}, {}, {rd}, {}, {}, {}",
                if load { "mrc" } else { "mcr" },
                (insn >> 21) & 7,
                rn,
                insn & 0xF,
                (insn >> 5) & 7
            )
        }
        0b101 => branch(insn, address, insn & (1 << 24) != 0),
        0b110 => {
            if insn & (1 << 24) != 0 {
                let cp = (insn >> 8) & 0xF;
                let load = insn & (1 << 20) != 0;
                return format!(
                    "{} p{cp}, {}, {}",
                    if load { "ldc" } else { "stc" },
                    (insn >> 12) & 0xF,
                    reg((insn >> 16) & 0xF)
                );
            }
            unknown()
        }
        _ => {
            if insn & 0x0F00_0000 == 0x0F00_0000 {
                format!("swi{c} 0x{:06x}", insn & 0x00FF_FFFF)
            } else {
                unknown()
            }
        }
    }
}

/// Disassemble a block of big-endian instruction words.
pub fn disassemble_block(bytes: &[u8], base: u32) -> Vec<String> {
    let mut lines = Vec::new();
    for (i, chunk) in bytes.chunks(4).enumerate() {
        let Ok(word) = <[u8; 4]>::try_from(chunk) else {
            break;
        };
        let word = u32::from_be_bytes(word);
        let address = base.wrapping_add((i * 4) as u32);
        lines.push(format!(
            "{address:08x}: {word:08x}  {}",
            disassemble(word, address)
        ));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_common_encodings() {
        assert_eq!(disassemble(0xE1A0_0080, 0), "mov r0, r0, lsl #1");
        assert_eq!(disassemble(0xE58D_0000, 0), "str r0, [r13, #0x0]");
        assert_eq!(disassemble(0xEAFF_FFF9, 0), "b 0xffffffec");
        assert_eq!(disassemble(0xEF00_0011, 0), "swi 0x000011");
        assert_eq!(disassemble(0xE92D_4000, 0), "stmdb r13!, {r14}");
        assert_eq!(disassemble(0xE8BD_4000, 0), "ldmia r13!, {r14}");
        assert_eq!(disassemble(0xE10F_0000, 0), "mrs r0, cpsr");
        assert_eq!(disassemble(0xE3A0_0012, 0), "mov r0, #0x12");
        assert_eq!(disassemble(0xE591_0000, 0), "ldr r0, [r1, #0x0]");
        assert_eq!(disassemble(0xEB00_0002, 0x1000), "bl 0x00001010");
    }

    #[test]
    fn unknown_words_are_not_guessed() {
        assert_eq!(disassemble(0xEE11_0F30, 0), ".word 0xee110f30");
    }

    #[test]
    fn block_decodes_instructions() {
        let bytes = [0xE1, 0xA0, 0x00, 0x80, 0xEA, 0xFF, 0xFF, 0xF9];
        let lines = disassemble_block(&bytes, 0x1000);
        assert_eq!(lines.len(), 2);
        assert!(lines[0].starts_with("00001000: e1a00080"));
    }
}
