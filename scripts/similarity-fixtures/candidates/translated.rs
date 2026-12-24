// Synthetic candidate: C switch decoder translated to a Rust match.
pub fn decode_opcode(opcode: u32) -> i32 {
    match opcode {
        0x01 => return 10,
        0x02 => return 20,
        0x03 => return 30,
        _ => return 0,
    }
}
