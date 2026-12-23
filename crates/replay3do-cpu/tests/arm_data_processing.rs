//! Differential test of the data-processing instruction class against a
//! from-first-principles model of the ARMv3 semantics (barrel shifter, ALU
//! carry/overflow, flag updates). The model is written directly from the ARM
//! architecture rules, not from any emulator.

use replay3do_cpu::arm::MODE_SUPERVISOR_BITS;
use replay3do_cpu::{Arm60, Bus, FLAG_C, FLAG_N, FLAG_V, FLAG_Z};

/// A bus that serves a single instruction word at address 0.
struct OneInsnBus(u32);

impl Bus for OneInsnBus {
    fn read8(&mut self, _addr: u32) -> u32 {
        0
    }
    fn read16(&mut self, _addr: u32) -> u32 {
        0
    }
    fn read32(&mut self, _addr: u32) -> u32 {
        0
    }
    fn write8(&mut self, _addr: u32, _value: u32) {}
    fn write16(&mut self, _addr: u32, _value: u32) {}
    fn write32(&mut self, _addr: u32, _value: u32) {}
    fn fetch32(&mut self, _addr: u32) -> u32 {
        self.0
    }
}

fn sign_bit(value: u32) -> bool {
    value & 0x8000_0000 != 0
}

fn sign_fill(value: u32) -> u32 {
    if sign_bit(value) {
        u32::MAX
    } else {
        0
    }
}

/// ARM barrel shifter, immediate-encoded shift (5-bit amount).
fn ref_shift_imm(value: u32, ty: u32, amount: u32, carry_in: bool) -> (u32, bool) {
    match ty {
        0 => {
            if amount == 0 {
                (value, carry_in)
            } else {
                (value << amount, (value >> (32 - amount)) & 1 != 0)
            }
        }
        1 => {
            if amount == 0 {
                (0, sign_bit(value))
            } else {
                (value >> amount, (value >> (amount - 1)) & 1 != 0)
            }
        }
        2 => {
            if amount == 0 {
                (sign_fill(value), sign_bit(value))
            } else {
                (
                    ((value as i32) >> amount) as u32,
                    (value >> (amount - 1)) & 1 != 0,
                )
            }
        }
        _ => {
            if amount == 0 {
                // RRX
                ((value >> 1) | ((carry_in as u32) << 31), value & 1 != 0)
            } else {
                let r = value.rotate_right(amount);
                (r, sign_bit(r))
            }
        }
    }
}

/// ARM barrel shifter, register-encoded shift (amount is the low byte of Rs).
fn ref_shift_reg(value: u32, ty: u32, amount: u32, carry_in: bool) -> (u32, bool) {
    if amount == 0 {
        return (value, carry_in);
    }
    match ty {
        0 => {
            if amount < 32 {
                (value << amount, (value >> (32 - amount)) & 1 != 0)
            } else if amount == 32 {
                (0, value & 1 != 0)
            } else {
                (0, false)
            }
        }
        1 => {
            if amount < 32 {
                (value >> amount, (value >> (amount - 1)) & 1 != 0)
            } else if amount == 32 {
                (0, sign_bit(value))
            } else {
                (0, false)
            }
        }
        2 => {
            if amount < 32 {
                (
                    ((value as i32) >> amount) as u32,
                    (value >> (amount - 1)) & 1 != 0,
                )
            } else {
                (sign_fill(value), sign_bit(value))
            }
        }
        _ => {
            let a = amount & 31;
            if a == 0 {
                (value, sign_bit(value))
            } else {
                let r = value.rotate_right(a);
                (r, sign_bit(r))
            }
        }
    }
}

fn ref_add(a: u32, b: u32, carry: bool) -> (u32, bool, bool) {
    let sum = a as u64 + b as u64 + carry as u64;
    let result = sum as u32;
    let c = sum > u32::MAX as u64;
    let v = ((a ^ result) & (b ^ result) & 0x8000_0000) != 0;
    (result, c, v)
}

fn ref_sub(a: u32, b: u32, carry: bool) -> (u32, bool, bool) {
    let borrow = !carry;
    let result = a.wrapping_sub(b).wrapping_sub(borrow as u32);
    let c = (a as u64) >= (b as u64 + borrow as u64);
    let v = ((a ^ b) & (a ^ result) & 0x8000_0000) != 0;
    (result, c, v)
}

struct Expected {
    result: u32,
    c: bool,
    v: bool,
}

fn reference(opcode: u32, a: u32, shifter: (u32, bool), carry_in: bool) -> Expected {
    let (op2, shifter_carry) = shifter;
    let mut e = Expected {
        result: 0,
        c: carry_in,
        v: false,
    };
    let arith = |r: (u32, bool, bool), e: &mut Expected| {
        e.result = r.0;
        e.c = r.1;
        e.v = r.2;
    };
    match opcode {
        0x0 | 0x8 => e.result = a & op2,
        0x1 | 0x9 => e.result = a ^ op2,
        0x2 | 0xA => arith(ref_sub(a, op2, true), &mut e),
        0x3 => arith(ref_sub(op2, a, true), &mut e),
        0x4 | 0xB => arith(ref_add(a, op2, false), &mut e),
        0x5 => arith(ref_add(a, op2, carry_in), &mut e),
        0x6 => arith(ref_sub(a, op2, carry_in), &mut e),
        0x7 => arith(ref_sub(op2, a, carry_in), &mut e),
        0xC => e.result = a | op2,
        0xD => e.result = op2,
        0xE => e.result = a & !op2,
        0xF => e.result = !op2,
        _ => unreachable!(),
    }
    if matches!(opcode, 0x0 | 0x1 | 0x8 | 0x9 | 0xC | 0xD | 0xE | 0xF) {
        e.c = shifter_carry;
    }
    e
}

fn encode_dp(opcode: u32, s: bool, rn: u32, rd: u32, op2: u32) -> u32 {
    0xE000_0000 | (opcode << 21) | ((s as u32) << 20) | (rn << 16) | (rd << 12) | op2
}

#[test]
fn data_processing_matches_reference_model() {
    let mut state = 0x1234_5678_9ABC_DEF0u64;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state as u32
    };

    for _ in 0..40_000 {
        let opcode = next() & 0xF;
        let register_form = next() & 1 != 0;
        let ty = next() & 3;
        let carry_in = next() & 1 != 0;
        let a = next();
        let b = next();
        let shamt = next();

        let op2 = if register_form {
            (2) | (ty << 5) | (1 << 4) | (3 << 8)
        } else {
            let amount = shamt & 0x1F;
            let imm = next();
            let rot = next() & 0xF;
            // Mix immediate- and register-shifted forms: when bit 4 is clear
            // the operand is a register with an immediate shift.
            if next() & 1 != 0 {
                (1 << 25) | (rot << 8) | (imm & 0xFF)
            } else {
                (2) | (ty << 5) | (amount << 7)
            }
        };

        // Opcode 0xD/0xF (MOV/MVN) ignore Rn; test opcodes ignore Rd.
        let rn = 1u32;
        let rd = if matches!(opcode, 0x8..=0xB) { 0 } else { 4 };
        let insn = encode_dp(opcode, true, rn, rd, op2);

        let mut cpu = Arm60::new();
        cpu.cpsr = MODE_SUPERVISOR_BITS
            | if carry_in { FLAG_C } else { 0 }
            | if next() & 1 != 0 { FLAG_N } else { 0 }
            | if next() & 1 != 0 { FLAG_Z } else { 0 }
            | if next() & 1 != 0 { FLAG_V } else { 0 };
        let before = cpu.cpsr;
        cpu.r[1] = a;
        cpu.r[2] = b;
        cpu.r[3] = shamt;
        cpu.r[4] = 0xDEAD_BEEF;

        let shifter = if register_form {
            ref_shift_reg(b, ty, shamt & 0xFF, carry_in)
        } else if op2 & (1 << 25) != 0 {
            let rot = ((op2 >> 8) & 0xF) * 2;
            let imm = op2 & 0xFF;
            let value = imm.rotate_right(rot);
            let carry = if rot == 0 {
                carry_in
            } else {
                value & 0x8000_0000 != 0
            };
            (value, carry)
        } else {
            ref_shift_imm(b, ty, (op2 >> 7) & 0x1F, carry_in)
        };

        let expected = reference(opcode, a, shifter, carry_in);

        let mut bus = OneInsnBus(insn);
        cpu.step(&mut bus);

        let ctx = format!(
            "insn={insn:08X} opcode={opcode:X} a={a:08X} b={b:08X} carry_in={carry_in} cpsr_before={before:08X}"
        );
        if !matches!(opcode, 0x8..=0xB) {
            assert_eq!(cpu.r[4], expected.result, "result: {ctx}");
        }
        assert_eq!(
            cpu.cpsr & FLAG_N != 0,
            sign_bit(expected.result),
            "N: {ctx}"
        );
        assert_eq!(cpu.cpsr & FLAG_Z != 0, expected.result == 0, "Z: {ctx}");
        assert_eq!(cpu.cpsr & FLAG_C != 0, expected.c, "C: {ctx}");
        let logical = matches!(opcode, 0x0 | 0x1 | 0x8 | 0x9 | 0xC | 0xD | 0xE | 0xF);
        let expected_v = if logical {
            before & FLAG_V != 0
        } else {
            expected.v
        };
        assert_eq!(cpu.cpsr & FLAG_V != 0, expected_v, "V: {ctx}");
    }
}
