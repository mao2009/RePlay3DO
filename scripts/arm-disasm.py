#!/usr/bin/env python3
"""Standalone ARM disassembler for 3DO / ARM60 memory dumps.

No external dependencies: only the Python standard library is used.  The
input is a raw memory image; ``--base`` gives the address at which the
image is loaded and ``--start``/``--length`` select the virtual-address
range to decode.

3DO ARM60 memory dumps store instruction words in the CPU's (big-endian)
memory order, so the default is to read each 32-bit word big-endian.  Use
``--endian little`` for a byte-swapped / little-endian image.
"""

import argparse
import sys

REG = ["r%d" % i for i in range(13)] + ["sp", "lr", "pc"]
COND = ["eq", "ne", "cs", "cc", "mi", "pl", "vs", "vc",
        "hi", "ls", "ge", "lt", "gt", "le", "", "nv"]
SHIFT = ["lsl", "lsr", "asr", "ror"]
DP_OPS = ["AND", "EOR", "SUB", "RSB", "ADD", "ADC", "SBC", "RSC",
          "TST", "TEQ", "CMP", "CMN", "ORR", "MOV", "BIC", "MVN"]
PSR_FIELDS = (("f", 8), ("s", 4), ("x", 2), ("c", 1))


def reg(n):
    return REG[n]


def ror32(value, amount):
    amount &= 31
    if amount == 0:
        return value & 0xffffffff
    return ((value >> amount) | (value << (32 - amount))) & 0xffffffff


def imm(value):
    return "#0" if value == 0 else "#0x%x" % value


def suffix_cond(name, cond):
    return name + (COND[cond].upper() if cond != 14 else "")


def shift_text(rm, kind, amount):
    if kind == 0:
        return rm if amount == 0 else "%s, lsl #%d" % (rm, amount)
    if kind == 1:
        return "%s, lsr #%d" % (rm, amount if amount else 32)
    if kind == 2:
        return "%s, asr #%d" % (rm, amount if amount else 32)
    return "%s, rrx" % rm if amount == 0 else "%s, ror #%d" % (rm, amount)


def operand2(w):
    """Format the ARM shifter operand (bit 25 chooses immediate)."""
    if w & (1 << 25):
        value = ror32(w & 0xff, ((w >> 8) & 0xf) * 2)
        return imm(value)
    rm = reg(w & 0xf)
    kind = (w >> 5) & 3
    if not (w & 0x10):
        return shift_text(rm, kind, (w >> 7) & 0x1f)
    return "%s, %s %s" % (rm, SHIFT[kind], reg((w >> 8) & 0xf))


def shifted_reg(w):
    """Format a register offset for LDR/STR (bit 4 is always zero)."""
    return shift_text(reg(w & 0xf), (w >> 5) & 3, (w >> 7) & 0x1f)


def offset_text(base_off, up, register=False):
    if up:
        return base_off
    if register:
        return "-" + base_off
    return "#-" + base_off[1:]


def transfer_operands(w, rd, rn, off, pre, writeback):
    if pre:
        inner = rn
        if off and off not in ("#0", "r0"):
            inner += ", " + off
        elif off == "r0":
            inner += ", " + off
        return "%s, [%s]%s" % (rd, inner, "!" if writeback else "")
    return "%s, [%s], %s" % (rd, rn, off if off else "#0")


def reglist(mask):
    parts = []
    i = 0
    while i < 16:
        if not (mask >> i) & 1:
            i += 1
            continue
        if i >= 13:
            parts.append(REG[i])
            i += 1
            continue
        j = i
        while j + 1 < 13 and (mask >> (j + 1)) & 1:
            j += 1
        parts.append("r%d" % i if j == i else "r%d-r%d" % (i, j))
        i = j + 1
    return "{" + ", ".join(parts) + "}"


def decode_multiply(w, cond):
    if (w & 0x0fc000f0) == 0x00000090:
        rd, rn = (w >> 16) & 0xf, (w >> 12) & 0xf
        rs, rm = (w >> 8) & 0xf, w & 0xf
        name = ("MLA" if w & (1 << 21) else "MUL") + ("S" if w & (1 << 20) else "")
        ops = "%s, %s, %s" % (reg(rd), reg(rm), reg(rs))
        if w & (1 << 21):
            ops += ", " + reg(rn)
        return suffix_cond(name, cond), ops
    if (w & 0x0f8000f0) == 0x00800090:
        hi, lo = (w >> 16) & 0xf, (w >> 12) & 0xf
        rs, rm = (w >> 8) & 0xf, w & 0xf
        signed = (w >> 22) & 1
        accumulate = (w >> 21) & 1
        name = ("S" if signed else "U") + ("MLAL" if accumulate else "MULL")
        if w & (1 << 20):
            name += "S"
        return suffix_cond(name, cond), "%s, %s, %s, %s" % (
            reg(lo), reg(hi), reg(rm), reg(rs))
    return None


def decode_halfword_multiply(w, cond):
    # bits 27-23 = 00010, bit 20 = 0, bit 7 = 1, bit 4 = 0
    if (w & 0x0f900090) != 0x01000080:
        return None
    rd, rn = (w >> 16) & 0xf, (w >> 12) & 0xf
    rs, rm = (w >> 8) & 0xf, w & 0xf
    group = (w >> 21) & 3
    xy = ("T" if w & 0x20 else "B") + ("T" if w & 0x40 else "B")
    if group == 0:
        return suffix_cond("SMLA" + xy, cond), "%s, %s, %s, %s" % (
            reg(rd), reg(rs), reg(rm), reg(rn))
    if group == 1:
        y = "T" if w & 0x20 else "B"
        if w & 0x40:
            return suffix_cond("SMULW" + y, cond), "%s, %s, %s" % (
                reg(rd), reg(rs), reg(rm))
        return suffix_cond("SMLAW" + y, cond), "%s, %s, %s, %s" % (
            reg(rd), reg(rs), reg(rm), reg(rn))
    if group == 2:
        return suffix_cond("SMLAL" + xy, cond), "%s, %s, %s, %s" % (
            reg(rn), reg(rd), reg(rs), reg(rm))
    return suffix_cond("SMUL" + xy, cond), "%s, %s, %s" % (
        reg(rd), reg(rs), reg(rm))


def decode_halfword_transfer(w, cond):
    # Halfword/signed transfers live in the bit27-25 = 000 space.
    if (w & 0x02000090) != 0x90 or ((w >> 5) & 3) == 0:
        return None
    load = (w >> 20) & 1
    sh = (w >> 5) & 3
    if sh == 1:
        name = "LDRH" if load else "STRH"
    elif sh == 2 and load:
        name = "LDRSB"
    elif sh == 3 and load:
        name = "LDRSH"
    else:
        return None
    pre, up, immediate, writeback = ((w >> 24) & 1, (w >> 23) & 1,
                                    (w >> 22) & 1, (w >> 21) & 1)
    rn, rd = reg((w >> 16) & 0xf), reg((w >> 12) & 0xf)
    if immediate:
        off = imm(((w >> 8) & 0xf) << 4 | (w & 0xf))
    else:
        off = reg(w & 0xf)
    off = offset_text(off, up, register=not immediate)
    return suffix_cond(name, cond), transfer_operands(
        w, rd, rn, off, pre, writeback and pre)


def decode_single_transfer(w, cond):
    # Bit 25 is 0 for an immediate offset and 1 for a register offset.
    immediate = 1 - ((w >> 25) & 1)
    pre, up, byte, writeback, load = ((w >> 24) & 1, (w >> 23) & 1,
                                     (w >> 22) & 1, (w >> 21) & 1,
                                     (w >> 20) & 1)
    rn, rd = reg((w >> 16) & 0xf), reg((w >> 12) & 0xf)
    if immediate:
        off = imm(w & 0xfff)
    else:
        off = shifted_reg(w)
    off = offset_text(off, up, register=not immediate)
    name = ("LDR" if load else "STR") + ("B" if byte else "")
    return suffix_cond(name, cond), transfer_operands(
        w, rd, rn, off, pre, writeback and pre)


def decode_block_transfer(w, cond):
    pre, up, user, writeback, load = ((w >> 24) & 1, (w >> 23) & 1,
                                      (w >> 22) & 1, (w >> 21) & 1,
                                      (w >> 20) & 1)
    mode = "IB" if up and pre else "IA" if up else "DB" if pre else "DA"
    name = ("LDM" if load else "STM") + mode
    ops = "%s%s, %s%s" % (reg((w >> 16) & 0xf), "!" if writeback else "",
                         reglist(w & 0xffff), "^" if user else "")
    return suffix_cond(name, cond), ops


def decode_mrs_msr(w, cond):
    if (w & 0x0fbf0fff) == 0x010f0000:
        psr = "SPSR" if w & (1 << 22) else "CPSR"
        return suffix_cond("MRS", cond), "%s, %s" % (reg((w >> 12) & 0xf), psr)
    if (w & 0x0fb0fff0) == 0x0120f000:
        mask = (w >> 16) & 0xf
        fields = "".join(name for name, bit in PSR_FIELDS if mask & bit)
        psr = "SPSR" if w & (1 << 22) else "CPSR"
        if fields:
            psr += "_" + fields
        return suffix_cond("MSR", cond), "%s, %s" % (psr, reg(w & 0xf))
    if (w & 0x0fb0f000) == 0x0320f000:
        mask = (w >> 16) & 0xf
        fields = "".join(name for name, bit in PSR_FIELDS if mask & bit)
        psr = "SPSR" if w & (1 << 22) else "CPSR"
        if fields:
            psr += "_" + fields
        return suffix_cond("MSR", cond), "%s, %s" % (psr, operand2(w))
    return None


def decode_swap(w, cond):
    if (w & 0x0fb00ff0) != 0x01000090:
        return None
    name = "SWPB" if w & (1 << 22) else "SWP"
    return suffix_cond(name, cond), "%s, %s, [%s]" % (
        reg((w >> 12) & 0xf), reg(w & 0xf), reg((w >> 16) & 0xf))


def decode_data_processing(w, cond):
    opcode = (w >> 21) & 0xf
    set_flags = (w >> 20) & 1
    rn, rd = reg((w >> 16) & 0xf), reg((w >> 12) & 0xf)
    if opcode in (8, 9, 10, 11):
        if not set_flags:
            return None
        return suffix_cond(DP_OPS[opcode], cond), "%s, %s" % (rn, operand2(w))
    name = DP_OPS[opcode] + ("S" if set_flags else "")
    if opcode in (13, 15):
        return suffix_cond(name, cond), "%s, %s" % (rd, operand2(w))
    return suffix_cond(name, cond), "%s, %s, %s" % (rd, rn, operand2(w))


def decode(w, addr):
    cond = (w >> 28) & 0xf
    if cond == 15:
        return None
    category = (w >> 26) & 3
    if category == 0:
        if not (w & 0x10):
            dec = decode_halfword_multiply(w, cond)
            if dec:
                return dec
            dec = decode_mrs_msr(w, cond)
            if dec:
                return dec
        else:
            dec = decode_swap(w, cond)
            if dec:
                return dec
            dec = decode_multiply(w, cond)
            if dec:
                return dec
            dec = decode_halfword_transfer(w, cond)
            if dec:
                return dec
        return decode_data_processing(w, cond)
    if category == 1:
        return decode_single_transfer(w, cond)
    if category == 2:
        if w & (1 << 25):
            offset = w & 0xffffff
            if offset & 0x800000:
                offset -= 0x1000000
            target = (addr + 8 + (offset << 2)) & 0xffffffff
            return suffix_cond("BL" if w & (1 << 24) else "B", cond), "0x%x" % target
        return decode_block_transfer(w, cond)
    if (w & 0x0f000000) == 0x0f000000:
        return suffix_cond("SWI", cond), "0x%x" % (w & 0xffffff)
    return None


def parse_args(argv):
    parser = argparse.ArgumentParser(
        description="Disassemble a raw ARM memory image.")
    parser.add_argument("--bin", required=True, metavar="FILE",
                        help="raw memory image")
    parser.add_argument("--base", type=lambda s: int(s, 0), default=0,
                        metavar="ADDR", help="load address of the image")
    parser.add_argument("--start", type=lambda s: int(s, 0), required=True,
                        metavar="ADDR", help="first virtual address to decode")
    parser.add_argument("--length", type=lambda s: int(s, 0), required=True,
                        metavar="BYTES", help="number of bytes to decode")
    parser.add_argument("--endian", choices=("big", "little"), default="big",
                        help="byte order of the image (default: big, as used "
                             "by 3DO ARM60 dumps)")
    return parser.parse_args(argv)


def main(argv=None):
    args = parse_args(sys.argv[1:] if argv is None else argv)
    with open(args.bin, "rb") as fh:
        image = fh.read()
    offset = args.start - args.base
    if offset < 0 or offset + args.length > len(image):
        raise SystemExit("range 0x%x+0x%x is outside the image (base 0x%x, "
                         "size 0x%x)" % (args.start, args.length, args.base,
                                        len(image)))
    end = args.length & ~3
    for pos in range(0, end, 4):
        addr = (args.start + pos) & 0xffffffff
        word = int.from_bytes(image[offset + pos:offset + pos + 4], args.endian)
        decoded = decode(word, addr)
        if decoded is None:
            text = ".word 0x%08x" % word
        else:
            mnemonic, operands = decoded
            text = ("%-8s%s" % (mnemonic, operands)).rstrip()
        print("%08x: %08x  %s" % (addr, word, text))


if __name__ == "__main__":
    main()
