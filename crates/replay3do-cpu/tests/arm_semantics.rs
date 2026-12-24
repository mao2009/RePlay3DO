//! Targeted ARMv3 semantics probes: addressing writeback, block transfers,
//! multiply-long accumulate, MRS/MSR and sign-extending loads.

use replay3do_cpu::{Arm60, Bus, Mode};

struct Flat {
    mem: Vec<u8>,
}

impl Flat {
    fn new() -> Self {
        Self {
            mem: vec![0; 0x10000],
        }
    }
    fn write_word(&mut self, addr: u32, value: u32) {
        let a = addr as usize;
        self.mem[a..a + 4].copy_from_slice(&value.to_be_bytes());
    }
    fn write_half(&mut self, addr: u32, value: u16) {
        let a = addr as usize;
        self.mem[a..a + 2].copy_from_slice(&value.to_be_bytes());
    }
    fn read_word(&self, addr: u32) -> u32 {
        let a = addr as usize;
        u32::from_be_bytes(self.mem[a..a + 4].try_into().unwrap())
    }
    fn load(&mut self, code: &[u32]) {
        for (i, insn) in code.iter().enumerate() {
            self.write_word(i as u32 * 4, *insn);
        }
    }
}

impl Bus for Flat {
    fn read8(&mut self, addr: u32) -> u32 {
        self.mem.get(addr as usize).copied().unwrap_or(0) as u32
    }
    fn read16(&mut self, addr: u32) -> u32 {
        let a = addr as usize;
        match self.mem.get(a..a + 2) {
            Some(b) => u16::from_be_bytes([b[0], b[1]]) as u32,
            None => 0,
        }
    }
    fn read32(&mut self, addr: u32) -> u32 {
        let a = addr as usize;
        match self.mem.get(a..a + 4) {
            Some(b) => u32::from_be_bytes([b[0], b[1], b[2], b[3]]),
            None => 0,
        }
    }
    fn write8(&mut self, addr: u32, value: u32) {
        if let Some(b) = self.mem.get_mut(addr as usize) {
            *b = value as u8;
        }
    }
    fn write16(&mut self, addr: u32, value: u32) {
        let a = addr as usize;
        if let Some(b) = self.mem.get_mut(a..a + 2) {
            b.copy_from_slice(&(value as u16).to_be_bytes());
        }
    }
    fn write32(&mut self, addr: u32, value: u32) {
        let a = addr as usize;
        if let Some(b) = self.mem.get_mut(a..a + 4) {
            b.copy_from_slice(&value.to_be_bytes());
        }
    }
}

fn run(code: &[u32]) -> (Arm60, Flat) {
    let mut bus = Flat::new();
    bus.load(code);
    let mut cpu = Arm60::new();
    cpu.run(&mut bus, code.len() as u64);
    (cpu, bus)
}

#[allow(clippy::too_many_arguments)]
fn single(
    pre: bool,
    up: bool,
    byte: bool,
    wb: bool,
    load: bool,
    rn: u32,
    rd: u32,
    offset: u32,
) -> u32 {
    0xE400_0000
        | ((pre as u32) << 24)
        | ((up as u32) << 23)
        | ((byte as u32) << 22)
        | ((wb as u32) << 21)
        | ((load as u32) << 20)
        | (rn << 16)
        | (rd << 12)
        | offset
}

fn block(pre: bool, up: bool, s: bool, wb: bool, load: bool, rn: u32, list: u32) -> u32 {
    0xE800_0000
        | ((pre as u32) << 24)
        | ((up as u32) << 23)
        | ((s as u32) << 22)
        | ((wb as u32) << 21)
        | ((load as u32) << 20)
        | (rn << 16)
        | list
}

#[allow(clippy::too_many_arguments)]
fn half(
    pre: bool,
    up: bool,
    imm: bool,
    wb: bool,
    load: bool,
    rn: u32,
    rd: u32,
    op: u32,
    offset: u32,
) -> u32 {
    0xE000_0090
        | ((pre as u32) << 24)
        | ((up as u32) << 23)
        | ((imm as u32) << 22)
        | ((wb as u32) << 21)
        | ((load as u32) << 20)
        | (rn << 16)
        | (rd << 12)
        | (op << 5)
        | (offset & 0xF)
        | ((offset & 0xF0) << 4)
}

#[test]
fn ldm_writeback_with_base_in_list_keeps_loaded_value() {
    // ldmia r0!, {r0, r1}
    let mut bus = Flat::new();
    bus.write_word(0x800, 0xAAAA_AAAA);
    bus.write_word(0x804, 0xBBBB_BBBB);
    bus.load(&[0xE3A0_0B02, block(false, true, false, true, true, 0, 0b11)]);
    let mut cpu = Arm60::new();
    cpu.run(&mut bus, 2);
    assert_eq!(cpu.r[0], 0xAAAA_AAAA, "loaded value wins over writeback");
    assert_eq!(cpu.r[1], 0xBBBB_BBBB);
}

#[test]
fn stm_writeback_with_base_in_list_stores_old_base() {
    // stmia r0!, {r0, r1}
    let (cpu, bus) = run(&[
        0xE3A0_0B02, // mov r0,#0x800
        0xE3A0_1007, // mov r1,#7
        block(false, true, false, true, false, 0, 0b11),
    ]);
    assert_eq!(bus.read_word(0x800), 0x800, "old base is stored");
    assert_eq!(bus.read_word(0x804), 7);
    assert_eq!(cpu.r[0], 0x808, "writeback still happens for STM");
}

#[test]
fn ldr_post_index_writes_back() {
    // ldr r0, [r1], #4
    let mut bus = Flat::new();
    bus.write_word(0x400, 0x1234_5678);
    bus.load(&[
        0xE3A0_1B01, // mov r1,#0x400
        single(false, true, false, false, true, 1, 0, 4),
    ]);
    let mut cpu = Arm60::new();
    cpu.run(&mut bus, 2);
    assert_eq!(cpu.r[0], 0x1234_5678);
    assert_eq!(cpu.r[1], 0x404);
}

#[test]
fn ldr_pre_index_writeback_updates_base() {
    // ldr r2, [r1, #8]!
    let mut bus = Flat::new();
    bus.write_word(0x408, 0xCAFE_F00D);
    bus.load(&[
        0xE3A0_1B01, // mov r1,#0x400
        single(true, true, false, true, true, 1, 2, 8),
    ]);
    let mut cpu = Arm60::new();
    cpu.run(&mut bus, 2);
    assert_eq!(cpu.r[2], 0xCAFE_F00D);
    assert_eq!(cpu.r[1], 0x408);
}

#[test]
fn mla_destination_is_also_accumulator() {
    // mla r0, r1, r2, r0  -> r0 = r1*r2 + r0
    let (cpu, _) = run(&[
        0xE3A0_0005, // mov r0,#5
        0xE3A0_1003, // mov r1,#3
        0xE3A0_2004, // mov r2,#4
        0xE020_0291, // mla r0, r1, r2, r0
    ]);
    assert_eq!(cpu.r[0], 17);
}

#[test]
fn umlal_and_smlal_accumulate() {
    let (cpu, _) = run(&[
        0xE3A0_0001, // mov r0,#1  (rdlo)
        0xE3A0_1002, // mov r1,#2  (rdhi)
        0xE3A0_2003, // mov r2,#3
        0xE3A0_3004, // mov r3,#4
        0xE0A1_0392, // umlal r1, r0, r2, r3 -> r1:r0 += 3*4
    ]);
    assert_eq!(
        (cpu.r[1] as u64) << 32 | cpu.r[0] as u64,
        (2u64 << 32) + 1 + 12
    );
    let (cpu, _) = run(&[
        0xE3E0_0000, // mvn r0,#0 -> 0xFFFFFFFF (rdlo)
        0xE3A0_1000, // mov r1,#0  (rdhi)
        0xE3A0_2002, // mov r2,#2
        0xE3A0_3003, // mov r3,#3
        0xE0E1_0392, // smlal r1, r0, r2, r3 -> r1:r0 += 6
    ]);
    assert_eq!((cpu.r[1] as u64) << 32 | cpu.r[0] as u64, 0x1_0000_0005);
}

#[test]
fn smull_negative_operands() {
    let (cpu, _) = run(&[
        0xE3E0_0001, // mvn r0,#1 -> -2
        0xE3A0_1003, // mov r1,#3
        0xE0D2_1190, // smull r1, r2, r0, r1 -> r2:r1 = -6
    ]);
    let value = ((cpu.r[2] as u64) << 32 | cpu.r[1] as u64) as i64;
    assert_eq!(value, -6);
}

#[test]
fn msr_flags_only_keeps_mode_and_control() {
    // msr cpsr_f, r0
    let (cpu, _) = run(&[
        0xE3A0_04F0, // mov r0,#0xF0000000
        0xE128_F000, // msr cpsr_f, r0
    ]);
    assert_eq!(cpu.mode, Mode::Supervisor);
    assert_eq!(cpu.cpsr & 0xF000_0000, 0xF000_0000);
    assert_eq!(cpu.cpsr & 0x1F, 0x13);
}

#[test]
fn mrs_reads_banked_spsr() {
    let mut bus = Flat::new();
    bus.write_word(0, 0xE1A0_0000); // mov r0, r0
    bus.write_word(replay3do_cpu::VECTOR_IRQ, 0xE14F_0000); // mrs r0, spsr
    let mut cpu = Arm60::new();
    cpu.cpsr &= !replay3do_cpu::FLAG_I;
    cpu.irq_line = true;
    cpu.step(&mut bus); // enter IRQ, SPSR_irq = old CPSR
    let saved = cpu.spsr;
    cpu.irq_line = false;
    cpu.step(&mut bus); // mrs r0, spsr
    assert_eq!(cpu.r[0], saved);
    assert_eq!(cpu.mode, Mode::Irq);
}

#[test]
fn ldrsb_and_ldrsh_sign_extend() {
    let mut bus = Flat::new();
    bus.mem[0x400] = 0x80;
    bus.write_half(0x402, 0x8001);
    bus.load(&[
        0xE3A0_1B01,                                     // mov r1,#0x400
        half(true, true, true, false, true, 1, 2, 2, 0), // ldrsb r2,[r1]
        half(true, true, true, false, true, 1, 3, 3, 2), // ldrsh r3,[r1,#2]
    ]);
    let mut cpu = Arm60::new();
    cpu.run(&mut bus, 3);
    assert_eq!(cpu.r[2], 0xFFFF_FF80);
    assert_eq!(cpu.r[3], 0xFFFF_8001);
}

#[test]
fn ldrh_post_index_writes_back() {
    let mut bus = Flat::new();
    bus.write_half(0x400, 0x1234);
    bus.load(&[
        0xE3A0_1B01, // mov r1,#0x400
        half(false, true, true, false, true, 1, 0, 1, 2),
    ]);
    let mut cpu = Arm60::new();
    cpu.run(&mut bus, 2);
    assert_eq!(cpu.r[0], 0x1234);
    assert_eq!(cpu.r[1], 0x402);
}

#[test]
fn block_transfer_all_addressing_modes() {
    // r0 = 0x800; r1 = 1; r2 = 2.
    // stmib r0, {r1,r2}  -> 0x804, 0x808
    // stmda r0, {r1,r2}  -> 0x800, 0x7FC
    let (cpu, bus) = run(&[
        0xE3A0_0B02,                                        // mov r0,#0x800
        0xE3A0_1001,                                        // mov r1,#1
        0xE3A0_2002,                                        // mov r2,#2
        block(true, true, false, false, false, 0, 0b110),   // stmib r0,{r1,r2}
        block(false, false, false, false, false, 0, 0b110), // stmda r0,{r1,r2}
    ]);
    assert_eq!(bus.read_word(0x804), 1);
    assert_eq!(bus.read_word(0x808), 2);
    assert_eq!(bus.read_word(0x7FC), 1);
    assert_eq!(bus.read_word(0x800), 2);
    assert_eq!(cpu.r[0], 0x800, "no writeback");
}

#[test]
fn ldm_pc_without_s_bit_branches_without_cpsr_restore() {
    // ldmia r0, {r1, pc}
    let mut bus = Flat::new();
    bus.write_word(0x800, 0x1111);
    bus.write_word(0x804, 0x900);
    bus.load(&[
        0xE3A0_0B02, // mov r0,#0x800
        block(false, true, false, false, true, 0, (1 << 1) | (1 << 15)),
    ]);
    let mut cpu = Arm60::new();
    let cpsr = cpu.cpsr;
    cpu.run(&mut bus, 2);
    assert_eq!(cpu.r[1], 0x1111);
    assert_eq!(cpu.r[15], 0x900);
    assert_eq!(cpu.cpsr, cpsr, "no CPSR restore without the S bit");
}

#[test]
fn stm_stores_pipelined_pc() {
    // stmia r0, {pc}
    let (_, bus) = run(&[
        0xE3A0_0B02,
        block(false, true, false, false, false, 0, 1 << 15),
    ]);
    assert_eq!(bus.read_word(0x800), 0x0C, "PC reads as instruction + 8");
}

#[test]
fn pc_register_operands_are_pipelined() {
    // ldr r0, [pc, #8] at address 0 -> base 8 + 8 = 16
    let mut bus = Flat::new();
    bus.write_word(16, 0xDEAD_BEEF);
    bus.load(&[single(true, true, false, false, true, 15, 0, 8)]);
    let mut cpu = Arm60::new();
    cpu.run(&mut bus, 1);
    assert_eq!(cpu.r[0], 0xDEAD_BEEF);
}

#[test]
fn msr_immediate_writes_selected_field() {
    // msr cpsr_f, #0xF0000000
    let (cpu, _) = run(&[0xE328_F4F0]);
    assert_eq!(cpu.cpsr & 0xF000_0000, 0xF000_0000);
    assert_eq!(cpu.mode, Mode::Supervisor);
}

#[test]
fn exception_from_user_returns_to_user() {
    let mut bus = Flat::new();
    bus.write_word(0, 0xE1A0_0000); // mov r0, r0
    bus.write_word(replay3do_cpu::VECTOR_IRQ, 0xE25E_F004); // subs pc, lr, #4
    let mut cpu = Arm60::new();
    cpu.mode = Mode::User;
    cpu.cpsr = replay3do_cpu::arm::MODE_USER_BITS;
    cpu.r[13] = 0x7000;
    cpu.r[14] = 0x1234;
    cpu.irq_line = true;
    cpu.step(&mut bus); // take IRQ
    assert_eq!(cpu.mode, Mode::Irq);
    cpu.irq_line = false;
    cpu.step(&mut bus); // return
    assert_eq!(cpu.mode, Mode::User);
    assert_eq!(cpu.cpsr & 0x1F, replay3do_cpu::arm::MODE_USER_BITS);
    assert_eq!(cpu.r[13], 0x7000, "user sp restored");
    assert_eq!(cpu.r[14], 0x1234, "user lr restored");
    assert_eq!(cpu.r[15], 0, "returned to the interrupted instruction");
}

#[test]
fn fiq_r8_to_r12_survive_exception_and_return() {
    let mut bus = Flat::new();
    bus.write_word(0, 0xE1A0_0000); // mov r0, r0
    bus.write_word(replay3do_cpu::VECTOR_FIQ, 0xE25E_F004); // subs pc, lr, #4
    let mut cpu = Arm60::new();
    cpu.r[8] = 0x88;
    cpu.r[12] = 0xCC;
    cpu.cpsr &= !(replay3do_cpu::FLAG_I | replay3do_cpu::FLAG_F);
    cpu.fiq_line = true;
    cpu.step(&mut bus);
    assert_eq!(cpu.mode, Mode::Fiq);
    assert_eq!(cpu.r[8], 0);
    cpu.r[8] = 0xF8;
    cpu.fiq_line = false;
    cpu.step(&mut bus);
    assert_eq!(cpu.mode, Mode::Supervisor);
    assert_eq!(cpu.r[8], 0x88, "user r8 restored");
    assert_eq!(cpu.r[12], 0xCC, "user r12 restored");
}

#[test]
fn swi_from_user_saves_spsr_and_returns() {
    let mut bus = Flat::new();
    bus.write_word(0, 0xEF00_0000); // swi
    bus.write_word(replay3do_cpu::VECTOR_SWI, 0xE1B0_F00E); // movs pc, lr
    let mut cpu = Arm60::new();
    cpu.mode = Mode::User;
    cpu.cpsr = replay3do_cpu::arm::MODE_USER_BITS | replay3do_cpu::FLAG_Z;
    cpu.step(&mut bus);
    assert_eq!(cpu.mode, Mode::Supervisor);
    assert_eq!(cpu.spsr & 0x1F, replay3do_cpu::arm::MODE_USER_BITS);
    assert_eq!(cpu.r[14], 4);
    cpu.step(&mut bus);
    assert_eq!(cpu.mode, Mode::User);
    assert!(cpu.cpsr & replay3do_cpu::FLAG_Z != 0, "flags restored");
    assert_eq!(cpu.r[15], 4, "returns to the instruction after the SWI");
}

#[test]
fn undefined_from_user_saves_spsr() {
    let mut bus = Flat::new();
    bus.write_word(0, 0xEE00_0010); // coprocessor -> undefined
    let mut cpu = Arm60::new();
    cpu.mode = Mode::User;
    cpu.cpsr = replay3do_cpu::arm::MODE_USER_BITS;
    let before = cpu.cpsr;
    cpu.step(&mut bus);
    assert_eq!(cpu.mode, Mode::Undefined);
    assert_eq!(cpu.spsr, before);
    assert_eq!(cpu.r[14], 4);
}

#[test]
fn empty_ldm_stm_lists_take_undefined_without_transfer() {
    // CR-P2-01 / CR-R3-05: pins CURRENT interpreter behaviour only. The
    // ARM60 hardware behaviour for an empty list is unconfirmed (see the
    // comment in block_transfer); this test is not hardware proof.
    for load in [true, false] {
        let mut bus = Flat::new();
        bus.write_word(0x800, 0xDEAD_BEEF);
        bus.load(&[
            0xE3A0_0B02, // mov r0,#0x800
            block(false, true, false, true, load, 0, 0),
        ]);
        let mut cpu = Arm60::new();
        cpu.run(&mut bus, 2);
        assert_eq!(cpu.r[15], replay3do_cpu::VECTOR_UNDEFINED, "load={load}");
        assert_eq!(cpu.mode, Mode::Undefined, "load={load}");
        assert_eq!(cpu.stats.undefined, 1, "load={load}");
        assert_eq!(cpu.exceptions.undefined, 1, "load={load}");
        assert_eq!(cpu.r[0], 0x800, "no writeback transfer, load={load}");
        assert_eq!(bus.read_word(0x800), 0xDEAD_BEEF, "memory untouched");
    }
}

#[test]
fn empty_ldm_stm_matrix_pins_current_behaviour() {
    // CR-R3-05: current-behaviour matrix (not hardware proof): every
    // P/U/W combination for LDM and STM takes undefined exactly once,
    // base unchanged, memory untouched; a failed condition is a NOP.
    for load in [true, false] {
        for pre in [true, false] {
            for up in [true, false] {
                for wb in [true, false] {
                    let mut bus = Flat::new();
                    bus.write_word(0x800, 0xDEAD_BEEF);
                    bus.load(&[0xE3A0_0B02, block(pre, up, false, wb, load, 0, 0)]);
                    let mut cpu = Arm60::new();
                    cpu.run(&mut bus, 2);
                    assert_eq!(
                        cpu.r[15],
                        replay3do_cpu::VECTOR_UNDEFINED,
                        "load={load} pre={pre} up={up} wb={wb}"
                    );
                    assert_eq!(
                        cpu.r[0], 0x800,
                        "base unchanged load={load} pre={pre} up={up} wb={wb}"
                    );
                    assert_eq!(
                        cpu.stats.undefined, 1,
                        "stats load={load} pre={pre} up={up} wb={wb}"
                    );
                    assert_eq!(
                        cpu.exceptions.undefined, 1,
                        "exceptions load={load} pre={pre} up={up} wb={wb}"
                    );
                    assert_eq!(bus.read_word(0x800), 0xDEAD_BEEF);
                }
            }
        }
    }
    // Condition failed: NOP, no exception (EQ with Z=0).
    let mut bus = Flat::new();
    bus.load(&[0xE3A0_0B02, 0x08A0_0000]); // ldmeqia r0, {}
    let mut cpu = Arm60::new();
    cpu.cpsr &= !replay3do_cpu::arm::FLAG_Z;
    cpu.run(&mut bus, 2);
    assert_eq!(
        cpu.stats.undefined, 0,
        "cond-fail empty LDM must not take undefined"
    );
    assert_eq!(cpu.r[15], 8, "cond-fail falls through");
    // User mode: SPSR/LR conventions of take_undefined.
    let mut bus = Flat::new();
    bus.load(&[0xE3A0_0B02, block(false, true, false, true, true, 0, 0)]);
    let mut cpu = Arm60::new();
    cpu.mode = replay3do_cpu::Mode::User;
    cpu.cpsr = replay3do_cpu::arm::MODE_USER_BITS;
    let before = cpu.cpsr;
    cpu.run(&mut bus, 2);
    assert_eq!(cpu.mode, replay3do_cpu::Mode::Undefined);
    assert_eq!(cpu.spsr, before, "SPSR preserved");
    assert_eq!(cpu.r[14], 8, "LR_und = pc(4)+4");
}

#[test]
fn data_abort_from_user_sets_lr_and_spsr() {
    let mut cpu = Arm60::new();
    cpu.mode = Mode::User;
    cpu.cpsr = replay3do_cpu::arm::MODE_USER_BITS;
    cpu.r[15] = 0x500;
    let before = cpu.cpsr;
    cpu.take_data_abort();
    assert_eq!(cpu.mode, Mode::Abort);
    assert_eq!(cpu.r[14], 0x508);
    assert_eq!(cpu.r[15], replay3do_cpu::VECTOR_DATA_ABORT);
    assert_eq!(cpu.spsr, before);
}

fn cond_holds(cond: u32, n: bool, z: bool, c: bool, v: bool) -> bool {
    match cond {
        0x0 => z,
        0x1 => !z,
        0x2 => c,
        0x3 => !c,
        0x4 => n,
        0x5 => !n,
        0x6 => v,
        0x7 => !v,
        0x8 => c && !z,
        0x9 => !c || z,
        0xA => n == v,
        0xB => n != v,
        0xC => !z && n == v,
        0xD => z || n != v,
        0xE => true,
        _ => false,
    }
}

#[test]
fn condition_codes_exhaustive() {
    for cond in 0..16u32 {
        for flags in 0..16u32 {
            let n = flags & 8 != 0;
            let z = flags & 4 != 0;
            let c = flags & 2 != 0;
            let v = flags & 1 != 0;
            let cpsr = replay3do_cpu::arm::MODE_SUPERVISOR_BITS
                | if n { replay3do_cpu::FLAG_N } else { 0 }
                | if z { replay3do_cpu::FLAG_Z } else { 0 }
                | if c { replay3do_cpu::FLAG_C } else { 0 }
                | if v { replay3do_cpu::FLAG_V } else { 0 };
            let mut bus = Flat::new();
            bus.load(&[(cond << 28) | 0x03A0_0001]); // mov<cond> r0, #1
            let mut cpu = Arm60::new();
            cpu.cpsr = cpsr;
            cpu.step(&mut bus);
            let expected = if cond_holds(cond, n, z, c, v) { 1 } else { 0 };
            assert_eq!(cpu.r[0], expected, "cond={cond:X} flags={flags:X}");
        }
    }
}

#[test]
fn multiply_flags() {
    // mov r0,#0 ; movs r1,r0,r0 -> Z; mvn r2,#0 ; movs r3,r2,r2 -> N
    let (cpu, _) = run(&[
        0xE3A0_0000, // mov r0,#0
        0xE010_0090, // muls r1, r0, r0
        0xE3A0_2102, // mov r2,#0x80000000
        0xE3A0_4001, // mov r4,#1
        0xE013_0492, // muls r3, r2, r4
    ]);
    assert_eq!(cpu.r[1], 0);
    assert_eq!(cpu.r[3], 0x8000_0000);
    assert!(cpu.cpsr & replay3do_cpu::FLAG_N != 0);
}

#[test]
fn ldrb_and_strb_byte_lanes_big_endian() {
    let mut bus = Flat::new();
    bus.write_word(0x400, 0x1122_3344);
    bus.load(&[
        0xE3A0_1B01,                                    // mov r1,#0x400
        single(true, true, true, false, true, 1, 0, 0), // ldrb r0,[r1]
        single(true, true, true, false, true, 1, 2, 1), // ldrb r2,[r1,#1]
        single(true, true, true, false, true, 1, 3, 3), // ldrb r3,[r1,#3]
    ]);
    let mut cpu = Arm60::new();
    cpu.run(&mut bus, 4);
    assert_eq!((cpu.r[0], cpu.r[2], cpu.r[3]), (0x11, 0x22, 0x44));
}

#[test]
fn swpb_uses_the_addressed_byte() {
    let mut bus = Flat::new();
    bus.write_word(0x400, 0x1122_3344);
    bus.load(&[0xE141_0092]); // swpb r0, r2, [r1]
    let mut cpu = Arm60::new();
    cpu.r[1] = 0x401;
    cpu.r[2] = 0x99;
    cpu.step(&mut bus);
    assert_eq!(cpu.r[0], 0x22, "addressed byte of the aligned word");
    assert_eq!(bus.mem[0x401], 0x99);
    assert_eq!(bus.mem[0x400], 0x11, "other bytes untouched");
}

#[test]
fn msr_spsr_roundtrips_through_mrs() {
    // In SVC: msr spsr_fsxc, r0 ; mrs r1, spsr
    let (cpu, _) = run(&[
        0xE3A0_04F0, // mov r0,#0xF0000000
        0xE16F_F000, // msr spsr_fsxc, r0
        0xE14F_1000, // mrs r1, spsr
    ]);
    assert_eq!(cpu.r[1], 0xF000_0000);
    assert_eq!(cpu.spsr, 0xF000_0000);
}

#[test]
fn msr_partial_field_masks() {
    // Start spsr = 0xA5A5A5A5, write only byte 1 with 0x00.
    let (cpu, _) = run(&[
        0xE59F_000C, // ldr r0, [pc, #12] -> 0xA5A5A5A5
        0xE16F_F000, // msr spsr_fsxc, r0
        0xE59F_0008, // ldr r0, [pc, #8] -> 0
        0xE162_F000, // msr spsr_x, r0  (field mask 2 -> byte 1)
        0xE1A0_0000, // nop
        0xA5A5_A5A5, // literal
        0x0000_0000, // literal
    ]);
    assert_eq!(
        cpu.spsr, 0xA5A5_00A5,
        "byte 1 cleared, other bytes untouched"
    );
}

#[test]
fn halfword_register_offset_and_downward() {
    let mut bus = Flat::new();
    bus.write_half(0x402, 0x1234);
    bus.write_half(0x3FC, 0xABCD);
    bus.load(&[
        0xE3A0_1B01,                                      // mov r1,#0x400
        0xE3A0_2002,                                      // mov r2,#2
        half(true, true, false, false, true, 1, 0, 1, 2), // ldrh r0,[r1,r2]
        half(true, false, true, false, true, 1, 3, 1, 4), // ldrh r3,[r1,#-4]
    ]);
    let mut cpu = Arm60::new();
    cpu.run(&mut bus, 4);
    assert_eq!(cpu.r[0], 0x1234);
    assert_eq!(cpu.r[3], 0xABCD);
}

#[test]
fn strh_immediate_high_offset_bits() {
    let mut bus = Flat::new();
    bus.load(&[
        0xE3A0_1B01,                                         // mov r1,#0x400
        0xE3A0_5012,                                         // mov r5,#0x12
        half(true, true, true, false, false, 1, 5, 1, 0x24), // strh r5,[r1,#0x24]
    ]);
    let mut cpu = Arm60::new();
    cpu.run(&mut bus, 3);
    assert_eq!(bus.read16(0x424), 0x0012);
}

#[test]
fn str_with_pc_data_stores_pipelined_value() {
    let (_, bus) = run(&[
        0xE3A0_0B02,
        single(true, true, false, false, false, 0, 15, 0),
    ]);
    assert_eq!(bus.read_word(0x800), 0x0C);
}

#[test]
fn halfword_signed_store_encodings_are_undefined() {
    // SH=10/11 with L=0 are LDRSB/LDRSH-only encodings; on ARMv3 they are
    // undefined (LDRD/STRD are ARMv5 and the ARM60 has neither).
    for op in [2u32, 3] {
        let insn = half(true, true, true, false, false, 0, 1, op, 0);
        let mut bus = Flat::new();
        bus.load(&[insn]);
        let mut cpu = Arm60::new();
        cpu.step(&mut bus);
        assert_eq!(cpu.mode, Mode::Undefined, "op={op} insn={insn:08X}");
        assert_eq!(cpu.r[15], replay3do_cpu::VECTOR_UNDEFINED, "op={op}");
        assert_eq!(cpu.stats.undefined, 1, "op={op}");
    }
}
