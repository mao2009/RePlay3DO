//! Instruction-level trace records and normalization.
//!
//! Two dialects are understood:
//!
//! * the 5DO `trace` command: a first line `# pc=... cpsr=... r0=...` with
//!   register names, then one `PC CPSR INSN disassembly` line per instruction,
//! * RePlay3DO's canonical form: `I pc=... cpsr=... insn=... r0=...`.
//!
//! Both normalize to [`InstructionRecord`], so a differential run does not
//! need to know which emulator produced which side.

/// Register state from a trace header line.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TraceHeader {
    pub pc: Option<u32>,
    pub cpsr: Option<u32>,
    pub registers: std::collections::BTreeMap<String, u32>,
    /// Free-form key/values that are not registers (cdStatus, disc, ...).
    pub extra: std::collections::BTreeMap<String, String>,
}

impl TraceHeader {
    /// Parse a header comment. Returns `None` when the line is a header but
    /// carries no machine state (for example the DSP or stack line).
    pub fn parse(line: &str) -> Option<Self> {
        let body = line.strip_prefix('#')?.trim();
        let mut header = TraceHeader::default();
        let mut seen_state = false;
        for token in body.split_whitespace() {
            let Some((key, value)) = token.split_once('=') else {
                continue;
            };
            if key == "pc" {
                if let Some(v) = parse_hex(value) {
                    header.pc = Some(v);
                    seen_state = true;
                }
            } else if key == "cpsr" {
                if let Some(v) = parse_hex(value) {
                    header.cpsr = Some(v);
                    seen_state = true;
                }
            } else if is_register_name(key) {
                if let Some(v) = parse_hex(value) {
                    header.registers.insert(key.to_string(), v);
                    seen_state = true;
                }
            } else if !value.is_empty() {
                header.extra.insert(key.to_string(), value.to_string());
            }
        }
        if seen_state && (header.cpsr.is_some() || !header.registers.is_empty()) {
            Some(header)
        } else {
            None
        }
    }
}

fn is_register_name(name: &str) -> bool {
    matches!(
        name,
        "r0" | "r1"
            | "r2"
            | "r3"
            | "r4"
            | "r5"
            | "r6"
            | "r7"
            | "r8"
            | "r9"
            | "r10"
            | "r11"
            | "r12"
            | "r13"
            | "r14"
            | "r15"
            | "sp"
            | "lr"
            | "pc"
    )
}

/// Register name to index (`sp` = r13, `lr` = r14).
pub fn register_index(name: &str) -> Option<usize> {
    match name {
        "sp" => Some(13),
        "lr" => Some(14),
        "pc" => Some(15),
        _ => name
            .strip_prefix('r')
            .and_then(|n| n.parse::<usize>().ok())
            .filter(|n| *n < 16),
    }
}

fn parse_hex(text: &str) -> Option<u32> {
    let text = text.trim();
    let text = text.strip_prefix("0x").unwrap_or(text);
    if text.is_empty() || text.len() > 8 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(text, 16).ok()
}

/// One executed instruction, optionally with a full register snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstructionRecord {
    pub pc: u32,
    pub cpsr: u32,
    pub insn: Option<u32>,
    /// r0..r15 when the producer recorded them. 5DO instruction lines do not.
    pub registers: Option<[u32; 16]>,
}

impl InstructionRecord {
    pub fn new(pc: u32, cpsr: u32, insn: u32, registers: [u32; 16]) -> Self {
        Self {
            pc,
            cpsr,
            insn: Some(insn),
            registers: Some(registers),
        }
    }

    /// Parse either dialect. Returns `None` for comments and blank lines.
    pub fn parse(line: &str) -> Option<Self> {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            return None;
        }
        if let Some(rest) = line.strip_prefix("I ") {
            return Self::parse_canonical(rest);
        }
        Self::parse_fivedo(line)
    }

    /// `pc=... cpsr=... insn=... r0=...` (the leading `I ` removed).
    fn parse_canonical(rest: &str) -> Option<Self> {
        let mut pc = None;
        let mut cpsr = None;
        let mut insn = None;
        let mut registers = [0u32; 16];
        let mut any_register = false;
        for token in rest.split_whitespace() {
            let (key, value) = token.split_once('=')?;
            let value = parse_hex(value)?;
            match key {
                "pc" => pc = Some(value),
                "cpsr" => cpsr = Some(value),
                "insn" => insn = Some(value),
                other => {
                    if let Some(index) = register_index(other) {
                        registers[index] = value;
                        any_register = true;
                    }
                }
            }
        }
        let pc = pc?;
        registers[15] = pc;
        Some(Self {
            pc,
            cpsr: cpsr?,
            insn,
            registers: any_register.then_some(registers),
        })
    }

    /// `PC CPSR INSN disassembly...`
    fn parse_fivedo(line: &str) -> Option<Self> {
        let mut fields = line.split_whitespace();
        let pc = parse_hex(fields.next()?)?;
        let cpsr = parse_hex(fields.next()?)?;
        let insn = fields.next().and_then(parse_hex);
        Some(Self {
            pc,
            cpsr,
            insn,
            registers: None,
        })
    }

    /// Canonical, diffable text. Field order is fixed.
    pub fn to_canonical(&self) -> String {
        let mut out = format!("I pc={:08x} cpsr={:08x}", self.pc, self.cpsr);
        if let Some(insn) = self.insn {
            out.push_str(&format!(" insn={insn:08x}"));
        }
        if let Some(registers) = &self.registers {
            for (index, value) in registers.iter().enumerate() {
                out.push_str(&format!(" r{index}={value:08x}"));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_fivedo_instruction_line() {
        let record =
            InstructionRecord::parse("000284ec 00000010 e1a00080 mov r0, r0, lsl #1").unwrap();
        assert_eq!(record.pc, 0x0002_84ec);
        assert_eq!(record.cpsr, 0x10);
        assert_eq!(record.insn, Some(0xe1a0_0080));
        assert!(record.registers.is_none());
    }

    #[test]
    fn parses_a_fivedo_header() {
        let header = TraceHeader::parse(
            "# pc=000284ec cpsr=00000010 r0=00000000 r13=000360cc r14=000183d4 cdStatus=e3 disc=yes",
        )
        .unwrap();
        assert_eq!(header.pc, Some(0x0002_84ec));
        assert_eq!(header.registers.get("r13"), Some(&0x0003_60cc));
        assert_eq!(header.registers.get("sp"), None);
        assert_eq!(header.extra.get("cdStatus").map(String::as_str), Some("e3"));
    }

    #[test]
    fn dsp_and_stack_headers_are_not_machine_headers() {
        assert!(TraceHeader::parse("# dsp running=True pc=002d").is_none());
        assert!(TraceHeader::parse("# stack: 00000000 00000400").is_none());
    }

    #[test]
    fn canonical_round_trip() {
        let mut registers = [0u32; 16];
        registers[0] = 1;
        registers[13] = 0x200;
        registers[15] = 0x1000;
        let original = InstructionRecord::new(0x1000, 0x13, 0xe1a0_0000, registers);
        let text = original.to_canonical();
        let parsed = InstructionRecord::parse(&text).unwrap();
        assert_eq!(original, parsed);
    }
}
